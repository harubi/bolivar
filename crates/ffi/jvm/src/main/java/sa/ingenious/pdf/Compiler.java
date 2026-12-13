package sa.ingenious.pdf;

import java.lang.foreign.MemorySegment;
import java.lang.ref.Reference;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.function.Function;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.internal.BundledFonts;
import sa.ingenious.pdf.internal.CreateNative;
import sa.ingenious.pdf.internal.JsonWriter;
import sa.ingenious.pdf.internal.Native;
import sa.ingenious.pdf.internal.NativeResource;

/**
 * Reusable, thread-safe Typst PDF compiler holding a cached font collection.
 *
 * <p>For one-off renders with default fonts, call the static {@link #render(Source)} or {@link
 * #render(Source, CompileOptions)} methods; they share a single lazily created default compiler.
 * For custom fonts or explicit resource lifecycle, build a compiler with {@link #create()} or
 * {@link #builder()} and close it in try-with-resources.
 */
public final class Compiler implements AutoCloseable {
  private static final Object DEFAULT_LOCK = new Object();
  private static volatile @Nullable Compiler defaultCompiler;

  private final NativeResource resource;

  private Compiler(MemorySegment handle) {
    this.resource = new NativeResource(this, handle, CreateNative::compilerFree);
  }

  /** Create a compiler with default font discovery (bundled JAR fonts + system fonts). */
  public static Compiler create() {
    return builder().build();
  }

  /** Start building a {@code Compiler} with custom font discovery or font files. */
  public static Builder builder() {
    return new Builder();
  }

  /** Render {@code source} using the shared default compiler and default options. */
  public static CompileResult render(Source source) {
    return render(source, CompileOptions.defaults());
  }

  /** Render {@code source} with {@code options} using the shared default compiler. */
  public static CompileResult render(Source source, @Nullable CompileOptions options) {
    Objects.requireNonNull(source, "source");
    return defaultCompiler().compile(source, options);
  }

  /** Compile {@code source} using this compiler's cached fonts and default options. */
  public CompileResult compile(Source source) {
    return compile(source, CompileOptions.defaults());
  }

  /** Compile {@code source} with {@code options} using this compiler's cached fonts. */
  public CompileResult compile(Source source, @Nullable CompileOptions options) {
    Objects.requireNonNull(source, "source");
    CompileOptions effective = options == null ? CompileOptions.defaults() : options;
    return switch (source) {
      case Source.Typst t ->
          runCompile(CreateNative.KIND_TYPST, "typst", t.source(), null, effective);
      case Source.TypstFile f ->
          runCompile(CreateNative.KIND_TYPST_FILE, "file", f.path().toString(), null, effective);
      case Source.Markdown m ->
          runCompile(CreateNative.KIND_MARKDOWN, "markdown", m.source(), m.style(), effective);
      case Source.Html h ->
          runCompile(CreateNative.KIND_HTML, "html", h.source(), h.style(), effective);
    };
  }

  private CompileResult runCompile(
      int kind,
      String kindLabel,
      String payload,
      @Nullable DocumentStyle style,
      CompileOptions options) {
    byte[] sourceUtf8 = payload.getBytes(StandardCharsets.UTF_8);
    byte @Nullable [] optionsJson = options.toJson(style);
    @Nullable Map<String, byte[]> files = options.rawFiles();
    return borrow(handle ->
        Decode.compileResult(
            CreateNative.compile(
                handle, kind, kindLabel, sourceUtf8, optionsJson, files, Decode::diagnostics)));
  }

  private <T> T borrow(Function<MemorySegment, T> fn) {
    long stamp = resource.acquire();
    if (stamp == 0) {
      throw new IllegalStateException("Compiler is closed");
    }
    try {
      return fn.apply(resource.handle());
    } finally {
      resource.release(stamp);
      Reference.reachabilityFence(this);
    }
  }

  @Override
  public void close() {
    try {
      resource.close();
    } finally {
      Reference.reachabilityFence(this);
    }
  }

  /**
   * The process-wide compiler with default fonts, made on first use and kept for the life of the
   * process. A failure is not remembered.
   */
  private static Compiler defaultCompiler() {
    Compiler made = defaultCompiler;
    if (made != null) {
      return made;
    }
    synchronized (DEFAULT_LOCK) {
      made = defaultCompiler;
      if (made == null) {
        made = create();
        defaultCompiler = made;
      }
      return made;
    }
  }

  /** Fluent builder configuring font discovery for a {@link Compiler}. */
  public static final class Builder {
    private @Nullable Boolean systemFonts;
    private @Nullable Boolean embeddedFonts;
    private final List<Path> fontPaths = new ArrayList<>();
    private final List<byte[]> fontBytes = new ArrayList<>();

    private Builder() {}

    /** Whether to discover fonts installed on the host system (default {@code true}). */
    public Builder systemFonts(boolean enabled) {
      this.systemFonts = enabled;
      return this;
    }

    /** Whether to load the bundled fallback fonts shipped with Bolivar (default {@code true}). */
    public Builder embeddedFonts(boolean enabled) {
      this.embeddedFonts = enabled;
      return this;
    }

    /** Add a font file or directory to search for fonts. */
    public Builder fontPath(Path path) {
      this.fontPaths.add(Objects.requireNonNull(path, "path"));
      return this;
    }

    /** Add font files or directories to search for fonts. */
    public Builder fontPaths(List<Path> paths) {
      Objects.requireNonNull(paths, "paths");
      for (Path p : paths) {
        this.fontPaths.add(Objects.requireNonNull(p, "path"));
      }
      return this;
    }

    /** Add an in-memory TTF/OTF/TTC font payload. */
    public Builder fontBytes(byte[] bytes) {
      this.fontBytes.add(Objects.requireNonNull(bytes, "bytes").clone());
      return this;
    }

    /** Add multiple in-memory TTF/OTF/TTC font payloads. */
    public Builder fontBytesList(List<byte[]> payloads) {
      Objects.requireNonNull(payloads, "payloads");
      for (byte[] b : payloads) {
        this.fontBytes.add(Objects.requireNonNull(b, "bytes").clone());
      }
      return this;
    }

    /** Build the native {@link Compiler}. */
    public Compiler build() {
      Native.ensureLoaded();
      MemorySegment pack =
          Boolean.FALSE.equals(embeddedFonts) ? MemorySegment.NULL : BundledFonts.pack();
      byte @Nullable [] configJson = buildConfigJson();
      MemorySegment handle = CreateNative.compilerNew(configJson, fontBytes, pack);
      try {
        return new Compiler(handle);
      } catch (RuntimeException | Error error) {
        CreateNative.compilerFree(handle);
        throw error;
      }
    }

    private byte @Nullable [] buildConfigJson() {
      if (systemFonts == null && embeddedFonts == null && fontPaths.isEmpty()) {
        return null;
      }
      JsonWriter w = new JsonWriter().beginObject();
      if (systemFonts != null) {
        w.field("system_fonts", systemFonts);
      }
      if (embeddedFonts != null) {
        w.field("embedded_fonts", embeddedFonts);
      }
      if (!fontPaths.isEmpty()) {
        w.key("font_paths").beginArray();
        for (Path path : fontPaths) {
          w.string(path.toString());
        }
        w.endArray();
      }
      return w.endObject().toUtf8Bytes();
    }
  }
}
