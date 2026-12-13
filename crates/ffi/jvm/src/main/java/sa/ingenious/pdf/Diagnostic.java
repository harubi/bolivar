package sa.ingenious.pdf;

import java.util.List;
import org.jspecify.annotations.Nullable;

/** A structured warning or error emitted by the Typst compiler or PDF exporter. */
public record Diagnostic(
    Severity severity,
    String message,
    List<String> hints,
    @Nullable String file,
    @Nullable Integer line,
    @Nullable Integer column) {

  public Diagnostic {
    hints = List.copyOf(hints);
  }

  /** Whether a diagnostic is a warning or a fatal error. */
  public enum Severity {
    WARNING,
    ERROR
  }
}
