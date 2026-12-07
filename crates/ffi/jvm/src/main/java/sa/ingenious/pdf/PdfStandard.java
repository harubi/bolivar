package sa.ingenious.pdf;

import java.util.Locale;
import java.util.Objects;

/** Target PDF version, archival (PDF/A), or accessibility (PDF/UA) standard for PDF export. */
public enum PdfStandard {
  PDF_1_4("1.4"),
  PDF_1_5("1.5"),
  PDF_1_6("1.6"),
  PDF_1_7("1.7"),
  PDF_2_0("2.0"),
  A_1B("a-1b"),
  A_1A("a-1a"),
  A_2B("a-2b"),
  A_2U("a-2u"),
  A_2A("a-2a"),
  A_3B("a-3b"),
  A_3U("a-3u"),
  A_3A("a-3a"),
  A_4("a-4"),
  A_4F("a-4f"),
  A_4E("a-4e"),
  UA_1("ua-1");

  private final String value;

  PdfStandard(String value) {
    this.value = value;
  }

  /** The canonical Typst standard name, e.g. {@code 1.7}, {@code a-2b}, {@code ua-1}. */
  public String value() {
    return value;
  }

  /** Parse a canonical, compact, or enum-style PDF standard name. */
  public static PdfStandard parse(String raw) {
    Objects.requireNonNull(raw, "pdfStandard");
    String norm = raw.trim().toLowerCase(Locale.ROOT).replace('_', '-');
    // Check enum names first so "PDF_1_7" / "pdf-1-7" match before stripping "pdf-".
    for (PdfStandard std : values()) {
      if (std.name().toLowerCase(Locale.ROOT).replace('_', '-').equals(norm)) {
        return std;
      }
    }
    if (norm.startsWith("pdf/")) {
      norm = norm.substring(4);
    } else if (norm.startsWith("pdf-")) {
      norm = norm.substring(4);
    }
    return switch (norm) {
      case "1.4", "1-4", "v-1-4" -> PDF_1_4;
      case "1.5", "1-5", "v-1-5" -> PDF_1_5;
      case "1.6", "1-6", "v-1-6" -> PDF_1_6;
      case "1.7", "1-7", "v-1-7" -> PDF_1_7;
      case "2.0", "2-0", "v-2-0" -> PDF_2_0;
      case "a-1b", "a1b" -> A_1B;
      case "a-1a", "a1a" -> A_1A;
      case "a-2b", "a2b" -> A_2B;
      case "a-2u", "a2u" -> A_2U;
      case "a-2a", "a2a" -> A_2A;
      case "a-3b", "a3b" -> A_3B;
      case "a-3u", "a3u" -> A_3U;
      case "a-3a", "a3a" -> A_3A;
      case "a-4", "a4" -> A_4;
      case "a-4f", "a4f" -> A_4F;
      case "a-4e", "a4e" -> A_4E;
      case "ua-1", "ua1" -> UA_1;
      default ->
          throw new IllegalArgumentException(
              "Unknown PDF standard '" + raw + "'; expected e.g. 1.7, 2.0, a-2b, ua-1");
    };
  }
}
