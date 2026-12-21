package sa.ingenious.pdf.internal;

import static java.lang.foreign.ValueLayout.ADDRESS;
import static java.lang.foreign.ValueLayout.JAVA_BYTE;
import static java.lang.foreign.ValueLayout.JAVA_INT;
import static java.lang.foreign.ValueLayout.JAVA_LONG;

import java.lang.foreign.Arena;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.function.Function;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.Diagnostic;
import sa.ingenious.pdf.PdfException;

/**
 * Typst PDF creation FFM downcalls (5 C functions: font pack, compiler, unified compile). Not part
 * of the public API.
 *
 * <p>Method handles live in a lazy holder class so read-only workloads never bind creation symbols.
 */
@SuppressWarnings("restricted") // Restricted FFM calls are confined to this package.
public final class CreateNative {
  private CreateNative() {}

  public static final int KIND_TYPST = Contract.CompileKind.TYPST.code();
  public static final int KIND_TYPST_FILE = Contract.CompileKind.TYPST_FILE.code();
  public static final int KIND_MARKDOWN = Contract.CompileKind.MARKDOWN.code();
  public static final int KIND_HTML = Contract.CompileKind.HTML.code();

  private static final long BLOB_SIZE = Contract.NAMED_BLOB.byteSize();
  private static final long BLOB_NAME = Contract.offset(Contract.NAMED_BLOB, "name");
  private static final long BLOB_NAME_LEN = Contract.offset(Contract.NAMED_BLOB, "name_len");
  private static final long BLOB_DATA = Contract.offset(Contract.NAMED_BLOB, "data");
  private static final long BLOB_DATA_LEN = Contract.offset(Contract.NAMED_BLOB, "data_len");

  private static final class Lib {
    private Lib() {}

    static MethodHandle bind(String name, @Nullable MemoryLayout result, MemoryLayout... args) {
      return Native.bind(NativeLoader.lookup(), name, result, args);
    }

    static final MethodHandle FONT_PACK_NEW =
        bind("bolivar_font_pack_new", JAVA_INT, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS);
    static final MethodHandle FONT_PACK_FREE = bind("bolivar_font_pack_free", null, ADDRESS);
    static final MethodHandle COMPILER_NEW =
        bind(
            "bolivar_compiler_new",
            JAVA_INT,
            ADDRESS,
            JAVA_LONG,
            ADDRESS,
            JAVA_LONG,
            ADDRESS,
            ADDRESS,
            ADDRESS);
    static final MethodHandle COMPILER_FREE = bind("bolivar_compiler_free", null, ADDRESS);
    static final MethodHandle COMPILE =
        bind(
            "bolivar_compile",
            JAVA_INT,
            ADDRESS,
            JAVA_INT,
            ADDRESS,
            JAVA_LONG,
            ADDRESS,
            JAVA_LONG,
            ADDRESS,
            JAVA_LONG,
            ADDRESS,
            ADDRESS);
  }

  /**
   * Index font files into a native font pack, which holds each file open so a later temp-dir clean
   * cannot disrupt it.
   */
  public static MemorySegment fontPackNew(List<Path> files) {
    JsonWriter json = new JsonWriter().beginArray();
    for (Path file : files) {
      json.string(file.toString());
    }
    byte[] payload = json.endArray().toUtf8Bytes();
    try (var arena = Arena.ofConfined()) {
      MemorySegment seg = bytesSeg(arena, payload);
      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame),
          e -> (int) Lib.FONT_PACK_NEW.invokeExact(seg, (long) payload.length, out, e));
      return out.get(ADDRESS, 0);
    }
  }

  /** Free a native font pack handle. */
  public static void fontPackFree(MemorySegment pack) {
    Native.run(() -> {
      Lib.FONT_PACK_FREE.invokeExact(pack);
    });
  }

  /**
   * Create a native reusable compiler handle. {@code configJson} may be null for defaults; {@code
   * fallbackPack} may be {@link MemorySegment#NULL}.
   */
  public static MemorySegment compilerNew(
      byte @Nullable [] configJson, List<byte[]> fontBytes, MemorySegment fallbackPack) {
    try (var arena = Arena.ofConfined()) {
      MemorySegment cfgSeg = bytesSeg(arena, configJson);
      long cfgLen = configJson == null ? 0L : configJson.length;
      MemorySegment blobs = packUnnamedBlobs(arena, fontBytes);
      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame),
          e ->
              (int)
                  Lib.COMPILER_NEW.invokeExact(
                      cfgSeg, cfgLen, blobs, (long) fontBytes.size(), fallbackPack, out, e));
      return out.get(ADDRESS, 0);
    }
  }

  /** Free a native compiler handle. */
  public static void compilerFree(MemorySegment compiler) {
    Native.run(() -> {
      Lib.COMPILER_FREE.invokeExact(compiler);
    });
  }

  /**
   * Compile a source payload with the hybrid ABI: raw UTF-8 {@code sourceUtf8}, optional UTF-8
   * {@code optionsJson} (null for defaults), and raw virtual {@code files} blobs.
   */
  public static Columns compile(
      MemorySegment compiler,
      int kind,
      String sourceKindLabel,
      byte[] sourceUtf8,
      byte @Nullable [] optionsJson,
      @Nullable Map<String, byte[]> files,
      Function<Columns, List<Diagnostic>> diagDecoder) {
    var event = Events.compile();
    long pages = 0;
    long pdfBytes = 0;
    try (var arena = Arena.ofConfined()) {
      MemorySegment srcSeg = bytesSeg(arena, sourceUtf8);
      MemorySegment optSeg = bytesSeg(arena, optionsJson);
      long optLen = optionsJson == null ? 0L : optionsJson.length;
      MemorySegment filesSeg = packNamedBlobs(arena, files);
      long filesLen = files == null ? 0L : files.size();

      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      var err = Native.errorOut(frame);
      int status;
      try {
        status =
            (int)
                Lib.COMPILE.invokeExact(
                    compiler,
                    kind,
                    srcSeg,
                    (long) sourceUtf8.length,
                    optSeg,
                    optLen,
                    filesSeg,
                    filesLen,
                    out,
                    err);
      } catch (Throwable error) {
        throw Native.rethrow(error);
      }
      if (status != 0) {
        MemorySegment diagBatch = out.get(ADDRESS, 0);
        boolean batchConsumed = false;
        try {
          if (status == Contract.Status.COMPILE_ERROR.code()) {
            String message;
            try {
              message =
                  Native.utf16(
                      err.get(ADDRESS, Native.ERR_MESSAGE),
                      err.get(JAVA_LONG, Native.ERR_MESSAGE_LEN));
            } finally {
              Native.errorFree(err);
            }
            List<Diagnostic> diags = List.of();
            if (diagBatch.address() != 0) {
              batchConsumed = true;
              diags = diagDecoder.apply(Columns.readAndFree(diagBatch, Schema.Kind.COMPILE));
            }
            throw new PdfException.CompileError(
                message == null || message.isEmpty() ? "Typst compilation failed" : message, diags);
          }
          throw Native.failure(status, err);
        } finally {
          if (!batchConsumed && diagBatch.address() != 0) {
            Native.batchFree(diagBatch);
          }
        }
      }
      Columns columns = Columns.readAndFree(out.get(ADDRESS, 0), Schema.Kind.COMPILE);
      pages = columns.integer(Schema.Compile.IntSlot.PageCount);
      pdfBytes = columns.u8(Schema.Compile.Col.Pdf).length;
      return columns;
    } finally {
      event.end(sourceKindLabel, pages, pdfBytes);
    }
  }

  private static MemorySegment bytesSeg(Arena arena, byte @Nullable [] bytes) {
    return bytes == null || bytes.length == 0
        ? MemorySegment.NULL
        : arena.allocateFrom(JAVA_BYTE, bytes);
  }

  private static MemorySegment packUnnamedBlobs(Arena arena, List<byte[]> items) {
    if (items.isEmpty()) {
      return MemorySegment.NULL;
    }
    MemorySegment blobs = arena.allocate(Contract.NAMED_BLOB, items.size());
    for (int i = 0; i < items.size(); i++) {
      long base = i * BLOB_SIZE;
      byte[] data = items.get(i);
      blobs.set(ADDRESS, base + BLOB_NAME, MemorySegment.NULL);
      blobs.set(JAVA_LONG, base + BLOB_NAME_LEN, 0L);
      blobs.set(ADDRESS, base + BLOB_DATA, bytesSeg(arena, data));
      blobs.set(JAVA_LONG, base + BLOB_DATA_LEN, data.length);
    }
    return blobs;
  }

  private static MemorySegment packNamedBlobs(Arena arena, @Nullable Map<String, byte[]> files) {
    if (files == null || files.isEmpty()) {
      return MemorySegment.NULL;
    }
    MemorySegment blobs = arena.allocate(Contract.NAMED_BLOB, files.size());
    int i = 0;
    for (var entry : files.entrySet()) {
      long base = i * BLOB_SIZE;
      byte[] name = entry.getKey().getBytes(StandardCharsets.UTF_8);
      byte[] data = entry.getValue();
      blobs.set(ADDRESS, base + BLOB_NAME, bytesSeg(arena, name));
      blobs.set(JAVA_LONG, base + BLOB_NAME_LEN, name.length);
      blobs.set(ADDRESS, base + BLOB_DATA, bytesSeg(arena, data));
      blobs.set(JAVA_LONG, base + BLOB_DATA_LEN, data.length);
      i++;
    }
    return blobs;
  }
}
