//! Typst-powered PDF creation for the bolivar PDF toolkit.
//!
//! Provides:
//! - Direct Typst 0.15 compilation from strings or files with standard `sys.inputs`,
//!   virtual in-memory files (`json("data.json")`, `cbor("data.cbor")`, images, modules),
//!   offline local packages, and reusable thread-safe font collections.
//! - PDF output controls (PDF 1.4–2.0, PDF/A, PDF/UA-1, tagged PDF, page ranges,
//!   deterministic timestamps, creator/ident metadata).
//! - Optional Markdown (CommonMark + GFM) and semantic HTML to PDF convenience compilers.

pub mod compile;
pub mod error;
pub mod fonts;
#[cfg(feature = "html")]
pub mod html;
#[cfg(feature = "markdown")]
pub mod markdown;
pub mod options;
pub mod typst_emit;
mod world;

#[cfg(feature = "html")]
pub use compile::compile_html;
#[cfg(feature = "markdown")]
pub use compile::compile_markdown;
pub use compile::{
    CompileOutput, Compiler, compile_file, compile_file_to_file, compile_source,
    compile_source_to_file,
};
pub use error::{Diagnostic, Result, Severity, TypstError};
pub use fonts::{FallbackFonts, FontCollection, FontOptions, embedded_font_bytes};
#[cfg(feature = "html")]
pub use html::html_to_typst;
#[cfg(feature = "markdown")]
pub use markdown::markdown_to_typst;
pub use options::{CompileOptions, PdfExportOptions, PdfStandard};
pub use typst::foundations::Bytes;
pub use typst_emit::{DocumentStyle, Margin, PaperSize};
