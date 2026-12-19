//! Integration and round-trip tests for `bolivar-typst` + `bolivar-core`.

use std::sync::{Arc, OnceLock};

use bolivar_core::document::PDFDocument;
use bolivar_core::extract::{ExtractOptions, extract_tables_stream_from_doc, extract_text};
#[cfg(feature = "markdown")]
use bolivar_typst::compile_markdown;
#[cfg(feature = "html")]
use bolivar_typst::html_to_typst;
use bolivar_typst::{
    CompileOptions, Compiler, FallbackFonts, FontCollection, FontOptions, PdfStandard, TypstError,
    compile_source,
};
#[cfg(any(feature = "markdown", feature = "html"))]
use bolivar_typst::{DocumentStyle, PaperSize};

#[test]
fn roundtrip_typst_source_and_inputs() {
    let opts = CompileOptions::default()
        .with_input("title", "Quarterly Report")
        .with_input("quarter", "Q4 2026")
        .with_creator("bolivar-test");

    let source = r#"
#set document(title: sys.inputs.title, author: "Bolivar Team")
= #sys.inputs.title

Prepared for #sys.inputs.quarter.
"#;

    let out = test_compiler()
        .compile_source(source, &opts)
        .expect("compile typst");
    assert!(out.pdf.starts_with(b"%PDF-"));
    assert_eq!(out.page_count, 1);

    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("Quarterly Report"), "got: {text}");
    assert!(text.contains("Prepared for Q4 2026."), "got: {text}");
}

#[test]
fn roundtrip_virtual_json_and_module_files() {
    let data = serde_json::json!({
        "company": "Acme Corp",
        "items": ["Alpha", "Beta", "Gamma"]
    });
    let opts = CompileOptions::default()
        .with_json_file("data.json", &data)
        .expect("attach json")
        .with_file("helpers.typ", b"#let banner(x) = [== #x]".to_vec());

    let source = r#"
#import "helpers.typ": banner
#let d = json("data.json")
#banner(d.company)
#for item in d.items [ - #item \ ]
"#;

    let out = test_compiler()
        .compile_source(source, &opts)
        .expect("compile with virtual files");
    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("Acme Corp"), "got: {text}");
    assert!(text.contains("Alpha"), "got: {text}");
    assert!(text.contains("Gamma"), "got: {text}");
}

#[test]
fn roundtrip_data_driven_template_table_extraction_and_concurrency() {
    let data = serde_json::json!({
        "title": "Invoice Summary",
        "rows": [
            ["Widget", "2", "$20"],
            ["Gadget", "1", "$50"]
        ]
    });
    let template = r#"
#let d = json("data.json")
= #d.title
#table(
  columns: (2fr, 1fr, 1fr),
  stroke: 0.5pt + luma(160),
  table.header([*Item*], [*Qty*], [*Price*]),
  ..d.rows.flatten()
)
#pagebreak()
== Appendix
Second page content.
"#;

    let opts = CompileOptions::default()
        .with_json_file("data.json", &data)
        .expect("attach json");
    let out = test_compiler()
        .compile_source(template, &opts)
        .expect("compile data-driven invoice");
    assert_eq!(out.page_count, 2);

    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("Invoice Summary"), "got: {text}");
    assert!(text.contains("Second page content."), "got: {text}");

    let pdf_doc = Arc::new(PDFDocument::new(&out.pdf, "").expect("open generated pdf"));
    let pages: Vec<_> = extract_tables_stream_from_doc(pdf_doc, ExtractOptions::default())
        .expect("extract tables")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect tables");
    assert!(!pages.is_empty());
    let flat_cells: String = pages
        .iter()
        .flat_map(|(_, tables)| tables.iter())
        .flat_map(|t| t.iter())
        .flat_map(|r| r.iter())
        .filter_map(|c| c.as_deref())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(flat_cells.contains("Widget"), "table cells: {flat_cells}");
    assert!(flat_cells.contains("$50"), "table cells: {flat_cells}");

    // 8 concurrent threads sharing one Compiler (exercises gated comemo eviction + cached FileIds)
    let compiler = test_compiler();
    let handles: Vec<_> = (0..8)
        .map(|tid| {
            std::thread::spawn(move || {
                for i in 0..10 {
                    let src = format!("= Thread {tid} Doc {i}\nBody text.");
                    let compiled = compiler
                        .compile_source(&src, &CompileOptions::default())
                        .unwrap();
                    assert_eq!(compiled.page_count, 1);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

#[cfg(feature = "markdown")]
#[test]
fn roundtrip_markdown_gfm() {
    let md = r#"
# Release Notes

Bolivar now supports **PDF creation** with *Typst*, `inline code`, and ~~legacy~~ modern APIs.

| Surface | Status |
| :--- | ---: |
| Rust | Ready |
| Python | Ready |

- [x] Read PDFs
- [x] Create PDFs

```rust
let x = "```not broken```";
```
"#;

    let style = DocumentStyle::default()
        .with_title("Release Notes")
        .with_paper(PaperSize::letter());
    let out = test_compiler()
        .compile_markdown(md, &style, &CompileOptions::default())
        .expect("compile md");
    assert_eq!(out.page_count, 1);

    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("Release Notes"), "got: {text}");
    assert!(text.contains("PDF creation"), "got: {text}");
    assert!(text.contains("```not broken```"), "got: {text}");
    assert!(text.contains("Python"), "got: {text}");
}

#[cfg(feature = "html")]
#[test]
fn roundtrip_semantic_html_with_colspan_and_styles() {
    let html = r#"
<!doctype html>
<html>
  <head><title>HTML Invoice</title></head>
  <body>
    <h1 style="text-align: center; color: #1a2b3c;">HTML Invoice</h1>
    <p>Total due: <strong style="color: red;">$120.00</strong></p>
    <table>
      <thead>
        <tr><th colspan="2">Summary</th></tr>
      </thead>
      <tbody>
        <tr><td>Hosting</td><td>$100</td></tr>
        <tr><td>Domain</td><td>$20</td></tr>
      </tbody>
    </table>
    <pre><code class="language-python">print("hello")</code></pre>
  </body>
</html>
"#;

    let out = test_compiler()
        .compile_html(html, &DocumentStyle::default(), &CompileOptions::default())
        .expect("compile html");
    assert_eq!(out.page_count, 1);

    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("HTML Invoice"), "got: {text}");
    assert!(text.contains("$120.00"), "got: {text}");
    assert!(text.contains("Hosting"), "got: {text}");
    assert!(text.contains("print(\"hello\")"), "got: {text}");
}

#[test]
fn pdf_standards_page_ranges_tagged_and_determinism() {
    let source = r#"
#set document(title: "Standards Test", author: "Bolivar")
#set text(lang: "en")
= Page One
Hello one.
#pagebreak()
= Page Two
Hello two.
#pagebreak()
= Page Three
Hello three.
"#;

    // PDF/A-2b + deterministic timestamp + ident
    let opts_a = CompileOptions::default()
        .with_pdf_standards(vec![PdfStandard::A2b])
        .with_creation_timestamp(1_700_000_000)
        .with_ident("bolivar-stable-id");
    let compiler = test_compiler();
    let out1 = compiler
        .compile_source(source, &opts_a)
        .expect("compile pdf/a-2b #1");
    let out2 = compiler
        .compile_source(source, &opts_a)
        .expect("compile pdf/a-2b #2");
    assert_eq!(
        out1.pdf, out2.pdf,
        "deterministic PDFs must be byte-identical"
    );
    assert_eq!(out1.page_count, 3);

    // Page range selection: only page 2
    let opts_p2 = CompileOptions::default().with_page_ranges("2");
    let out_p2 = compiler
        .compile_source(source, &opts_p2)
        .expect("compile page 2 only");
    let text_p2 = extract_text(&out_p2.pdf, None).expect("extract page 2");
    assert!(text_p2.contains("Hello two."), "got: {text_p2}");
    assert!(!text_p2.contains("Hello one."), "got: {text_p2}");
    assert!(!text_p2.contains("Hello three."), "got: {text_p2}");

    let err = compile_source(source, &opts_p2.with_tagged(true)).unwrap_err();
    assert_eq!(err.field(), Some("tagged"));

    // Incompatible PDF standards fail fast with field = "pdf_standards"
    let bad_opts =
        CompileOptions::default().with_pdf_standards(vec![PdfStandard::Pdf14, PdfStandard::Pdf20]);
    let err = compile_source(source, &bad_opts).unwrap_err();
    assert_eq!(err.field(), Some("pdf_standards"));
}

#[test]
fn compile_error_reports_file_line_and_column() {
    let source = "= Good\n#let x = unknown_symbol\n";
    let err = compile_source(source, &CompileOptions::default()).unwrap_err();
    match err {
        TypstError::Compile(diags) => {
            assert!(!diags.is_empty());
            let d = &diags[0];
            assert_eq!(d.file.as_deref(), Some("main.typ"));
            assert_eq!(d.line, Some(2));
            assert!(d.column.is_some());
            assert!(d.message.contains("unknown variable"), "msg: {}", d.message);
        }
        other => panic!("expected Compile error, got {other:?}"),
    }
}

#[test]
fn sandbox_blocks_parent_and_symlink_escape() {
    let dir = std::env::temp_dir().join(format!("bolivar_typst_sandbox_{}", std::process::id()));
    let root = dir.join("root");
    let secret = dir.join("secret.txt");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&secret, "TOP_SECRET").unwrap();

    #[cfg(unix)]
    {
        let link = root.join("escape.txt");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let opts = CompileOptions::default().with_root(&root);
        let err = compile_source("#read(\"escape.txt\")", &opts).unwrap_err();
        assert!(matches!(err, TypstError::Compile(_)), "got: {err:?}");
    }

    // Markdown defaults to root = None so host files cannot be read
    #[cfg(feature = "markdown")]
    {
        let md_err = compile_markdown(
            &format!("![x]({})", secret.display()),
            &DocumentStyle::default(),
            &CompileOptions::default(),
        );
        assert!(md_err.is_err());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compile_from_disk_file_and_reusable_compiler() {
    let dir = std::env::temp_dir().join(format!("bolivar_typst_file_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_typ = dir.join("doc.typ");
    std::fs::write(dir.join("part.typ"), "Included from disk.").unwrap();
    std::fs::write(&main_typ, "= Disk Doc\n#include \"part.typ\"\n").unwrap();

    let compiler = test_compiler();
    let out = compiler
        .compile_file(&main_typ, &CompileOptions::default())
        .expect("compile file");
    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("Included from disk."), "got: {text}");

    let out2 = compiler
        .compile_source("= Reusable\nFast render.", &CompileOptions::default())
        .expect("reuse compiler");
    let text2 = extract_text(&out2.pdf, None).expect("extract text");
    assert!(text2.contains("Reusable"), "got: {text2}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "markdown", feature = "html"))]
#[test]
fn regression_pdfa_default_timestamp_markdown_images_footnotes_and_html_edge_cases() {
    // 1. PDF/A-2b works out of the box without explicit creation_timestamp (default UTC timestamp)
    let pdfa = compile_source(
        "#set document(title: \"Auto Date\")\n= Auto Date",
        &CompileOptions::default().with_pdf_standards(vec![PdfStandard::A2b]),
    )
    .expect("PDF/A-2b should succeed with default UTC timestamp");
    assert!(pdfa.pdf.starts_with(b"%PDF-"));

    // 2. Markdown: data: URI image (not dropped!), footnote body (not dropped!), empty & unsafe links
    let tiny_svg = "data:image/svg+xml;charset=utf-8;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxMCIgaGVpZ2h0PSIxMCI+PHJlY3Qgd2lkdGg9IjEwIiBoZWlnaHQ9IjEwIiBmaWxsPSJyZWQiLz48L3N2Zz4";
    let md = format!(
        "Paragraph with [empty]() and [unsafe](javascript:alert(1)) and footnote[^1].\n\n![Red Box]({tiny_svg})\n\n[^1]: Footnote body text.\n"
    );
    let md_out = test_compiler()
        .compile_markdown(&md, &DocumentStyle::default(), &CompileOptions::default())
        .unwrap();
    assert!(
        md_out.warnings.is_empty(),
        "Markdown image/footnote must not emit Typst dropped-element warnings: {:?}",
        md_out.warnings
    );
    let md_text = extract_text(&md_out.pdf, None).unwrap();
    assert!(md_text.contains("Footnote body text."), "got: {md_text}");

    // 3. HTML: inline whitespace between tags, <p><img></p>, page-break inside <div>, ragged + extreme colspan/rowspan
    let html = format!(
        r#"<div>
  <p><strong>foo</strong> <em>bar</em> <a href="">baz</a> <a href="javascript:evil()">qux</a></p>
  <p><img src="{tiny_svg}" alt="box"></p>
  <table>
    <thead><tr><th rowspan="5">H1</th><th>H2</th><th>H3</th></tr></thead>
    <tbody>
      <tr><td>OnlyOne</td></tr>
      <tr><td colspan="999999" rowspan="999999" style="color: green !important;">Clamped</td></tr>
    </tbody>
  </table>
  <p style="page-break-before: always;">Second Page</p>
</div>"#
    );
    let html_out = test_compiler()
        .compile_html(&html, &DocumentStyle::default(), &CompileOptions::default())
        .unwrap();
    assert_eq!(html_out.page_count, 2);
    assert!(
        html_out.warnings.is_empty(),
        "HTML image must not be dropped: {:?}",
        html_out.warnings
    );
    let html_text = extract_text(&html_out.pdf, None).unwrap();
    assert!(html_text.contains("foo bar baz qux"), "got: {html_text}");
    assert!(html_text.contains("Clamped"), "got: {html_text}");
    assert!(html_text.contains("Second Page"), "got: {html_text}");
}

/// A fresh folder under the system temp folder, unique to this process and `name`.
fn fresh_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bolivar_typst_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Keep text fixtures independent of host fonts, including in the JVM feature set.
fn test_compiler() -> &'static Compiler {
    static COMPILER: OnceLock<Compiler> = OnceLock::new();
    COMPILER.get_or_init(|| {
        Compiler::new(&FontOptions {
            system_fonts: false,
            #[cfg(not(feature = "embedded-fonts"))]
            font_bytes: typst_assets::fonts().map(<[u8]>::to_vec).collect(),
            ..FontOptions::default()
        })
        .expect("load test fonts")
    })
}

#[cfg(all(feature = "markdown", feature = "html"))]
#[test]
fn non_ascii_inline_styles_and_image_paths_do_not_panic() {
    let compiler = test_compiler();
    let opts = CompileOptions::default();
    let style = DocumentStyle::default();

    // A non-ASCII CSS value of 10+ bytes once sliced inside a character in `strip_important`.
    let out = compiler
        .compile_html(
            "<p style=\"font-family: 微软雅黑\">hi</p><p style=\"color: red !IMPORTANT\">red</p>",
            &style,
            &opts,
        )
        .expect("compile non-ASCII style");
    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("hi") && text.contains("red"), "got: {text}");

    // A non-ASCII image path once sliced inside a character in the `data:` check. The file
    // does not exist, so the compile fails, but it must fail with an error, not a panic.
    for result in [
        compiler.compile_markdown("![x](日本.png)", &style, &opts),
        compiler.compile_html("<img src=\"日本.png\">", &style, &opts),
    ] {
        assert!(
            matches!(result, Err(TypstError::Compile(_))),
            "got: {result:?}"
        );
    }
}

#[test]
fn entry_file_does_not_hide_a_real_main_typ() {
    let dir = fresh_dir("main_sibling");
    std::fs::write(dir.join("main.typ"), "#let x = [MAINFILE]").unwrap();
    let report = dir.join("report.typ");
    std::fs::write(&report, "#import \"main.typ\": x\n= Report #x\n").unwrap();
    let compiler = test_compiler();

    let out = compiler
        .compile_file(&report, &CompileOptions::default())
        .expect("import a sibling main.typ");
    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("Report MAINFILE"), "got: {text}");

    // An in-memory entry must not hide a user's virtual `main.typ` either.
    let opts = CompileOptions::default().with_file("main.typ", b"VIRTUAL MAIN".to_vec());
    let out = compiler
        .compile_source("#read(\"main.typ\")", &opts)
        .expect("read a virtual main.typ");
    let text = extract_text(&out.pdf, None).expect("extract text");
    assert!(text.contains("VIRTUAL MAIN"), "got: {text}");

    // Diagnostics still name the entry file by its real name.
    std::fs::write(&report, "#let y = missing_symbol\n").unwrap();
    let Err(err) = compiler.compile_file(&report, &CompileOptions::default()) else {
        panic!("expected a compile error");
    };
    assert_eq!(
        err.diagnostics()[0].file.as_deref(),
        Some("report.typ"),
        "got: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn virtual_files_reject_root_empty_and_nul_paths_and_support_reexported_bytes() {
    let compiler = test_compiler();
    for bad in ["", "/", ".", "\0main.typ", "a/\0b.txt"] {
        let opts =
            CompileOptions::default().with_bytes(bad, bolivar_typst::Bytes::from_string("x"));
        let err = compiler
            .compile_source("= Hi", &opts)
            .expect_err(&format!("expected '{bad:?}' to fail"));
        assert!(
            matches!(err, TypstError::InvalidOption { field, .. } if field == "files"),
            "unexpected error for '{bad:?}': {err:?}"
        );
    }
    assert_eq!(
        bolivar_typst::typst_emit::validate_length("margin", "-0mm", false).unwrap(),
        "0mm"
    );
}

#[cfg(feature = "html")]
#[test]
fn html_keeps_nbsp_and_ordered_list_starts() {
    let style = DocumentStyle::default();
    let (typst, _) = html_to_typst("<p>10&nbsp;&nbsp;&nbsp;kg  and\n\tmore</p>", &style).unwrap();
    assert!(typst.contains("10\u{a0}\u{a0}\u{a0}kg"), "got: {typst}");
    assert!(
        !typst.contains("kg  "),
        "ASCII whitespace still collapses: {typst}"
    );

    for (start, expected) in [("0", 0), ("-3", 0), ("7", 7), ("junk", 1)] {
        let html = format!("<ol start=\"{start}\"><li>a</li></ol>");
        let (typst, _) = html_to_typst(&html, &style).unwrap();
        assert!(
            typst.contains(&format!("#enum(start: {expected},")),
            "start={start}: {typst}"
        );
    }
}

#[test]
fn fallback_fonts_load_lazily_from_disk_and_are_shared() {
    let dir = fresh_dir("fallback_fonts");
    let paths: Vec<_> = typst_assets::fonts()
        .enumerate()
        .map(|(i, data)| {
            let path = dir.join(format!("font{i}.bin"));
            std::fs::write(&path, data).unwrap();
            path
        })
        .collect();
    let fallback = FallbackFonts::from_paths(paths.clone()).expect("index fallback fonts");
    assert!(fallback.len() >= 17, "faces: {}", fallback.len());
    // A temp-folder cleaner may delete the files before a document first uses a face. The
    // pack holds each file open, so the faces still load.
    for path in &paths {
        std::fs::remove_file(path).unwrap();
    }

    let opts = FontOptions {
        embedded_fonts: true,
        system_fonts: false,
        font_paths: Vec::new(),
        font_bytes: Vec::new(),
    };
    for _ in 0..2 {
        let collection = FontCollection::from_options_with_fallback(&opts, Some(&fallback))
            .expect("build collection");
        assert_eq!(collection.len(), fallback.len());
        let out = Compiler::from_collection(Arc::new(collection))
            .compile_source("= Lazy fonts", &CompileOptions::default())
            .expect("compile with fallback fonts");
        let text = extract_text(&out.pdf, None).expect("extract text");
        assert!(text.contains("Lazy fonts"), "got: {text}");
    }

    let bad = dir.join("bad.ttf");
    std::fs::write(&bad, b"not a font").unwrap();
    for path in [bad, dir.join("missing.ttf")] {
        let result = FallbackFonts::from_paths([path.clone()]);
        assert!(
            matches!(result, Err(TypstError::Font(_))),
            "{}: {result:?}",
            path.display()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without the `system-fonts` feature, font directories are scanned by our own code.
#[cfg(not(feature = "system-fonts"))]
#[test]
fn font_directory_scan_reports_bad_font_files() {
    let dir = fresh_dir("font_scan");
    std::fs::write(dir.join("broken.ttf"), b"not a font").unwrap();
    let opts = FontOptions {
        embedded_fonts: false,
        system_fonts: false,
        font_paths: vec![dir.clone()],
        font_bytes: Vec::new(),
    };
    let result = FontCollection::from_options(&opts);
    assert!(
        matches!(&result, Err(TypstError::Font(msg)) if msg.contains("broken.ttf")),
        "got: {:?}",
        result.err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "html")]
#[test]
fn footer_respects_single_and_total_page_patterns() {
    let compiler = test_compiler();
    for (pattern, expected) in [("1", ["1", "2"]), ("1 / 1", ["1 / 2", "2 / 2"])] {
        let style = DocumentStyle::default()
            .with_footer("Footer")
            .with_page_numbering(pattern);
        let out = compiler
            .compile_html(
                r#"<p>First</p><p style="break-before:page">Second</p>"#,
                &style,
                &CompileOptions::default(),
            )
            .unwrap();
        let text = extract_text(&out.pdf, None).unwrap();
        let pages: Vec<_> = text.split_terminator('\x0c').collect();
        assert_eq!(pages.len(), 2);
        for (page, number) in pages.iter().zip(expected) {
            assert!(
                page.contains("Footer") && page.lines().any(|line| line == number),
                "{page}"
            );
        }
    }
}

#[cfg(feature = "html")]
#[test]
fn html_blocks_separate_inline_text_and_keep_nested_page_breaks() {
    let compiler = test_compiler();
    for style in [
        "",
        "color:red",
        "text-align:center",
        "text-align:justify;font-weight:bold",
    ] {
        let html = format!(
            r#"Intro<p>Hello</p><div style="{style}">Outer<div>Inner</div><p style="page-break-before:always">Next</p></div>"#
        );
        let out = compiler
            .compile_html(&html, &DocumentStyle::default(), &CompileOptions::default())
            .unwrap();
        assert_eq!(out.page_count, 2, "style: {style}");
        let text = extract_text(&out.pdf, None).unwrap();
        let (first, second) = text.split_once('\x0c').unwrap();
        assert_eq!(
            first
                .lines()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>(),
            ["Intro", "Hello", "Outer", "Inner"],
            "style: {style}"
        );
        assert_eq!(second.trim(), "Next");
    }
}
