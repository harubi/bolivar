package sa.ingenious.pdf.internal;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Locale;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class BundledFontsTest {
  private static final String HASH = "a".repeat(64);

  @Test
  void manifestLinesParseWithOrWithoutHashes() {
    var entries =
        BundledFonts.parseManifest(
            "# comment\n\n"
                + HASH
                + "  Regular.otf\n"
                + HASH.toUpperCase(Locale.ROOT)
                + " *Bold.otf\r\n"
                + "Bare Name.ttf\n");
    assertEquals(
        List.of(
            new BundledFonts.Entry(HASH, "Regular.otf"),
            new BundledFonts.Entry(HASH, "Bold.otf"),
            new BundledFonts.Entry(null, "Bare Name.ttf")),
        entries);
  }

  @Test
  void manifestNamesMustBePlainFileNames() {
    for (String bad : List.of("../evil.otf", "dir/font.otf", "dir\\font.otf", ".hidden")) {
      assertThrows(
          IllegalStateException.class, () -> BundledFonts.parseManifest(HASH + "  " + bad), bad);
    }
  }

  @Test
  void bundledFontsExtractOnlyWhenTheirHashMatches(@TempDir Path cache) throws Exception {
    String manifest;
    try (InputStream stream = BundledFonts.class.getResourceAsStream("/fonts/manifest.txt")) {
      assertTrue(stream != null, "the test classpath stages the bundled fonts");
      manifest = new String(stream.readAllBytes(), StandardCharsets.UTF_8);
    }
    var first = BundledFonts.parseManifest(manifest).getFirst();
    assertTrue(first.sha256() != null, "the staged manifest records hashes");
    String resource = "/fonts/" + first.name();

    String previous = System.getProperty(NativeLoader.CACHE_DIR_PROPERTY);
    System.setProperty(NativeLoader.CACHE_DIR_PROPERTY, cache.toString());
    try {
      Path extracted = NativeLoader.extractResource(resource, first.sha256(), first.name());
      assertEquals(first.sha256(), NativeLoader.sha256(extracted));
      // A verified cached copy is reused as is.
      long modified = Files.getLastModifiedTime(extracted).toMillis();
      assertEquals(extracted, NativeLoader.extractResource(resource, first.sha256(), first.name()));
      assertEquals(modified, Files.getLastModifiedTime(extracted).toMillis());

      assertThrows(
          IllegalStateException.class,
          () -> NativeLoader.extractResource(resource, HASH, first.name()));
      assertThrows(
          IllegalStateException.class,
          () -> NativeLoader.extractResource("/fonts/missing.otf", null, "missing.otf"));
      assertFalse(Files.exists(cache.resolve("missing.otf")));
    } finally {
      if (previous == null) {
        System.clearProperty(NativeLoader.CACHE_DIR_PROPERTY);
      } else {
        System.setProperty(NativeLoader.CACHE_DIR_PROPERTY, previous);
      }
    }
  }
}
