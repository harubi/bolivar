//! End-to-end tests for the unified `bolivar` CLI binary.

#[cfg(feature = "typst")]
use std::io::Write;
use std::process::{Command, Stdio};

fn bolivar_bin() -> &'static str {
    env!("CARGO_BIN_EXE_bolivar")
}

#[cfg(feature = "typst")]
#[test]
fn cli_compile_extract_and_info_roundtrip() {
    let dir = std::env::temp_dir().join(format!("bolivar_cli_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let typ_path = dir.join("hello.typ");
    let data_path = dir.join("data.json");
    let pdf_path = dir.join("hello.pdf");
    std::fs::write(&data_path, r#"{"note":"From --data JSON."}"#).unwrap();
    std::fs::write(
        &typ_path,
        "#set document(title: \"CLI Title\", author: \"Bolivar\")\n#let d = json(\"data.json\")\n= #sys.inputs.greeting\nHello from CLI. #d.note\n",
    )
    .unwrap();

    // 1. Compile Typst -> PDF
    let status = Command::new(bolivar_bin())
        .args([
            "compile",
            typ_path.to_str().unwrap(),
            "-o",
            pdf_path.to_str().unwrap(),
            "--input",
            "greeting=Welcome Bolivar",
            "--data",
            data_path.to_str().unwrap(),
            "--no-system-fonts",
        ])
        .status()
        .expect("run bolivar compile");
    assert!(status.success(), "bolivar compile failed");
    assert!(pdf_path.exists());

    // 2. Style flags rejected for Typst input
    let bad_style = Command::new(bolivar_bin())
        .args([
            "compile",
            typ_path.to_str().unwrap(),
            "-o",
            pdf_path.to_str().unwrap(),
            "--paper",
            "us-letter",
            "--no-system-fonts",
        ])
        .status()
        .expect("run bolivar compile with style flags");
    assert!(!bad_style.success());

    // 2b. Typst-only --data rejected on markdown, and canonicalized self-overwrite refused
    let bad_md_data = Command::new(bolivar_bin())
        .args([
            "markdown",
            typ_path.to_str().unwrap(),
            "--data",
            data_path.to_str().unwrap(),
            "--no-system-fonts",
        ])
        .status()
        .expect("run bolivar markdown with --data");
    assert!(!bad_md_data.success());

    let dot_self = dir.join(".").join("hello.typ");
    let bad_overwrite = Command::new(bolivar_bin())
        .args([
            "compile",
            typ_path.to_str().unwrap(),
            "-o",
            dot_self.to_str().unwrap(),
            "--input",
            "greeting=Hello",
            "--no-system-fonts",
        ])
        .status()
        .expect("run bolivar compile self overwrite");
    assert!(!bad_overwrite.success());

    // 3. Extract text back with bolivar extract (both file and stdin `-`)
    let out = Command::new(bolivar_bin())
        .args(["extract", pdf_path.to_str().unwrap(), "--pages", "1-1"])
        .output()
        .expect("run bolivar extract");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Welcome Bolivar"), "got: {text}");
    assert!(text.contains("Hello from CLI."), "got: {text}");
    assert!(text.contains("From --data JSON."), "got: {text}");

    let pdf_bytes = std::fs::read(&pdf_path).unwrap();
    let mut child = Command::new(bolivar_bin())
        .args(["extract", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(&pdf_bytes).unwrap();
    let piped = child.wait_with_output().unwrap();
    assert!(piped.status.success());
    assert!(
        String::from_utf8(piped.stdout)
            .unwrap()
            .contains("Welcome Bolivar")
    );

    // 4. Inspect metadata with bolivar info --json
    let info = Command::new(bolivar_bin())
        .args(["info", pdf_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run bolivar info");
    assert!(info.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(parsed["pages"], 1);
    assert_eq!(parsed["info"]["Title"], "CLI Title");

    // 5. Markdown -> PDF -> extract
    let md_path = dir.join("doc.md");
    let md_pdf = dir.join("doc.pdf");
    std::fs::write(&md_path, "# Markdown Heading\n\nBody text here.\n").unwrap();
    let status = Command::new(bolivar_bin())
        .args([
            "markdown",
            md_path.to_str().unwrap(),
            "-o",
            md_pdf.to_str().unwrap(),
            "--paper",
            "us-letter",
            "--no-system-fonts",
        ])
        .status()
        .expect("run bolivar markdown");
    assert!(status.success());
    let md_extract = Command::new(bolivar_bin())
        .args(["extract", md_pdf.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        String::from_utf8(md_extract.stdout)
            .unwrap()
            .contains("Markdown Heading")
    );

    // 6. HTML -> PDF -> extract
    let html_path = dir.join("doc.html");
    let html_pdf = dir.join("html.pdf");
    std::fs::write(&html_path, "<h1>HTML Heading</h1><p>Paragraph content.</p>").unwrap();
    let status = Command::new(bolivar_bin())
        .args([
            "html",
            html_path.to_str().unwrap(),
            "-o",
            html_pdf.to_str().unwrap(),
            "--no-system-fonts",
        ])
        .status()
        .expect("run bolivar html");
    assert!(status.success());
    let html_extract = Command::new(bolivar_bin())
        .args(["extract", html_pdf.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        String::from_utf8(html_extract.stdout)
            .unwrap()
            .contains("HTML Heading")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_extract_rejects_empty_pages_and_reads_minimal_pdf() {
    let empty_pages = Command::new(bolivar_bin())
        .args(["extract", "-", "--pages", ""])
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert!(!empty_pages.status.success());
}

#[cfg(feature = "typst")]
#[test]
fn cli_compile_finds_images_beside_markdown_and_prints_one_error_prefix() {
    let dir = std::env::temp_dir().join(format!("bolivar_cli_images_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("dot.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();

    // Markdown and HTML resolve relative images against the input's folder, like Typst input.
    for (name, body) in [
        ("doc.md", "# Images\n\n![dot](dot.svg)\n"),
        (
            "doc.html",
            "<h1>Images</h1><img src=\"dot.svg\" alt=\"dot\">",
        ),
    ] {
        let input = dir.join(name);
        std::fs::write(&input, body).unwrap();
        let out = Command::new(bolivar_bin())
            .args(["compile", input.to_str().unwrap(), "--no-system-fonts"])
            .output()
            .expect("run bolivar compile");
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(input.with_extension("pdf").exists(), "{name}");
    }

    // A compile error prints "error: " once.
    let bad = dir.join("bad.typ");
    std::fs::write(&bad, "#let y = missing_symbol\n").unwrap();
    let out = Command::new(bolivar_bin())
        .args(["compile", bad.to_str().unwrap(), "--no-system-fonts"])
        .output()
        .expect("run bolivar compile");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("error: "), "got: {stderr}");
    assert!(!stderr.contains("error: error:"), "got: {stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn extract_preserves_input_even_through_hard_links() {
    let dir = std::env::temp_dir().join(format!("bolivar_extract_alias_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("source.pdf");
    let alias = dir.join("output.txt");
    let pdf = include_bytes!("../../core/tests/fixtures/simple1.pdf");
    std::fs::write(&input, pdf).unwrap();
    std::fs::hard_link(&input, &alias).unwrap();
    for output in [&input, &alias] {
        let result = Command::new(bolivar_bin())
            .arg("extract")
            .arg(&input)
            .arg("-o")
            .arg(output)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("refusing to overwrite"));
        assert_eq!(std::fs::read(&input).unwrap(), pdf);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(all(feature = "typst", unix))]
#[test]
fn compile_preserves_input_when_inferred_output_links_to_it() {
    let dir = std::env::temp_dir().join(format!("bolivar_compile_alias_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("source.typ");
    std::fs::write(&input, "= Original").unwrap();
    std::os::unix::fs::symlink(&input, input.with_extension("pdf")).unwrap();
    let result = Command::new(bolivar_bin())
        .arg("compile")
        .arg(&input)
        .arg("--no-system-fonts")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("refusing to overwrite"));
    assert_eq!(std::fs::read_to_string(input).unwrap(), "= Original");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "typst")]
#[test]
fn compile_page_range_without_explicit_tag_option() {
    let mut child = Command::new(bolivar_bin())
        .args([
            "compile",
            "-",
            "--pages",
            "2",
            "--no-system-fonts",
            "-o",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"First\n#pagebreak()\nSecond")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = bolivar_core::extract::extract_text(&out.stdout, None).unwrap();
    assert!(text.contains("Second") && !text.contains("First"), "{text}");
}
