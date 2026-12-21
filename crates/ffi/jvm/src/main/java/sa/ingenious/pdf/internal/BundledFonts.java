package sa.ingenious.pdf.internal;

import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.lang.foreign.MemorySegment;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import org.jspecify.annotations.Nullable;

/**
 * The Typst fallback fonts packaged once in {@code /fonts/} of this jar, as one native font pack.
 * Not part of the public API.
 *
 * <p>The pack is made on the first compile, not when the library loads, so code that only reads
 * PDFs never touches the fonts. The fonts are written once to the same verified cache as the native
 * library; the pack keeps their metadata and holds each file open, and Rust reads a face when a
 * document first uses it. A temp-folder cleaner that deletes the files later does not affect the
 * pack: the open handles keep them readable (POSIX) or undeletable (Windows). The pack lives as
 * long as the process: it is the root font context that every {@code Compiler} shares.
 */
public final class BundledFonts {
  private static final String DIR = "/fonts/";
  private static final String MANIFEST = DIR + "manifest.txt";
  private static final System.Logger LOG = System.getLogger("sa.ingenious.bolivar");
  private static final Object LOCK = new Object();
  private static volatile @Nullable MemorySegment pack;

  private BundledFonts() {}

  /** One manifest line: a font file name, with the SHA-256 the build recorded, if any. */
  record Entry(@Nullable String sha256, String name) {}

  /**
   * The native font pack of the bundled fonts, made on first use; {@link MemorySegment#NULL} when
   * the jar has no fonts. A failure is not remembered: the next call tries again.
   */
  public static MemorySegment pack() {
    MemorySegment made = pack;
    if (made != null) {
      return made;
    }
    synchronized (LOCK) {
      made = pack;
      if (made == null) {
        List<Path> files = extractAll();
        made = files.isEmpty() ? MemorySegment.NULL : CreateNative.fontPackNew(files);
        pack = made;
      }
      return made;
    }
  }

  private static List<Path> extractAll() {
    String manifest;
    try (InputStream stream = BundledFonts.class.getResourceAsStream(MANIFEST)) {
      if (stream == null) {
        LOG.log(
            System.Logger.Level.WARNING,
            "No bundled Typst fonts found at {0}; falling back to system fonts",
            MANIFEST);
        return List.of();
      }
      manifest = new String(stream.readAllBytes(), StandardCharsets.UTF_8);
    } catch (IOException error) {
      throw new UncheckedIOException("Cannot read the bundled Typst font manifest", error);
    }
    List<Path> files = new ArrayList<>();
    for (Entry entry : parseManifest(manifest)) {
      try {
        files.add(NativeLoader.extractResource(DIR + entry.name(), entry.sha256(), entry.name()));
      } catch (IOException error) {
        throw new UncheckedIOException("Cannot extract bundled font " + entry.name(), error);
      }
    }
    return files;
  }

  /**
   * Parse the manifest: one font per line, as {@code <sha256> <name>} (sha256sum's form) or a bare
   * {@code <name>}; blank lines and {@code #} comments are skipped.
   *
   * @throws IllegalStateException when a name is not a plain file name
   */
  static List<Entry> parseManifest(String text) {
    List<Entry> entries = new ArrayList<>();
    for (String line : text.lines().map(String::strip).toList()) {
      if (line.isEmpty() || line.startsWith("#")) {
        continue;
      }
      int gap = line.indexOf(' ');
      String first = gap < 0 ? line : line.substring(0, gap).toLowerCase(Locale.ROOT);
      String hash = null;
      String name = line;
      if (gap > 0 && NativeLoader.isSha256(first)) {
        hash = first;
        String rest = line.substring(gap).strip();
        // sha256sum marks binary mode with '*' before the name.
        name = rest.startsWith("*") ? rest.substring(1) : rest;
      }
      if (name.isEmpty() || name.contains("/") || name.contains("\\") || name.startsWith(".")) {
        throw new IllegalStateException("Bad bundled font name in " + MANIFEST + ": " + name);
      }
      entries.add(new Entry(hash, name));
    }
    return entries;
  }
}
