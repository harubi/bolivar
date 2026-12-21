//! High-level compilation entry points and reusable `Compiler`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use typst::foundations::Smart;
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, PdfStandards};

use crate::error::{Diagnostic, Result, TypstError};
use crate::fonts::{FontCollection, FontOptions};
#[cfg(feature = "html")]
use crate::html::html_to_typst;
#[cfg(feature = "markdown")]
use crate::markdown::markdown_to_typst;
use crate::options::{CompileOptions, PdfExportOptions, parse_page_ranges};
#[cfg(any(feature = "markdown", feature = "html"))]
use crate::typst_emit::DocumentStyle;
use crate::world::BolivarWorld;

/// Output of a successful PDF compilation.
#[derive(Debug, Clone)]
pub struct CompileOutput {
    /// Exported PDF bytes.
    pub pdf: Vec<u8>,
    /// Number of laid-out pages in the compiled document (before `page_ranges` filtering).
    pub page_count: usize,
    /// Non-fatal compiler warnings.
    pub warnings: Vec<Diagnostic>,
}

/// Reusable, thread-safe Typst compiler holding a cached [`FontCollection`].
///
/// Constructing a `Compiler` once and reusing it across compilations avoids
/// repeatedly scanning system or custom font directories.
#[derive(Clone)]
pub struct Compiler {
    fonts: Arc<FontCollection>,
}

impl Compiler {
    /// Create a compiler using the process-wide default cached font collection.
    pub fn with_default_fonts() -> Self {
        Self {
            fonts: FontCollection::shared_default(),
        }
    }

    /// Create a compiler with explicit [`FontOptions`].
    pub fn new(fonts: &FontOptions) -> Result<Self> {
        let collection = if fonts.is_default() {
            FontCollection::shared_default()
        } else {
            Arc::new(FontCollection::from_options(fonts)?)
        };
        Ok(Self { fonts: collection })
    }

    /// Create a compiler from an existing shared [`FontCollection`].
    pub fn from_collection(fonts: Arc<FontCollection>) -> Self {
        Self { fonts }
    }

    /// Access the cached font collection.
    pub fn fonts(&self) -> &Arc<FontCollection> {
        &self.fonts
    }

    fn compile_in_memory(
        &self,
        source: &str,
        main_name: &str,
        options: &CompileOptions,
        extra_files: BTreeMap<String, Vec<u8>>,
    ) -> Result<CompileOutput> {
        let world = BolivarWorld::from_source(
            source,
            main_name,
            options,
            extra_files,
            Arc::clone(&self.fonts),
        )?;
        compile_world(&world, &options.pdf)
    }

    /// Compile an in-memory Typst markup string to PDF.
    pub fn compile_source(&self, source: &str, options: &CompileOptions) -> Result<CompileOutput> {
        self.compile_in_memory(source, "main.typ", options, BTreeMap::new())
    }

    /// Compile a `.typ` file on disk to PDF.
    pub fn compile_file(
        &self,
        path: impl AsRef<Path>,
        options: &CompileOptions,
    ) -> Result<CompileOutput> {
        let world = BolivarWorld::from_file(path.as_ref(), options, Arc::clone(&self.fonts))?;
        compile_world(&world, &options.pdf)
    }

    /// Compile Markdown (CommonMark + GFM) to PDF.
    ///
    /// Note: `options.root` is respected only if explicitly set by the caller; by default
    /// (`root: None`), Markdown cannot read arbitrary files from the host filesystem.
    #[cfg(feature = "markdown")]
    pub fn compile_markdown(
        &self,
        markdown: &str,
        style: &DocumentStyle,
        options: &CompileOptions,
    ) -> Result<CompileOutput> {
        let (source, extracted_files) = markdown_to_typst(markdown, style)?;
        self.compile_in_memory(&source, "markdown.typ", options, extracted_files)
    }

    /// Compile semantic HTML to PDF.
    #[cfg(feature = "html")]
    pub fn compile_html(
        &self,
        html: &str,
        style: &DocumentStyle,
        options: &CompileOptions,
    ) -> Result<CompileOutput> {
        let (source, extracted_files) = html_to_typst(html, style)?;
        self.compile_in_memory(&source, "html.typ", options, extracted_files)
    }
}

/// Periodic, non-blocking-to-peers eviction guard.
///
/// Calling `typst::comemo::evict` on *every* compile acquires global write locks across
/// comemo's memo caches and clears active accelerators, causing severe negative scaling
/// under concurrent load. Evicting once every `EVICT_INTERVAL` compiles with a small
/// `EVICT_MAX_AGE` (1 interval, so cold one-shot entries expire within 1–2 intervals
/// while hot shared templates/fonts reset their age on every hit) keeps memory bounded
/// in long-running servers while preserving multi-core throughput.
static COMPILE_COUNT: AtomicU64 = AtomicU64::new(0);
static EVICTING: AtomicBool = AtomicBool::new(false);
const EVICT_INTERVAL: u64 = 64;
const EVICT_MAX_AGE: usize = 1;

struct EvictOnDrop;

impl Drop for EvictOnDrop {
    fn drop(&mut self) {
        let n = COMPILE_COUNT
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        if n.is_multiple_of(EVICT_INTERVAL)
            && EVICTING
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        {
            struct Reset;
            impl Drop for Reset {
                fn drop(&mut self) {
                    EVICTING.store(false, Ordering::Release);
                }
            }
            let _reset = Reset;
            typst::comemo::evict(EVICT_MAX_AGE);
        }
    }
}

fn build_pdf_options(world: &BolivarWorld, pdf_opts: &PdfExportOptions) -> Result<PdfOptions> {
    let standards = if pdf_opts.standards.is_empty() {
        PdfStandards::default()
    } else {
        let list: Vec<typst_pdf::PdfStandard> =
            pdf_opts.standards.iter().map(|s| s.to_typst()).collect();
        PdfStandards::new(&list)
            .map_err(|err| TypstError::invalid_option("pdf_standards", err.message().to_string()))?
    };

    let page_ranges = match &pdf_opts.page_ranges {
        Some(spec) => Some(parse_page_ranges(spec)?),
        None => None,
    };

    let tagged = pdf_opts.tagged.unwrap_or(page_ranges.is_none());
    if tagged && page_ranges.is_some() {
        return Err(TypstError::invalid_option(
            "tagged",
            "tagged PDF output is incompatible with page ranges",
        ));
    }

    let ident = match &pdf_opts.ident {
        Some(id) => Smart::Custom(id.clone()),
        None => Smart::Auto,
    };

    let creator = match &pdf_opts.creator {
        Some(c) => Smart::Custom(Some(c.clone())),
        None => Smart::Auto,
    };

    Ok(PdfOptions {
        ident,
        creator,
        timestamp: world.pdf_timestamp(),
        page_ranges,
        standards,
        tagged,
        pretty: false,
    })
}

fn compile_world(world: &BolivarWorld, pdf_opts: &PdfExportOptions) -> Result<CompileOutput> {
    // Validate PDF options before compiling so invalid options fail fast with exact field name.
    let typst_pdf_opts = build_pdf_options(world, pdf_opts)?;
    let _evict = EvictOnDrop;

    let warned = typst::compile::<PagedDocument>(world);
    let warnings = world.convert_diagnostics(&warned.warnings);
    let document = warned
        .output
        .map_err(|errors| TypstError::Compile(world.convert_diagnostics(&errors)))?;

    let page_count = document.pages().len();
    let pdf = typst_pdf::pdf(&document, &typst_pdf_opts)
        .map_err(|errors| TypstError::PdfExport(world.convert_diagnostics(&errors)))?;

    Ok(CompileOutput {
        pdf,
        page_count,
        warnings,
    })
}

// ---- Top-level convenience functions (use cached default fonts) ------------

/// Compile an in-memory Typst source string to PDF using the cached default font collection.
pub fn compile_source(source: &str, options: &CompileOptions) -> Result<CompileOutput> {
    Compiler::with_default_fonts().compile_source(source, options)
}

/// Compile a `.typ` file on disk to PDF using the cached default font collection.
pub fn compile_file(path: impl AsRef<Path>, options: &CompileOptions) -> Result<CompileOutput> {
    Compiler::with_default_fonts().compile_file(path, options)
}

/// Compile a Typst source string and write the resulting PDF to `output`.
pub fn compile_source_to_file(
    source: &str,
    output: impl AsRef<Path>,
    options: &CompileOptions,
) -> Result<CompileOutput> {
    let result = compile_source(source, options)?;
    std::fs::write(output, &result.pdf)?;
    Ok(result)
}

/// Compile a `.typ` file and write the resulting PDF to `output`.
pub fn compile_file_to_file(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    options: &CompileOptions,
) -> Result<CompileOutput> {
    let result = compile_file(input, options)?;
    std::fs::write(output, &result.pdf)?;
    Ok(result)
}

/// Compile Markdown (CommonMark + GFM) to PDF using the cached default font collection.
#[cfg(feature = "markdown")]
pub fn compile_markdown(
    markdown: &str,
    style: &DocumentStyle,
    options: &CompileOptions,
) -> Result<CompileOutput> {
    Compiler::with_default_fonts().compile_markdown(markdown, style, options)
}

/// Compile semantic HTML to PDF using the cached default font collection.
#[cfg(feature = "html")]
pub fn compile_html(
    html: &str,
    style: &DocumentStyle,
    options: &CompileOptions,
) -> Result<CompileOutput> {
    Compiler::with_default_fonts().compile_html(html, style, options)
}
