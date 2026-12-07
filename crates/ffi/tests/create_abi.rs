//! End-to-end C ABI tests for the 5-function Typst PDF creation ABI.

use bolivar::abi::{Code, ErrorOut, bolivar_debug_live_handles, bolivar_error_free};
use bolivar::batch::{Batch, BatchHeader, Elem, bolivar_batch_free, compile as compile_schema};
use bolivar::create::{
    CompilerHandle, FontPackHandle, KIND_HTML, KIND_MARKDOWN, KIND_TYPST, KIND_TYPST_FILE,
    NamedBlob, bolivar_compile, bolivar_compiler_free, bolivar_compiler_new,
    bolivar_font_pack_free, bolivar_font_pack_new,
};

fn blob_kv(k: &str, v: &[u8]) -> NamedBlob {
    NamedBlob {
        name: k.as_ptr(),
        name_len: k.len() as i64,
        data: v.as_ptr(),
        data_len: v.len() as i64,
    }
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bolivar_ffi_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

unsafe fn read_utf16(ptr: *const u16, len: i64) -> String {
    if ptr.is_null() || len <= 0 {
        return String::new();
    }
    let units = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    String::from_utf16_lossy(units)
}

unsafe fn make_font_pack() -> *mut FontPackHandle {
    let dir = temp_dir("fonts");
    let paths: Vec<String> = typst_assets::fonts()
        .enumerate()
        .map(|(i, data)| {
            let path = dir.join(format!("font{i}.bin"));
            std::fs::write(&path, data).unwrap();
            path.to_str().unwrap().to_owned()
        })
        .collect();
    let json = serde_json::to_vec(&paths).unwrap();
    let mut pack: *mut FontPackHandle = std::ptr::null_mut();
    let mut err = ErrorOut::default();
    let code =
        unsafe { bolivar_font_pack_new(json.as_ptr(), json.len() as i64, &mut pack, &mut err) };
    assert_eq!(code, Code::Ok as i32);
    assert!(!pack.is_null());
    unsafe { bolivar_error_free(&mut err) };
    std::fs::remove_dir_all(&dir).unwrap();
    pack
}

unsafe fn make_test_compiler() -> *mut CompilerHandle {
    let pack = unsafe { make_font_pack() };
    let cfg = br#"{"system_fonts":false,"embedded_fonts":true}"#;
    let mut compiler: *mut CompilerHandle = std::ptr::null_mut();
    let mut err = ErrorOut::default();
    let code = unsafe {
        bolivar_compiler_new(
            cfg.as_ptr(),
            cfg.len() as i64,
            std::ptr::null(),
            0,
            pack,
            &mut compiler,
            &mut err,
        )
    };
    assert_eq!(code, Code::Ok as i32);
    assert!(!compiler.is_null());
    unsafe {
        bolivar_error_free(&mut err);
        bolivar_font_pack_free(pack);
    }
    compiler
}

unsafe fn read_pdf_from_batch(batch: *mut Batch) -> (Vec<u8>, i64) {
    let header = unsafe { &*(batch as *const BatchHeader) };
    assert_eq!(header.kind, compile_schema::KIND);
    let cols = unsafe { std::slice::from_raw_parts(header.cols, header.ncols as usize) };
    let ints_desc = &cols[bolivar::batch::common::INTS];
    assert_eq!(ints_desc.elem, Elem::I64 as u32);
    let ints =
        unsafe { std::slice::from_raw_parts(ints_desc.ptr as *const i64, ints_desc.len as usize) };
    let page_count = ints[compile_schema::Int::PageCount as usize];

    let pdf_desc = &cols[compile_schema::Col::Pdf as usize];
    assert_eq!(pdf_desc.elem, Elem::U8 as u32);
    let pdf = unsafe { std::slice::from_raw_parts(pdf_desc.ptr, pdf_desc.len as usize) }.to_vec();
    (pdf, page_count)
}

#[test]
fn ffi_hybrid_compile_typst_file_markdown_html_errors_and_zero_leaks() {
    let before = bolivar_debug_live_handles();

    unsafe {
        let compiler = make_test_compiler();

        // 1. Typst source with inputs + virtual data.json + PDF/A-2b
        let src = r#"#set document(title: "FFI")
#let d = json("data.json")
= Hello #sys.inputs.who (#d.val)"#;
        let opts = br#"{"inputs":{"who":"FFI"},"pdf_standards":["a-2b"],"creator":"bolivar-ffi"}"#;
        let files = [blob_kv("data.json", br#"{"val":42}"#)];
        let mut batch: *mut Batch = std::ptr::null_mut();
        let mut err = ErrorOut::default();
        let code = bolivar_compile(
            compiler,
            KIND_TYPST,
            src.as_ptr(),
            src.len() as i64,
            opts.as_ptr(),
            opts.len() as i64,
            files.as_ptr(),
            files.len() as i64,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::Ok as i32);
        let (pdf, pages) = read_pdf_from_batch(batch);
        assert_eq!(pages, 1);
        assert!(pdf.starts_with(b"%PDF-"));
        let txt = bolivar_core::extract::extract_text(&pdf, None).unwrap();
        assert!(txt.contains("Hello FFI (42)"), "got: {txt}");
        bolivar_batch_free(batch);
        bolivar_error_free(&mut err);

        // 2. Typst with NULL options_json fast path
        let minimal = "= Fast Path";
        batch = std::ptr::null_mut();
        let code = bolivar_compile(
            compiler,
            KIND_TYPST,
            minimal.as_ptr(),
            minimal.len() as i64,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::Ok as i32);
        bolivar_batch_free(batch);
        bolivar_error_free(&mut err);

        // 3. Markdown + style
        let md = "# FFI Markdown\n\nParagraph.";
        let md_opts = br#"{"style":{"title":"MD","paper":"a4","margin":"15mm"}}"#;
        batch = std::ptr::null_mut();
        let code = bolivar_compile(
            compiler,
            KIND_MARKDOWN,
            md.as_ptr(),
            md.len() as i64,
            md_opts.as_ptr(),
            md_opts.len() as i64,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::Ok as i32);
        let (pdf, _) = read_pdf_from_batch(batch);
        assert!(
            bolivar_core::extract::extract_text(&pdf, None)
                .unwrap()
                .contains("FFI Markdown")
        );
        bolivar_batch_free(batch);
        bolivar_error_free(&mut err);

        // 4. HTML + custom paper_size
        let html = "<h1>FFI HTML</h1><p>Works.</p>";
        let html_opts = br#"{"style":{"paper_size":[400,600]}}"#;
        batch = std::ptr::null_mut();
        let code = bolivar_compile(
            compiler,
            KIND_HTML,
            html.as_ptr(),
            html.len() as i64,
            html_opts.as_ptr(),
            html_opts.len() as i64,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::Ok as i32);
        let (pdf, _) = read_pdf_from_batch(batch);
        assert!(
            bolivar_core::extract::extract_text(&pdf, None)
                .unwrap()
                .contains("FFI HTML")
        );
        bolivar_batch_free(batch);
        bolivar_error_free(&mut err);

        // 5. File compile
        let dir = temp_dir("typst_file");
        let typ = dir.join("hello.typ");
        std::fs::write(&typ, "= From File").unwrap();
        let path_str = typ.to_str().unwrap();
        batch = std::ptr::null_mut();
        let code = bolivar_compile(
            compiler,
            KIND_TYPST_FILE,
            path_str.as_ptr(),
            path_str.len() as i64,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::Ok as i32);
        bolivar_batch_free(batch);
        bolivar_error_free(&mut err);
        std::fs::remove_dir_all(&dir).unwrap();

        // 6. Exact field error on unknown JSON option & style on Typst
        let bad_opt = br#"{"bogus_opt":1}"#;
        batch = std::ptr::null_mut();
        let code = bolivar_compile(
            compiler,
            KIND_TYPST,
            minimal.as_ptr(),
            minimal.len() as i64,
            bad_opt.as_ptr(),
            bad_opt.len() as i64,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::InvalidArgument as i32);
        assert!(batch.is_null());
        assert_eq!(read_utf16(err.field, err.field_len), "bogus_opt");
        bolivar_error_free(&mut err);

        let bad_style = br#"{"style":{"title":"No"}}"#;
        let code = bolivar_compile(
            compiler,
            KIND_TYPST,
            minimal.as_ptr(),
            minimal.len() as i64,
            bad_style.as_ptr(),
            bad_style.len() as i64,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::InvalidArgument as i32);
        assert_eq!(read_utf16(err.field, err.field_len), "style");
        bolivar_error_free(&mut err);

        // 6b. Eager style validation preserves exact JSON field names (incl. shadowed margin)
        for (payload, expected_field) in [
            (
                br#"{"style":{"paper_size":[-10,100]}}"#.as_slice(),
                "paper_size",
            ),
            (
                br#"{"style":{"font_size_pt":0}}"#.as_slice(),
                "font_size_pt",
            ),
            (
                br#"{"style":{"margin_top":"bogus"}}"#.as_slice(),
                "margin_top",
            ),
            (
                br#"{"style":{"margin":"bogus","margin_top":"10mm","margin_right":"10mm","margin_bottom":"10mm","margin_left":"10mm"}}"#
                    .as_slice(),
                "margin",
            ),
        ] {
            batch = std::ptr::null_mut();
            let code = bolivar_compile(
                compiler,
                KIND_MARKDOWN,
                md.as_ptr(),
                md.len() as i64,
                payload.as_ptr(),
                payload.len() as i64,
                std::ptr::null(),
                0,
                &mut batch,
                &mut err,
            );
            assert_eq!(code, Code::InvalidArgument as i32);
            assert!(batch.is_null());
            assert_eq!(read_utf16(err.field, err.field_len), expected_field);
            bolivar_error_free(&mut err);
        }

        // 7. CompileError returns diagnostic batch
        let broken = "= Ok\n#let z = missing_var\n";
        batch = std::ptr::null_mut();
        let code = bolivar_compile(
            compiler,
            KIND_TYPST,
            broken.as_ptr(),
            broken.len() as i64,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            &mut batch,
            &mut err,
        );
        assert_eq!(code, Code::CompileError as i32);
        assert!(!batch.is_null());
        bolivar_batch_free(batch);
        bolivar_error_free(&mut err);

        bolivar_compiler_free(compiler);
    }

    assert_eq!(bolivar_debug_live_handles(), before);
}
