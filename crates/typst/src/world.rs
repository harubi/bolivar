//! Sandboxed `typst::World` implementation for `bolivar-typst`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use chrono::{DateTime, Datelike, Timelike, Utc};
use typst::diag::{FileError, FileResult, Severity as TypstSeverity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Dict, Duration, Str, Value};
use typst::syntax::{DiagSpanKind, FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::datetime::Time;

use crate::error::{Diagnostic, Result, Severity, TypstError};
use crate::fonts::FontCollection;
use crate::options::CompileOptions;

/// Shared or per-compile Typst standard library.
enum LibraryHolder {
    Shared(&'static LazyHash<Library>),
    Owned(Box<LazyHash<Library>>),
}

impl LibraryHolder {
    fn shared_empty() -> Self {
        static EMPTY_LIBRARY: OnceLock<LazyHash<Library>> = OnceLock::new();
        Self::Shared(EMPTY_LIBRARY.get_or_init(|| LazyHash::new(Library::builder().build())))
    }

    fn as_ref(&self) -> &LazyHash<Library> {
        match self {
            Self::Shared(lib) => lib,
            Self::Owned(lib) => lib,
        }
    }
}

/// Cached file slot (either raw `Bytes` and optional lazily parsed `Source`).
struct CachedFile {
    bytes: Bytes,
    source: Option<Source>,
}

/// A thread-safe, sandboxed `typst::World` supporting:
/// - Virtual in-memory files (checked first, with parsed `Source` caching)
/// - Relative filesystem files safely confined under `root` (with symlink canonicalization)
/// - Local offline packages under `package_root` (no network downloads)
/// - Standard `Dict<Str, Str>` `sys.inputs`
/// - Multi-threaded local date support via `typst-kit::datetime::Time`, plus valid default
///   UTC PDF creation timestamps (so PDF/A-2b works out of the box) and deterministic timestamps
pub(crate) struct BolivarWorld {
    library: LibraryHolder,
    fonts: Arc<FontCollection>,
    main_id: FileId,
    /// Optional real display name for `main_id` (used when a disk file reuses a fixed `FileId`).
    main_display_name: Option<String>,
    main_source: Source,
    main_bytes: OnceLock<Bytes>,
    root: Option<PathBuf>,
    package_root: Option<PathBuf>,
    virtual_files: HashMap<VirtualPath, Bytes>,
    virtual_sources: RwLock<HashMap<FileId, Source>>,
    disk_cache: RwLock<HashMap<FileId, CachedFile>>,
    time: Time,
    pdf_timestamp: typst_pdf::Timestamp,
}

/// Intern the `FileId` of an entry file that has no real path of its own.
///
/// The name starts with a NUL byte. No file system allows NUL in a file name and no caller
/// writes one in an import, so this id never hides a real `root` file or a user virtual file
/// of the same name. Common entry names are cached in `OnceLock` to avoid acquiring
/// `typst-syntax`'s global `INTERNER.write()` lock on every concurrent compile.
fn reserved_main_id(name: &str) -> Result<FileId> {
    fn intern(name: &str) -> Result<FileId> {
        let reserved = format!("\0{name}");
        let vpath = VirtualPath::new(&reserved).map_err(|e| {
            TypstError::invalid_option("main", format!("invalid virtual path '{name}': {e:?}"))
        })?;
        Ok(RootedPath::new(VirtualRoot::Project, vpath).intern())
    }

    match name {
        "main.typ" => {
            static MAIN_ID: OnceLock<FileId> = OnceLock::new();
            Ok(*MAIN_ID.get_or_init(|| intern("main.typ").expect("valid reserved main.typ")))
        }
        "markdown.typ" => {
            static MD_ID: OnceLock<FileId> = OnceLock::new();
            Ok(*MD_ID.get_or_init(|| intern("markdown.typ").expect("valid reserved markdown.typ")))
        }
        "html.typ" => {
            static HTML_ID: OnceLock<FileId> = OnceLock::new();
            Ok(*HTML_ID.get_or_init(|| intern("html.typ").expect("valid reserved html.typ")))
        }
        other => intern(other),
    }
}

impl BolivarWorld {
    /// Build a `BolivarWorld` for an in-memory Typst source string.
    pub(crate) fn from_source(
        source: &str,
        main_vpath: &str,
        options: &CompileOptions,
        extra_files: BTreeMap<String, Vec<u8>>,
        fonts: Arc<FontCollection>,
    ) -> Result<Self> {
        let main_id = reserved_main_id(main_vpath)?;
        let main_source = Source::new(main_id, source.to_owned());
        Self::build(
            main_id,
            Some(main_vpath.to_owned()),
            main_source,
            options,
            None,
            extra_files,
            fonts,
        )
    }

    /// Build a `BolivarWorld` for a Typst file on disk.
    pub(crate) fn from_file(
        path: &Path,
        options: &CompileOptions,
        fonts: Arc<FontCollection>,
    ) -> Result<Self> {
        let canonical_file = std::fs::canonicalize(path)?;
        let (root_path, main_id, main_display_name) = match &options.root {
            Some(r) => {
                let root_path = canonicalize_dir("root", r)?;
                let vpath = VirtualPath::virtualize(&root_path, &canonical_file).map_err(|_| {
                    TypstError::invalid_option(
                        "root",
                        format!(
                            "input file '{}' is outside root '{}'",
                            canonical_file.display(),
                            root_path.display()
                        ),
                    )
                })?;
                let id = RootedPath::new(VirtualRoot::Project, vpath).intern();
                (root_path, id, None)
            }
            None => {
                // Parent directory is the root: reuse a fixed reserved FileId so compiling
                // thousands of uniquely named files never exhausts Typst's 65,535 FileId interner.
                let root_path =
                    canonical_file
                        .parent()
                        .map(Path::to_path_buf)
                        .ok_or_else(|| {
                            TypstError::invalid_option("path", "input file has no parent directory")
                        })?;
                let id = reserved_main_id("main.typ")?;
                let display = canonical_file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned());
                (root_path, id, display)
            }
        };

        let text = std::fs::read_to_string(&canonical_file)?;
        let main_source = Source::new(main_id, text);

        Self::build(
            main_id,
            main_display_name,
            main_source,
            options,
            Some(root_path),
            BTreeMap::new(),
            fonts,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        main_id: FileId,
        main_display_name: Option<String>,
        main_source: Source,
        options: &CompileOptions,
        root_override: Option<PathBuf>,
        extra_files: BTreeMap<String, Vec<u8>>,
        fonts: Arc<FontCollection>,
    ) -> Result<Self> {
        let root = match root_override {
            Some(r) => Some(r),
            None => match &options.root {
                Some(r) => Some(canonicalize_dir("root", r)?),
                None => None,
            },
        };
        let package_root = match &options.package_root {
            Some(r) => Some(canonicalize_dir("package_root", r)?),
            None => None,
        };

        let mut virtual_files = HashMap::with_capacity(options.files.len() + extra_files.len());
        for (raw_path, bytes) in &options.files {
            if raw_path.contains('\0') {
                return Err(TypstError::invalid_option(
                    "files",
                    "virtual file path must not contain NUL bytes",
                ));
            }
            let vpath = VirtualPath::new(raw_path).map_err(|e| {
                TypstError::invalid_option(
                    "files",
                    format!("invalid virtual file path '{raw_path}': {e:?}"),
                )
            })?;
            if vpath.is_root() {
                return Err(TypstError::invalid_option(
                    "files",
                    format!("virtual file path '{raw_path}' must name a file, not the root"),
                ));
            }
            // `Bytes::clone()` is an O(1) Arc refcount bump (zero data copy).
            virtual_files.insert(vpath, bytes.clone());
        }
        // Internal extracted files (e.g. data: URI images) take precedence
        // under their dedicated internal prefix so user files cannot hijack them.
        for (raw_path, bytes) in extra_files {
            if raw_path.contains('\0') {
                return Err(TypstError::invalid_option(
                    "files",
                    "virtual file path must not contain NUL bytes",
                ));
            }
            let vpath = VirtualPath::new(&raw_path).map_err(|e| {
                TypstError::invalid_option(
                    "files",
                    format!("invalid virtual file path '{raw_path}': {e:?}"),
                )
            })?;
            if vpath.is_root() {
                return Err(TypstError::invalid_option(
                    "files",
                    format!("virtual file path '{raw_path}' must name a file, not the root"),
                ));
            }
            virtual_files.insert(vpath, Bytes::new(bytes));
        }

        // Reuse the process-wide cached Library when `inputs` is empty; otherwise build one
        // with strictly `Dict<Str, Str>` matching official `typst compile --input`.
        let library = if options.inputs.is_empty() {
            LibraryHolder::shared_empty()
        } else {
            let mut dict = Dict::new();
            for (k, v) in &options.inputs {
                dict.insert(Str::from(k.as_str()), Value::Str(Str::from(v.as_str())));
            }
            LibraryHolder::Owned(Box::new(LazyHash::new(
                Library::builder().with_inputs(dict).build(),
            )))
        };

        let (time, utc_dt) = match options.creation_timestamp {
            Some(ts) => {
                let t = Time::fixed_timestamp(ts).map_err(|e| {
                    TypstError::invalid_option(
                        "creation_timestamp",
                        format!("invalid Unix timestamp {ts}: {e}"),
                    )
                })?;
                let dt = DateTime::<Utc>::from_timestamp(ts, 0).ok_or_else(|| {
                    TypstError::invalid_option(
                        "creation_timestamp",
                        format!("Unix timestamp {ts} is out of range"),
                    )
                })?;
                (t, dt)
            }
            None => (Time::system(), Utc::now()),
        };

        let typst_dt = Datetime::from_ymd_hms(
            utc_dt.year(),
            utc_dt.month() as u8,
            utc_dt.day() as u8,
            utc_dt.hour() as u8,
            utc_dt.minute() as u8,
            utc_dt.second() as u8,
        )
        .ok_or_else(|| {
            TypstError::invalid_option(
                "creation_timestamp",
                format!(
                    "timestamp year {} is out of range for PDF metadata",
                    utc_dt.year()
                ),
            )
        })?;
        let pdf_timestamp = typst_pdf::Timestamp::new_utc(typst_dt);

        Ok(Self {
            library,
            fonts,
            main_id,
            main_display_name,
            main_source,
            main_bytes: OnceLock::new(),
            root,
            package_root,
            virtual_files,
            virtual_sources: RwLock::new(HashMap::new()),
            disk_cache: RwLock::new(HashMap::new()),
            time,
            pdf_timestamp,
        })
    }

    /// Return the PDF creation timestamp (deterministic when `creation_timestamp` is set,
    /// current UTC otherwise — matching `typst-cli` so PDF/A-2b works out of the box).
    pub(crate) fn pdf_timestamp(&self) -> Option<typst_pdf::Timestamp> {
        Some(self.pdf_timestamp)
    }

    /// Convert a slice of Typst `SourceDiagnostic`s into structured `Diagnostic`s with 1-based line/col.
    pub(crate) fn convert_diagnostics(&self, diags: &[SourceDiagnostic]) -> Vec<Diagnostic> {
        diags.iter().map(|d| self.convert_diagnostic(d)).collect()
    }

    fn convert_diagnostic(&self, diag: &SourceDiagnostic) -> Diagnostic {
        let severity = match diag.severity {
            TypstSeverity::Error => Severity::Error,
            TypstSeverity::Warning => Severity::Warning,
        };
        let hints = diag.hints.iter().map(|h| h.v.to_string()).collect();

        let (file, line, column) = self.locate_span(diag);

        Diagnostic {
            severity,
            message: diag.message.to_string(),
            hints,
            file,
            line,
            column,
        }
    }

    fn locate_span(
        &self,
        diag: &SourceDiagnostic,
    ) -> (Option<String>, Option<usize>, Option<usize>) {
        let (file_id, byte_start) = match diag.span.get() {
            DiagSpanKind::Detached => return (None, None, None),
            DiagSpanKind::Number { id, num, sub_range } => {
                let file_name = self.display_file_name(id);
                let Ok(source) = self.source(id) else {
                    return (Some(file_name), None, None);
                };
                let Some(range) = source.range(num, sub_range) else {
                    return (Some(file_name), None, None);
                };
                let Some((line0, col0)) = source.lines().byte_to_line_column(range.start) else {
                    return (Some(file_name), None, None);
                };
                return (Some(file_name), Some(line0 + 1), Some(col0 + 1));
            }
            DiagSpanKind::Range { id, range } => (id, range.start),
        };
        let file_name = self.display_file_name(file_id);
        let Ok(source) = self.source(file_id) else {
            return (Some(file_name), None, None);
        };
        let Some((line0, col0)) = source.lines().byte_to_line_column(byte_start) else {
            return (Some(file_name), None, None);
        };
        (Some(file_name), Some(line0 + 1), Some(col0 + 1))
    }

    fn display_file_name(&self, id: FileId) -> String {
        if id == self.main_id
            && let Some(name) = &self.main_display_name
        {
            return name.clone();
        }
        id.vpath().get_without_slash().to_owned()
    }

    /// Resolve a `FileId` safely against `root` or `package_root`, verifying symlink containment.
    fn resolve_disk_path(&self, id: FileId) -> FileResult<PathBuf> {
        let (base_root, vpath) = match id.root() {
            VirtualRoot::Project => {
                let Some(root) = &self.root else {
                    return Err(FileError::NotFound(PathBuf::from(
                        id.vpath().get_without_slash(),
                    )));
                };
                (root.clone(), id.vpath())
            }
            VirtualRoot::Package(spec) => {
                let Some(pkg_root) = &self.package_root else {
                    return Err(FileError::Other(Some(
                        format!(
                            "offline package resolution disabled; set package_root to load @{}/{}:{}",
                            spec.namespace, spec.name, spec.version
                        )
                        .into(),
                    )));
                };
                let pkg_dir = pkg_root
                    .join(spec.namespace.as_str())
                    .join(spec.name.as_str())
                    .join(spec.version.to_string());
                let canonical_pkg_dir = std::fs::canonicalize(&pkg_dir)
                    .map_err(|_| FileError::NotFound(pkg_dir.clone()))?;
                if !canonical_pkg_dir.starts_with(pkg_root) {
                    return Err(FileError::AccessDenied);
                }
                (canonical_pkg_dir, id.vpath())
            }
        };

        let candidate = vpath
            .realize(&base_root)
            .map_err(|_| FileError::AccessDenied)?;
        let canonical =
            std::fs::canonicalize(&candidate).map_err(|err| FileError::from_io(err, &candidate))?;
        // Symlink containment check: resolved target must stay inside canonical base_root.
        if !canonical.starts_with(&base_root) {
            return Err(FileError::AccessDenied);
        }
        Ok(canonical)
    }

    fn load_disk_bytes(&self, id: FileId) -> FileResult<Bytes> {
        if let Some(cached) = self
            .disk_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
        {
            return Ok(cached.bytes.clone());
        }
        let path = self.resolve_disk_path(id)?;
        let raw = std::fs::read(&path).map_err(|e| FileError::from_io(e, &path))?;
        let bytes = Bytes::new(raw);
        let mut cache = self.disk_cache.write().unwrap_or_else(|e| e.into_inner());
        cache.entry(id).or_insert_with(|| CachedFile {
            bytes: bytes.clone(),
            source: None,
        });
        Ok(bytes)
    }

    fn load_disk_source(&self, id: FileId) -> FileResult<Source> {
        if let Some(cached) = self
            .disk_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            && let Some(src) = &cached.source
        {
            return Ok(src.clone());
        }
        let bytes = self.load_disk_bytes(id)?;
        let text = std::str::from_utf8(bytes.as_slice())
            .map_err(|_| FileError::InvalidUtf8)?
            .to_owned();
        let source = Source::new(id, text);
        let mut cache = self.disk_cache.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get_mut(&id) {
            entry.source = Some(source.clone());
        }
        Ok(source)
    }
}

fn canonicalize_dir(field: &'static str, path: &Path) -> Result<PathBuf> {
    let canonical = std::fs::canonicalize(path).map_err(|e| {
        TypstError::invalid_option(field, format!("cannot access '{}': {e}", path.display()))
    })?;
    if !canonical.is_dir() {
        return Err(TypstError::invalid_option(
            field,
            format!("'{}' is not a directory", path.display()),
        ));
    }
    Ok(canonical)
}

impl World for BolivarWorld {
    fn library(&self) -> &LazyHash<Library> {
        self.library.as_ref()
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main_id {
            return Ok(self.main_source.clone());
        }
        if matches!(id.root(), VirtualRoot::Project)
            && let Some(bytes) = self.virtual_files.get(id.vpath())
        {
            if let Some(cached) = self
                .virtual_sources
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
            {
                return Ok(cached.clone());
            }
            let text = std::str::from_utf8(bytes.as_slice())
                .map_err(|_| FileError::InvalidUtf8)?
                .to_owned();
            let src = Source::new(id, text);
            self.virtual_sources
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, src.clone());
            return Ok(src);
        }
        self.load_disk_source(id)
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main_id {
            return Ok(self
                .main_bytes
                .get_or_init(|| Bytes::from_string(self.main_source.text().to_owned()))
                .clone());
        }
        if matches!(id.root(), VirtualRoot::Project)
            && let Some(bytes) = self.virtual_files.get(id.vpath())
        {
            return Ok(bytes.clone());
        }
        self.load_disk_bytes(id)
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        self.time.today(offset)
    }
}
