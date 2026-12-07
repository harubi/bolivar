package sa.ingenious.pdf.internal;

import static java.lang.foreign.ValueLayout.ADDRESS;
import static java.lang.foreign.ValueLayout.JAVA_BYTE;
import static java.lang.foreign.ValueLayout.JAVA_CHAR;
import static java.lang.foreign.ValueLayout.JAVA_INT;
import static java.lang.foreign.ValueLayout.JAVA_LONG;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SegmentAllocator;
import java.lang.foreign.SymbolLookup;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.PdfException;

/**
 * Shared FFM handshake, error decoding, and library metadata. Not part of the public API.
 *
 * <p>Read-side downcalls live in {@link ReadNative} and creation downcalls live in {@link
 * CreateNative}, each with its own lazy holder class so read-only workloads never bind creation
 * symbols and vice versa. {@link #ensureLoaded} verifies the ABI version, library version, batch
 * schemas, and hand-mirrored layouts before any holder is initialized.
 */
@SuppressWarnings("restricted") // Restricted FFM calls are confined to this package.
public final class Native {
  private Native() {}

  /** The ABI version this jar speaks; must equal {@code bolivar_abi_version()}. */
  public static final int ABI_VERSION = 5;

  static final long ERR_FIELD = Contract.offset(Contract.ERROR_OUT, "field");
  static final long ERR_FIELD_LEN = Contract.offset(Contract.ERROR_OUT, "field_len");
  static final long ERR_MESSAGE = Contract.offset(Contract.ERROR_OUT, "message");
  static final long ERR_MESSAGE_LEN = Contract.offset(Contract.ERROR_OUT, "message_len");

  /** Room for the out-slots and the {@code ErrorOut} of any one call. */
  private static final long FRAME_BYTES = 4 * ADDRESS.byteSize() + Contract.ERROR_OUT.byteSize();

  private static final class Lib {
    private Lib() {}

    static MethodHandle bind(String name, @Nullable MemoryLayout result, MemoryLayout... args) {
      return Native.bind(NativeLoader.lookup(), name, result, args);
    }

    static final MethodHandle VERSION = bind("bolivar_version", null, ADDRESS, ADDRESS);
    static final MethodHandle SCHEMA =
        bind("bolivar_schema", JAVA_INT, JAVA_INT, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle DESCRIBE =
        bind("bolivar_describe", JAVA_INT, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle LIVE_HANDLES = bind("bolivar_debug_live_handles", JAVA_LONG);
    static final MethodHandle ERROR_FREE = bind("bolivar_error_free", null, ADDRESS);
    static final MethodHandle BATCH_FREE = bind("bolivar_batch_free", null, ADDRESS);
  }

  static MethodHandle bind(
      SymbolLookup lookup, String name, @Nullable MemoryLayout result, MemoryLayout... args) {
    var symbol =
        lookup
            .find(name)
            .orElseThrow(() -> new UnsatisfiedLinkError("missing native symbol " + name));
    var descriptor =
        result == null ? FunctionDescriptor.ofVoid(args) : FunctionDescriptor.of(result, args);
    return Linker.nativeLinker().downcallHandle(symbol, descriptor);
  }

  private static volatile boolean verified;

  /**
   * Load the library and check that it matches this jar, once. Until that succeeds every call
   * retries and fails with the real cause, rather than a {@code NoClassDefFoundError}.
   */
  public static void ensureLoaded() {
    if (verified) {
      return;
    }
    synchronized (Native.class) {
      if (verified) {
        return;
      }
      // Check ABI and library version through one-off handles so a mismatched library never
      // initializes any holder class, whose symbols it may lack.
      SymbolLookup lookup = NativeLoader.lookup();
      int abi;
      try {
        abi = (int) bind(lookup, "bolivar_abi_version", JAVA_INT).invokeExact();
      } catch (Throwable error) {
        throw new IllegalStateException("Cannot read the Bolivar native ABI version", error);
      }
      if (abi != ABI_VERSION) {
        throw new IllegalStateException(
            "Bolivar native ABI " + abi + " does not match the jar's ABI " + ABI_VERSION);
      }
      String nativeVersion;
      try (var arena = Arena.ofConfined()) {
        var frame = frame(arena);
        var ptr = frame.allocate(ADDRESS);
        var len = frame.allocate(JAVA_LONG);
        bind(lookup, "bolivar_version", null, ADDRESS, ADDRESS).invokeExact(ptr, len);
        nativeVersion = utf8(ptr.get(ADDRESS, 0), len.get(JAVA_LONG, 0));
      } catch (Throwable error) {
        throw new IllegalStateException("Cannot read the Bolivar native version", error);
      }
      String jarVersion = NativeLoader.jarVersion();
      if (!nativeVersion.equals(jarVersion)) {
        throw new IllegalStateException(
            "Bolivar version mismatch: JVM " + jarVersion + ", native " + nativeVersion);
      }
      Schema.verify(Native::schema);
      Contract.verify(Native::describe);
      verified = true;
    }
  }

  // ---- shared FFM call helpers ------------------------------------------------------------

  /** A status-returning native call, given the {@code ErrorOut} to fill. */
  @FunctionalInterface
  interface Call {
    int invoke(MemorySegment err) throws Throwable;
  }

  /** A native call that returns nothing. */
  @FunctionalInterface
  interface VoidCall {
    void invoke() throws Throwable;
  }

  /** A status-returning call that writes one out-pointer, given that slot and the ErrorOut. */
  @FunctionalInterface
  interface OutCall {
    int invoke(MemorySegment out, MemorySegment err) throws Throwable;
  }

  /** A call that writes static UTF-8 text as a pointer and a length. */
  @FunctionalInterface
  interface TextCall {
    int invoke(Arena arena, MemorySegment ptr, MemorySegment len, MemorySegment err)
        throws Throwable;
  }

  /** Space for one call's out-slots and {@code ErrorOut}, carved from a confined arena. */
  static SegmentAllocator frame(Arena arena) {
    return SegmentAllocator.slicingAllocator(arena.allocate(FRAME_BYTES, 8));
  }

  static MemorySegment errorOut(SegmentAllocator allocator) {
    return allocator.allocate(Contract.ERROR_OUT);
  }

  /** Run a status-returning call and throw {@link PdfException} on failure. */
  static void call(MemorySegment err, Call call) {
    int status;
    try {
      status = call.invoke(err);
    } catch (Throwable error) {
      throw rethrow(error);
    }
    if (status != 0) {
      throw failure(status, err);
    }
  }

  /** Run a void native call. */
  static void run(VoidCall call) {
    try {
      call.invoke();
    } catch (Throwable error) {
      throw rethrow(error);
    }
  }

  /** {@code error} as an unchecked exception to throw: itself, or wrapped when checked. */
  static RuntimeException rethrow(Throwable error) {
    if (error instanceof Error fatal) {
      throw fatal;
    }
    return error instanceof RuntimeException unchecked
        ? unchecked
        : new IllegalStateException("native call failed", error);
  }

  /** Run a call that writes static UTF-8 text, and copy the text. */
  private static String text(TextCall call) {
    try (var arena = Arena.ofConfined()) {
      var frame = frame(arena);
      var ptr = frame.allocate(ADDRESS);
      var len = frame.allocate(JAVA_LONG);
      call(errorOut(frame), e -> call.invoke(arena, ptr, len, e));
      return utf8(ptr.get(ADDRESS, 0), len.get(JAVA_LONG, 0));
    }
  }

  /** Run a call that returns a batch of {@code kind}, recording an event, and read the batch. */
  static Columns batch(Schema.Kind kind, OutCall call) {
    var event = Events.batch();
    try (var arena = Arena.ofConfined()) {
      var frame = frame(arena);
      var out = frame.allocate(ADDRESS);
      call(errorOut(frame), e -> call.invoke(out, e));
      return readBatch(event, out, kind);
    }
  }

  /** Read and free the batch an out-slot holds, recording an event. */
  static Columns readBatch(Events.BatchSpan event, MemorySegment out, Schema.Kind kind) {
    Columns columns = Columns.readAndFree(out.get(ADDRESS, 0), kind);
    event.end(kind.name(), columns.elements());
    return columns;
  }

  static PdfException failure(int status, MemorySegment err) {
    try {
      String field = utf16(err.get(ADDRESS, ERR_FIELD), err.get(JAVA_LONG, ERR_FIELD_LEN));
      String message = utf16(err.get(ADDRESS, ERR_MESSAGE), err.get(JAVA_LONG, ERR_MESSAGE_LEN));
      return PdfException.of(status, message, field);
    } finally {
      errorFree(err);
    }
  }

  static void errorFree(MemorySegment err) {
    run(() -> {
      Lib.ERROR_FREE.invokeExact(err);
    });
  }

  static void batchFree(MemorySegment batch) {
    run(() -> {
      Lib.BATCH_FREE.invokeExact(batch);
    });
  }

  /** Copy {@code len} UTF-16 units at {@code ptr}; null for a null pointer. */
  static @Nullable String utf16(MemorySegment ptr, long len) {
    if (ptr.address() == 0) {
      return null;
    }
    return new String(ptr.reinterpret(Math.multiplyExact(len, 2L)).toArray(JAVA_CHAR));
  }

  /** Copy {@code len} UTF-8 bytes at {@code ptr}. */
  static String utf8(MemorySegment ptr, long len) {
    if (len == 0) {
      return "";
    }
    return new String(ptr.reinterpret(len).toArray(JAVA_BYTE), StandardCharsets.UTF_8);
  }

  /**
   * Per-cursor scratch: an out-slot and an {@code ErrorOut}, reused by every {@link
   * ReadNative#cursorNext} call of one cursor. Its arena is automatic: closing a shared arena per
   * cursor would cost a JVM-wide handshake, and calls may come from different threads.
   */
  public record Scratch(MemorySegment out, MemorySegment err) {
    private static final long SCRATCH_BYTES = ADDRESS.byteSize() + Contract.ERROR_OUT.byteSize();

    public static Scratch allocate() {
      var allocator = SegmentAllocator.slicingAllocator(Arena.ofAuto().allocate(SCRATCH_BYTES, 8));
      return new Scratch(allocator.allocate(ADDRESS), errorOut(allocator));
    }
  }

  // ---- library metadata & diagnostics -----------------------------------------------------

  /** The native library's version. */
  public static String version() {
    return text((arena, ptr, len, e) -> {
      Lib.VERSION.invokeExact(ptr, len);
      return 0;
    });
  }

  /** The native schema text of a batch kind. */
  public static String schema(int kind) {
    return text((arena, ptr, len, e) -> (int) Lib.SCHEMA.invokeExact(kind, ptr, len, e));
  }

  /** The native description of something this jar mirrors: a struct layout or named values. */
  public static String describe(String name) {
    byte[] bytes = name.getBytes(StandardCharsets.UTF_8);
    return text((arena, ptr, len, e) ->
        (int)
            Lib.DESCRIBE.invokeExact(
                arena.allocateFrom(JAVA_BYTE, bytes), (long) bytes.length, ptr, len, e));
  }

  /** Live native handles of every kind; for leak tests. */
  public static long liveHandles() {
    try {
      return (long) Lib.LIVE_HANDLES.invokeExact();
    } catch (Throwable error) {
      throw rethrow(error);
    }
  }
}
