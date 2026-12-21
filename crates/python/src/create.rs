//! Python bindings for Typst-powered PDF creation (`bolivar-typst`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use bolivar_typst::typst_emit::validate_length;
use bolivar_typst::{
    CompileOptions, CompileOutput, Compiler, Diagnostic, DocumentStyle, FontOptions, Margin,
    PaperSize, PdfExportOptions, PdfStandard, TypstError, compile_file as rust_compile_file,
    compile_html as rust_compile_html, compile_markdown as rust_compile_markdown,
    compile_source as rust_compile_source,
};
use pyo3::buffer::PyBuffer;
use pyo3::create_exception;
use pyo3::exceptions::{
    PyException, PyFileNotFoundError, PyOSError, PyPermissionError, PyRuntimeError, PyTypeError,
    PyValueError,
};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyMapping, PyMemoryView, PyString, PyTuple};

use crate::document::PyPDFDocument;

create_exception!(
    bolivar._bolivar,
    CompileError,
    PyException,
    "Raised when Typst compilation or PDF export fails."
);

/// Structured warning or error diagnostic emitted by the Typst compiler.
#[pyclass(
    name = "Diagnostic",
    module = "bolivar._bolivar",
    frozen,
    from_py_object
)]
#[derive(Clone, Debug)]
pub struct PyDiagnostic {
    #[pyo3(get)]
    pub severity: String,
    #[pyo3(get)]
    pub message: String,
    #[pyo3(get)]
    pub hints: Vec<String>,
    #[pyo3(get)]
    pub file: Option<String>,
    #[pyo3(get)]
    pub line: Option<usize>,
    #[pyo3(get)]
    pub column: Option<usize>,
}

impl From<Diagnostic> for PyDiagnostic {
    fn from(d: Diagnostic) -> Self {
        Self {
            severity: d.severity.as_str().to_owned(),
            message: d.message,
            hints: d.hints,
            file: d.file,
            line: d.line,
            column: d.column,
        }
    }
}

#[pymethods]
impl PyDiagnostic {
    fn __str__(&self) -> String {
        let mut s = match (&self.file, self.line, self.column) {
            (Some(file), Some(line), Some(col)) => {
                format!("{}: {} ({file}:{line}:{col})", self.severity, self.message)
            }
            (Some(file), _, _) => format!("{}: {} ({file})", self.severity, self.message),
            _ => format!("{}: {}", self.severity, self.message),
        };
        for hint in &self.hints {
            s.push_str("\n  hint: ");
            s.push_str(hint);
        }
        s
    }

    fn __repr__(&self) -> String {
        format!(
            "Diagnostic(severity={:?}, message={:?}, hints={:?}, file={:?}, line={:?}, column={:?})",
            self.severity, self.message, self.hints, self.file, self.line, self.column
        )
    }
}

/// Output of a successful PDF compilation.
#[pyclass(name = "CompileResult", module = "bolivar._bolivar", frozen)]
pub struct PyCompileResult {
    pdf_obj: Py<PyBytes>,
    #[pyo3(get)]
    pub page_count: usize,
    #[pyo3(get)]
    pub warnings: Vec<PyDiagnostic>,
}

impl PyCompileResult {
    fn from_output(py: Python<'_>, out: CompileOutput) -> Self {
        Self {
            pdf_obj: PyBytes::new(py, &out.pdf).unbind(),
            page_count: out.page_count,
            warnings: out.warnings.into_iter().map(PyDiagnostic::from).collect(),
        }
    }
}

#[pymethods]
impl PyCompileResult {
    #[getter]
    fn pdf(&self, py: Python<'_>) -> Py<PyBytes> {
        self.pdf_obj.clone_ref(py)
    }

    /// Open the compiled PDF for reading with Bolivar's `PDFDocument`.
    #[pyo3(signature = (password = "", caching = true, fallback = true))]
    fn open(
        &self,
        py: Python<'_>,
        password: &str,
        caching: bool,
        fallback: bool,
    ) -> PyResult<PyPDFDocument> {
        PyPDFDocument::new(self.pdf_obj.bind(py).as_any(), password, caching, fallback)
    }

    fn __repr__(&self, py: Python<'_>) -> String {
        format!(
            "CompileResult(pdf=<{} bytes>, page_count={}, warnings={})",
            self.pdf_obj.bind(py).as_bytes().len(),
            self.page_count,
            self.warnings.len()
        )
    }
}

fn typst_error_to_py(py: Python<'_>, err: TypstError) -> PyErr {
    match err {
        TypstError::Compile(diags) | TypstError::PdfExport(diags) => {
            let msg = diags
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            let py_diags: Vec<PyDiagnostic> = diags.into_iter().map(PyDiagnostic::from).collect();
            let exc = CompileError::new_err(if msg.is_empty() {
                "Typst compilation failed".to_owned()
            } else {
                msg
            });
            let bound = exc.value(py);
            if let Err(err) = bound.setattr("diagnostics", py_diags) {
                return err;
            }
            exc
        }
        TypstError::InvalidOption { field, message } => {
            PyValueError::new_err(format!("invalid {field}: {message}"))
        }
        TypstError::Font(msg) => PyValueError::new_err(format!("font error: {msg}")),
        TypstError::Io(io_err) => match io_err.kind() {
            std::io::ErrorKind::NotFound => PyFileNotFoundError::new_err(io_err.to_string()),
            std::io::ErrorKind::PermissionDenied => PyPermissionError::new_err(io_err.to_string()),
            _ => PyOSError::new_err(io_err.to_string()),
        },
    }
}

fn extract_bytes(py: Python<'_>, obj: &Bound<'_, PyAny>, label: &str) -> PyResult<Vec<u8>> {
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(ba) = obj.cast::<PyByteArray>() {
        // PyO3 holds the bytearray critical section on free-threaded Python.
        return Ok(ba.to_vec());
    }
    let buf = PyBuffer::<u8>::get(obj)
        .map_err(|_| PyTypeError::new_err(format!("{label} must be a bytes-like object")))?;
    buf.to_vec(py)
}

fn extract_bytes_seq(
    py: Python<'_>,
    obj: Option<&Bound<'_, PyAny>>,
    label: &str,
) -> PyResult<Vec<Vec<u8>>> {
    let Some(obj) = obj else {
        return Ok(Vec::new());
    };
    if obj.is_instance_of::<PyBytes>()
        || obj.is_instance_of::<PyByteArray>()
        || obj.is_instance_of::<PyMemoryView>()
        || obj.is_instance_of::<PyString>()
    {
        return Err(PyTypeError::new_err(format!(
            "{label} must be a sequence of bytes-like objects"
        )));
    }
    let mut out = Vec::new();
    for item in obj.try_iter()? {
        let item = item?;
        out.push(extract_bytes(py, &item, label)?);
    }
    Ok(out)
}

fn extract_map<V>(
    obj: Option<&Bound<'_, PyAny>>,
    label: &str,
    expected_desc: &str,
    mut parse_val: impl FnMut(&Bound<'_, PyAny>) -> PyResult<V>,
) -> PyResult<BTreeMap<String, V>> {
    let Some(obj) = obj else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    let mut insert_pair = |k: &Bound<'_, PyAny>, v: &Bound<'_, PyAny>| -> PyResult<()> {
        let ks: String = k
            .extract()
            .map_err(|_| PyTypeError::new_err(format!("{label} keys must be str")))?;
        out.insert(ks, parse_val(v)?);
        Ok(())
    };
    if let Ok(dict) = obj.cast::<PyDict>() {
        for (k, v) in dict.iter() {
            insert_pair(&k, &v)?;
        }
        return Ok(out);
    }
    let mapping = obj
        .cast::<PyMapping>()
        .map_err(|_| PyTypeError::new_err(format!("{label} must be {expected_desc}")))?;
    for entry in mapping.items()?.iter() {
        let (k, v): (Bound<'_, PyAny>, Bound<'_, PyAny>) = entry.extract()?;
        insert_pair(&k, &v)?;
    }
    Ok(out)
}

fn extract_string_map(
    obj: Option<&Bound<'_, PyAny>>,
    label: &str,
) -> PyResult<BTreeMap<String, String>> {
    extract_map(obj, label, "a mapping of str to str", |v| {
        v.extract()
            .map_err(|_| PyTypeError::new_err(format!("{label} values must be str")))
    })
}

fn extract_bytes_map(
    py: Python<'_>,
    obj: Option<&Bound<'_, PyAny>>,
    label: &str,
) -> PyResult<BTreeMap<String, Vec<u8>>> {
    extract_map(obj, label, "a mapping of str to bytes-like", |v| {
        extract_bytes(py, v, label)
    })
}

static JSON_DUMPS: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn json_dump_utf8(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    let dumps = JSON_DUMPS
        .get_or_try_init(py, || -> PyResult<Py<PyAny>> {
            Ok(py.import("json")?.getattr("dumps")?.unbind())
        })?
        .bind(py);
    let kwargs = PyDict::new(py);
    kwargs.set_item("allow_nan", false)?;
    kwargs.set_item("ensure_ascii", false)?;
    let dumped: String = dumps.call((value,), Some(&kwargs))?.extract()?;
    Ok(dumped.into_bytes())
}

fn extract_data_files(
    py: Python<'_>,
    data: Option<&Bound<'_, PyAny>>,
) -> PyResult<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    if let Some(data) = data {
        out.insert("data.json".to_owned(), json_dump_utf8(py, data)?);
    }
    Ok(out)
}

fn build_font_options(
    py: Python<'_>,
    system_fonts: bool,
    embedded_fonts: bool,
    font_paths: Option<Vec<PathBuf>>,
    font_bytes: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<FontOptions>> {
    let parsed_font_bytes = extract_bytes_seq(py, font_bytes, "font_bytes")?;
    let paths = font_paths.unwrap_or_default();
    if system_fonts && embedded_fonts && paths.is_empty() && parsed_font_bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(FontOptions {
        embedded_fonts,
        system_fonts,
        font_paths: paths,
        font_bytes: parsed_font_bytes,
    }))
}

fn build_compile_options(
    py: Python<'_>,
    root: Option<PathBuf>,
    package_root: Option<PathBuf>,
    inputs: Option<&Bound<'_, PyAny>>,
    files: Option<&Bound<'_, PyAny>>,
    data: Option<&Bound<'_, PyAny>>,
    pdf_standards: Option<Vec<String>>,
    tagged: Option<bool>,
    page_ranges: Option<String>,
    creator: Option<String>,
    ident: Option<String>,
    timestamp: Option<i64>,
) -> PyResult<CompileOptions> {
    let parsed_inputs = extract_string_map(inputs, "inputs")?;
    let mut merged_files = extract_data_files(py, data)?;
    for (k, v) in extract_bytes_map(py, files, "files")? {
        merged_files.insert(k, v);
    }

    let mut standards = Vec::new();
    if let Some(raw_stds) = pdf_standards {
        for s in raw_stds {
            let parsed = s
                .parse::<PdfStandard>()
                .map_err(|e| PyValueError::new_err(e.to_string()))?;
            standards.push(parsed);
        }
    }

    let mut opts = CompileOptions {
        root,
        package_root,
        inputs: parsed_inputs,
        files: BTreeMap::new(),
        creation_timestamp: timestamp,
        pdf: PdfExportOptions {
            standards,
            tagged,
            page_ranges,
            creator,
            ident,
        },
    };
    for (k, v) in merged_files {
        opts = opts.with_file(k, v);
    }
    Ok(opts)
}

fn parse_margin(margin: Option<&Bound<'_, PyAny>>) -> PyResult<Margin> {
    let Some(obj) = margin else {
        return Ok(Margin::default());
    };
    if let Ok(s) = obj.extract::<String>() {
        let valid = validate_length("margin", &s, true)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        return Ok(Margin::uniform(valid));
    }
    if let Ok(tup) = obj.cast::<PyTuple>() {
        if tup.len() != 4 {
            return Err(PyValueError::new_err(
                "margin tuple must have 4 strings: (top, right, bottom, left)",
            ));
        }
        let sides: Vec<String> = (0..4)
            .map(|i| {
                let raw: String = tup.get_item(i)?.extract()?;
                validate_length("margin", &raw, true)
                    .map_err(|e| PyValueError::new_err(e.to_string()))
            })
            .collect::<PyResult<_>>()?;
        return Ok(Margin {
            top: sides[0].clone(),
            right: sides[1].clone(),
            bottom: sides[2].clone(),
            left: sides[3].clone(),
        });
    }
    if obj.is_instance_of::<PyDict>() || obj.cast::<PyMapping>().is_ok() {
        let entries = extract_string_map(Some(obj), "margin")?;
        let mut out = Margin::default();
        for (k, v) in entries {
            let valid = validate_length("margin", &v, true)
                .map_err(|e| PyValueError::new_err(e.to_string()))?;
            match k.as_str() {
                "top" => out.top = valid,
                "right" => out.right = valid,
                "bottom" => out.bottom = valid,
                "left" => out.left = valid,
                _ => {
                    return Err(PyValueError::new_err(format!(
                        "unknown margin key '{k}'; expected top, right, bottom, or left"
                    )));
                }
            }
        }
        return Ok(out);
    }
    Err(PyTypeError::new_err(
        "margin must be a length str, a 4-tuple (top, right, bottom, left), or a mapping",
    ))
}

fn build_document_style(
    title: Option<String>,
    authors: Option<Vec<String>>,
    description: Option<String>,
    keywords: Option<Vec<String>>,
    paper: Option<String>,
    paper_size: Option<(f64, f64)>,
    landscape: bool,
    margin: Option<&Bound<'_, PyAny>>,
    font: Option<String>,
    font_size: Option<f64>,
    lang: Option<String>,
    header: Option<String>,
    footer: Option<String>,
    page_numbering: Option<String>,
) -> PyResult<DocumentStyle> {
    if paper.is_some() && paper_size.is_some() {
        return Err(PyValueError::new_err(
            "cannot specify both paper and paper_size",
        ));
    }
    let resolved_paper = match (paper, paper_size) {
        (Some(p), None) => {
            PaperSize::parse(&p).map_err(|e| PyValueError::new_err(e.to_string()))?
        }
        (None, Some((w, h))) => {
            if !w.is_finite() || w <= 0.0 || !h.is_finite() || h <= 0.0 {
                return Err(PyValueError::new_err(
                    "invalid paper_size: width_pt and height_pt must be positive finite numbers",
                ));
            }
            PaperSize::Custom {
                width_pt: w,
                height_pt: h,
            }
        }
        (None, None) => PaperSize::default(),
        (Some(_), Some(_)) => unreachable!(),
    };
    if let Some(pt) = font_size
        && (!pt.is_finite() || pt <= 0.0)
    {
        return Err(PyValueError::new_err(
            "invalid font_size: must be a positive finite number",
        ));
    }
    let resolved_margin = parse_margin(margin)?;
    Ok(DocumentStyle {
        title,
        authors: authors.unwrap_or_default(),
        description,
        keywords: keywords.unwrap_or_default(),
        paper: resolved_paper,
        landscape,
        margin: resolved_margin,
        font,
        font_size_pt: font_size,
        lang,
        header,
        footer,
        page_numbering,
    })
}

/// Reusable, thread-safe Typst compiler holding a cached font collection.
#[pyclass(name = "TypstCompiler", module = "bolivar._bolivar", frozen)]
pub struct PyTypstCompiler {
    inner: Compiler,
}

#[pymethods]
impl PyTypstCompiler {
    #[new]
    #[pyo3(signature = (*, system_fonts = true, embedded_fonts = true, font_paths = None, font_bytes = None))]
    fn new(
        py: Python<'_>,
        system_fonts: bool,
        embedded_fonts: bool,
        font_paths: Option<Vec<PathBuf>>,
        font_bytes: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let parsed_font_bytes = extract_bytes_seq(py, font_bytes, "font_bytes")?;
        let font_opts = FontOptions {
            embedded_fonts,
            system_fonts,
            font_paths: font_paths.unwrap_or_default(),
            font_bytes: parsed_font_bytes,
        };
        let inner = py
            .detach(|| Compiler::new(&font_opts))
            .map_err(|e| typst_error_to_py(py, e))?;
        Ok(Self { inner })
    }

    #[pyo3(signature = (source, *, root = None, package_root = None, inputs = None, files = None, data = None, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
    fn compile_typst(
        &self,
        py: Python<'_>,
        source: &str,
        root: Option<PathBuf>,
        package_root: Option<PathBuf>,
        inputs: Option<&Bound<'_, PyAny>>,
        files: Option<&Bound<'_, PyAny>>,
        data: Option<&Bound<'_, PyAny>>,
        pdf_standards: Option<Vec<String>>,
        tagged: Option<bool>,
        page_ranges: Option<String>,
        creator: Option<String>,
        ident: Option<String>,
        timestamp: Option<i64>,
    ) -> PyResult<PyCompileResult> {
        let opts = build_compile_options(
            py,
            root,
            package_root,
            inputs,
            files,
            data,
            pdf_standards,
            tagged,
            page_ranges,
            creator,
            ident,
            timestamp,
        )?;
        let out = py
            .detach(|| self.inner.compile_source(source, &opts))
            .map_err(|e| typst_error_to_py(py, e))?;
        Ok(PyCompileResult::from_output(py, out))
    }

    #[pyo3(signature = (source, *, root = None, package_root = None, inputs = None, files = None, data = None, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
    fn compile_typst_async<'py>(
        &self,
        py: Python<'py>,
        source: String,
        root: Option<PathBuf>,
        package_root: Option<PathBuf>,
        inputs: Option<&Bound<'_, PyAny>>,
        files: Option<&Bound<'_, PyAny>>,
        data: Option<&Bound<'_, PyAny>>,
        pdf_standards: Option<Vec<String>>,
        tagged: Option<bool>,
        page_ranges: Option<String>,
        creator: Option<String>,
        ident: Option<String>,
        timestamp: Option<i64>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let opts = build_compile_options(
            py,
            root,
            package_root,
            inputs,
            files,
            data,
            pdf_standards,
            tagged,
            page_ranges,
            creator,
            ident,
            timestamp,
        )?;
        let compiler = self.inner.clone();
        let locals = pyo3_async_runtimes::tokio::get_current_locals(py)?;
        pyo3_async_runtimes::tokio::future_into_py_with_locals(py, locals, async move {
            tokio::task::spawn_blocking(move || {
                let res = compiler.compile_source(&source, &opts);
                Python::attach(|py| match res {
                    Ok(out) => Py::new(py, PyCompileResult::from_output(py, out)),
                    Err(err) => Err(typst_error_to_py(py, err)),
                })
            })
            .await
            .map_err(|e| PyRuntimeError::new_err(format!("compilation task failed: {e}")))?
        })
    }

    #[pyo3(signature = (path, *, root = None, package_root = None, inputs = None, files = None, data = None, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
    fn compile_typst_file(
        &self,
        py: Python<'_>,
        path: PathBuf,
        root: Option<PathBuf>,
        package_root: Option<PathBuf>,
        inputs: Option<&Bound<'_, PyAny>>,
        files: Option<&Bound<'_, PyAny>>,
        data: Option<&Bound<'_, PyAny>>,
        pdf_standards: Option<Vec<String>>,
        tagged: Option<bool>,
        page_ranges: Option<String>,
        creator: Option<String>,
        ident: Option<String>,
        timestamp: Option<i64>,
    ) -> PyResult<PyCompileResult> {
        let opts = build_compile_options(
            py,
            root,
            package_root,
            inputs,
            files,
            data,
            pdf_standards,
            tagged,
            page_ranges,
            creator,
            ident,
            timestamp,
        )?;
        let out = py
            .detach(|| self.inner.compile_file(&path, &opts))
            .map_err(|e| typst_error_to_py(py, e))?;
        Ok(PyCompileResult::from_output(py, out))
    }

    #[pyo3(signature = (markdown, *, title = None, authors = None, description = None, keywords = None, paper = None, paper_size = None, landscape = false, margin = None, font = None, font_size = None, lang = None, header = None, footer = None, page_numbering = None, root = None, files = None, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
    fn compile_markdown(
        &self,
        py: Python<'_>,
        markdown: &str,
        title: Option<String>,
        authors: Option<Vec<String>>,
        description: Option<String>,
        keywords: Option<Vec<String>>,
        paper: Option<String>,
        paper_size: Option<(f64, f64)>,
        landscape: bool,
        margin: Option<&Bound<'_, PyAny>>,
        font: Option<String>,
        font_size: Option<f64>,
        lang: Option<String>,
        header: Option<String>,
        footer: Option<String>,
        page_numbering: Option<String>,
        root: Option<PathBuf>,
        files: Option<&Bound<'_, PyAny>>,
        pdf_standards: Option<Vec<String>>,
        tagged: Option<bool>,
        page_ranges: Option<String>,
        creator: Option<String>,
        ident: Option<String>,
        timestamp: Option<i64>,
    ) -> PyResult<PyCompileResult> {
        let style = build_document_style(
            title,
            authors,
            description,
            keywords,
            paper,
            paper_size,
            landscape,
            margin,
            font,
            font_size,
            lang,
            header,
            footer,
            page_numbering,
        )?;
        let opts = build_compile_options(
            py,
            root,
            None,
            None,
            files,
            None,
            pdf_standards,
            tagged,
            page_ranges,
            creator,
            ident,
            timestamp,
        )?;
        let out = py
            .detach(|| self.inner.compile_markdown(markdown, &style, &opts))
            .map_err(|e| typst_error_to_py(py, e))?;
        Ok(PyCompileResult::from_output(py, out))
    }

    #[pyo3(signature = (html, *, title = None, authors = None, description = None, keywords = None, paper = None, paper_size = None, landscape = false, margin = None, font = None, font_size = None, lang = None, header = None, footer = None, page_numbering = None, root = None, files = None, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
    fn compile_html(
        &self,
        py: Python<'_>,
        html: &str,
        title: Option<String>,
        authors: Option<Vec<String>>,
        description: Option<String>,
        keywords: Option<Vec<String>>,
        paper: Option<String>,
        paper_size: Option<(f64, f64)>,
        landscape: bool,
        margin: Option<&Bound<'_, PyAny>>,
        font: Option<String>,
        font_size: Option<f64>,
        lang: Option<String>,
        header: Option<String>,
        footer: Option<String>,
        page_numbering: Option<String>,
        root: Option<PathBuf>,
        files: Option<&Bound<'_, PyAny>>,
        pdf_standards: Option<Vec<String>>,
        tagged: Option<bool>,
        page_ranges: Option<String>,
        creator: Option<String>,
        ident: Option<String>,
        timestamp: Option<i64>,
    ) -> PyResult<PyCompileResult> {
        let style = build_document_style(
            title,
            authors,
            description,
            keywords,
            paper,
            paper_size,
            landscape,
            margin,
            font,
            font_size,
            lang,
            header,
            footer,
            page_numbering,
        )?;
        let opts = build_compile_options(
            py,
            root,
            None,
            None,
            files,
            None,
            pdf_standards,
            tagged,
            page_ranges,
            creator,
            ident,
            timestamp,
        )?;
        let out = py
            .detach(|| self.inner.compile_html(html, &style, &opts))
            .map_err(|e| typst_error_to_py(py, e))?;
        Ok(PyCompileResult::from_output(py, out))
    }
}

fn run_with_fonts<F, G>(
    fonts: Option<FontOptions>,
    with_default: F,
    with_compiler: G,
) -> bolivar_typst::Result<CompileOutput>
where
    F: FnOnce() -> bolivar_typst::Result<CompileOutput>,
    G: FnOnce(&Compiler) -> bolivar_typst::Result<CompileOutput>,
{
    match fonts {
        None => with_default(),
        Some(f) => {
            let compiler = Compiler::new(&f)?;
            with_compiler(&compiler)
        }
    }
}

#[pyfunction]
#[pyo3(signature = (source, *, root = None, package_root = None, inputs = None, files = None, data = None, font_paths = None, font_bytes = None, system_fonts = true, embedded_fonts = true, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
fn compile_typst<'py>(
    py: Python<'py>,
    source: &str,
    root: Option<PathBuf>,
    package_root: Option<PathBuf>,
    inputs: Option<&Bound<'_, PyAny>>,
    files: Option<&Bound<'_, PyAny>>,
    data: Option<&Bound<'_, PyAny>>,
    font_paths: Option<Vec<PathBuf>>,
    font_bytes: Option<&Bound<'_, PyAny>>,
    system_fonts: bool,
    embedded_fonts: bool,
    pdf_standards: Option<Vec<String>>,
    tagged: Option<bool>,
    page_ranges: Option<String>,
    creator: Option<String>,
    ident: Option<String>,
    timestamp: Option<i64>,
) -> PyResult<Bound<'py, PyBytes>> {
    let fonts = build_font_options(py, system_fonts, embedded_fonts, font_paths, font_bytes)?;
    let opts = build_compile_options(
        py,
        root,
        package_root,
        inputs,
        files,
        data,
        pdf_standards,
        tagged,
        page_ranges,
        creator,
        ident,
        timestamp,
    )?;
    let out = py
        .detach(|| {
            run_with_fonts(
                fonts,
                || rust_compile_source(source, &opts),
                |c| c.compile_source(source, &opts),
            )
        })
        .map_err(|e| typst_error_to_py(py, e))?;
    Ok(PyBytes::new(py, &out.pdf))
}

#[pyfunction]
#[pyo3(signature = (path, *, root = None, package_root = None, inputs = None, files = None, data = None, font_paths = None, font_bytes = None, system_fonts = true, embedded_fonts = true, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
fn compile_typst_file<'py>(
    py: Python<'py>,
    path: PathBuf,
    root: Option<PathBuf>,
    package_root: Option<PathBuf>,
    inputs: Option<&Bound<'_, PyAny>>,
    files: Option<&Bound<'_, PyAny>>,
    data: Option<&Bound<'_, PyAny>>,
    font_paths: Option<Vec<PathBuf>>,
    font_bytes: Option<&Bound<'_, PyAny>>,
    system_fonts: bool,
    embedded_fonts: bool,
    pdf_standards: Option<Vec<String>>,
    tagged: Option<bool>,
    page_ranges: Option<String>,
    creator: Option<String>,
    ident: Option<String>,
    timestamp: Option<i64>,
) -> PyResult<Bound<'py, PyBytes>> {
    let fonts = build_font_options(py, system_fonts, embedded_fonts, font_paths, font_bytes)?;
    let opts = build_compile_options(
        py,
        root,
        package_root,
        inputs,
        files,
        data,
        pdf_standards,
        tagged,
        page_ranges,
        creator,
        ident,
        timestamp,
    )?;
    let out = py
        .detach(|| {
            run_with_fonts(
                fonts,
                || rust_compile_file(&path, &opts),
                |c| c.compile_file(&path, &opts),
            )
        })
        .map_err(|e| typst_error_to_py(py, e))?;
    Ok(PyBytes::new(py, &out.pdf))
}

#[pyfunction]
#[pyo3(signature = (markdown, *, title = None, authors = None, description = None, keywords = None, paper = None, paper_size = None, landscape = false, margin = None, font = None, font_size = None, lang = None, header = None, footer = None, page_numbering = None, root = None, files = None, font_paths = None, font_bytes = None, system_fonts = true, embedded_fonts = true, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
fn compile_markdown<'py>(
    py: Python<'py>,
    markdown: &str,
    title: Option<String>,
    authors: Option<Vec<String>>,
    description: Option<String>,
    keywords: Option<Vec<String>>,
    paper: Option<String>,
    paper_size: Option<(f64, f64)>,
    landscape: bool,
    margin: Option<&Bound<'_, PyAny>>,
    font: Option<String>,
    font_size: Option<f64>,
    lang: Option<String>,
    header: Option<String>,
    footer: Option<String>,
    page_numbering: Option<String>,
    root: Option<PathBuf>,
    files: Option<&Bound<'_, PyAny>>,
    font_paths: Option<Vec<PathBuf>>,
    font_bytes: Option<&Bound<'_, PyAny>>,
    system_fonts: bool,
    embedded_fonts: bool,
    pdf_standards: Option<Vec<String>>,
    tagged: Option<bool>,
    page_ranges: Option<String>,
    creator: Option<String>,
    ident: Option<String>,
    timestamp: Option<i64>,
) -> PyResult<Bound<'py, PyBytes>> {
    let fonts = build_font_options(py, system_fonts, embedded_fonts, font_paths, font_bytes)?;
    let style = build_document_style(
        title,
        authors,
        description,
        keywords,
        paper,
        paper_size,
        landscape,
        margin,
        font,
        font_size,
        lang,
        header,
        footer,
        page_numbering,
    )?;
    let opts = build_compile_options(
        py,
        root,
        None,
        None,
        files,
        None,
        pdf_standards,
        tagged,
        page_ranges,
        creator,
        ident,
        timestamp,
    )?;
    let out = py
        .detach(|| {
            run_with_fonts(
                fonts,
                || rust_compile_markdown(markdown, &style, &opts),
                |c| c.compile_markdown(markdown, &style, &opts),
            )
        })
        .map_err(|e| typst_error_to_py(py, e))?;
    Ok(PyBytes::new(py, &out.pdf))
}

#[pyfunction]
#[pyo3(signature = (html, *, title = None, authors = None, description = None, keywords = None, paper = None, paper_size = None, landscape = false, margin = None, font = None, font_size = None, lang = None, header = None, footer = None, page_numbering = None, root = None, files = None, font_paths = None, font_bytes = None, system_fonts = true, embedded_fonts = true, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
fn compile_html<'py>(
    py: Python<'py>,
    html: &str,
    title: Option<String>,
    authors: Option<Vec<String>>,
    description: Option<String>,
    keywords: Option<Vec<String>>,
    paper: Option<String>,
    paper_size: Option<(f64, f64)>,
    landscape: bool,
    margin: Option<&Bound<'_, PyAny>>,
    font: Option<String>,
    font_size: Option<f64>,
    lang: Option<String>,
    header: Option<String>,
    footer: Option<String>,
    page_numbering: Option<String>,
    root: Option<PathBuf>,
    files: Option<&Bound<'_, PyAny>>,
    font_paths: Option<Vec<PathBuf>>,
    font_bytes: Option<&Bound<'_, PyAny>>,
    system_fonts: bool,
    embedded_fonts: bool,
    pdf_standards: Option<Vec<String>>,
    tagged: Option<bool>,
    page_ranges: Option<String>,
    creator: Option<String>,
    ident: Option<String>,
    timestamp: Option<i64>,
) -> PyResult<Bound<'py, PyBytes>> {
    let fonts = build_font_options(py, system_fonts, embedded_fonts, font_paths, font_bytes)?;
    let style = build_document_style(
        title,
        authors,
        description,
        keywords,
        paper,
        paper_size,
        landscape,
        margin,
        font,
        font_size,
        lang,
        header,
        footer,
        page_numbering,
    )?;
    let opts = build_compile_options(
        py,
        root,
        None,
        None,
        files,
        None,
        pdf_standards,
        tagged,
        page_ranges,
        creator,
        ident,
        timestamp,
    )?;
    let out = py
        .detach(|| {
            run_with_fonts(
                fonts,
                || rust_compile_html(html, &style, &opts),
                |c| c.compile_html(html, &style, &opts),
            )
        })
        .map_err(|e| typst_error_to_py(py, e))?;
    Ok(PyBytes::new(py, &out.pdf))
}

#[pyfunction]
#[pyo3(signature = (source, *, root = None, package_root = None, inputs = None, files = None, data = None, font_paths = None, font_bytes = None, system_fonts = true, embedded_fonts = true, pdf_standards = None, tagged = None, page_ranges = None, creator = None, ident = None, timestamp = None))]
fn compile_typst_async<'py>(
    py: Python<'py>,
    source: String,
    root: Option<PathBuf>,
    package_root: Option<PathBuf>,
    inputs: Option<&Bound<'_, PyAny>>,
    files: Option<&Bound<'_, PyAny>>,
    data: Option<&Bound<'_, PyAny>>,
    font_paths: Option<Vec<PathBuf>>,
    font_bytes: Option<&Bound<'_, PyAny>>,
    system_fonts: bool,
    embedded_fonts: bool,
    pdf_standards: Option<Vec<String>>,
    tagged: Option<bool>,
    page_ranges: Option<String>,
    creator: Option<String>,
    ident: Option<String>,
    timestamp: Option<i64>,
) -> PyResult<Bound<'py, PyAny>> {
    let fonts = build_font_options(py, system_fonts, embedded_fonts, font_paths, font_bytes)?;
    let opts = build_compile_options(
        py,
        root,
        package_root,
        inputs,
        files,
        data,
        pdf_standards,
        tagged,
        page_ranges,
        creator,
        ident,
        timestamp,
    )?;
    let locals = pyo3_async_runtimes::tokio::get_current_locals(py)?;
    pyo3_async_runtimes::tokio::future_into_py_with_locals(py, locals, async move {
        tokio::task::spawn_blocking(move || {
            let res = run_with_fonts(
                fonts,
                || rust_compile_source(&source, &opts),
                |c| c.compile_source(&source, &opts),
            );
            Python::attach(|py| match res {
                Ok(out) => Ok(PyBytes::new(py, &out.pdf).unbind()),
                Err(err) => Err(typst_error_to_py(py, err)),
            })
        })
        .await
        .map_err(|e| PyRuntimeError::new_err(format!("compilation task failed: {e}")))?
    })
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let compile_err_ty = py.get_type::<CompileError>();
    let ns = PyDict::new(py);
    ns.set_item("Exception", py.get_type::<PyException>())?;
    py.run(
        c"def __init__(self, *args, diagnostics=None):\n    Exception.__init__(self, *args)\n    self.diagnostics = list(diagnostics) if diagnostics is not None else []\n",
        Some(&ns),
        Some(&ns),
    )?;
    if let Some(init_fn) = ns.get_item("__init__")? {
        compile_err_ty.setattr("__init__", init_fn)?;
    }
    m.add("CompileError", compile_err_ty)?;
    m.add_class::<PyDiagnostic>()?;
    m.add_class::<PyCompileResult>()?;
    m.add_class::<PyTypstCompiler>()?;
    m.add_function(wrap_pyfunction!(compile_typst, m)?)?;
    m.add_function(wrap_pyfunction!(compile_typst_file, m)?)?;
    m.add_function(wrap_pyfunction!(compile_markdown, m)?)?;
    m.add_function(wrap_pyfunction!(compile_html, m)?)?;
    m.add_function(wrap_pyfunction!(compile_typst_async, m)?)?;
    Ok(())
}
