package sa.ingenious.pdf;

import java.io.Serial;
import java.util.List;
import java.util.Objects;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.internal.Contract.Status;

/**
 * A failure reported by Bolivar. Each subclass matches one native status; {@link #code()} is that
 * status and {@link #field()} names the option at fault for {@link InvalidArgument}.
 */
public abstract sealed class PdfException extends RuntimeException
    permits PdfException.InvalidPath,
        PdfException.InvalidArgument,
        PdfException.IoNotFound,
        PdfException.IoPermissionDenied,
        PdfException.IoError,
        PdfException.SyntaxError,
        PdfException.EncryptionError,
        PdfException.MalformedPdf,
        PdfException.DecodeError,
        PdfException.Cancelled,
        PdfException.RuntimeError,
        PdfException.Unsupported,
        PdfException.NativeError,
        PdfException.CompileError {
  @Serial private static final long serialVersionUID = 1L;

  private final int code;
  private final @Nullable String field;

  PdfException(int code, String message, @Nullable String field, @Nullable Throwable cause) {
    super(message, cause);
    this.code = code;
    this.field = field;
  }

  /** The native status code: 1 to 14, as {@code crates/ffi/src/abi.rs} defines them. */
  public int code() {
    return code;
  }

  /** The option field at fault, or null. */
  public @Nullable String field() {
    return field;
  }

  /**
   * The exception for a native status. Public only so the internal native layer can reach it; not
   * meant for callers.
   */
  public static PdfException of(int code, @Nullable String message, @Nullable String field) {
    String text = message == null || message.isEmpty() ? "native error " + code : message;
    Status status = Status.of(code);
    if (status == null) {
      return new NativeError(code, text, null);
    }
    return switch (status) {
      case INVALID_PATH -> new InvalidPath(text);
      case INVALID_ARGUMENT -> new InvalidArgument(text, field);
      case IO_NOT_FOUND -> new IoNotFound(text);
      case IO_PERMISSION_DENIED -> new IoPermissionDenied(text);
      case IO_ERROR -> new IoError(text, null);
      case SYNTAX_ERROR -> new SyntaxError(text);
      case ENCRYPTION_ERROR -> new EncryptionError(text);
      case MALFORMED_PDF -> new MalformedPdf(text);
      case DECODE_ERROR -> new DecodeError(text);
      case CANCELLED -> new Cancelled(text);
      case RUNTIME_ERROR -> new RuntimeError(text);
      case UNSUPPORTED -> new Unsupported(text);
      case COMPILE_ERROR -> new CompileError(text, List.of());
      case PANICKED -> new NativeError(code, text, null);
    };
  }

  /** The path is empty, holds a NUL, or is a URL. */
  public static final class InvalidPath extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public InvalidPath(String message) {
      super(Status.INVALID_PATH.code(), message, null, null);
    }
  }

  /** An option or argument is invalid; {@link #field()} names it. */
  public static final class InvalidArgument extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public InvalidArgument(String message, @Nullable String field) {
      super(Status.INVALID_ARGUMENT.code(), message, field, null);
    }
  }

  public static final class IoNotFound extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public IoNotFound(String message) {
      super(Status.IO_NOT_FOUND.code(), message, null, null);
    }
  }

  public static final class IoPermissionDenied extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public IoPermissionDenied(String message) {
      super(Status.IO_PERMISSION_DENIED.code(), message, null, null);
    }
  }

  public static final class IoError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public IoError(String message, @Nullable Throwable cause) {
      super(Status.IO_ERROR.code(), message, null, cause);
    }
  }

  public static final class SyntaxError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public SyntaxError(String message) {
      super(Status.SYNTAX_ERROR.code(), message, null, null);
    }
  }

  /** The document is encrypted and the password is missing or wrong. */
  public static final class EncryptionError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public EncryptionError(String message) {
      super(Status.ENCRYPTION_ERROR.code(), message, null, null);
    }
  }

  /** The document is damaged beyond recovery. */
  public static final class MalformedPdf extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public MalformedPdf(String message) {
      super(Status.MALFORMED_PDF.code(), message, null, null);
    }
  }

  public static final class DecodeError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public DecodeError(String message) {
      super(Status.DECODE_ERROR.code(), message, null, null);
    }
  }

  /** A cursor was cancelled while it worked. */
  public static final class Cancelled extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public Cancelled(String message) {
      super(Status.CANCELLED.code(), message, null, null);
    }
  }

  public static final class RuntimeError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public RuntimeError(String message) {
      super(Status.RUNTIME_ERROR.code(), message, null, null);
    }
  }

  /** The document uses a feature Bolivar does not support. */
  public static final class Unsupported extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public Unsupported(String message) {
      super(Status.UNSUPPORTED.code(), message, null, null);
    }
  }

  /** The native library failed unexpectedly (code 12 is a caught native panic). */
  public static final class NativeError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    public NativeError(int code, String message, @Nullable Throwable cause) {
      super(code, message, null, cause);
    }
  }

  /**
   * Typst compilation failed (code 14). {@link #diagnostics()} carries the structured Typst error
   * and warning diagnostics with file, line, column, and hints when available.
   */
  public static final class CompileError extends PdfException {
    @Serial private static final long serialVersionUID = 1L;

    private final transient @Nullable List<Diagnostic> diagnostics;

    public CompileError(String message, List<Diagnostic> diagnostics) {
      super(Status.COMPILE_ERROR.code(), message, null, null);
      this.diagnostics = List.copyOf(Objects.requireNonNull(diagnostics, "diagnostics"));
    }

    /** Structured diagnostics reported by the Typst compiler. */
    public List<Diagnostic> diagnostics() {
      return diagnostics == null ? List.of() : diagnostics;
    }
  }
}
