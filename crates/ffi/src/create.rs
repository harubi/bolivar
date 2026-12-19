//! C ABI for Typst-powered PDF creation (`bolivar-typst`).
//!
//! Exports 5 functions + 1 binary-blob struct (`NamedBlob`):
//! - `bolivar_font_pack_new` / `bolivar_font_pack_free`: lazy open-FD fallback font pack
//! - `bolivar_compiler_new` / `bolivar_compiler_free`: reusable thread-safe `Compiler`
//! - `bolivar_compile`: unified hybrid compile entry point (`kind`, raw UTF-8 `source`,
//!   optional `options_json` with NULL zero-serde fast path, raw `NamedBlob[]` virtual files)
//!
//! Compile results and structured diagnostics return through columnar `Batch` kind `compile` (9),
//! reusing `bolivar_batch_free`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use bolivar_typst::typst_emit::validate_length;
use bolivar_typst::{
    CompileOptions, CompileOutput, Compiler, Diagnostic, DocumentStyle, FallbackFonts,
    FontCollection, FontOptions, PaperSize, PdfStandard, Severity,
};
use serde_json::{Map, Value};

use crate::abi::{
    ErrorOut, FfiError, FfiResult, free_handle, guard, handle_ref, require_out, slice,
    validate_path, write_handle,
};
use crate::batch::{Batch, Builder, compile as schema, to_i32};

/// Source kinds accepted by [`bolivar_compile`].
pub const KIND_TYPST: u32 = 1;
pub const KIND_TYPST_FILE: u32 = 2;
pub const KIND_MARKDOWN: u32 = 3;
pub const KIND_HTML: u32 = 4;

/// Compile kind names and codes exported through `bolivar_describe("CompileKind")`.
pub const COMPILE_KINDS: [(&str, u32); 4] = [
    ("TYPST", KIND_TYPST),
    ("TYPST_FILE", KIND_TYPST_FILE),
    ("MARKDOWN", KIND_MARKDOWN),
    ("HTML", KIND_HTML),
];

/// A named UTF-8/byte pair passed across FFI for raw virtual files and in-memory font bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NamedBlob {
    pub name: *const u8,
    pub name_len: i64,
    pub data: *const u8,
    pub data_len: i64,
}

/// Opaque lazy fallback font pack (`Send + Sync`).
pub struct FontPackHandle {
    fonts: FallbackFonts,
}

/// Opaque reusable Typst compiler handle holding cached fonts (`Send + Sync`).
pub struct CompilerHandle {
    compiler: Compiler,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<FontPackHandle>();
    assert_send_sync::<CompilerHandle>();
};

unsafe fn utf8_str<'a>(ptr: *const u8, len: i64, field: &'static str) -> FfiResult<&'a str> {
    let bytes = unsafe { slice(ptr, len, field)? };
    std::str::from_utf8(bytes).map_err(|_| FfiError::invalid(field, "must be valid UTF-8"))
}

unsafe fn clear_out<T>(out: *mut *mut T, field: &'static str) -> FfiResult<()> {
    require_out(out, field)?;
    unsafe { out.write(std::ptr::null_mut()) };
    Ok(())
}

unsafe fn opt_json_object(
    ptr: *const u8,
    len: i64,
    field: &'static str,
) -> FfiResult<Option<Map<String, Value>>> {
    if len < 0 {
        return Err(FfiError::invalid(field, "length is negative"));
    }
    if ptr.is_null() {
        return if len == 0 {
            Ok(None)
        } else {
            Err(FfiError::invalid(field, "pointer is null"))
        };
    }
    if len == 0 {
        return Ok(None);
    }
    let text = unsafe { utf8_str(ptr, len, field)? };
    let val: Value = serde_json::from_str(text)
        .map_err(|e| FfiError::invalid(field, format!("invalid JSON: {e}")))?;
    match val {
        Value::Object(map) => Ok(Some(map)),
        _ => Err(FfiError::invalid(field, "must be a JSON object")),
    }
}

fn json_bool(v: &Value, field: &'static str) -> FfiResult<bool> {
    v.as_bool()
        .ok_or_else(|| FfiError::invalid(field, format!("{field} must be a boolean")))
}

fn json_str<'a>(v: &'a Value, field: &'static str) -> FfiResult<&'a str> {
    v.as_str()
        .ok_or_else(|| FfiError::invalid(field, format!("{field} must be a string")))
}

fn json_f64(v: &Value, field: &'static str) -> FfiResult<f64> {
    v.as_f64()
        .ok_or_else(|| FfiError::invalid(field, format!("{field} must be a number")))
}

fn json_string_vec(v: &Value, field: &'static str) -> FfiResult<Vec<String>> {
    let arr = v
        .as_array()
        .ok_or_else(|| FfiError::invalid(field, format!("{field} must be an array of strings")))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(json_str(item, field)?.to_owned());
    }
    Ok(out)
}

fn parse_font_config(
    config: Option<Map<String, Value>>,
    font_blobs: &[NamedBlob],
) -> FfiResult<FontOptions> {
    let mut opts = FontOptions::default();
    if let Some(map) = config {
        for (k, v) in map {
            match k.as_str() {
                "system_fonts" => opts.system_fonts = json_bool(&v, "system_fonts")?,
                "embedded_fonts" => opts.embedded_fonts = json_bool(&v, "embedded_fonts")?,
                "font_paths" => {
                    opts.font_paths = json_string_vec(&v, "font_paths")?
                        .into_iter()
                        .map(PathBuf::from)
                        .collect();
                }
                _ => {
                    return Err(FfiError::invalid(
                        k.clone(),
                        format!("unknown font config field '{k}'"),
                    ));
                }
            }
        }
    }
    if !font_blobs.is_empty() {
        opts.font_bytes = Vec::with_capacity(font_blobs.len());
        for blob in font_blobs {
            let bytes = unsafe { slice(blob.data, blob.data_len, "font_bytes")? };
            opts.font_bytes.push(bytes.to_vec());
        }
    }
    Ok(opts)
}

fn parse_document_style(map: Map<String, Value>) -> FfiResult<DocumentStyle> {
    let mut style = DocumentStyle::default();
    let mut has_paper = false;
    let mut has_paper_size = false;
    let mut uniform_margin: Option<String> = None;
    let mut margin_top: Option<String> = None;
    let mut margin_right: Option<String> = None;
    let mut margin_bottom: Option<String> = None;
    let mut margin_left: Option<String> = None;

    for (k, v) in map {
        match k.as_str() {
            "title" => style.title = Some(json_str(&v, "title")?.to_owned()),
            "authors" => style.authors = json_string_vec(&v, "authors")?,
            "description" => style.description = Some(json_str(&v, "description")?.to_owned()),
            "keywords" => style.keywords = json_string_vec(&v, "keywords")?,
            "paper" => {
                has_paper = true;
                style.paper = PaperSize::parse(json_str(&v, "paper")?)?;
            }
            "paper_size" => {
                has_paper_size = true;
                let arr = v.as_array().ok_or_else(|| {
                    FfiError::invalid("paper_size", "paper_size must be [width_pt, height_pt]")
                })?;
                if arr.len() != 2 {
                    return Err(FfiError::invalid(
                        "paper_size",
                        "paper_size must have exactly 2 numbers",
                    ));
                }
                let width_pt = json_f64(&arr[0], "paper_size")?;
                let height_pt = json_f64(&arr[1], "paper_size")?;
                if width_pt <= 0.0 || height_pt <= 0.0 {
                    return Err(FfiError::invalid(
                        "paper_size",
                        "paper_size width and height must be positive finite numbers",
                    ));
                }
                style.paper = PaperSize::Custom {
                    width_pt,
                    height_pt,
                };
            }
            "landscape" => style.landscape = json_bool(&v, "landscape")?,
            "margin" => {
                let raw = json_str(&v, "margin")?;
                uniform_margin = Some(validate_length("margin", raw, true)?);
            }
            "margin_top" => {
                let raw = json_str(&v, "margin_top")?;
                margin_top = Some(validate_length("margin_top", raw, true)?);
            }
            "margin_right" => {
                let raw = json_str(&v, "margin_right")?;
                margin_right = Some(validate_length("margin_right", raw, true)?);
            }
            "margin_bottom" => {
                let raw = json_str(&v, "margin_bottom")?;
                margin_bottom = Some(validate_length("margin_bottom", raw, true)?);
            }
            "margin_left" => {
                let raw = json_str(&v, "margin_left")?;
                margin_left = Some(validate_length("margin_left", raw, true)?);
            }
            "font" => style.font = Some(json_str(&v, "font")?.to_owned()),
            "font_size_pt" => {
                let pt = json_f64(&v, "font_size_pt")?;
                if pt <= 0.0 {
                    return Err(FfiError::invalid(
                        "font_size_pt",
                        "font_size_pt must be a positive finite number",
                    ));
                }
                style.font_size_pt = Some(pt);
            }
            "lang" => style.lang = Some(json_str(&v, "lang")?.to_owned()),
            "header" => style.header = Some(json_str(&v, "header")?.to_owned()),
            "footer" => style.footer = Some(json_str(&v, "footer")?.to_owned()),
            "page_numbering" => {
                style.page_numbering = Some(json_str(&v, "page_numbering")?.to_owned());
            }
            _ => {
                return Err(FfiError::invalid(
                    k.clone(),
                    format!("unknown document style field '{k}'"),
                ));
            }
        }
    }

    if has_paper && has_paper_size {
        return Err(FfiError::invalid(
            "paper",
            "cannot set both named paper and custom paper_size",
        ));
    }
    if let Some(u) = uniform_margin {
        style.margin.top = u.clone();
        style.margin.right = u.clone();
        style.margin.bottom = u.clone();
        style.margin.left = u;
    }
    if let Some(v) = margin_top {
        style.margin.top = v;
    }
    if let Some(v) = margin_right {
        style.margin.right = v;
    }
    if let Some(v) = margin_bottom {
        style.margin.bottom = v;
    }
    if let Some(v) = margin_left {
        style.margin.left = v;
    }
    Ok(style)
}

fn parse_compile_options(
    options: Option<Map<String, Value>>,
    files: &[NamedBlob],
    allow_style: bool,
) -> FfiResult<(CompileOptions, DocumentStyle)> {
    let mut opts = CompileOptions::default();
    let mut style = DocumentStyle::default();

    if let Some(map) = options {
        for (k, v) in map {
            match k.as_str() {
                "root" => opts.root = Some(PathBuf::from(json_str(&v, "root")?)),
                "package_root" => {
                    opts.package_root = Some(PathBuf::from(json_str(&v, "package_root")?));
                }
                "inputs" => {
                    let obj = v.as_object().ok_or_else(|| {
                        FfiError::invalid("inputs", "inputs must be an object of strings")
                    })?;
                    let mut map = BTreeMap::new();
                    for (ik, iv) in obj {
                        map.insert(ik.clone(), json_str(iv, "inputs")?.to_owned());
                    }
                    opts.inputs = map;
                }
                "pdf_standards" => {
                    let raw = json_string_vec(&v, "pdf_standards")?;
                    let mut stds = Vec::with_capacity(raw.len());
                    for s in raw {
                        stds.push(s.parse::<PdfStandard>()?);
                    }
                    opts.pdf.standards = stds;
                }
                "tagged" => opts.pdf.tagged = Some(json_bool(&v, "tagged")?),
                "page_ranges" => {
                    opts.pdf.page_ranges = Some(json_str(&v, "page_ranges")?.to_owned());
                }
                "creator" => opts.pdf.creator = Some(json_str(&v, "creator")?.to_owned()),
                "ident" => opts.pdf.ident = Some(json_str(&v, "ident")?.to_owned()),
                "creation_timestamp" => {
                    let ts = v.as_i64().ok_or_else(|| {
                        FfiError::invalid(
                            "creation_timestamp",
                            "creation_timestamp must be a 64-bit integer",
                        )
                    })?;
                    opts.creation_timestamp = Some(ts);
                }
                "style" => {
                    if !allow_style {
                        return Err(FfiError::invalid(
                            "style",
                            "style applies only to Markdown and HTML compilation",
                        ));
                    }
                    let obj = match v {
                        Value::Object(m) => m,
                        _ => {
                            return Err(FfiError::invalid("style", "style must be a JSON object"));
                        }
                    };
                    style = parse_document_style(obj)?;
                }
                _ => {
                    return Err(FfiError::invalid(
                        k.clone(),
                        format!("unknown compile option '{k}'"),
                    ));
                }
            }
        }
    }

    for blob in files {
        let name = unsafe { utf8_str(blob.name, blob.name_len, "files")? };
        let data = unsafe { slice(blob.data, blob.data_len, "files")? };
        opts = opts.with_file(name, data.to_vec());
    }

    Ok((opts, style))
}

fn build_compile_batch(pdf: Vec<u8>, page_count: usize, diags: &[Diagnostic]) -> FfiResult<Batch> {
    let mut b = Builder::new(&schema::SCHEMA);
    b.int(schema::Int::PageCount, page_count as i64);
    *b.u8s(schema::Col::Pdf) = pdf;

    for diag in diags {
        let sev = match diag.severity {
            Severity::Warning => 0,
            Severity::Error => 1,
        };
        let msg_id = b.intern(0, &diag.message)?;
        let file_id = b.intern_opt(1, diag.file.as_deref())?;
        let line = diag.line.and_then(|n| i32::try_from(n).ok()).unwrap_or(-1);
        let col = diag
            .column
            .and_then(|n| i32::try_from(n).ok())
            .unwrap_or(-1);

        let hint_start = to_i32(b.i32s(schema::Col::DiagHints).len(), "diag_hints")?;
        for hint in &diag.hints {
            let hid = b.intern(2, hint)?;
            b.i32s(schema::Col::DiagHints).push(hid);
        }
        let hint_end = to_i32(b.i32s(schema::Col::DiagHints).len(), "diag_hints")?;

        b.i32s(schema::Col::DiagSeverity).push(sev);
        b.i32s(schema::Col::DiagMessage).push(msg_id);
        b.i32s(schema::Col::DiagFile).push(file_id);
        b.i32s(schema::Col::DiagLine).push(line);
        b.i32s(schema::Col::DiagColumn).push(col);
        b.i32s(schema::Col::DiagHintRange)
            .extend([hint_start, hint_end]);
    }

    Ok(b.finish()?.into_batch())
}

unsafe fn finish_compile(
    result: bolivar_typst::Result<CompileOutput>,
    out_batch: *mut *mut Batch,
) -> FfiResult<()> {
    match result {
        Ok(output) => {
            let batch = build_compile_batch(output.pdf, output.page_count, &output.warnings)?;
            unsafe { write_handle(out_batch, "out_batch", batch) }
        }
        Err(err) => {
            let diags = err.diagnostics();
            if !diags.is_empty() {
                let batch = build_compile_batch(Vec::new(), 0, diags)?;
                unsafe { write_handle(out_batch, "out_batch", batch)? };
            }
            Err(err.into())
        }
    }
}

// ---- 1-2. Bundled fallback font pack ---------------------------------------

/// Index fallback font files from a UTF-8 JSON array of filesystem paths.
///
/// # Safety
/// `paths_json` must cover `paths_json_len` readable bytes; `out_pack` must be writable;
/// `err` may be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bolivar_font_pack_new(
    paths_json: *const u8,
    paths_json_len: i64,
    out_pack: *mut *mut FontPackHandle,
    err: *mut ErrorOut,
) -> i32 {
    unsafe {
        guard(err, || {
            clear_out(out_pack, "out_pack")?;
            let text = utf8_str(paths_json, paths_json_len, "paths")?;
            let val: Value = serde_json::from_str(text)
                .map_err(|e| FfiError::invalid("paths", format!("invalid JSON: {e}")))?;
            let paths = json_string_vec(&val, "paths")?
                .into_iter()
                .map(PathBuf::from);
            let fonts = FallbackFonts::from_paths(paths)?;
            write_handle(out_pack, "out_pack", FontPackHandle { fonts })
        })
    }
}

/// Free a fallback font pack handle. Null is ignored.
///
/// # Safety
/// `pack` must be null or a live handle from [`bolivar_font_pack_new`], freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bolivar_font_pack_free(pack: *mut FontPackHandle) {
    unsafe { free_handle(pack) };
}

// ---- 3-4. Reusable Compiler lifecycle --------------------------------------

/// Create a reusable, thread-safe Typst compiler with cached fonts.
///
/// # Safety
/// `config_json` and `fallback` may be null; `font_blobs` must cover `font_blobs_len` entries;
/// `out_compiler` must be writable; `err` may be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bolivar_compiler_new(
    config_json: *const u8,
    config_json_len: i64,
    font_blobs: *const NamedBlob,
    font_blobs_len: i64,
    fallback: *const FontPackHandle,
    out_compiler: *mut *mut CompilerHandle,
    err: *mut ErrorOut,
) -> i32 {
    unsafe {
        guard(err, || {
            clear_out(out_compiler, "out_compiler")?;
            let config = opt_json_object(config_json, config_json_len, "config")?;
            let blobs = slice(font_blobs, font_blobs_len, "font_bytes")?;
            let font_opts = parse_font_config(config, blobs)?;
            let fallback_fonts = if fallback.is_null() {
                None
            } else {
                Some(&handle_ref(fallback)?.fonts)
            };
            let collection =
                FontCollection::from_options_with_fallback(&font_opts, fallback_fonts)?;
            let compiler = Compiler::from_collection(Arc::new(collection));
            write_handle(out_compiler, "out_compiler", CompilerHandle { compiler })
        })
    }
}

/// Free a compiler handle. Null is ignored.
///
/// # Safety
/// `compiler` must be null or a live handle from [`bolivar_compiler_new`], freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bolivar_compiler_free(compiler: *mut CompilerHandle) {
    unsafe { free_handle(compiler) };
}

// ---- 5. Unified hybrid compile entry point ---------------------------------

/// Compile Typst source, a `.typ` file, Markdown, or semantic HTML to PDF.
///
/// `kind`: `1` = Typst source, `2` = Typst file path, `3` = Markdown, `4` = HTML.
/// `source`/`source_len` is raw UTF-8 (never JSON-escaped).
/// `options_json` may be null or empty for default options (skips JSON parsing).
/// `files`/`files_len` holds raw virtual files (`NamedBlob.name` = virtual path, `data` = bytes).
///
/// # Ownership of `*out_batch`
/// `*out_batch` is cleared to NULL on entry. On `Code::Ok`, `*out_batch` receives the compiled
/// PDF batch. On `Code::CompileError` (14), if structured Typst diagnostics were produced,
/// `*out_batch` ALSO receives a diagnostic-only batch (with empty PDF column) so the caller can
/// read file/line/column/hint details. In BOTH cases, whenever `*out_batch` is non-NULL on return,
/// the caller owns the handle and MUST free it with `bolivar_batch_free`.
///
/// # Safety
/// `compiler` must be a live handle; pointer/length pairs must be readable;
/// `out_batch` must be writable; `err` may be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bolivar_compile(
    compiler: *const CompilerHandle,
    kind: u32,
    source: *const u8,
    source_len: i64,
    options_json: *const u8,
    options_json_len: i64,
    files: *const NamedBlob,
    files_len: i64,
    out_batch: *mut *mut Batch,
    err: *mut ErrorOut,
) -> i32 {
    unsafe {
        guard(err, || {
            clear_out(out_batch, "out_batch")?;
            let comp = &handle_ref(compiler)?.compiler;
            let src_field = match kind {
                KIND_TYPST => "source",
                KIND_TYPST_FILE => "path",
                KIND_MARKDOWN => "markdown",
                KIND_HTML => "html",
                _ => {
                    return Err(FfiError::invalid(
                        "kind",
                        format!("unknown compile kind {kind}"),
                    ));
                }
            };
            let src = utf8_str(source, source_len, src_field)?;
            if kind == KIND_TYPST_FILE {
                validate_path(src)?;
            }
            let raw_opts = opt_json_object(options_json, options_json_len, "options")?;
            let file_blobs = slice(files, files_len, "files")?;
            let allow_style = matches!(kind, KIND_MARKDOWN | KIND_HTML);
            let (opts, style) = parse_compile_options(raw_opts, file_blobs, allow_style)?;

            let result = match kind {
                KIND_TYPST => comp.compile_source(src, &opts),
                KIND_TYPST_FILE => comp.compile_file(src, &opts),
                KIND_MARKDOWN => comp.compile_markdown(src, &style, &opts),
                KIND_HTML => comp.compile_html(src, &style, &opts),
                _ => unreachable!(),
            };
            finish_compile(result, out_batch)
        })
    }
}
