package sa.ingenious.pdf;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.Objects;
import org.jspecify.annotations.Nullable;

/**
 * Output of a successful PDF compilation: the PDF bytes, page count, and any warnings.
 *
 * <p>Call {@link #open()} to inspect or verify the compiled PDF with Bolivar's reader, or {@link
 * #writeTo(Path)} to write it directly to disk.
 */
public final class CompileResult {
  private final byte[] pdf;
  private final int pageCount;
  private final List<Diagnostic> warnings;

  public CompileResult(byte[] pdf, int pageCount, List<Diagnostic> warnings) {
    this(pdf, pageCount, warnings, true);
  }

  private CompileResult(byte[] pdf, int pageCount, List<Diagnostic> warnings, boolean clonePdf) {
    Objects.requireNonNull(pdf, "pdf");
    if (pageCount < 0) {
      throw new IllegalArgumentException("pageCount must be non-negative: " + pageCount);
    }
    this.pdf = clonePdf ? pdf.clone() : pdf;
    this.pageCount = pageCount;
    this.warnings = List.copyOf(Objects.requireNonNull(warnings, "warnings"));
  }

  static CompileResult ofOwned(byte[] ownedPdf, int pageCount, List<Diagnostic> warnings) {
    return new CompileResult(ownedPdf, pageCount, warnings, false);
  }

  /**
   * The generated PDF bytes. Returned directly without an extra copy; treat the array as read-only
   * if this {@code CompileResult} is shared.
   */
  public byte[] pdf() {
    return pdf;
  }

  /** The number of laid-out pages in the compiled document. */
  public int pageCount() {
    return pageCount;
  }

  /** Non-fatal warnings emitted during compilation. */
  public List<Diagnostic> warnings() {
    return warnings;
  }

  /** Open the compiled PDF for reading and verification. */
  public Document open() {
    return Document.open(pdf);
  }

  /** Open the compiled PDF for reading with explicit reader {@code options}. */
  public Document open(Options options) {
    return Document.open(pdf, options);
  }

  /** Write the compiled PDF bytes to {@code destination}. */
  public void writeTo(Path destination) throws IOException {
    Files.write(Objects.requireNonNull(destination, "destination"), pdf);
  }

  @Override
  public boolean equals(@Nullable Object obj) {
    if (this == obj) {
      return true;
    }
    if (!(obj instanceof CompileResult other)) {
      return false;
    }
    return pageCount == other.pageCount
        && Arrays.equals(pdf, other.pdf)
        && warnings.equals(other.warnings);
  }

  @Override
  public int hashCode() {
    int result = Objects.hash(pageCount, warnings);
    result = 31 * result + Arrays.hashCode(pdf);
    return result;
  }

  @Override
  public String toString() {
    return "CompileResult[pdf=<"
        + pdf.length
        + " bytes>, pageCount="
        + pageCount
        + ", warnings="
        + warnings.size()
        + "]";
  }
}
