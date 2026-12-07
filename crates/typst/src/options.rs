//! Compilation and PDF export options for `bolivar-typst`.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use typst::foundations::Bytes;
use typst::layout::{PageRange, PageRanges};

use crate::error::{Result, TypstError};

/// Supported PDF version and archival/accessibility standards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PdfStandard {
    Pdf14,
    Pdf15,
    Pdf16,
    Pdf17,
    Pdf20,
    A1b,
    A1a,
    A2b,
    A2u,
    A2a,
    A3b,
    A3u,
    A3a,
    A4,
    A4f,
    A4e,
    Ua1,
}

impl PdfStandard {
    /// All supported standard variants, in stable order.
    pub const ALL: &'static [Self] = &[
        Self::Pdf14,
        Self::Pdf15,
        Self::Pdf16,
        Self::Pdf17,
        Self::Pdf20,
        Self::A1b,
        Self::A1a,
        Self::A2b,
        Self::A2u,
        Self::A2a,
        Self::A3b,
        Self::A3u,
        Self::A3a,
        Self::A4,
        Self::A4f,
        Self::A4e,
        Self::Ua1,
    ];

    /// Canonical Typst CLI string identifier (e.g. `"1.7"`, `"a-2b"`, `"ua-1"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pdf14 => "1.4",
            Self::Pdf15 => "1.5",
            Self::Pdf16 => "1.6",
            Self::Pdf17 => "1.7",
            Self::Pdf20 => "2.0",
            Self::A1b => "a-1b",
            Self::A1a => "a-1a",
            Self::A2b => "a-2b",
            Self::A2u => "a-2u",
            Self::A2a => "a-2a",
            Self::A3b => "a-3b",
            Self::A3u => "a-3u",
            Self::A3a => "a-3a",
            Self::A4 => "a-4",
            Self::A4f => "a-4f",
            Self::A4e => "a-4e",
            Self::Ua1 => "ua-1",
        }
    }

    pub(crate) const fn to_typst(self) -> typst_pdf::PdfStandard {
        match self {
            Self::Pdf14 => typst_pdf::PdfStandard::V_1_4,
            Self::Pdf15 => typst_pdf::PdfStandard::V_1_5,
            Self::Pdf16 => typst_pdf::PdfStandard::V_1_6,
            Self::Pdf17 => typst_pdf::PdfStandard::V_1_7,
            Self::Pdf20 => typst_pdf::PdfStandard::V_2_0,
            Self::A1b => typst_pdf::PdfStandard::A_1b,
            Self::A1a => typst_pdf::PdfStandard::A_1a,
            Self::A2b => typst_pdf::PdfStandard::A_2b,
            Self::A2u => typst_pdf::PdfStandard::A_2u,
            Self::A2a => typst_pdf::PdfStandard::A_2a,
            Self::A3b => typst_pdf::PdfStandard::A_3b,
            Self::A3u => typst_pdf::PdfStandard::A_3u,
            Self::A3a => typst_pdf::PdfStandard::A_3a,
            Self::A4 => typst_pdf::PdfStandard::A_4,
            Self::A4f => typst_pdf::PdfStandard::A_4f,
            Self::A4e => typst_pdf::PdfStandard::A_4e,
            Self::Ua1 => typst_pdf::PdfStandard::Ua_1,
        }
    }
}

impl FromStr for PdfStandard {
    type Err = TypstError;

    fn from_str(s: &str) -> Result<Self> {
        let normalized = s.trim().to_ascii_lowercase().replace('_', "-");
        let stripped = normalized.strip_prefix("pdf/").unwrap_or(&normalized);
        let stripped = stripped.strip_prefix("pdf-").unwrap_or(stripped);
        match stripped {
            "1.4" | "v-1-4" => Ok(Self::Pdf14),
            "1.5" | "v-1-5" => Ok(Self::Pdf15),
            "1.6" | "v-1-6" => Ok(Self::Pdf16),
            "1.7" | "v-1-7" => Ok(Self::Pdf17),
            "2.0" | "v-2-0" => Ok(Self::Pdf20),
            "a-1b" | "a1b" => Ok(Self::A1b),
            "a-1a" | "a1a" => Ok(Self::A1a),
            "a-2b" | "a2b" => Ok(Self::A2b),
            "a-2u" | "a2u" => Ok(Self::A2u),
            "a-2a" | "a2a" => Ok(Self::A2a),
            "a-3b" | "a3b" => Ok(Self::A3b),
            "a-3u" | "a3u" => Ok(Self::A3u),
            "a-3a" | "a3a" => Ok(Self::A3a),
            "a-4" | "a4" => Ok(Self::A4),
            "a-4f" | "a4f" => Ok(Self::A4f),
            "a-4e" | "a4e" => Ok(Self::A4e),
            "ua-1" | "ua1" => Ok(Self::Ua1),
            _ => Err(TypstError::invalid_option(
                "pdf_standards",
                format!(
                    "unknown PDF standard '{s}'; expected one of: 1.4, 1.5, 1.6, 1.7, 2.0, a-1b, a-1a, a-2b, a-2u, a-2a, a-3b, a-3u, a-3a, a-4, a-4f, a-4e, ua-1"
                ),
            )),
        }
    }
}

/// PDF export settings passed to `typst-pdf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfExportOptions {
    /// Target PDF standards (e.g., `[PdfStandard::A2b, PdfStandard::Ua1]`).
    /// Empty means Typst's default (PDF 1.7).
    pub standards: Vec<PdfStandard>,
    /// Whether to emit a tagged PDF for accessibility (default `true`).
    pub tagged: bool,
    /// Optional 1-based page ranges expression, e.g. `"1-3, 5, 8-"`.
    pub page_ranges: Option<String>,
    /// Optional `/Creator` metadata override (default uses Typst's creator).
    pub creator: Option<String>,
    /// Optional stable document identifier for reproducible PDF document IDs.
    pub ident: Option<String>,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            standards: Vec::new(),
            tagged: true,
            page_ranges: None,
            creator: None,
            ident: None,
        }
    }
}

/// Full configuration for compiling a Typst document to PDF.
#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    /// Optional filesystem root for resolving relative paths (`#include`, `#image`, `#read`).
    /// When `None`, only virtual `files` are accessible from project root.
    pub root: Option<PathBuf>,
    /// Optional local directory containing offline Typst packages (`<package_root>/<namespace>/<name>/<version>/...`).
    /// No network downloads are ever performed.
    pub package_root: Option<PathBuf>,
    /// String key-value pairs exposed to Typst as `sys.inputs` (strictly `Dict<Str, Str>`,
    /// 100% compatible with `typst compile --input key=value`).
    pub inputs: BTreeMap<String, String>,
    /// Virtual in-memory files accessible from Typst (checked before `root`).
    /// Paths are normalized relative to project root (e.g. `"data.json"`, `"assets/logo.png"`).
    /// Stored as `typst::foundations::Bytes` (Arc-backed) so sharing across compiles is O(1).
    pub files: BTreeMap<String, Bytes>,
    /// Optional Unix epoch timestamp in seconds (UTC) for deterministic `#datetime.today()`
    /// and PDF `/CreationDate`.
    pub creation_timestamp: Option<i64>,
    /// PDF export settings.
    pub pdf: PdfExportOptions,
}

impl CompileOptions {
    /// Insert a string input into `sys.inputs`.
    pub fn with_input(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.inputs.insert(key.into(), value.into());
        self
    }

    /// Insert a virtual file into `files`.
    pub fn with_file(mut self, path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        self.files.insert(path.into(), Bytes::new(bytes.into()));
        self
    }

    /// Insert a pre-wrapped `Bytes` virtual file without copying.
    pub fn with_bytes(mut self, path: impl Into<String>, bytes: Bytes) -> Self {
        self.files.insert(path.into(), bytes);
        self
    }

    /// Serialize `value` as UTF-8 JSON and attach it as a virtual file so standard Typst
    /// templates can read structured data via `#let data = json("data.json")`.
    pub fn with_json_file<T: Serialize>(
        mut self,
        path: impl Into<String>,
        value: &T,
    ) -> Result<Self> {
        let json = serde_json::to_vec(value)
            .map_err(|e| TypstError::invalid_option("files", format!("JSON encode error: {e}")))?;
        self.files.insert(path.into(), Bytes::new(json));
        Ok(self)
    }

    /// Set the project root directory.
    pub fn with_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = Some(root.into());
        self
    }

    /// Set the offline package root directory.
    pub fn with_package_root(mut self, package_root: impl Into<PathBuf>) -> Self {
        self.package_root = Some(package_root.into());
        self
    }

    /// Set a deterministic UTC creation timestamp (Unix seconds).
    pub fn with_creation_timestamp(mut self, unix_seconds: i64) -> Self {
        self.creation_timestamp = Some(unix_seconds);
        self
    }

    /// Set target PDF standards.
    pub fn with_pdf_standards(mut self, standards: Vec<PdfStandard>) -> Self {
        self.pdf.standards = standards;
        self
    }

    /// Enable or disable tagged PDF output.
    pub fn with_tagged(mut self, tagged: bool) -> Self {
        self.pdf.tagged = tagged;
        self
    }

    /// Set 1-based page ranges (e.g. `"1-3, 5, 8-"`).
    pub fn with_page_ranges(mut self, ranges: impl Into<String>) -> Self {
        self.pdf.page_ranges = Some(ranges.into());
        self
    }

    /// Set PDF `/Creator` metadata.
    pub fn with_creator(mut self, creator: impl Into<String>) -> Self {
        self.pdf.creator = Some(creator.into());
        self
    }

    /// Set stable document identifier for reproducible PDF IDs.
    pub fn with_ident(mut self, ident: impl Into<String>) -> Self {
        self.pdf.ident = Some(ident.into());
        self
    }
}

/// Parse a 1-based page-ranges expression like `"1"`, `"1-3, 5, 8-"`, `"-2"`.
pub(crate) fn parse_page_ranges(spec: &str) -> Result<PageRanges> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(TypstError::invalid_option(
            "page_ranges",
            "page ranges cannot be empty",
        ));
    }
    let mut ranges: Vec<PageRange> = Vec::new();
    for raw_part in trimmed.split(',') {
        let part = raw_part.trim();
        if part.is_empty() {
            return Err(TypstError::invalid_option(
                "page_ranges",
                format!("empty page range segment in '{spec}'"),
            ));
        }
        if let Some((start_s, end_s)) = part.split_once('-') {
            let start = parse_opt_page(start_s.trim(), spec)?;
            let end = parse_opt_page(end_s.trim(), spec)?;
            if start.is_none() && end.is_none() {
                return Err(TypstError::invalid_option(
                    "page_ranges",
                    format!("range '-' must specify a start or end in '{spec}'"),
                ));
            }
            if let (Some(s), Some(e)) = (start, end)
                && s > e
            {
                return Err(TypstError::invalid_option(
                    "page_ranges",
                    format!("range start {s} exceeds end {e} in '{spec}'"),
                ));
            }
            ranges.push(start..=end);
        } else {
            let page = parse_req_page(part, spec)?;
            ranges.push(Some(page)..=Some(page));
        }
    }
    Ok(PageRanges::new(ranges))
}

fn parse_req_page(s: &str, full: &str) -> Result<NonZeroUsize> {
    let n: usize = s.parse().map_err(|_| {
        TypstError::invalid_option(
            "page_ranges",
            format!("invalid page number '{s}' in '{full}'"),
        )
    })?;
    NonZeroUsize::new(n).ok_or_else(|| {
        TypstError::invalid_option(
            "page_ranges",
            format!("page numbers are 1-based; got 0 in '{full}'"),
        )
    })
}

fn parse_opt_page(s: &str, full: &str) -> Result<Option<NonZeroUsize>> {
    if s.is_empty() {
        Ok(None)
    } else {
        Ok(Some(parse_req_page(s, full)?))
    }
}
