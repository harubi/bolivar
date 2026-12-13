//! Semantic HTML-to-Typst translator using `html5ever` with a lightweight arena `TreeSink`.
//!
//! Covers a semantic HTML subset (headings, paragraphs, inline formatting, links, lists,
//! blockquotes, code/pre, images with `data:` URI support, tables including `colspan`/`rowspan`,
//! `<title>`, and basic inline styles such as `text-align`, `color`, `font-weight`, `font-style`,
//! and `page-break-before`/`break-before`). It is not a full CSS layout engine.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use html5ever::parse_document;
use html5ever::tendril::{StrTendril, TendrilSink as _};
use markup5ever::interface::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use markup5ever::{Attribute, LocalName, Namespace, QualName};

use crate::error::Result;
use crate::typst_emit::{
    DocumentStyle, css_color_to_typst, emit_preamble, emit_raw_block, emit_raw_inline, emit_text,
    resolve_image_src, sanitize_link_url, write_quoted_str,
};

/// Upper bound on HTML DOM traversal depth to prevent stack overflow on pathological inputs.
const MAX_DOM_DEPTH: usize = 256;

/// Upper bound on HTML `colspan`/`rowspan` (HTML5 spec caps colspan at 1000).
const MAX_TABLE_SPAN: usize = 1000;

/// Convert semantic HTML into Typst source plus any extracted `data:` URI image files.
pub fn html_to_typst(
    html: &str,
    style: &DocumentStyle,
) -> Result<(String, BTreeMap<String, Vec<u8>>)> {
    let dom = parse_html(html);
    let mut effective_style = style.clone();
    if effective_style.title.is_none()
        && let Some(doc_title) = find_html_title(&dom)
    {
        effective_style.title = Some(doc_title);
    }

    let mut out = String::new();
    let mut virtual_files = BTreeMap::new();
    let mut img_counter = 0usize;

    emit_preamble(&mut out, &effective_style)?;

    let root = find_element(&dom, 0, "body").unwrap_or(0);
    let mut ctx = EmitCtx {
        dom: &dom,
        out: &mut out,
        virtual_files: &mut virtual_files,
        img_counter: &mut img_counter,
        at_block_start: true,
        pending_space: false,
        container_depth: 0,
    };
    ctx.emit_children(root, 0);

    Ok((out, virtual_files))
}

// ---- Minimal arena DOM + html5ever TreeSink --------------------------------

enum NodeData {
    Document,
    Element {
        name: QualName,
        attrs: Vec<(String, String)>,
        template_contents: Option<usize>,
    },
    Text(String),
    Other,
}

struct Node {
    parent: Option<usize>,
    children: Vec<usize>,
    data: NodeData,
}

struct ArenaDom {
    nodes: Vec<Node>,
}

impl ArenaDom {
    fn new() -> Self {
        Self {
            nodes: vec![Node {
                parent: None,
                children: Vec::new(),
                data: NodeData::Document,
            }],
        }
    }

    fn push(&mut self, data: NodeData) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data,
        });
        id
    }

    fn detach(&mut self, child: usize) {
        if let Some(parent) = self.nodes[child].parent.take() {
            self.nodes[parent].children.retain(|&c| c != child);
        }
    }

    fn append_child(&mut self, parent: usize, child: usize) {
        self.detach(child);
        self.nodes[child].parent = Some(parent);
        self.nodes[parent].children.push(child);
    }

    fn append_text(&mut self, parent: usize, text: &str) {
        if let Some(&last) = self.nodes[parent].children.last()
            && let NodeData::Text(existing) = &mut self.nodes[last].data
        {
            existing.push_str(text);
            return;
        }
        let id = self.push(NodeData::Text(text.to_owned()));
        self.append_child(parent, id);
    }
}

#[derive(Debug)]
struct OwnedElemName(QualName);

impl markup5ever::interface::tree_builder::ElemName for OwnedElemName {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

struct ArenaSink {
    dom: RefCell<ArenaDom>,
}

impl ArenaSink {
    fn new() -> Self {
        Self {
            dom: RefCell::new(ArenaDom::new()),
        }
    }
}

impl TreeSink for ArenaSink {
    type Handle = usize;
    type Output = ArenaDom;
    type ElemName<'a> = OwnedElemName;

    fn finish(self) -> Self::Output {
        self.dom.into_inner()
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> Self::Handle {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        let dom = self.dom.borrow();
        match &dom.nodes[*target].data {
            NodeData::Element { name, .. } => OwnedElemName(name.clone()),
            _ => panic!("elem_name called on non-element node"),
        }
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        flags: ElementFlags,
    ) -> Self::Handle {
        let mut dom = self.dom.borrow_mut();
        let template_contents = if flags.template {
            Some(dom.push(NodeData::Document))
        } else {
            None
        };
        let attrs = attrs
            .into_iter()
            .map(|a| {
                (
                    a.name.local.as_ref().to_ascii_lowercase(),
                    a.value.to_string(),
                )
            })
            .collect();
        dom.push(NodeData::Element {
            name,
            attrs,
            template_contents,
        })
    }

    fn create_comment(&self, _text: StrTendril) -> Self::Handle {
        self.dom.borrow_mut().push(NodeData::Other)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Self::Handle {
        self.dom.borrow_mut().push(NodeData::Other)
    }

    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        let mut dom = self.dom.borrow_mut();
        match child {
            NodeOrText::AppendNode(id) => dom.append_child(*parent, id),
            NodeOrText::AppendText(t) => dom.append_text(*parent, &t),
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        let has_parent = self.dom.borrow().nodes[*element].parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public_id: StrTendril,
        _system_id: StrTendril,
    ) {
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        let dom = self.dom.borrow();
        match &dom.nodes[*target].data {
            NodeData::Element {
                template_contents: Some(id),
                ..
            } => *id,
            _ => panic!("not a template element"),
        }
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        let mut dom = self.dom.borrow_mut();
        let Some(parent) = dom.nodes[*sibling].parent else {
            return;
        };
        let Some(pos) = dom.nodes[parent]
            .children
            .iter()
            .position(|&c| c == *sibling)
        else {
            return;
        };
        match new_node {
            NodeOrText::AppendNode(id) => {
                dom.detach(id);
                dom.nodes[id].parent = Some(parent);
                let insert_pos = dom.nodes[parent]
                    .children
                    .iter()
                    .position(|&c| c == *sibling)
                    .unwrap_or(pos);
                dom.nodes[parent].children.insert(insert_pos, id);
            }
            NodeOrText::AppendText(t) => {
                if pos > 0 {
                    let prev = dom.nodes[parent].children[pos - 1];
                    if let NodeData::Text(existing) = &mut dom.nodes[prev].data {
                        existing.push_str(&t);
                        return;
                    }
                }
                let id = dom.push(NodeData::Text(t.to_string()));
                dom.nodes[id].parent = Some(parent);
                dom.nodes[parent].children.insert(pos, id);
            }
        }
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, new_attrs: Vec<Attribute>) {
        let mut dom = self.dom.borrow_mut();
        if let NodeData::Element { attrs, .. } = &mut dom.nodes[*target].data {
            for attr in new_attrs {
                let key = attr.name.local.as_ref().to_ascii_lowercase();
                if !attrs.iter().any(|(k, _)| k == &key) {
                    attrs.push((key, attr.value.to_string()));
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        self.dom.borrow_mut().detach(*target);
    }

    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        let mut dom = self.dom.borrow_mut();
        let children = std::mem::take(&mut dom.nodes[*node].children);
        for child in children {
            dom.nodes[child].parent = Some(*new_parent);
            dom.nodes[*new_parent].children.push(child);
        }
    }
}

fn parse_html(html: &str) -> ArenaDom {
    parse_document(ArenaSink::new(), Default::default()).one(html)
}

/// Iterative DFS so deeply nested HTML never overflows the stack.
fn find_element(dom: &ArenaDom, start: usize, tag: &str) -> Option<usize> {
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        if let NodeData::Element { name, .. } = &dom.nodes[id].data
            && name.local.as_ref().eq_ignore_ascii_case(tag)
        {
            return Some(id);
        }
        for &child in dom.nodes[id].children.iter().rev() {
            stack.push(child);
        }
    }
    None
}

/// Iterative plain-text collector (preserving `<br>` as newline inside `<pre>`).
fn collect_plain_text(dom: &ArenaDom, start: usize, buf: &mut String) {
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        match &dom.nodes[id].data {
            NodeData::Text(t) => buf.push_str(t),
            NodeData::Element { name, .. } if name.local.as_ref() == "br" => buf.push('\n'),
            _ => {
                for &child in dom.nodes[id].children.iter().rev() {
                    stack.push(child);
                }
            }
        }
    }
}

fn find_html_title(dom: &ArenaDom) -> Option<String> {
    let title_id = find_element(dom, 0, "title")?;
    let mut text = String::new();
    collect_plain_text(dom, title_id, &mut text);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

// ---- DOM -> Typst emitter --------------------------------------------------

struct InlineCss<'a> {
    text_align: Option<&'a str>,
    color: Option<String>,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    page_break_before: bool,
}

impl InlineCss<'_> {
    fn has_inline_style(&self) -> bool {
        self.color.is_some() || self.bold || self.italic || self.underline || self.strike
    }
}

/// HTML's ASCII whitespace set. U+00A0 (`&nbsp;`) is not in it, so it is kept and does not
/// break a line.
fn is_html_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r')
}

fn strip_important(v: &str) -> &str {
    let trimmed = v.trim();
    let Some(cut) = trimmed.len().checked_sub("!important".len()) else {
        return trimmed;
    };
    // `get` returns None when `cut` falls inside a multi-byte character, so a
    // non-ASCII value cannot panic here.
    match trimmed.get(cut..) {
        Some(tail) if tail.eq_ignore_ascii_case("!important") => trimmed[..cut].trim(),
        _ => trimmed,
    }
}

fn parse_inline_style(raw: &str) -> InlineCss<'_> {
    let mut css = InlineCss {
        text_align: None,
        color: None,
        bold: false,
        italic: false,
        underline: false,
        strike: false,
        page_break_before: false,
    };
    for decl in raw.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = strip_important(v);
        if key.eq_ignore_ascii_case("text-align") {
            css.text_align = match val.to_ascii_lowercase().as_str() {
                "left" | "start" => Some("left"),
                "center" => Some("center"),
                "right" | "end" => Some("right"),
                "justify" => Some("justify"),
                _ => None,
            };
        } else if key.eq_ignore_ascii_case("color") {
            css.color = css_color_to_typst(val);
        } else if key.eq_ignore_ascii_case("font-weight") {
            let low = val.to_ascii_lowercase();
            if low == "bold" || low == "bolder" || low.parse::<u16>().is_ok_and(|w| w >= 600) {
                css.bold = true;
            }
        } else if key.eq_ignore_ascii_case("font-style") {
            let low = val.to_ascii_lowercase();
            if low == "italic" || low == "oblique" {
                css.italic = true;
            }
        } else if key.eq_ignore_ascii_case("text-decoration")
            || key.eq_ignore_ascii_case("text-decoration-line")
        {
            let low = val.to_ascii_lowercase();
            if low.contains("underline") {
                css.underline = true;
            }
            if low.contains("line-through") {
                css.strike = true;
            }
        } else if key.eq_ignore_ascii_case("page-break-before")
            || key.eq_ignore_ascii_case("break-before")
        {
            let low = val.to_ascii_lowercase();
            if low == "always" || low == "page" {
                css.page_break_before = true;
            }
        }
    }
    css
}

fn get_attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

struct EmitCtx<'a> {
    dom: &'a ArenaDom,
    out: &'a mut String,
    virtual_files: &'a mut BTreeMap<String, Vec<u8>>,
    img_counter: &'a mut usize,
    /// True at the start of a block/cell: suppresses leading collapsed whitespace.
    at_block_start: bool,
    /// True when whitespace was seen after inline content and should flush before the next inline content.
    pending_space: bool,
    /// Nesting depth inside Typst block/table/quote/list containers where `#pagebreak()` is forbidden.
    container_depth: usize,
}

impl<'a> EmitCtx<'a> {
    fn reset_block(&mut self) {
        self.at_block_start = true;
        self.pending_space = false;
    }

    fn flush_space_before_inline(&mut self) {
        if self.pending_space && !self.at_block_start {
            self.out.push(' ');
        }
        self.pending_space = false;
        self.at_block_start = false;
    }

    fn emit_collapsed_text(&mut self, text: &str) {
        let mut iter = text.chars().peekable();
        while iter.peek().is_some() {
            let mut saw_ws = false;
            while iter.peek().is_some_and(|c| is_html_space(*c)) {
                iter.next();
                saw_ws = true;
            }
            if saw_ws && !self.at_block_start {
                self.pending_space = true;
            }
            let mut run = String::new();
            while let Some(&ch) = iter.peek() {
                if is_html_space(ch) {
                    break;
                }
                run.push(ch);
                iter.next();
            }
            if !run.is_empty() {
                self.flush_space_before_inline();
                emit_text(self.out, &run);
            }
        }
    }

    fn emit_children(&mut self, id: usize, depth: usize) {
        if depth >= MAX_DOM_DEPTH {
            return;
        }
        for &child in &self.dom.nodes[id].children {
            self.emit_node(child, depth + 1);
        }
    }

    fn emit_styled_children(&mut self, id: usize, css: &InlineCss<'_>, depth: usize) {
        let mut closers: Vec<&str> = Vec::new();
        if let Some(color) = &css.color {
            let _ = write!(self.out, "#text(fill: {color})[");
            closers.push("]");
        }
        if css.bold {
            self.out.push_str("#strong[");
            closers.push("]");
        }
        if css.italic {
            self.out.push_str("#emph[");
            closers.push("]");
        }
        if css.underline {
            self.out.push_str("#underline[");
            closers.push("]");
        }
        if css.strike {
            self.out.push_str("#strike[");
            closers.push("]");
        }
        self.emit_children(id, depth);
        for c in closers.into_iter().rev() {
            self.out.push_str(c);
        }
    }

    fn emit_node(&mut self, id: usize, depth: usize) {
        if depth >= MAX_DOM_DEPTH {
            return;
        }
        match &self.dom.nodes[id].data {
            NodeData::Document => self.emit_children(id, depth),
            NodeData::Other => {}
            NodeData::Text(t) => self.emit_collapsed_text(t),
            NodeData::Element { name, attrs, .. } => {
                let tag = name.local.as_ref();
                let style_str = get_attr(attrs, "style").unwrap_or("");
                let css = parse_inline_style(style_str);

                if css.page_break_before && self.container_depth == 0 {
                    self.reset_block();
                    self.out.push_str("#pagebreak()\n\n");
                }

                match tag {
                    "script" | "style" | "head" | "meta" | "link" | "noscript" | "template" => {}
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        let lvl = tag.as_bytes()[1] - b'0';
                        self.reset_block();
                        self.wrap_align(css.text_align, |this| {
                            let _ = write!(this.out, "#heading(level: {lvl})[");
                            this.container_depth += 1;
                            this.reset_block();
                            this.emit_styled_children(id, &css, depth);
                            this.container_depth -= 1;
                            this.out.push_str("]\n\n");
                        });
                        self.reset_block();
                    }
                    "p" => {
                        self.reset_block();
                        if css.text_align == Some("justify") {
                            self.out.push_str("#par(justify: true)[");
                            self.container_depth += 1;
                            self.emit_styled_children(id, &css, depth);
                            self.container_depth -= 1;
                            self.out.push_str("]\n\n");
                        } else if let Some(align @ ("left" | "center" | "right")) = css.text_align {
                            let _ = write!(self.out, "#align({align})[");
                            self.container_depth += 1;
                            self.emit_styled_children(id, &css, depth);
                            self.container_depth -= 1;
                            self.out.push_str("]\n\n");
                        } else {
                            self.emit_styled_children(id, &css, depth);
                            self.out.push_str("\n\n");
                        }
                        self.reset_block();
                    }
                    "br" => {
                        self.pending_space = false;
                        self.at_block_start = true;
                        self.out.push_str("#linebreak()");
                    }
                    "hr" => {
                        self.reset_block();
                        self.out
                            .push_str("#line(length: 100%, stroke: 0.5pt + luma(180))\n\n");
                    }
                    "strong" | "b" => {
                        self.flush_space_before_inline();
                        self.out.push_str("#strong[");
                        self.emit_styled_children(id, &css, depth);
                        self.out.push(']');
                    }
                    "em" | "i" => {
                        self.flush_space_before_inline();
                        self.out.push_str("#emph[");
                        self.emit_styled_children(id, &css, depth);
                        self.out.push(']');
                    }
                    "u" => {
                        self.flush_space_before_inline();
                        self.out.push_str("#underline[");
                        self.emit_styled_children(id, &css, depth);
                        self.out.push(']');
                    }
                    "s" | "del" | "strike" => {
                        self.flush_space_before_inline();
                        self.out.push_str("#strike[");
                        self.emit_styled_children(id, &css, depth);
                        self.out.push(']');
                    }
                    "sup" => {
                        self.flush_space_before_inline();
                        self.out.push_str("#super[");
                        self.emit_styled_children(id, &css, depth);
                        self.out.push(']');
                    }
                    "sub" => {
                        self.flush_space_before_inline();
                        self.out.push_str("#sub[");
                        self.emit_styled_children(id, &css, depth);
                        self.out.push(']');
                    }
                    "code" => {
                        self.flush_space_before_inline();
                        let mut text = String::new();
                        collect_plain_text(self.dom, id, &mut text);
                        emit_raw_inline(self.out, &text);
                    }
                    "pre" => {
                        self.reset_block();
                        let mut text = String::new();
                        collect_plain_text(self.dom, id, &mut text);
                        let trimmed = text.strip_suffix('\n').unwrap_or(&text);
                        let lang = self.extract_code_lang(id);
                        emit_raw_block(self.out, trimmed, lang.as_deref());
                        self.reset_block();
                    }
                    "blockquote" => {
                        self.reset_block();
                        self.out.push_str("#quote(block: true)[");
                        self.container_depth += 1;
                        self.emit_styled_children(id, &css, depth);
                        self.container_depth -= 1;
                        self.out.push_str("]\n\n");
                        self.reset_block();
                    }
                    "ul" => self.emit_list(id, false, 1, depth),
                    "ol" => {
                        // HTML allows any integer, but Typst's `enum(start:)` is a u64, so
                        // negative starts clamp to 0.
                        let start: u64 = get_attr(attrs, "start")
                            .and_then(|s| s.trim().parse::<i64>().ok())
                            .map_or(1, |n| n.max(0).unsigned_abs());
                        self.emit_list(id, true, start, depth);
                    }
                    "a" => {
                        self.flush_space_before_inline();
                        if let Some(href) = get_attr(attrs, "href").and_then(sanitize_link_url) {
                            self.out.push_str("#link(");
                            write_quoted_str(self.out, href);
                            self.out.push_str(")[");
                            self.emit_styled_children(id, &css, depth);
                            self.out.push(']');
                        } else {
                            self.emit_styled_children(id, &css, depth);
                        }
                    }
                    "img" => {
                        if let Some(src) = get_attr(attrs, "src") {
                            let resolved =
                                resolve_image_src(src, self.virtual_files, self.img_counter);
                            if let Some(path) = resolved {
                                self.flush_space_before_inline();
                                // Wrap in `#box(...)` so `<p><img></p>` is never dropped by Typst 0.15.
                                self.out.push_str("#box(image(");
                                write_quoted_str(self.out, &path);
                                if let Some(alt) = get_attr(attrs, "alt")
                                    && !alt.is_empty()
                                {
                                    self.out.push_str(", alt: ");
                                    write_quoted_str(self.out, alt);
                                }
                                self.out.push_str("))");
                            } else if let Some(alt) = get_attr(attrs, "alt")
                                && !alt.is_empty()
                            {
                                self.flush_space_before_inline();
                                emit_text(self.out, alt);
                            }
                        }
                    }
                    "table" => {
                        self.reset_block();
                        self.emit_html_table(id, depth);
                        self.reset_block();
                    }
                    "div" | "section" | "article" | "main" | "header" | "footer" | "aside"
                    | "nav" => {
                        // Only wrap in `#block[...]` when styled/aligned; keeping bare layout
                        // wrappers flat allows `page-break-before` inside `<div>` to work cleanly.
                        self.reset_block();
                        if css.text_align.is_some() || css.has_inline_style() {
                            self.wrap_align(css.text_align, |this| {
                                this.out.push_str("#block[");
                                this.container_depth += 1;
                                this.reset_block();
                                this.emit_styled_children(id, &css, depth);
                                this.container_depth -= 1;
                                this.out.push_str("]\n\n");
                            });
                        } else {
                            self.emit_children(id, depth);
                            if !self.out.ends_with("\n\n") {
                                self.out.push_str("\n\n");
                            }
                        }
                        self.reset_block();
                    }
                    _ => {
                        if css.has_inline_style() {
                            self.flush_space_before_inline();
                        }
                        self.emit_styled_children(id, &css, depth);
                    }
                }
            }
        }
    }

    fn emit_list(&mut self, id: usize, ordered: bool, start: u64, depth: usize) {
        self.reset_block();
        if ordered {
            let _ = writeln!(self.out, "#enum(start: {start},");
        } else {
            self.out.push_str("#list(\n");
        }
        self.container_depth += 1;
        for &child in &self.dom.nodes[id].children {
            if let NodeData::Element { name, attrs, .. } = &self.dom.nodes[child].data {
                let child_tag = name.local.as_ref();
                if child_tag.eq_ignore_ascii_case("li") {
                    let li_css = parse_inline_style(get_attr(attrs, "style").unwrap_or(""));
                    self.out.push_str("  [");
                    self.reset_block();
                    self.emit_styled_children(child, &li_css, depth + 1);
                    self.out.push_str("],\n");
                } else if child_tag.eq_ignore_ascii_case("ul")
                    || child_tag.eq_ignore_ascii_case("ol")
                {
                    self.out.push_str("  [");
                    self.emit_node(child, depth + 1);
                    self.out.push_str("],\n");
                }
            }
        }
        self.container_depth -= 1;
        self.out.push_str(")\n\n");
        self.reset_block();
    }

    fn wrap_align(&mut self, text_align: Option<&str>, f: impl FnOnce(&mut Self)) {
        match text_align {
            Some(align @ ("left" | "center" | "right")) => {
                let _ = write!(self.out, "#align({align})[");
                self.container_depth += 1;
                f(self);
                self.container_depth -= 1;
                self.out.push_str("]\n");
            }
            Some("justify") => {
                self.out.push_str("#block[#set par(justify: true)\n");
                self.container_depth += 1;
                f(self);
                self.container_depth -= 1;
                self.out.push_str("]\n");
            }
            _ => f(self),
        }
    }

    fn extract_code_lang(&self, pre_id: usize) -> Option<String> {
        for &child in &self.dom.nodes[pre_id].children {
            if let NodeData::Element { name, attrs, .. } = &self.dom.nodes[child].data
                && name.local.as_ref() == "code"
                && let Some(class) = get_attr(attrs, "class")
            {
                for tok in class.split_whitespace() {
                    if let Some(lang) = tok
                        .strip_prefix("language-")
                        .or_else(|| tok.strip_prefix("lang-"))
                    {
                        return Some(lang.to_owned());
                    }
                }
            }
        }
        None
    }

    fn emit_html_table(&mut self, table_id: usize, depth: usize) {
        let mut rows: Vec<(bool, Vec<HtmlCell>)> = Vec::new();
        collect_table_rows(self.dom, table_id, false, &mut rows, 0);
        if rows.is_empty() {
            return;
        }

        // Determine leading header section (contiguous leading `<thead>` or all-`<th>` rows).
        let header_row_count = rows
            .iter()
            .take_while(|(is_thead, cells)| {
                *is_thead || (!cells.is_empty() && cells.iter().all(|c| c.is_th))
            })
            .count();

        // Clamp cell spans (HTML5 spec cap + never cross header/body boundary or past table end).
        let total_rows = rows.len();
        for (r_idx, (_, cells)) in rows.iter_mut().enumerate() {
            let max_rs = if r_idx < header_row_count {
                (header_row_count - r_idx).min(MAX_TABLE_SPAN)
            } else {
                (total_rows - r_idx).min(MAX_TABLE_SPAN)
            };
            for cell in cells {
                cell.colspan = cell.colspan.clamp(1, MAX_TABLE_SPAN);
                cell.rowspan = cell.rowspan.clamp(1, max_rs.max(1));
            }
        }

        // Compute true column count using a bounded occupancy grid.
        let mut grid: Vec<Vec<bool>> = vec![Vec::new(); total_rows];
        let mut max_cols = 0usize;
        for (r_idx, (_, cells)) in rows.iter().enumerate() {
            let mut col = 0usize;
            for cell in cells {
                while grid[r_idx].get(col).copied().unwrap_or(false) {
                    col += 1;
                }
                let cs = cell.colspan;
                let rs = cell.rowspan;
                let end_col = col.saturating_add(cs).min(MAX_TABLE_SPAN);
                for grid_row in grid
                    .iter_mut()
                    .take((r_idx + rs).min(total_rows))
                    .skip(r_idx)
                {
                    if grid_row.len() < end_col {
                        grid_row.resize(end_col, false);
                    }
                    for slot in &mut grid_row[col..end_col] {
                        *slot = true;
                    }
                }
                col = end_col;
                max_cols = max_cols.max(col);
            }
        }
        if max_cols == 0 {
            return;
        }

        self.out.push_str("#table(\n");
        let _ = writeln!(self.out, "  columns: {max_cols},");
        self.container_depth += 1;

        // Track actual emitted occupancy per row so ragged rows get padded with explicit `[], `.
        let mut emit_grid: Vec<Vec<bool>> = vec![vec![false; max_cols]; total_rows];

        for (r_idx, (_, cells)) in rows.iter().enumerate() {
            if r_idx == 0 && header_row_count > 0 {
                self.out.push_str("  table.header(\n");
            }
            if r_idx == header_row_count && header_row_count > 0 {
                self.out.push_str("  ),\n");
            }

            self.out.push_str("  ");
            let mut col = 0usize;
            for cell in cells {
                while col < max_cols && emit_grid[r_idx][col] {
                    col += 1;
                }
                if col >= max_cols {
                    break;
                }
                let cs = cell.colspan.min(max_cols - col).max(1);
                let rs = cell.rowspan.min(total_rows - r_idx).max(1);
                for row_occ in emit_grid.iter_mut().take(r_idx + rs).skip(r_idx) {
                    for slot in &mut row_occ[col..col + cs] {
                        *slot = true;
                    }
                }
                col += cs;

                let cell_style = match &self.dom.nodes[cell.node_id].data {
                    NodeData::Element { attrs, .. } => get_attr(attrs, "style").unwrap_or(""),
                    _ => "",
                };
                let css = parse_inline_style(cell_style);
                let align_arg = match css.text_align {
                    Some(a @ ("left" | "center" | "right")) => Some(a),
                    _ => None,
                };

                let need_cell_fn = cs > 1 || rs > 1 || cell.is_th || align_arg.is_some();
                if need_cell_fn {
                    self.out.push_str("table.cell(");
                    let mut first = true;
                    if cs > 1 {
                        let _ = write!(self.out, "colspan: {cs}");
                        first = false;
                    }
                    if rs > 1 {
                        if !first {
                            self.out.push_str(", ");
                        }
                        let _ = write!(self.out, "rowspan: {rs}");
                        first = false;
                    }
                    if let Some(align) = align_arg {
                        if !first {
                            self.out.push_str(", ");
                        }
                        let _ = write!(self.out, "align: {align}");
                        first = false;
                    }
                    if cell.is_th {
                        if !first {
                            self.out.push_str(", ");
                        }
                        self.out.push_str("fill: luma(238)");
                    }
                    self.out.push_str(")[");
                } else {
                    self.out.push('[');
                }

                if cell.is_th {
                    self.out.push_str("#strong[");
                }
                self.reset_block();
                self.emit_styled_children(cell.node_id, &css, depth + 1);
                if cell.is_th {
                    self.out.push(']');
                }
                self.out.push_str("], ");
            }

            // Pad any remaining unoccupied cells in this row so subsequent rows stay aligned.
            while col < max_cols {
                if !emit_grid[r_idx][col] {
                    self.out.push_str("[], ");
                }
                col += 1;
            }
            self.out.push('\n');
        }

        if header_row_count > 0 && header_row_count == total_rows {
            self.out.push_str("  ),\n");
        }
        self.container_depth -= 1;
        self.out.push_str(")\n\n");
    }
}

struct HtmlCell {
    node_id: usize,
    is_th: bool,
    colspan: usize,
    rowspan: usize,
}

fn collect_table_rows(
    dom: &ArenaDom,
    node_id: usize,
    in_thead: bool,
    out: &mut Vec<(bool, Vec<HtmlCell>)>,
    depth: usize,
) {
    if depth >= MAX_DOM_DEPTH {
        return;
    }
    for &child in &dom.nodes[node_id].children {
        if let NodeData::Element { name, .. } = &dom.nodes[child].data {
            match name.local.as_ref() {
                "thead" => collect_table_rows(dom, child, true, out, depth + 1),
                "tbody" | "tfoot" => collect_table_rows(dom, child, false, out, depth + 1),
                "tr" => {
                    let mut cells = Vec::new();
                    for &cell_id in &dom.nodes[child].children {
                        if let NodeData::Element { name, attrs, .. } = &dom.nodes[cell_id].data {
                            let tag = name.local.as_ref();
                            if tag == "th" || tag == "td" {
                                let colspan = get_attr(attrs, "colspan")
                                    .and_then(|s| s.trim().parse::<usize>().ok())
                                    .unwrap_or(1)
                                    .clamp(1, MAX_TABLE_SPAN);
                                let rowspan = get_attr(attrs, "rowspan")
                                    .and_then(|s| s.trim().parse::<usize>().ok())
                                    .unwrap_or(1)
                                    .clamp(1, MAX_TABLE_SPAN);
                                cells.push(HtmlCell {
                                    node_id: cell_id,
                                    is_th: tag == "th",
                                    colspan,
                                    rowspan,
                                });
                            }
                        }
                    }
                    if !cells.is_empty() {
                        out.push((in_thead, cells));
                    }
                }
                _ => {}
            }
        }
    }
}
