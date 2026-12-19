//! bolivar - Unified PDF toolkit CLI (read, inspect, and create PDFs via Typst).

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;

use bolivar_core::extract::{
    ExtractOptions, extract_tables_stream_from_doc, extract_text_with_document,
};
use bolivar_core::model::PDFObject;
use bolivar_core::pdfdocument::PDFDocument;
use bolivar_core::utils::decode_text;
use clap::{Args, Parser, Subcommand};

#[cfg(feature = "typst")]
use bolivar_typst::typst_emit::validate_length;
#[cfg(feature = "typst")]
use bolivar_typst::{
    CompileOptions, Compiler, DocumentStyle, FontOptions, Margin, PaperSize, PdfExportOptions,
    PdfStandard,
};

#[derive(Parser, Debug)]
#[command(
    name = "bolivar",
    version,
    about = "Fast PDF toolkit: read, inspect, and create PDFs with Typst"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Compile Typst, Markdown, or semantic HTML to PDF
    #[cfg(feature = "typst")]
    Compile(CompileArgs),
    /// Compile Markdown (CommonMark + GFM) to PDF
    #[cfg(feature = "typst")]
    Markdown(StyleRenderArgs),
    /// Compile semantic HTML to PDF
    #[cfg(feature = "typst")]
    Html(StyleRenderArgs),
    /// Extract text or tables from a PDF file (or "-" for stdin)
    Extract(ExtractArgs),
    /// Show metadata and summary information for a PDF file (or "-" for stdin)
    Info(InfoArgs),
}

#[cfg(feature = "typst")]
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum InputFormat {
    Typst,
    Markdown,
    Html,
}

#[cfg(feature = "typst")]
#[derive(Args, Debug)]
struct CommonCreateArgs {
    /// Output PDF path ("-" writes raw PDF bytes to stdout)
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,

    /// Project root directory for relative files/imports
    #[arg(long)]
    root: Option<PathBuf>,

    /// Offline local package directory
    #[arg(long)]
    package_root: Option<PathBuf>,

    /// String input for Typst sys.inputs (KEY=VALUE, repeatable)
    #[arg(long = "input", value_name = "KEY=VALUE")]
    inputs: Vec<String>,

    /// Attach a local file as a virtual file (VPATH=LOCAL_PATH, repeatable)
    #[arg(long = "file", value_name = "VPATH=PATH")]
    files: Vec<String>,

    /// Attach a JSON file as virtual `data.json` (shorthand for --file data.json=PATH)
    #[arg(long = "data", value_name = "PATH")]
    data: Option<PathBuf>,

    /// Additional font file or directory (repeatable)
    #[arg(long = "font-path")]
    font_paths: Vec<PathBuf>,

    /// Disable scanning OS system fonts
    #[arg(long)]
    no_system_fonts: bool,

    /// Disable bundled Typst fallback fonts
    #[arg(long)]
    no_embedded_fonts: bool,

    /// Target PDF standard(s) (e.g. 1.7, 2.0, a-2b, ua-1; repeatable)
    #[arg(long = "pdf-standard")]
    pdf_standards: Vec<String>,

    /// Disable tagged PDF output
    #[arg(long)]
    no_tags: bool,

    /// 1-based page ranges to export without PDF tags (e.g. "1-3, 5, 8-")
    #[arg(long)]
    pages: Option<String>,

    /// PDF /Creator metadata override
    #[arg(long)]
    creator: Option<String>,

    /// Stable identifier for reproducible PDF document IDs
    #[arg(long)]
    ident: Option<String>,

    /// Deterministic UTC creation timestamp (Unix seconds)
    #[arg(long)]
    timestamp: Option<i64>,
}

#[cfg(feature = "typst")]
#[derive(Args, Debug)]
struct StyleFlags {
    /// Document title metadata (Markdown/HTML only)
    #[arg(long)]
    title: Option<String>,

    /// Document author metadata (repeatable; Markdown/HTML only)
    #[arg(long = "author")]
    authors: Vec<String>,

    /// Paper size (e.g. a4, us-letter, us-legal, or WxH in pt; Markdown/HTML only)
    #[arg(long)]
    paper: Option<String>,

    /// Landscape orientation (Markdown/HTML only)
    #[arg(long)]
    landscape: bool,

    /// Uniform page margin (e.g. 20mm, 1in; Markdown/HTML only)
    #[arg(long)]
    margin: Option<String>,

    /// Base font family name (Markdown/HTML only)
    #[arg(long)]
    font: Option<String>,

    /// Base font size in points (Markdown/HTML only)
    #[arg(long)]
    font_size: Option<f64>,

    /// Document language code (e.g. en, ar, de; Markdown/HTML only)
    #[arg(long)]
    lang: Option<String>,

    /// Page numbering pattern (e.g. "1 / 1"; Markdown/HTML only)
    #[arg(long)]
    page_numbering: Option<String>,
}

#[cfg(feature = "typst")]
impl StyleFlags {
    fn any_set(&self) -> bool {
        self.title.is_some()
            || !self.authors.is_empty()
            || self.paper.is_some()
            || self.landscape
            || self.margin.is_some()
            || self.font.is_some()
            || self.font_size.is_some()
            || self.lang.is_some()
            || self.page_numbering.is_some()
    }
}

#[cfg(feature = "typst")]
#[derive(Args, Debug)]
struct CompileArgs {
    /// Input file path ("-" to read from stdin)
    input: PathBuf,

    /// Input format (inferred from extension if omitted; defaults to typst for stdin)
    #[arg(long = "from", value_enum)]
    format: Option<InputFormat>,

    #[command(flatten)]
    common: CommonCreateArgs,

    #[command(flatten)]
    style: StyleFlags,
}

#[cfg(feature = "typst")]
#[derive(Args, Debug)]
struct StyleRenderArgs {
    /// Input file path ("-" to read from stdin)
    input: PathBuf,

    #[command(flatten)]
    common: CommonCreateArgs,

    #[command(flatten)]
    style: StyleFlags,
}

#[derive(Args, Debug)]
struct ExtractArgs {
    /// Input PDF file ("-" to read from stdin)
    input: PathBuf,

    /// Output file path (defaults to stdout)
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,

    /// Password for encrypted PDFs
    #[arg(short = 'P', long, default_value = "")]
    password: String,

    /// 1-based comma-separated page numbers or inclusive ranges (e.g. 1,3-5)
    #[arg(long)]
    pages: Option<String>,

    /// Extract tables as JSON instead of plain text
    #[arg(long)]
    tables: bool,
}

#[derive(Args, Debug)]
struct InfoArgs {
    /// Input PDF file ("-" to read from stdin)
    input: PathBuf,

    /// Password for encrypted PDFs
    #[arg(short = 'P', long, default_value = "")]
    password: String,

    /// Emit JSON output
    #[arg(long)]
    json: bool,
}

fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("{}", error_line(err.as_ref()));
        process::exit(1);
    }
}

/// Format a fatal error for stderr. Compile diagnostics already start with their severity
/// ("error: ..."), so they get no second prefix.
fn error_line(err: &(dyn std::error::Error + 'static)) -> String {
    #[cfg(feature = "typst")]
    if let Some(typst_err) = err.downcast_ref::<bolivar_typst::TypstError>()
        && !typst_err.diagnostics().is_empty()
    {
        return typst_err.to_string();
    }
    format!("error: {err}")
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        #[cfg(feature = "typst")]
        Command::Compile(args) => {
            let format = args.format.unwrap_or_else(|| infer_format(&args.input));
            run_create(&args.input, format, &args.common, &args.style)
        }
        #[cfg(feature = "typst")]
        Command::Markdown(args) => run_create(
            &args.input,
            InputFormat::Markdown,
            &args.common,
            &args.style,
        ),
        #[cfg(feature = "typst")]
        Command::Html(args) => {
            run_create(&args.input, InputFormat::Html, &args.common, &args.style)
        }
        Command::Extract(args) => run_extract(&args),
        Command::Info(args) => run_info(&args),
    }
}

#[cfg(feature = "typst")]
fn infer_format(path: &Path) -> InputFormat {
    if path.as_os_str() == "-" {
        return InputFormat::Typst;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("md" | "markdown") => InputFormat::Markdown,
        Some("html" | "htm") => InputFormat::Html,
        _ => InputFormat::Typst,
    }
}

#[cfg(feature = "typst")]
fn build_compile_options(
    common: &CommonCreateArgs,
) -> Result<CompileOptions, Box<dyn std::error::Error>> {
    let mut inputs = BTreeMap::new();
    for pair in &common.inputs {
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| format!("--input must be KEY=VALUE, got '{pair}'"))?;
        if k.is_empty() {
            return Err(format!("--input key cannot be empty in '{pair}'").into());
        }
        inputs.insert(k.to_owned(), v.to_owned());
    }

    let mut standards = Vec::with_capacity(common.pdf_standards.len());
    for raw in &common.pdf_standards {
        standards.push(raw.parse::<PdfStandard>()?);
    }

    let mut opts = CompileOptions {
        root: common.root.clone(),
        package_root: common.package_root.clone(),
        inputs,
        files: BTreeMap::new(),
        creation_timestamp: common.timestamp,
        pdf: PdfExportOptions {
            standards,
            tagged: common.no_tags.then_some(false),
            page_ranges: common.pages.clone(),
            creator: common.creator.clone(),
            ident: common.ident.clone(),
        },
    };
    if let Some(data_path) = &common.data {
        let bytes = std::fs::read(data_path)
            .map_err(|e| format!("failed to read --data '{}': {e}", data_path.display()))?;
        opts = opts.with_file("data.json", bytes);
    }
    for pair in &common.files {
        let (vpath, local) = pair
            .split_once('=')
            .ok_or_else(|| format!("--file must be VPATH=LOCAL_PATH, got '{pair}'"))?;
        if vpath.trim().is_empty() {
            return Err(format!("--file virtual path cannot be empty in '{pair}'").into());
        }
        let data =
            std::fs::read(local).map_err(|e| format!("failed to read --file '{local}': {e}"))?;
        opts = opts.with_file(vpath, data);
    }

    Ok(opts)
}

#[cfg(feature = "typst")]
fn build_style(flags: &StyleFlags) -> Result<DocumentStyle, Box<dyn std::error::Error>> {
    let mut style = DocumentStyle::default();
    style.title.clone_from(&flags.title);
    style.authors.clone_from(&flags.authors);
    if let Some(paper) = &flags.paper {
        style.paper = PaperSize::parse(paper)?;
    }
    style.landscape = flags.landscape;
    if let Some(margin) = &flags.margin {
        let valid = validate_length("margin", margin, true)?;
        style.margin = Margin::uniform(valid);
    }
    style.font.clone_from(&flags.font);
    if let Some(pt) = flags.font_size
        && (!pt.is_finite() || pt <= 0.0)
    {
        return Err("invalid --font-size: must be a positive finite number".into());
    }
    style.font_size_pt = flags.font_size;
    style.lang.clone_from(&flags.lang);
    style.page_numbering.clone_from(&flags.page_numbering);
    Ok(style)
}

#[cfg(feature = "typst")]
fn read_input_string(input: &Path) -> Result<String, Box<dyn std::error::Error>> {
    if input.as_os_str() == "-" {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf)?;
        Ok(buf)
    } else {
        std::fs::read_to_string(input)
            .map_err(|e| format!("failed to read '{}': {e}", input.display()).into())
    }
}

/// Compare the open destination with the input before truncating it. Both
/// symbolic and hard links can point at the input, even for inferred outputs.
fn write_output(input: &Path, output: &Path, bytes: &[u8]) -> io::Result<()> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(output)?;
    if !file.metadata()?.is_file() {
        return (&file).write_all(bytes);
    }
    let mut destination = same_file::Handle::from_file(file)?;
    if input.as_os_str() != "-" && same_file::Handle::from_path(input)? == destination {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to overwrite input file '{}' (specify a different -o/--output)",
                input.display()
            ),
        ));
    }
    destination.as_file().set_len(0)?;
    destination.as_file_mut().write_all(bytes)
}

#[cfg(feature = "typst")]
fn resolve_output_path(
    input: &Path,
    output: Option<&Path>,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(out) = output {
        return Ok(out.to_path_buf());
    }
    if input.as_os_str() == "-" {
        return Err("specify -o/--output when reading from stdin".into());
    }
    if input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return Err(format!(
            "input '{}' already ends in .pdf; specify an explicit -o/--output path",
            input.display()
        )
        .into());
    }
    Ok(input.with_extension("pdf"))
}

#[cfg(feature = "typst")]
fn run_create(
    input: &Path,
    format: InputFormat,
    common: &CommonCreateArgs,
    style_flags: &StyleFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    if matches!(format, InputFormat::Typst) && style_flags.any_set() {
        return Err(
            "style flags (--title, --author, --paper, --landscape, --margin, --font, --font-size, --lang, --page-numbering) apply only to Markdown/HTML; set them directly in Typst source"
                .into(),
        );
    }
    if !matches!(format, InputFormat::Typst)
        && (!common.inputs.is_empty() || common.data.is_some() || common.package_root.is_some())
    {
        return Err(
            "Typst-only flags (--input, --data, --package-root) apply only to Typst inputs".into(),
        );
    }

    let mut opts = build_compile_options(common)?;
    let out_path = resolve_output_path(input, common.output.as_deref())?;

    // Validate style and read/verify input BEFORE scanning OS system fonts so bad flags or
    // missing files fail immediately.
    enum PreparedInput {
        TypstSource(String),
        TypstFile(PathBuf),
        Markdown(String, DocumentStyle),
        Html(String, DocumentStyle),
    }

    let prepared = match format {
        InputFormat::Typst => {
            if input.as_os_str() == "-" {
                PreparedInput::TypstSource(read_input_string(input)?)
            } else {
                let canonical = std::fs::canonicalize(input)
                    .map_err(|e| format!("failed to read '{}': {e}", input.display()))?;
                PreparedInput::TypstFile(canonical)
            }
        }
        InputFormat::Markdown | InputFormat::Html => {
            let style = build_style(style_flags)?;
            let text = read_input_string(input)?;
            // Markdown and HTML resolve relative image paths against `root`. Without `--root`,
            // canonicalize the input first (matching `BolivarWorld::from_file`) so symlinks
            // resolve relative images against the real file's folder.
            if opts.root.is_none() && input.as_os_str() != "-" {
                let canonical =
                    std::fs::canonicalize(input).unwrap_or_else(|_| input.to_path_buf());
                let dir = canonical.parent().filter(|d| !d.as_os_str().is_empty());
                opts.root = Some(dir.map_or_else(|| PathBuf::from("."), Path::to_path_buf));
            }
            match format {
                InputFormat::Markdown => PreparedInput::Markdown(text, style),
                InputFormat::Html => PreparedInput::Html(text, style),
                InputFormat::Typst => unreachable!(),
            }
        }
    };

    let font_opts = FontOptions {
        embedded_fonts: !common.no_embedded_fonts,
        system_fonts: !common.no_system_fonts,
        font_paths: common.font_paths.clone(),
        font_bytes: Vec::new(),
    };
    let compiler = Compiler::new(&font_opts)?;

    let compiled = match prepared {
        PreparedInput::TypstSource(src) => compiler.compile_source(&src, &opts)?,
        PreparedInput::TypstFile(path) => compiler.compile_file(&path, &opts)?,
        PreparedInput::Markdown(md, style) => compiler.compile_markdown(&md, &style, &opts)?,
        PreparedInput::Html(html, style) => compiler.compile_html(&html, &style, &opts)?,
    };

    for warn in &compiled.warnings {
        eprintln!("{warn}");
    }

    if out_path.as_os_str() == "-" {
        let mut stdout = io::stdout().lock();
        stdout.write_all(&compiled.pdf)?;
        stdout.flush()?;
    } else {
        write_output(input, &out_path, &compiled.pdf)
            .map_err(|e| format!("failed to write '{}': {e}", out_path.display()))?;
    }
    Ok(())
}

fn parse_one_based_page(raw: &str, label: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let n: usize = raw
        .trim()
        .parse()
        .map_err(|_| format!("invalid {label} '{raw}'"))?;
    if n == 0 {
        return Err("page numbers are 1-based; got 0".into());
    }
    Ok(n)
}

fn parse_page_list(raw: &str) -> Result<Vec<usize>, Box<dyn std::error::Error>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("--pages cannot be empty".into());
    }
    let mut pages = Vec::new();
    for tok in trimmed.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            return Err(format!("empty page specifier in '--pages {raw}'").into());
        }
        if let Some((start_s, end_s)) = t.split_once('-') {
            let start = parse_one_based_page(start_s, "page range start")?;
            let end = parse_one_based_page(end_s, "page range end")?;
            if start > end {
                return Err(format!("page range start {start} exceeds end {end}").into());
            }
            pages.extend((start..=end).map(|p| p - 1));
        } else {
            pages.push(parse_one_based_page(t, "1-based page number")? - 1);
        }
    }
    Ok(pages)
}

fn open_pdf_input(
    input: &Path,
    password: &str,
) -> Result<(PDFDocument, u64), Box<dyn std::error::Error>> {
    if input.as_os_str() == "-" {
        let mut buf = Vec::new();
        io::stdin().read_to_end(&mut buf)?;
        let len = buf.len() as u64;
        let doc = PDFDocument::new(buf, password)?;
        Ok((doc, len))
    } else {
        let size = std::fs::metadata(input)
            .map_err(|e| format!("failed to access '{}': {e}", input.display()))?
            .len();
        let doc = PDFDocument::new_from_path(input, password)?;
        Ok((doc, size))
    }
}

fn run_extract(args: &ExtractArgs) -> Result<(), Box<dyn std::error::Error>> {
    let (doc, _) = open_pdf_input(&args.input, &args.password)?;
    let doc = Arc::new(doc);
    let mut opts = ExtractOptions {
        password: args.password.clone(),
        ..ExtractOptions::default()
    };
    if let Some(raw_pages) = &args.pages {
        opts.page_numbers = Some(parse_page_list(raw_pages)?);
    }

    let rendered = if args.tables {
        let pages: Vec<_> =
            extract_tables_stream_from_doc(doc, opts)?.collect::<Result<Vec<_>, _>>()?;
        let json_pages: Vec<_> = pages
            .into_iter()
            .map(|(page_idx, tables)| {
                serde_json::json!({
                    "page": page_idx + 1,
                    "tables": tables,
                })
            })
            .collect();
        serde_json::to_string_pretty(&json_pages)?
    } else {
        extract_text_with_document(&doc, opts)?
    };

    match &args.output {
        Some(path) if path.as_os_str() != "-" => {
            write_output(&args.input, path, rendered.as_bytes())
                .map_err(|e| format!("failed to write '{}': {e}", path.display()))?
        }
        _ => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(rendered.as_bytes())?;
            if !rendered.ends_with('\n') {
                stdout.write_all(b"\n")?;
            }
            stdout.flush()?;
        }
    }
    Ok(())
}

fn run_info(args: &InfoArgs) -> Result<(), Box<dyn std::error::Error>> {
    let (doc, file_size) = open_pdf_input(&args.input, &args.password)?;
    let page_count = doc.page_count();
    let encrypted = doc.is_encrypted();

    let mut info_map = BTreeMap::new();
    for dict in doc.info() {
        for (k, v) in dict {
            if let Ok(PDFObject::String(bytes)) = doc.resolve(v) {
                info_map.insert(k.to_string(), decode_text(&bytes));
            }
        }
    }

    if args.json {
        let payload = serde_json::json!({
            "pages": page_count,
            "encrypted": encrypted,
            "file_size_bytes": file_size,
            "info": info_map,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        println!("Pages: {page_count}");
        println!("Encrypted: {encrypted}");
        println!("Size: {file_size} bytes");
        for (k, v) in info_map {
            println!("{k}: {v}");
        }
    }
    Ok(())
}
