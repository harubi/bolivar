package sa.ingenious.pdf;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import sa.ingenious.pdf.internal.Native;

class CompilerTest {
  /**
   * Static compiles share a default compiler and the bundled font pack, both made on the first
   * compile and kept for the process. Make them before any test counts live handles.
   */
  @BeforeAll
  static void makeSharedCompilerState() {
    Compiler.render(Source.typst("= Warm up"));
  }

  @Test
  void customFontBuildersWorkWithoutLeaking() {
    long before = Native.liveHandles();
    try (var bundledOnly = Compiler.builder().systemFonts(false).build()) {
      var res = bundledOnly.compile(Source.typst("= Bundled only"));
      try (var doc = res.open()) {
        assertTrue(doc.text().contains("Bundled only"));
      }
    }

    // No bundled and no system fonts: nothing to set text in, but the compile still runs.
    try (var noFonts = Compiler.builder().systemFonts(false).embeddedFonts(false).build()) {
      assertEquals(1, noFonts.compile(Source.typst("= None")).pageCount());
    }
    assertEquals(before, Native.liveHandles());
  }

  @Test
  void compileTypstWithInputsAndVirtualFilesRoundTripsThroughOpenAndWriteTo(@TempDir Path tempDir)
      throws Exception {
    long before = Native.liveHandles();
    var opts =
        CompileOptions.defaults()
            .withInput("who", "Java 25")
            .withFile("data.json", "{\"items\":[\"Alpha\",\"Beta\"]}")
            .withCreator("bolivar-jvm-test");
    var source =
        Source.typst(
            """
            #let d = json("data.json")
            = Hello #sys.inputs.who
            #for x in d.items [ - #x \\ ]
            """);

    CompileResult result = Compiler.render(source, opts);
    assertEquals(1, result.pageCount());
    assertTrue(result.pdf().length > 100);

    try (var doc = result.open()) {
      assertTrue(doc.metadata().tagged());
      String text = doc.text();
      assertTrue(text.contains("Hello Java 25"), text);
      assertTrue(text.contains("Alpha"), text);
      assertTrue(text.contains("Beta"), text);
    }

    Path outFile = tempDir.resolve("out.pdf");
    result.writeTo(outFile);
    assertArrayEquals(result.pdf(), Files.readAllBytes(outFile));
    assertEquals(before, Native.liveHandles());
  }

  @Test
  void reusableCompilerHandlesMarkdownHtmlFileAndStandards(@TempDir Path tempDir) throws Exception {
    long before = Native.liveHandles();
    try (var compiler = Compiler.create()) {
      // Markdown with rich DocumentStyle
      var mdStyle =
          DocumentStyle.defaults()
              .withTitle("MD Doc")
              .withAuthor("Alice")
              .withAuthor("Bob")
              .withPaper("us-letter")
              .withMargin("18mm", "15mm", "18mm", "15mm")
              .withFontSizePt(10.5);
      CompileResult md =
          compiler.compile(
              Source.markdown("# Java Markdown\n\n| A | B |\n|---|---|\n| 1 | 2 |\n", mdStyle));
      assertEquals(1, md.pageCount());
      try (var doc = md.open()) {
        assertTrue(doc.text().contains("Java Markdown"));
        assertEquals("MD Doc", doc.metadata().title());
      }

      // HTML with custom paper size
      var htmlStyle = DocumentStyle.defaults().withPaperSizePt(420.0, 595.0);
      CompileResult html =
          compiler.compile(Source.html("<h1>Java HTML</h1><p>Paragraph</p>", htmlStyle));
      assertTrue(Document.extractText(html.pdf()).contains("Java HTML"));

      // Deterministic PDF/A-2b + page range
      var typFile = tempDir.resolve("report.typ");
      Files.writeString(
          typFile,
          "#set document(title: \"Determinism\")\n#set text(lang: \"en\")\n= One\n#pagebreak()\n= Two\n");
      var detOpts =
          CompileOptions.defaults()
              .withStandards(PdfStandard.A_2B)
              .withCreationTimestamp(1_700_000_000L)
              .withIdent("java-stable");
      byte[] pdf1 = compiler.compile(Source.file(typFile), detOpts).pdf();
      byte[] pdf2 = compiler.compile(Source.file(typFile), detOpts).pdf();
      assertArrayEquals(pdf1, pdf2);

      var p2Opts = CompileOptions.defaults().withPageRanges("2");
      try (var page = compiler.compile(Source.file(typFile), p2Opts).open()) {
        assertFalse(page.metadata().tagged());
        assertEquals(1, page.pageCount());
        String p2Text = page.text();
        assertTrue(p2Text.contains("Two"), p2Text);
        assertFalse(p2Text.contains("One"), p2Text);
      }
      var error =
          assertThrows(
              PdfException.InvalidArgument.class,
              () -> compiler.compile(Source.file(typFile), p2Opts.withTagged(true)));
      assertEquals("tagged", error.field());
    }
    assertEquals(before, Native.liveHandles());
  }

  @Test
  void compileErrorIsSealedPdfExceptionWithStructuredDiagnostics() {
    long before = Native.liveHandles();
    var ex =
        assertThrows(
            PdfException.CompileError.class,
            () -> Compiler.render(Source.typst("= Ok\n#let y = missing_symbol\n")));
    assertEquals(14, ex.code());
    assertFalse(ex.diagnostics().isEmpty());
    Diagnostic first = ex.diagnostics().getFirst();
    assertEquals(Diagnostic.Severity.ERROR, first.severity());
    assertEquals("main.typ", first.file());
    assertEquals(2, first.line());
    assertTrue(first.message().contains("unknown variable"), first.message());
    assertEquals(before, Native.liveHandles());
  }

  @Test
  void invalidOptionNamesField() {
    var bad = CompileOptions.defaults().withPageRanges("0");
    var ex =
        assertThrows(
            PdfException.InvalidArgument.class, () -> Compiler.render(Source.typst("= Hi"), bad));
    assertEquals("page_ranges", ex.field());
  }

  @Test
  void pdfStandardParseAcceptsEnumNamesHyphensAndCompactForms() {
    assertEquals(PdfStandard.PDF_1_7, PdfStandard.parse("PDF_1_7"));
    assertEquals(PdfStandard.PDF_1_7, PdfStandard.parse("pdf-1-7"));
    assertEquals(PdfStandard.PDF_1_7, PdfStandard.parse("1.7"));
    assertEquals(PdfStandard.PDF_2_0, PdfStandard.parse("v-2-0"));
    assertEquals(PdfStandard.A_2B, PdfStandard.parse("a2b"));
    assertEquals(PdfStandard.A_2B, PdfStandard.parse("A_2B"));
    assertEquals(PdfStandard.UA_1, PdfStandard.parse("ua1"));
  }

  @Test
  void valueTypesEnforceInvariantsContentEqualityAndDefensiveCopies() {
    assertThrows(
        IllegalArgumentException.class,
        () -> DocumentStyle.defaults().withPaperSizePt(-10.0, 200.0));
    assertThrows(
        IllegalArgumentException.class, () -> DocumentStyle.defaults().withFontSizePt(Double.NaN));

    // Switching between named and custom paper keeps them mutually exclusive.
    var custom = DocumentStyle.defaults().withPaper("a4").withPaperSizePt(300.0, 400.0);
    assertEquals(null, custom.paper());
    assertEquals(300.0, custom.paperWidthPt());
    var named = custom.withPaper("us-letter");
    assertEquals("us-letter", named.paper());
    assertEquals(null, named.paperWidthPt());

    // CompileOptions byte[] equality + defensive copy
    byte[] payload = "abc".getBytes(StandardCharsets.UTF_8);
    var co1 = CompileOptions.defaults().withFile("a.txt", payload);
    var co2 = CompileOptions.defaults().withFile("a.txt", "abc");
    assertEquals(co1, co2);
    assertEquals(co1.hashCode(), co2.hashCode());
    Map<String, byte[]> files = co1.files();
    assertTrue(files != null);
    files.get("a.txt")[0] = 'X';
    assertEquals('a', co1.files().get("a.txt")[0]);
  }

  @Test
  void compilerLifecycleConcurrencyAndPdfADefaultTimestamp() throws Exception {
    long before = Native.liveHandles();
    // PDF/A-2b succeeds without explicit creationTimestamp
    var pdfA =
        Compiler.render(
            Source.typst("#set document(title: \"Archive\")\n= Archived"),
            CompileOptions.defaults().withStandards(PdfStandard.A_2B));
    assertEquals(1, pdfA.pageCount());

    // Concurrent virtual threads sharing one Compiler
    Compiler closedRef;
    try (var compiler = Compiler.create()) {
      closedRef = compiler;
      try (var pool = Executors.newVirtualThreadPerTaskExecutor()) {
        List<Future<String>> futures = new ArrayList<>();
        for (int i = 0; i < 8; i++) {
          int idx = i;
          futures.add(
              pool.submit(() -> {
                var res = compiler.compile(Source.typst("= Thread " + idx));
                return Document.extractText(res.pdf());
              }));
        }
        for (int i = 0; i < 8; i++) {
          assertTrue(futures.get(i).get().contains("Thread " + i));
        }
      }
    }
    assertThrows(
        IllegalStateException.class, () -> closedRef.compile(Source.typst("= After close")));
    assertEquals(before, Native.liveHandles());
  }
}
