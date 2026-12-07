package sa.ingenious.pdf;

import java.io.File;
import java.nio.file.Path;
import java.util.Objects;

/**
 * Input source for PDF compilation: raw Typst markup, a {@code .typ} file on disk, Markdown, or
 * semantic HTML.
 *
 * <p>Use the static factories ({@link #typst}, {@link #file}, {@link #markdown}, {@link #html}) and
 * pass the resulting source to {@link Compiler#render(Source)} or {@link Compiler#compile(Source)}.
 */
public sealed interface Source
    permits Source.Typst, Source.TypstFile, Source.Markdown, Source.Html {

  /** Inline Typst markup. */
  record Typst(String source) implements Source {
    public Typst {
      Objects.requireNonNull(source, "source");
    }
  }

  /** A {@code .typ} file on disk. */
  record TypstFile(Path path) implements Source {
    public TypstFile {
      Objects.requireNonNull(path, "path");
    }
  }

  /** CommonMark + GFM Markdown rendered with {@code style}. */
  record Markdown(String source, DocumentStyle style) implements Source {
    public Markdown {
      Objects.requireNonNull(source, "source");
      Objects.requireNonNull(style, "style");
    }
  }

  /** Semantic HTML rendered with {@code style}. */
  record Html(String source, DocumentStyle style) implements Source {
    public Html {
      Objects.requireNonNull(source, "source");
      Objects.requireNonNull(style, "style");
    }
  }

  /** Typst markup source. */
  static Source typst(String source) {
    return new Typst(source);
  }

  /** A {@code .typ} file on disk. */
  static Source file(Path path) {
    return new TypstFile(path);
  }

  /** A {@code .typ} file on disk. */
  static Source file(String path) {
    return new TypstFile(Path.of(Objects.requireNonNull(path, "path")));
  }

  /** A {@code .typ} file on disk. */
  static Source file(File file) {
    return new TypstFile(Objects.requireNonNull(file, "file").toPath());
  }

  /** Markdown source with default styling. */
  static Source markdown(String markdown) {
    return new Markdown(markdown, DocumentStyle.defaults());
  }

  /** Markdown source with explicit styling. */
  static Source markdown(String markdown, DocumentStyle style) {
    return new Markdown(markdown, style);
  }

  /** Semantic HTML source with default styling. */
  static Source html(String html) {
    return new Html(html, DocumentStyle.defaults());
  }

  /** Semantic HTML source with explicit styling. */
  static Source html(String html, DocumentStyle style) {
    return new Html(html, style);
  }
}
