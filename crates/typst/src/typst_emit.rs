//! Safe Typst source emission helpers and shared document styling types.

#[cfg(any(feature = "markdown", feature = "html"))]
use std::borrow::Cow;
#[cfg(any(feature = "markdown", feature = "html"))]
use std::collections::BTreeMap;
#[cfg(any(feature = "markdown", feature = "html"))]
use std::fmt::Write as _;

#[cfg(any(feature = "markdown", feature = "html"))]
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::error::{Result, TypstError};

/// Typst 0.15 `Url::new` maximum URL byte length.
#[cfg(any(feature = "markdown", feature = "html"))]
const MAX_URL_BYTES: usize = 8000;

/// Paper size specification for Markdown and HTML rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PaperSize {
    /// Named Typst paper size (e.g. `"a4"`, `"us-letter"`, `"us-legal"`, `"a5"`).
    Named(String),
    /// Custom page dimensions in Typst points (`pt`).
    Custom { width_pt: f64, height_pt: f64 },
}

impl Default for PaperSize {
    fn default() -> Self {
        Self::Named("a4".to_owned())
    }
}

impl PaperSize {
    pub fn a4() -> Self {
        Self::Named("a4".to_owned())
    }

    pub fn letter() -> Self {
        Self::Named("us-letter".to_owned())
    }

    pub fn legal() -> Self {
        Self::Named("us-legal".to_owned())
    }

    pub fn parse(spec: &str) -> Result<Self> {
        let s = spec.trim().to_ascii_lowercase();
        if s.is_empty() {
            return Err(TypstError::invalid_option(
                "paper",
                "paper size cannot be empty",
            ));
        }
        match s.as_str() {
            "a0" | "a1" | "a2" | "a3" | "a4" | "a5" | "a6" | "a7" | "a8" | "us-letter"
            | "us-legal" | "us-tabloid" | "us-executive" | "presentation-16-9"
            | "presentation-4-3" => Ok(Self::Named(s)),
            "letter" => Ok(Self::Named("us-letter".to_owned())),
            "legal" => Ok(Self::Named("us-legal".to_owned())),
            _ => {
                if let Some((w, h)) = s.split_once('x') {
                    let width_pt: f64 = w.trim().parse().map_err(|_| {
                        TypstError::invalid_option(
                            "paper",
                            format!("invalid paper width in '{spec}'"),
                        )
                    })?;
                    let height_pt: f64 = h.trim().parse().map_err(|_| {
                        TypstError::invalid_option(
                            "paper",
                            format!("invalid paper height in '{spec}'"),
                        )
                    })?;
                    if !width_pt.is_finite()
                        || !height_pt.is_finite()
                        || width_pt <= 0.0
                        || height_pt <= 0.0
                    {
                        return Err(TypstError::invalid_option(
                            "paper",
                            "custom paper dimensions must be positive finite numbers",
                        ));
                    }
                    Ok(Self::Custom {
                        width_pt,
                        height_pt,
                    })
                } else {
                    Err(TypstError::invalid_option(
                        "paper",
                        format!(
                            "unknown paper size '{spec}'; expected e.g. 'a4', 'us-letter', or '<w>x<h>' in pt"
                        ),
                    ))
                }
            }
        }
    }
}

/// Page margins in Typst length expressions (default `"20mm"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Margin {
    pub top: String,
    pub right: String,
    pub bottom: String,
    pub left: String,
}

impl Margin {
    pub fn uniform(value: impl Into<String>) -> Self {
        let v = value.into();
        Self {
            top: v.clone(),
            right: v.clone(),
            bottom: v.clone(),
            left: v,
        }
    }

    pub fn symmetric(vertical: impl Into<String>, horizontal: impl Into<String>) -> Self {
        let v = vertical.into();
        let h = horizontal.into();
        Self {
            top: v.clone(),
            right: h.clone(),
            bottom: v,
            left: h,
        }
    }
}

impl Default for Margin {
    fn default() -> Self {
        Self::uniform("20mm")
    }
}

/// Shared page, typography, and PDF metadata configuration for Markdown and HTML rendering.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocumentStyle {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub keywords: Vec<String>,
    pub paper: PaperSize,
    pub landscape: bool,
    pub margin: Margin,
    pub font: Option<String>,
    pub font_size_pt: Option<f64>,
    pub lang: Option<String>,
    pub header: Option<String>,
    pub footer: Option<String>,
    /// Typst page numbering pattern, e.g. `"1 / 1"` or `"1"`.
    pub page_numbering: Option<String>,
}

impl DocumentStyle {
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.authors.push(author.into());
        self
    }

    pub fn with_authors(mut self, authors: Vec<String>) -> Self {
        self.authors = authors;
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn with_keywords(mut self, keywords: Vec<String>) -> Self {
        self.keywords = keywords;
        self
    }

    pub fn with_paper(mut self, paper: PaperSize) -> Self {
        self.paper = paper;
        self
    }

    pub fn with_landscape(mut self, landscape: bool) -> Self {
        self.landscape = landscape;
        self
    }

    pub fn with_margin(mut self, margin: Margin) -> Self {
        self.margin = margin;
        self
    }

    pub fn with_font(mut self, font: impl Into<String>) -> Self {
        self.font = Some(font.into());
        self
    }

    pub fn with_font_size_pt(mut self, pt: f64) -> Self {
        self.font_size_pt = Some(pt);
        self
    }

    pub fn with_lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = Some(lang.into());
        self
    }

    pub fn with_header(mut self, header: impl Into<String>) -> Self {
        self.header = Some(header.into());
        self
    }

    pub fn with_footer(mut self, footer: impl Into<String>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    pub fn with_page_numbering(mut self, pattern: impl Into<String>) -> Self {
        self.page_numbering = Some(pattern.into());
        self
    }
}

/// Write a Rust string directly into `out` as a valid Typst double-quoted string literal (`"..."`)
/// without allocating an intermediate `String`.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn write_quoted_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Escape a Rust string into a valid Typst double-quoted string literal (`"..."`).
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn quote_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_quoted_str(&mut out, s);
    out
}

/// Emit safe text inside Typst markup mode using a string-literal expression (`#""`)
/// so no markup syntax (`#`, `$`, `*`, `_`, backticks, auto-links, smart quotes) can fire.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn emit_text(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push('#');
    write_quoted_str(out, text);
    out.push(';');
}

/// Emit a Typst `#raw(...)` block safely using a string literal (immune to triple backticks).
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn emit_raw_block(out: &mut String, code: &str, lang: Option<&str>) {
    out.push_str("#block(width: 100%, fill: luma(246), inset: 8pt, radius: 3pt)[#raw(block: true");
    if let Some(l) = lang
        && !l.trim().is_empty()
    {
        out.push_str(", lang: ");
        write_quoted_str(out, l.trim());
    }
    out.push_str(", ");
    write_quoted_str(out, code);
    out.push_str(")]\n\n");
}

/// Emit inline code safely using `#raw("...")`.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn emit_raw_inline(out: &mut String, code: &str) {
    out.push_str("#box(fill: luma(242), inset: (x: 3pt, y: 1pt), radius: 2pt)[#raw(");
    write_quoted_str(out, code);
    out.push_str(")]");
}

/// Validate a Typst length string (e.g. `"20mm"`, `"1in"`, `"12pt"`, `"50%"`, `"2cm"`, `"10em"`,
/// optionally `"auto"` when `allow_auto` is true). Case-insensitive units.
pub fn validate_length(field: &'static str, raw: &str, allow_auto: bool) -> Result<String> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("auto") {
        if allow_auto {
            return Ok("auto".to_owned());
        }
        return Err(TypstError::invalid_option(
            field,
            format!("'{raw}' is not allowed here; expected a numeric length (e.g. '10pt', '5mm')"),
        ));
    }
    let lower = s.to_ascii_lowercase();
    let unit = ["pt", "mm", "cm", "in", "em", "%"]
        .into_iter()
        .find(|u| lower.ends_with(u));
    let Some(unit) = unit else {
        let auto_hint = if allow_auto { " or 'auto'" } else { "" };
        return Err(TypstError::invalid_option(
            field,
            format!(
                "invalid length '{raw}'; expected number with unit (pt, mm, cm, in, em, %){auto_hint}"
            ),
        ));
    };
    let num_part = lower[..lower.len() - unit.len()].trim();
    let val: f64 = num_part.parse().map_err(|_| {
        TypstError::invalid_option(field, format!("invalid numeric length '{raw}'"))
    })?;
    if !val.is_finite() || val < 0.0 {
        return Err(TypstError::invalid_option(
            field,
            format!("length '{raw}' must be a non-negative finite number"),
        ));
    }
    let val = if val == 0.0 { 0.0 } else { val };
    Ok(format!("{val}{unit}"))
}

/// Validate a link destination URL for Typst `#link(...)`.
/// Returns `Some(trimmed_url)` only if non-empty, `<= 8000` bytes, and using a safe scheme
/// (`http://`, `https://`, `mailto:`, `tel:`). Rejects `javascript:`, `data:`, `file:`, etc.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn sanitize_link_url(raw: &str) -> Option<&str> {
    let url = raw.trim();
    if url.is_empty() || url.len() > MAX_URL_BYTES {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
    {
        Some(url)
    } else {
        None
    }
}

/// Emit the `#set document(...)`, `#set page(...)`, and `#set text(...)` preamble.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn emit_preamble(out: &mut String, style: &DocumentStyle) -> Result<()> {
    // #set document(...)
    let mut doc_args = Vec::new();
    if let Some(title) = &style.title {
        doc_args.push(format!("title: {}", quote_str(title)));
    }
    if !style.authors.is_empty() {
        let items: Vec<String> = style.authors.iter().map(|a| quote_str(a)).collect();
        doc_args.push(format!("author: ({},)", items.join(", ")));
    }
    if let Some(desc) = &style.description {
        doc_args.push(format!("description: {}", quote_str(desc)));
    }
    if !style.keywords.is_empty() {
        let items: Vec<String> = style.keywords.iter().map(|k| quote_str(k)).collect();
        doc_args.push(format!("keywords: ({},)", items.join(", ")));
    }
    if !doc_args.is_empty() {
        let _ = writeln!(out, "#set document({})", doc_args.join(", "));
    }

    // #set page(...)
    let mut page_args = Vec::new();
    match &style.paper {
        PaperSize::Named(name) => {
            page_args.push(format!("paper: {}", quote_str(name)));
        }
        PaperSize::Custom {
            width_pt,
            height_pt,
        } => {
            if !width_pt.is_finite()
                || !height_pt.is_finite()
                || *width_pt <= 0.0
                || *height_pt <= 0.0
            {
                return Err(TypstError::invalid_option(
                    "paper",
                    "custom paper dimensions must be positive finite numbers",
                ));
            }
            page_args.push(format!("width: {width_pt}pt"));
            page_args.push(format!("height: {height_pt}pt"));
        }
    }
    if style.landscape {
        page_args.push("flipped: true".to_owned());
    }
    let mt = validate_length("margin", &style.margin.top, true)?;
    let mr = validate_length("margin", &style.margin.right, true)?;
    let mb = validate_length("margin", &style.margin.bottom, true)?;
    let ml = validate_length("margin", &style.margin.left, true)?;
    page_args.push(format!(
        "margin: (top: {mt}, right: {mr}, bottom: {mb}, left: {ml})"
    ));
    if let Some(header) = &style.header {
        page_args.push(format!(
            "header: align(right)[#text(size: 9pt, fill: luma(100), {})]",
            quote_str(header)
        ));
    }
    match (&style.footer, &style.page_numbering) {
        (Some(footer), Some(numbering)) => {
            // Match Typst's built-in page numbering for a custom footer.
            let both = numbering
                .parse::<typst::model::NumberingPattern>()
                .map_err(|err| TypstError::invalid_option("page_numbering", err))?
                .pieces()
                >= 2;
            page_args.push(format!(
                "footer: context grid(columns: (1fr, auto), align: (left, right), text(size: 9pt, fill: luma(100), {}), text(size: 9pt, fill: luma(100), counter(page).display({}, both: {both})))",
                quote_str(footer),
                quote_str(numbering)
            ));
        }
        (Some(footer), None) => {
            page_args.push(format!(
                "footer: align(center)[#text(size: 9pt, fill: luma(100), {})]",
                quote_str(footer)
            ));
        }
        (None, Some(numbering)) => {
            page_args.push(format!("numbering: {}", quote_str(numbering)));
        }
        (None, None) => {}
    }
    let _ = writeln!(out, "#set page({})", page_args.join(", "));

    // #set text(...)
    let mut text_args = Vec::new();
    if let Some(font) = &style.font {
        text_args.push(format!("font: {}", quote_str(font)));
    }
    if let Some(size) = style.font_size_pt {
        if !size.is_finite() || size <= 0.0 {
            return Err(TypstError::invalid_option(
                "font_size_pt",
                "font_size_pt must be a positive finite number",
            ));
        }
        text_args.push(format!("size: {size}pt"));
    }
    if let Some(lang) = &style.lang {
        text_args.push(format!("lang: {}", quote_str(lang)));
    }
    if !text_args.is_empty() {
        let _ = writeln!(out, "#set text({})", text_args.join(", "));
    }

    // Sensible defaults for tables and links.
    out.push_str("#set table(inset: 6pt, stroke: 0.5pt + luma(190))\n");
    out.push_str("#show link: set text(fill: rgb(\"#0b5cad\"))\n\n");
    Ok(())
}

/// Parse a CSS hex color (`#rgb`, `#rrggbb`, `#rrggbbaa`) or common named color into a Typst color expr.
#[cfg(feature = "html")]
pub(crate) fn css_color_to_typst(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let valid_len = matches!(hex.len(), 3 | 4 | 6 | 8);
        if valid_len && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("rgb({})", quote_str(&s)));
        }
        return None;
    }
    match s.as_str() {
        "black" | "gray" | "grey" | "silver" | "white" | "navy" | "blue" | "aqua" | "teal"
        | "purple" | "fuchsia" | "maroon" | "red" | "orange" | "yellow" | "olive" | "green"
        | "lime" => {
            let name = if s == "grey" { "gray" } else { s.as_str() };
            Some(name.to_owned())
        }
        _ => None,
    }
}

/// Resolve an image `src` from Markdown or HTML:
/// - `data:` URIs (case-insensitive, with optional MIME parameters, standard or unpadded base64)
///   are decoded and stored as internal virtual files.
/// - Remote/external or unsafe URIs (`http://`, `https://`, `//`, `ftp://`, `blob:`, `file:`,
///   `javascript:`, empty) return `None` so callers fall back cleanly to `alt` text.
/// - Relative local/virtual paths return `Some(path)`.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn resolve_image_src(
    raw: &str,
    virtual_files: &mut BTreeMap<String, Vec<u8>>,
    counter: &mut usize,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if has_data_scheme(trimmed) {
        return attach_data_uri_image(trimmed, virtual_files, counter);
    }
    if trimmed.starts_with("//") || trimmed.contains("://") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("blob:")
        || lower.starts_with("file:")
        || lower.starts_with("about:")
    {
        return None;
    }
    Some(trimmed.to_owned())
}

/// True when `uri` starts with `data:`, ignoring ASCII case. Safe on any UTF-8 input.
#[cfg(any(feature = "markdown", feature = "html"))]
fn has_data_scheme(uri: &str) -> bool {
    uri.get(.."data:".len())
        .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
}

/// Decode a `data:<mime>[;param=...];base64,<payload>` URI into virtual image bytes + filename.
#[cfg(any(feature = "markdown", feature = "html"))]
pub(crate) fn attach_data_uri_image(
    uri: &str,
    virtual_files: &mut BTreeMap<String, Vec<u8>>,
    counter: &mut usize,
) -> Option<String> {
    if !has_data_scheme(uri) {
        return None;
    }
    let rest = &uri["data:".len()..];
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if !is_base64 {
        return None;
    }
    let ext = match mime.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        _ => return None,
    };
    let clean: Cow<'_, str> = if payload.bytes().any(|b| b.is_ascii_whitespace()) {
        Cow::Owned(payload.chars().filter(|c| !c.is_whitespace()).collect())
    } else {
        Cow::Borrowed(payload)
    };
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.as_bytes()))
        .ok()?;
    let idx = *counter;
    *counter += 1;
    let vpath = format!("_bolivar_internal_img_{idx}.{ext}");
    virtual_files.insert(vpath.clone(), decoded);
    Some(vpath)
}
