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
import org.jspecify.annotations.Nullable;

/**
 * Read-side FFM downcalls (documents, buffers, cursors). Not part of the public API.
 *
 * <p>Method handles live in a lazy holder class so the JIT treats them as constants and
 * creation-only workloads never bind read symbols.
 */
@SuppressWarnings("restricted") // Restricted FFM calls are confined to this package.
public final class ReadNative {
  private ReadNative() {}

  private static final class Lib {
    private Lib() {}

    static MethodHandle bind(String name, @Nullable MemoryLayout result, MemoryLayout... args) {
      return Native.bind(NativeLoader.lookup(), name, result, args);
    }

    static final MethodHandle OPEN_PATH =
        bind("bolivar_open_path", JAVA_INT, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle BUFFER_ALLOC =
        bind("bolivar_buffer_alloc", JAVA_INT, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle BUFFER_GROW =
        bind("bolivar_buffer_grow", JAVA_INT, ADDRESS, JAVA_LONG, JAVA_LONG, ADDRESS, ADDRESS);
    static final MethodHandle OPEN_BUFFER =
        bind("bolivar_open_buffer", JAVA_INT, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle BUFFER_FREE = bind("bolivar_buffer_free", null, ADDRESS);
    static final MethodHandle DOCUMENT_FREE = bind("bolivar_document_free", null, ADDRESS);
    static final MethodHandle DOCUMENT_TEXT =
        bind("bolivar_document_text", JAVA_INT, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle DOCUMENT_METADATA =
        bind("bolivar_document_metadata", JAVA_INT, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle DOCUMENT_RAW_PAGE =
        bind("bolivar_document_raw_page", JAVA_INT, ADDRESS, JAVA_LONG, ADDRESS, ADDRESS);
    static final MethodHandle DOCUMENT_COUNTS =
        bind("bolivar_document_counts", JAVA_INT, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle CURSOR_OPEN =
        bind(
            "bolivar_cursor_open", JAVA_INT, ADDRESS, JAVA_INT, ADDRESS, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle CURSOR_NEXT =
        bind("bolivar_cursor_next", JAVA_INT, ADDRESS, ADDRESS, ADDRESS);
    static final MethodHandle CURSOR_CANCEL = bind("bolivar_cursor_cancel", null, ADDRESS);
    static final MethodHandle CURSOR_FREE = bind("bolivar_cursor_free", null, ADDRESS);
  }

  /** A Rust-owned buffer and where to write into it. */
  public record Buffer(MemorySegment handle, MemorySegment data) {}

  /** Open a file by path. */
  public static MemorySegment openPath(String path, MemorySegment options) {
    var event = Events.open();
    try (var arena = Arena.ofConfined()) {
      byte[] bytes = path.getBytes(StandardCharsets.UTF_8);
      var pathSegment = arena.allocateFrom(JAVA_BYTE, bytes);
      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame),
          e -> (int) Lib.OPEN_PATH.invokeExact(pathSegment, (long) bytes.length, options, out, e));
      return out.get(ADDRESS, 0);
    } finally {
      event.end("path", 0);
    }
  }

  /** Allocate a buffer of at least {@code capacity} bytes. */
  public static Buffer bufferAlloc(long capacity) {
    try (var arena = Arena.ofConfined()) {
      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      var data = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame), e -> (int) Lib.BUFFER_ALLOC.invokeExact(capacity, out, data, e));
      return new Buffer(out.get(ADDRESS, 0), data.get(ADDRESS, 0).reinterpret(capacity));
    }
  }

  /** Grow a buffer whose first {@code filled} bytes are written; the data may move. */
  public static Buffer bufferGrow(MemorySegment buffer, long filled, long capacity) {
    try (var arena = Arena.ofConfined()) {
      var frame = Native.frame(arena);
      var data = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame),
          e -> (int) Lib.BUFFER_GROW.invokeExact(buffer, filled, capacity, data, e));
      return new Buffer(buffer, data.get(ADDRESS, 0).reinterpret(capacity));
    }
  }

  /** Open a buffer's first {@code filled} bytes. Consumes the buffer, even on failure. */
  public static MemorySegment openBuffer(MemorySegment buffer, long filled, MemorySegment options) {
    var event = Events.open();
    try (var arena = Arena.ofConfined()) {
      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame),
          e -> (int) Lib.OPEN_BUFFER.invokeExact(buffer, filled, options, out, e));
      return out.get(ADDRESS, 0);
    } finally {
      event.end("buffer", filled);
    }
  }

  /** Free a buffer that was never opened. */
  public static void bufferFree(MemorySegment buffer) {
    Native.run(() -> {
      Lib.BUFFER_FREE.invokeExact(buffer);
    });
  }

  /** Free a document. */
  public static void documentFree(MemorySegment document) {
    Native.run(() -> {
      Lib.DOCUMENT_FREE.invokeExact(document);
    });
  }

  /** The whole document's text, as a text batch. */
  public static Columns documentText(MemorySegment document) {
    return Native.batch(
        Schema.Kind.TEXT, (out, e) -> (int) Lib.DOCUMENT_TEXT.invokeExact(document, out, e));
  }

  /** The document's metadata, as a metadata batch. */
  public static Columns documentMetadata(MemorySegment document) {
    return Native.batch(
        Schema.Kind.METADATA,
        (out, e) -> (int) Lib.DOCUMENT_METADATA.invokeExact(document, out, e));
  }

  /** One 1-based page, as a raw batch. */
  public static Columns documentRawPage(MemorySegment document, long pageNumber) {
    return Native.batch(
        Schema.Kind.RAW,
        (out, e) -> (int) Lib.DOCUMENT_RAW_PAGE.invokeExact(document, pageNumber, out, e));
  }

  /** The declared page count and the number of pages the options select. */
  public static long[] documentCounts(MemorySegment document) {
    try (var arena = Arena.ofConfined()) {
      var frame = Native.frame(arena);
      var declared = frame.allocate(JAVA_LONG);
      var selected = frame.allocate(JAVA_LONG);
      Native.call(
          Native.errorOut(frame),
          e -> (int) Lib.DOCUMENT_COUNTS.invokeExact(document, declared, selected, e));
      return new long[] {declared.get(JAVA_LONG, 0), selected.get(JAVA_LONG, 0)};
    }
  }

  /**
   * Open a cursor of {@code kind} over a document. {@code tableOptions} and {@code cursorOptions}
   * may each be {@code NULL} for the defaults.
   */
  public static MemorySegment cursorOpen(
      MemorySegment document,
      Schema.Kind kind,
      MemorySegment tableOptions,
      MemorySegment cursorOptions) {
    int number = kind.number();
    try (var arena = Arena.ofConfined()) {
      var frame = Native.frame(arena);
      var out = frame.allocate(ADDRESS);
      Native.call(
          Native.errorOut(frame),
          e ->
              (int)
                  Lib.CURSOR_OPEN.invokeExact(
                      document, number, tableOptions, cursorOptions, out, e));
      return out.get(ADDRESS, 0);
    }
  }

  /** The next batch of a cursor, or null at its end. One call at a time per scratch. */
  public static @Nullable Columns cursorNext(
      MemorySegment cursor, Native.Scratch scratch, Schema.Kind kind) {
    var event = Events.batch();
    MemorySegment out = scratch.out();
    Native.call(scratch.err(), e -> (int) Lib.CURSOR_NEXT.invokeExact(cursor, out, e));
    return out.get(ADDRESS, 0).address() == 0 ? null : Native.readBatch(event, out, kind);
  }

  /** Ask a cursor to stop. Safe beside a running {@link #cursorNext}. */
  public static void cursorCancel(MemorySegment cursor) {
    Native.run(() -> {
      Lib.CURSOR_CANCEL.invokeExact(cursor);
    });
  }

  /** Free a cursor. */
  public static void cursorFree(MemorySegment cursor) {
    Native.run(() -> {
      Lib.CURSOR_FREE.invokeExact(cursor);
    });
  }
}
