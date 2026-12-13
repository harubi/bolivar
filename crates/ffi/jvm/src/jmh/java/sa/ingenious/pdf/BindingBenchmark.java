package sa.ingenious.pdf;

import java.nio.file.Path;
import java.util.concurrent.TimeUnit;
import org.openjdk.jmh.annotations.Benchmark;
import org.openjdk.jmh.annotations.BenchmarkMode;
import org.openjdk.jmh.annotations.Fork;
import org.openjdk.jmh.annotations.Measurement;
import org.openjdk.jmh.annotations.Mode;
import org.openjdk.jmh.annotations.OutputTimeUnit;
import org.openjdk.jmh.annotations.Scope;
import org.openjdk.jmh.annotations.Setup;
import org.openjdk.jmh.annotations.State;
import org.openjdk.jmh.annotations.TearDown;
import org.openjdk.jmh.annotations.Warmup;
import org.openjdk.jmh.infra.Blackhole;

/**
 * The binding's cost on the committed 50-page fixture (read) and Typst compilation (write). Run
 * with {@code ./gradlew jmh}; add {@code -prof gc} through {@code jmh.profilers} for allocation
 * rates.
 */
@State(Scope.Benchmark)
@BenchmarkMode(Mode.AverageTime)
@OutputTimeUnit(TimeUnit.MILLISECONDS)
@Warmup(iterations = 3, time = 2)
@Measurement(iterations = 5, time = 2)
@Fork(2)
public class BindingBenchmark {
  private Path fixturePath;
  private Document document;
  private Compiler compiler;
  private Source typstSource;

  @Setup
  public void open() {
    String repo = System.getProperty("bolivar.test.repo", "../../..");
    fixturePath = Path.of(repo, "crates/core/tests/fixtures/nonfree/i1040nr.pdf");
    document = Document.open(fixturePath);
    compiler = Compiler.create();
    typstSource = Source.typst("= Benchmark Report\n\nCompiled by Bolivar Typst.\n");
  }

  @TearDown
  public void close() {
    if (document != null) {
      document.close();
    }
    if (compiler != null) {
      compiler.close();
    }
  }

  @Benchmark
  public String coldOpenAndText() {
    try (var doc = Document.open(fixturePath)) {
      return doc.text();
    }
  }

  @Benchmark
  public String text() {
    return document.text();
  }

  @Benchmark
  public void layout(Blackhole sink) {
    try (var pages = document.pages()) {
      pages.forEachRemaining(sink::consume);
    }
  }

  @Benchmark
  public void layoutGlyphs(Blackhole sink) {
    try (var pages = document.pages()) {
      while (pages.hasNext()) {
        TextPage page = pages.next();
        int n = page.glyphCount();
        for (int i = 0; i < n; i++) {
          sink.consume(page.glyphX0(i));
        }
      }
    }
  }

  @Benchmark
  public void raw(Blackhole sink) {
    try (var pages = document.rawPages()) {
      pages.forEachRemaining(sink::consume);
    }
  }

  @Benchmark
  public void tables(Blackhole sink) {
    try (var tables = document.tables()) {
      tables.forEachRemaining(sink::consume);
    }
  }

  @Benchmark
  public CompileResult typstCompile() {
    return compiler.compile(typstSource);
  }
}
