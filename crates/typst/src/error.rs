//! Error and diagnostic types for `bolivar-typst`.

use std::fmt;

use thiserror::Error;

/// Severity of a Typst compilation or PDF export diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A structured diagnostic emitted by the Typst compiler or PDF exporter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub hints: Vec<String>,
    /// Virtual path of the source file, if the diagnostic has a span.
    pub file: Option<String>,
    /// 1-based line number, if known.
    pub line: Option<usize>,
    /// 1-based column number (UTF-8 char offset), if known.
    pub column: Option<usize>,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.file, self.line, self.column) {
            (Some(file), Some(line), Some(col)) => {
                write!(
                    f,
                    "{}: {} ({file}:{line}:{col})",
                    self.severity, self.message
                )?;
            }
            (Some(file), _, _) => {
                write!(f, "{}: {} ({file})", self.severity, self.message)?;
            }
            _ => {
                write!(f, "{}: {}", self.severity, self.message)?;
            }
        }
        for hint in &self.hints {
            write!(f, "\n  hint: {hint}")?;
        }
        Ok(())
    }
}

fn format_diagnostics(diags: &[Diagnostic]) -> String {
    if diags.is_empty() {
        return "unknown compilation error".to_owned();
    }
    diags
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Primary error type for `bolivar-typst`.
#[derive(Debug, Error)]
pub enum TypstError {
    /// One or more Typst compilation errors.
    #[error("{}", format_diagnostics(.0))]
    Compile(Vec<Diagnostic>),

    /// One or more PDF export errors (e.g., PDF/A or PDF/UA validation failures).
    #[error("{}", format_diagnostics(.0))]
    PdfExport(Vec<Diagnostic>),

    /// Caller supplied an invalid option, naming the offending field.
    #[error("invalid {field}: {message}")]
    InvalidOption {
        field: &'static str,
        message: String,
    },

    /// Filesystem I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// Font loading or parsing error.
    #[error("font error: {0}")]
    Font(String),
}

impl TypstError {
    pub fn invalid_option(field: &'static str, message: impl Into<String>) -> Self {
        Self::InvalidOption {
            field,
            message: message.into(),
        }
    }

    /// The structured diagnostics if this is a compile or PDF export failure.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            Self::Compile(d) | Self::PdfExport(d) => d,
            _ => &[],
        }
    }

    /// The offending option field name, if this is an `InvalidOption`.
    pub fn field(&self) -> Option<&'static str> {
        match self {
            Self::InvalidOption { field, .. } => Some(*field),
            _ => None,
        }
    }
}

/// Convenience result alias for `bolivar-typst`.
pub type Result<T> = std::result::Result<T, TypstError>;
