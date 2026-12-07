//! CommonMark + GFM Markdown-to-Typst translator powered by `pulldown-cmark`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use pulldown_cmark::{Alignment as MdAlign, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::error::Result;
use crate::typst_emit::{
    DocumentStyle, emit_preamble, emit_raw_block, emit_raw_inline, emit_text, resolve_image_src,
    sanitize_link_url, write_quoted_str,
};

/// Convert Markdown (CommonMark + GFM tables, strikethrough, task lists, footnotes)
/// into Typst source plus any extracted `data:` URI image files.
pub fn markdown_to_typst(
    markdown: &str,
    style: &DocumentStyle,
) -> Result<(String, BTreeMap<String, Vec<u8>>)> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_FOOTNOTES);

    let parser = Parser::new_ext(markdown, opts);
    let mut out = String::new();
    let mut virtual_files = BTreeMap::new();
    let mut img_counter = 0usize;

    emit_preamble(&mut out, style)?;

    let mut in_code_block = false;
    let mut code_lang: Option<String> = None;
    let mut code_buf = String::new();

    let mut image_depth: usize = 0;
    let mut image_url = String::new();
    let mut image_alt = String::new();

    // Track whether the current link emitted `#link(...)[` so End(Link) closes `]` only if opened.
    let mut link_stack: Vec<bool> = Vec::new();

    // Table accumulator so we can emit Typst `#table(...)` cleanly with `table.header(...)`.
    let mut table_state: Option<TableAcc> = None;

    for event in parser {
        if in_code_block {
            match event {
                Event::Text(t) | Event::Code(t) => code_buf.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    in_code_block = false;
                    let trimmed = code_buf.strip_suffix('\n').unwrap_or(&code_buf);
                    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
                    emit_raw_block(
                        target(&mut out, &mut table_state),
                        trimmed,
                        code_lang.as_deref(),
                    );
                    code_buf.clear();
                    code_lang = None;
                }
                _ => {}
            }
            continue;
        }

        if image_depth > 0 {
            match event {
                Event::Start(Tag::Image { .. }) => {
                    image_depth += 1;
                }
                Event::Text(t) | Event::Code(t) => image_alt.push_str(&t),
                Event::SoftBreak | Event::HardBreak => image_alt.push(' '),
                Event::End(TagEnd::Image) => {
                    image_depth -= 1;
                    if image_depth == 0 {
                        let resolved =
                            resolve_image_src(&image_url, &mut virtual_files, &mut img_counter);
                        let dst = target(&mut out, &mut table_state);
                        if let Some(src) = resolved {
                            // Wrap in `#box(...)` so images inside inline/paragraph flows are
                            // never dropped by Typst 0.15's paragraph collector.
                            dst.push_str("#box(image(");
                            write_quoted_str(dst, &src);
                            if !image_alt.is_empty() {
                                dst.push_str(", alt: ");
                                write_quoted_str(dst, &image_alt);
                            }
                            dst.push_str("))");
                        } else if !image_alt.is_empty() {
                            emit_text(dst, &image_alt);
                        }
                        image_url.clear();
                        image_alt.clear();
                    }
                }
                _ => {}
            }
            continue;
        }

        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let n = level as u8;
                let _ = write!(target(&mut out, &mut table_state), "#heading(level: {n})[");
            }
            Event::End(TagEnd::Heading(_)) => {
                target(&mut out, &mut table_state).push_str("]\n\n");
            }
            // Emit raw paragraph breaks (`\n\n`) rather than `#par[...]` so Typst's native
            // paragraph collector handles block children (images, lists, footnotes) without dropping them.
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => {
                if table_state.is_none() {
                    out.push_str("\n\n");
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                target(&mut out, &mut table_state).push_str("#quote(block: true)[");
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                target(&mut out, &mut table_state).push_str("]\n\n");
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                code_buf.clear();
                code_lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let lang = info.split_whitespace().next().unwrap_or("");
                        if lang.is_empty() {
                            None
                        } else {
                            Some(lang.to_owned())
                        }
                    }
                    CodeBlockKind::Indented => None,
                };
            }
            Event::Start(Tag::List(None)) => {
                target(&mut out, &mut table_state).push_str("#list(\n");
            }
            Event::Start(Tag::List(Some(start))) => {
                let _ = writeln!(target(&mut out, &mut table_state), "#enum(start: {start},");
            }
            Event::End(TagEnd::List(_)) => {
                target(&mut out, &mut table_state).push_str(")\n\n");
            }
            Event::Start(Tag::Item) => {
                target(&mut out, &mut table_state).push_str("  [");
            }
            Event::End(TagEnd::Item) => {
                target(&mut out, &mut table_state).push_str("],\n");
            }
            Event::Start(Tag::Strong) => {
                target(&mut out, &mut table_state).push_str("#strong[");
            }
            Event::End(TagEnd::Strong) => {
                target(&mut out, &mut table_state).push(']');
            }
            Event::Start(Tag::Emphasis) => {
                target(&mut out, &mut table_state).push_str("#emph[");
            }
            Event::End(TagEnd::Emphasis) => {
                target(&mut out, &mut table_state).push(']');
            }
            Event::Start(Tag::Strikethrough) => {
                target(&mut out, &mut table_state).push_str("#strike[");
            }
            Event::End(TagEnd::Strikethrough) => {
                target(&mut out, &mut table_state).push(']');
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if let Some(safe) = sanitize_link_url(&dest_url) {
                    let dst = target(&mut out, &mut table_state);
                    dst.push_str("#link(");
                    write_quoted_str(dst, safe);
                    dst.push_str(")[");
                    link_stack.push(true);
                } else {
                    link_stack.push(false);
                }
            }
            Event::End(TagEnd::Link) => {
                if link_stack.pop().unwrap_or(false) {
                    target(&mut out, &mut table_state).push(']');
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                image_depth = 1;
                image_url = dest_url.to_string();
                image_alt.clear();
            }
            Event::Start(Tag::Table(aligns)) => {
                table_state = Some(TableAcc::new(aligns));
            }
            Event::End(TagEnd::Table) => {
                if let Some(acc) = table_state.take() {
                    acc.emit(&mut out);
                }
            }
            Event::Start(Tag::TableHead) => {
                if let Some(acc) = &mut table_state {
                    acc.in_head = true;
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(acc) = &mut table_state {
                    acc.in_head = false;
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(acc) = &mut table_state {
                    acc.current_row.clear();
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(acc) = &mut table_state {
                    let row = std::mem::take(&mut acc.current_row);
                    acc.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(acc) = &mut table_state {
                    acc.current_cell.clear();
                    acc.in_cell = true;
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(acc) = &mut table_state {
                    acc.in_cell = false;
                    let cell = std::mem::take(&mut acc.current_cell);
                    if acc.in_head {
                        acc.headers.push(cell);
                    } else {
                        acc.current_row.push(cell);
                    }
                }
            }
            // Use `#block[...]` (not `#par[...]`) so paragraph children inside footnotes render cleanly.
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let dst = target(&mut out, &mut table_state);
                dst.push_str("#block(spacing: 0.6em)[#super[");
                emit_text(dst, &label);
                dst.push_str("] ");
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                target(&mut out, &mut table_state).push_str("]\n\n");
            }
            Event::FootnoteReference(label) => {
                let dst = target(&mut out, &mut table_state);
                dst.push_str("#super[");
                emit_text(dst, &label);
                dst.push(']');
            }
            Event::Text(text) => {
                emit_text(target(&mut out, &mut table_state), &text);
            }
            Event::Code(code) => {
                emit_raw_inline(target(&mut out, &mut table_state), &code);
            }
            Event::SoftBreak => {
                target(&mut out, &mut table_state).push(' ');
            }
            Event::HardBreak => {
                target(&mut out, &mut table_state).push_str("#linebreak()");
            }
            Event::Rule => {
                target(&mut out, &mut table_state)
                    .push_str("#line(length: 100%, stroke: 0.5pt + luma(180))\n\n");
            }
            Event::TaskListMarker(checked) => {
                let sym = if checked { "☑ " } else { "☐ " };
                emit_text(target(&mut out, &mut table_state), sym);
            }
            Event::Html(_)
            | Event::InlineHtml(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Start(_)
            | Event::End(_) => {}
        }
    }

    Ok((out, virtual_files))
}

fn target<'a>(out: &'a mut String, table: &'a mut Option<TableAcc>) -> &'a mut String {
    if let Some(acc) = table
        && acc.in_cell
    {
        return &mut acc.current_cell;
    }
    out
}

struct TableAcc {
    aligns: Vec<MdAlign>,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: String,
    in_head: bool,
    in_cell: bool,
}

impl TableAcc {
    fn new(aligns: Vec<MdAlign>) -> Self {
        Self {
            aligns,
            headers: Vec::new(),
            rows: Vec::new(),
            current_row: Vec::new(),
            current_cell: String::new(),
            in_head: false,
            in_cell: false,
        }
    }

    fn emit(self, out: &mut String) {
        let cols = self
            .headers
            .len()
            .max(self.aligns.len())
            .max(self.rows.iter().map(Vec::len).max().unwrap_or(0));
        if cols == 0 {
            return;
        }
        out.push_str("#table(\n");
        let _ = writeln!(out, "  columns: {cols},");
        if !self.aligns.is_empty() {
            let align_strs: Vec<&str> = (0..cols)
                .map(
                    |i| match self.aligns.get(i).copied().unwrap_or(MdAlign::None) {
                        MdAlign::Center => "center",
                        MdAlign::Right => "right",
                        MdAlign::Left | MdAlign::None => "left",
                    },
                )
                .collect();
            let _ = writeln!(out, "  align: ({},),", align_strs.join(", "));
        }
        if !self.headers.is_empty() {
            out.push_str("  fill: (_, y) => if y == 0 { luma(238) } else { none },\n");
            out.push_str("  table.header(");
            for i in 0..cols {
                let cell = self.headers.get(i).map(String::as_str).unwrap_or("");
                let _ = write!(out, "[#strong[{cell}]], ");
            }
            out.push_str("),\n");
        }
        for row in &self.rows {
            out.push_str("  ");
            for i in 0..cols {
                let cell = row.get(i).map(String::as_str).unwrap_or("");
                let _ = write!(out, "[{cell}], ");
            }
            out.push('\n');
        }
        out.push_str(")\n\n");
    }
}
