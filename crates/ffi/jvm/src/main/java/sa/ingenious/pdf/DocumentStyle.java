package sa.ingenious.pdf;

import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.internal.JsonWriter;

/**
 * Immutable page layout, typography, and PDF metadata for {@link Source.Markdown} and {@link
 * Source.Html} compilation.
 *
 * <p>Start from {@link #defaults()} and refine with {@code with*} methods. Any unset field uses the
 * native defaults (A4 portrait, 20mm margins, 11pt body font).
 */
public final class DocumentStyle {
  private static final DocumentStyle DEFAULTS =
      new DocumentStyle(
          null, null, null, null, null, null, null, null, null, null, null, null, null, null, null,
          null, null, null);

  private final @Nullable String title;
  private final @Nullable List<String> authors;
  private final @Nullable String description;
  private final @Nullable List<String> keywords;
  private final @Nullable String paper;
  private final @Nullable Double paperWidthPt;
  private final @Nullable Double paperHeightPt;
  private final @Nullable Boolean landscape;
  private final @Nullable String marginTop;
  private final @Nullable String marginRight;
  private final @Nullable String marginBottom;
  private final @Nullable String marginLeft;
  private final @Nullable String font;
  private final @Nullable Double fontSizePt;
  private final @Nullable String lang;
  private final @Nullable String header;
  private final @Nullable String footer;
  private final @Nullable String pageNumbering;

  private DocumentStyle(
      @Nullable String title,
      @Nullable List<String> authors,
      @Nullable String description,
      @Nullable List<String> keywords,
      @Nullable String paper,
      @Nullable Double paperWidthPt,
      @Nullable Double paperHeightPt,
      @Nullable Boolean landscape,
      @Nullable String marginTop,
      @Nullable String marginRight,
      @Nullable String marginBottom,
      @Nullable String marginLeft,
      @Nullable String font,
      @Nullable Double fontSizePt,
      @Nullable String lang,
      @Nullable String header,
      @Nullable String footer,
      @Nullable String pageNumbering) {
    this.title = title;
    this.authors = authors == null ? null : List.copyOf(authors);
    this.description = description;
    this.keywords = keywords == null ? null : List.copyOf(keywords);
    this.paper = paper;
    this.paperWidthPt = paperWidthPt;
    this.paperHeightPt = paperHeightPt;
    this.landscape = landscape;
    this.marginTop = marginTop;
    this.marginRight = marginRight;
    this.marginBottom = marginBottom;
    this.marginLeft = marginLeft;
    this.font = font;
    this.fontSizePt = fontSizePt;
    this.lang = lang;
    this.header = header;
    this.footer = footer;
    this.pageNumbering = pageNumbering;
  }

  /** Default document style (A4 portrait, 20mm margins, 11pt body font). */
  public static DocumentStyle defaults() {
    return DEFAULTS;
  }

  public @Nullable String title() {
    return title;
  }

  public @Nullable List<String> authors() {
    return authors;
  }

  public @Nullable String description() {
    return description;
  }

  public @Nullable List<String> keywords() {
    return keywords;
  }

  public @Nullable String paper() {
    return paper;
  }

  public @Nullable Double paperWidthPt() {
    return paperWidthPt;
  }

  public @Nullable Double paperHeightPt() {
    return paperHeightPt;
  }

  public @Nullable Boolean landscape() {
    return landscape;
  }

  public @Nullable String marginTop() {
    return marginTop;
  }

  public @Nullable String marginRight() {
    return marginRight;
  }

  public @Nullable String marginBottom() {
    return marginBottom;
  }

  public @Nullable String marginLeft() {
    return marginLeft;
  }

  public @Nullable String font() {
    return font;
  }

  public @Nullable Double fontSizePt() {
    return fontSizePt;
  }

  public @Nullable String lang() {
    return lang;
  }

  public @Nullable String header() {
    return header;
  }

  public @Nullable String footer() {
    return footer;
  }

  public @Nullable String pageNumbering() {
    return pageNumbering;
  }

  public DocumentStyle withTitle(@Nullable String title) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  /** Append one author to the document's author list. */
  public DocumentStyle withAuthor(String author) {
    Objects.requireNonNull(author, "author");
    List<String> next = authors == null ? new ArrayList<>(1) : new ArrayList<>(authors);
    next.add(author);
    return withAuthors(next);
  }

  public DocumentStyle withAuthors(@Nullable List<String> authors) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withDescription(@Nullable String description) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withKeywords(@Nullable List<String> keywords) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  /** Set a named paper size (e.g. {@code a4}, {@code us-letter}), clearing any custom size. */
  public DocumentStyle withPaper(@Nullable String paper) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        null,
        null,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  /** Set custom paper dimensions in points, clearing any named paper size. */
  public DocumentStyle withPaperSizePt(double widthPt, double heightPt) {
    if (!Double.isFinite(widthPt) || widthPt <= 0 || !Double.isFinite(heightPt) || heightPt <= 0) {
      throw new IllegalArgumentException(
          "paper dimensions must be finite positive numbers, got " + widthPt + "x" + heightPt);
    }
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        null,
        widthPt,
        heightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withLandscape(@Nullable Boolean landscape) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  /** Set a uniform margin (e.g. {@code 20mm}, {@code 1in}) on all four sides. */
  public DocumentStyle withMargin(@Nullable String all) {
    return withMargin(all, all, all, all);
  }

  /** Set individual page margins. Any {@code null} side keeps the default. */
  public DocumentStyle withMargin(
      @Nullable String top,
      @Nullable String right,
      @Nullable String bottom,
      @Nullable String left) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        top,
        right,
        bottom,
        left,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withFont(@Nullable String font) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withFontSizePt(@Nullable Double fontSizePt) {
    if (fontSizePt != null && (!Double.isFinite(fontSizePt) || fontSizePt <= 0)) {
      throw new IllegalArgumentException(
          "fontSizePt must be a finite positive number, got " + fontSizePt);
    }
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withLang(@Nullable String lang) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withHeader(@Nullable String header) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withFooter(@Nullable String footer) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  public DocumentStyle withPageNumbering(@Nullable String pageNumbering) {
    return new DocumentStyle(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  boolean isDefault() {
    return equals(DEFAULTS);
  }

  void writeJson(JsonWriter w) {
    w.beginObject();
    if (title != null) {
      w.field("title", title);
    }
    if (authors != null) {
      w.fieldStrings("authors", authors);
    }
    if (description != null) {
      w.field("description", description);
    }
    if (keywords != null) {
      w.fieldStrings("keywords", keywords);
    }
    if (paper != null) {
      w.field("paper", paper);
    }
    if (paperWidthPt != null && paperHeightPt != null) {
      w.key("paper_size").beginArray().number(paperWidthPt).number(paperHeightPt).endArray();
    }
    if (landscape != null) {
      w.field("landscape", landscape);
    }
    if (marginTop != null) {
      w.field("margin_top", marginTop);
    }
    if (marginRight != null) {
      w.field("margin_right", marginRight);
    }
    if (marginBottom != null) {
      w.field("margin_bottom", marginBottom);
    }
    if (marginLeft != null) {
      w.field("margin_left", marginLeft);
    }
    if (font != null) {
      w.field("font", font);
    }
    if (fontSizePt != null) {
      w.field("font_size_pt", fontSizePt);
    }
    if (lang != null) {
      w.field("lang", lang);
    }
    if (header != null) {
      w.field("header", header);
    }
    if (footer != null) {
      w.field("footer", footer);
    }
    if (pageNumbering != null) {
      w.field("page_numbering", pageNumbering);
    }
    w.endObject();
  }

  @Override
  public boolean equals(@Nullable Object obj) {
    if (this == obj) {
      return true;
    }
    if (!(obj instanceof DocumentStyle other)) {
      return false;
    }
    return Objects.equals(title, other.title)
        && Objects.equals(authors, other.authors)
        && Objects.equals(description, other.description)
        && Objects.equals(keywords, other.keywords)
        && Objects.equals(paper, other.paper)
        && Objects.equals(paperWidthPt, other.paperWidthPt)
        && Objects.equals(paperHeightPt, other.paperHeightPt)
        && Objects.equals(landscape, other.landscape)
        && Objects.equals(marginTop, other.marginTop)
        && Objects.equals(marginRight, other.marginRight)
        && Objects.equals(marginBottom, other.marginBottom)
        && Objects.equals(marginLeft, other.marginLeft)
        && Objects.equals(font, other.font)
        && Objects.equals(fontSizePt, other.fontSizePt)
        && Objects.equals(lang, other.lang)
        && Objects.equals(header, other.header)
        && Objects.equals(footer, other.footer)
        && Objects.equals(pageNumbering, other.pageNumbering);
  }

  @Override
  public int hashCode() {
    return Objects.hash(
        title,
        authors,
        description,
        keywords,
        paper,
        paperWidthPt,
        paperHeightPt,
        landscape,
        marginTop,
        marginRight,
        marginBottom,
        marginLeft,
        font,
        fontSizePt,
        lang,
        header,
        footer,
        pageNumbering);
  }

  @Override
  public String toString() {
    return "DocumentStyle[title="
        + title
        + ", paper="
        + paper
        + ", landscape="
        + landscape
        + ", font="
        + font
        + ", fontSizePt="
        + fontSizePt
        + "]";
  }
}
