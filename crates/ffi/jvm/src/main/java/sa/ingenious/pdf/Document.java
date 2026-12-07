package sa.ingenious.pdf;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.ref.Reference;
import java.nio.channels.Channels;
import java.nio.channels.ReadableByteChannel;
import java.nio.file.Path;
import java.util.Objects;
import java.util.function.Function;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.internal.Native;
import sa.ingenious.pdf.internal.NativeLoader;
import sa.ingenious.pdf.internal.NativeResource;
import sa.ingenious.pdf.internal.ReadNative;
import sa.ingenious.pdf.internal.Schema;

/**
 * An open PDF document. Use it in try-with-resources; a document that is never closed is freed by a
 * {@link java.lang.ref.Cleaner}.
 *
 * <p>Calls may come from several threads at once. {@link #close()} waits for calls in progress.
 * Cursors keep working after their document closes; a file opened by path stays mapped (and locked,
 * on Windows) until they close too.
 *
 * <p>The JVM must allow native access: pass {@code --enable-native-access=ALL-UNNAMED}, or the
 * module name {@code sa.ingenious.bolivar} on the module path.
 */
public final class Document implements AutoCloseable {
  private static final long INITIAL_STREAM_BUFFER = 1 << 16;
  private static final long MAX_READ = 1 << 30;

  private final NativeResource resource;

  private Document(MemorySegment handle) {
    this.resource = new NativeResource(this, handle, ReadNative::documentFree);
  }

  // ---- opening ------------------------------------------------------------------------------

  /** Open a file by path. The file is memory-mapped: keep it unchanged while it is open. */
  public static Document open(String path) {
    return open(path, Options.DEFAULT);
  }

  /** Open a file by path. The file is memory-mapped: keep it unchanged while it is open. */
  public static Document open(String path, Options options) {
    Objects.requireNonNull(path, "path");
    Native.ensureLoaded();
    try (var arena = Arena.ofConfined()) {
      return wrapHandle(ReadNative.openPath(path, NativeStructs.options(options, arena)));
    }
  }

  public static Document open(Path path) {
    return open(path, Options.DEFAULT);
  }

  public static Document open(Path path, Options options) {
    Objects.requireNonNull(path, "path");
    return open(path.toString(), options);
  }

  public static Document open(File file) {
    return open(file, Options.DEFAULT);
  }

  public static Document open(File file, Options options) {
    Objects.requireNonNull(file, "file");
    return open(file.getPath(), options);
  }

  /** Open PDF bytes. They are copied once into native memory. */
  public static Document open(byte[] bytes) {
    return open(bytes, Options.DEFAULT);
  }

  public static Document open(byte[] bytes, Options options) {
    Objects.requireNonNull(bytes, "bytes");
    return openCopy(MemorySegment.ofArray(bytes), options);
  }

  /**
   * Open PDF bytes held in a memory segment. They are copied once, so the segment may be freed as
   * soon as this returns.
   */
  public static Document open(MemorySegment bytes) {
    return open(bytes, Options.DEFAULT);
  }

  /**
   * Open PDF bytes held in a memory segment. They are copied once, so the segment may be freed as
   * soon as this returns.
   */
  public static Document open(MemorySegment bytes, Options options) {
    Objects.requireNonNull(bytes, "bytes");
    return openCopy(bytes, options);
  }

  /** Read a stream to its end, straight into native memory, then close it. */
  public static Document open(InputStream stream) {
    return open(stream, Options.DEFAULT);
  }

  public static Document open(InputStream stream, Options options) {
    Objects.requireNonNull(stream, "stream");
    Native.ensureLoaded();
    try (var arena = Arena.ofConfined()) {
      // Built before the buffer, so a failure here cannot leak it.
      MemorySegment nativeOptions = NativeStructs.options(options, arena);
      return readStream(stream, nativeOptions);
    }
  }

  private static Document readStream(InputStream stream, MemorySegment nativeOptions) {
    ReadNative.Buffer buffer = ReadNative.bufferAlloc(INITIAL_STREAM_BUFFER);
    long filled = 0;
    boolean owned = true;
    try {
      try (stream;
          ReadableByteChannel channel = Channels.newChannel(stream)) {
        while (true) {
          if (filled == buffer.data().byteSize()) {
            buffer =
                ReadNative.bufferGrow(
                    buffer.handle(), filled, Math.multiplyExact(buffer.data().byteSize(), 2L));
          }
          // A ByteBuffer holds at most Integer.MAX_VALUE bytes, so read in bounded chunks.
          long room = Math.min(buffer.data().byteSize() - filled, MAX_READ);
          int read = channel.read(buffer.data().asSlice(filled, room).asByteBuffer());
          if (read < 0) {
            break;
          }
          filled += read;
        }
      } catch (IOException error) {
        throw new PdfException.IoError(String.valueOf(error.getMessage()), error);
      }
      owned = false;
      return wrapHandle(ReadNative.openBuffer(buffer.handle(), filled, nativeOptions));
    } finally {
      if (owned) {
        ReadNative.bufferFree(buffer.handle());
      }
    }
  }

  private static Document openCopy(MemorySegment bytes, Options options) {
    Native.ensureLoaded();
    try (var arena = Arena.ofConfined()) {
      // Built before the buffer, so a failure here cannot leak it.
      MemorySegment nativeOptions = NativeStructs.options(options, arena);
      long size = bytes.byteSize();
      ReadNative.Buffer buffer = ReadNative.bufferAlloc(Math.max(size, 1));
      try {
        MemorySegment.copy(bytes, 0, buffer.data(), 0, size);
      } catch (RuntimeException | Error error) {
        ReadNative.bufferFree(buffer.handle());
        throw error;
      }
      return wrapHandle(ReadNative.openBuffer(buffer.handle(), size, nativeOptions));
    }
  }

  private static Document wrapHandle(MemorySegment handle) {
    try {
      return new Document(handle);
    } catch (RuntimeException | Error error) {
      ReadNative.documentFree(handle);
      throw error;
    }
  }

  // ---- one-shot conveniences ----------------------------------------------------------------

  /** Open, extract the whole text, and close. */
  public static String extractText(String path) {
    return extractText(path, Options.DEFAULT);
  }

  public static String extractText(String path, Options options) {
    try (var document = open(path, options)) {
      return document.text();
    }
  }

  public static String extractText(Path path) {
    return extractText(path, Options.DEFAULT);
  }

  public static String extractText(Path path, Options options) {
    Objects.requireNonNull(path, "path");
    return extractText(path.toString(), options);
  }

  public static String extractText(File file) {
    return extractText(file, Options.DEFAULT);
  }

  public static String extractText(File file, Options options) {
    Objects.requireNonNull(file, "file");
    return extractText(file.getPath(), options);
  }

  public static String extractText(byte[] bytes) {
    return extractText(bytes, Options.DEFAULT);
  }

  public static String extractText(byte[] bytes, Options options) {
    try (var document = open(bytes, options)) {
      return document.text();
    }
  }

  public static String extractText(InputStream stream) {
    return extractText(stream, Options.DEFAULT);
  }

  public static String extractText(InputStream stream, Options options) {
    try (var document = open(stream, options)) {
      return document.text();
    }
  }

  /** The native library's version; equal to the jar's. */
  public static String version() {
    Native.ensureLoaded();
    return Native.version();
  }

  /** The version this jar was built as; does not load the native library. */
  public static String jarVersion() {
    return NativeLoader.jarVersion();
  }

  // ---- reads --------------------------------------------------------------------------------

  private <R> R read(Function<MemorySegment, R> call) {
    long stamp = resource.acquire();
    if (stamp == 0) {
      throw new IllegalStateException("The document is closed");
    }
    try {
      return call.apply(resource.handle());
    } finally {
      resource.release(stamp);
      Reference.reachabilityFence(this);
    }
  }

  /** Package-private for tests that need their own decoder. */
  <T> Cursor<T> cursor(
      Schema.Kind kind,
      @Nullable TableOptions tables,
      CursorOptions selection,
      Cursor.Decoder<T> decoder) {
    Objects.requireNonNull(selection, "selection");
    return read(handle -> {
      try (var arena = Arena.ofConfined()) {
        MemorySegment nativeTables =
            tables == null ? MemorySegment.NULL : NativeStructs.tableOptions(tables, arena);
        MemorySegment nativeSelection =
            NativeStructs.cursorOptions(withTableMaxPages(selection, tables), arena);
        MemorySegment cursor = ReadNative.cursorOpen(handle, kind, nativeTables, nativeSelection);
        try {
          return new Cursor<>(cursor, kind, decoder);
        } catch (RuntimeException | Error error) {
          // Not yet owned by a Cursor, so nothing else would free it.
          ReadNative.cursorFree(cursor);
          throw error;
        }
      }
    });
  }

  /**
   * {@code selection} with a table cursor's deprecated {@link TableOptions#maxPages()} folded in:
   * when both limits are set the smaller wins.
   */
  private static CursorOptions withTableMaxPages(
      CursorOptions selection, @Nullable TableOptions tables) {
    Integer tableMax = tables == null ? null : tables.maxPages();
    if (tableMax == null) {
      return selection;
    }
    Integer own = selection.maxPages();
    int max = own == null ? tableMax : Math.min(own, tableMax);
    return new CursorOptions(selection.pages(), selection.skip(), max, selection.readAhead());
  }

  /** The whole document's text, pages separated by form feeds. */
  public String text() {
    return read(handle -> Decode.text(ReadNative.documentText(handle)));
  }

  public Metadata metadata() {
    return read(handle -> Decode.metadata(ReadNative.documentMetadata(handle)));
  }

  /** The pages in the file, as the document declares them in its page tree count. */
  public int declaredPageCount() {
    return read(handle -> Math.toIntExact(ReadNative.documentCounts(handle)[0]));
  }

  /** The pages this document's options select; every cursor reads within these. */
  public int pageCount() {
    return read(handle -> Math.toIntExact(ReadNative.documentCounts(handle)[1]));
  }

  /** One 1-based page with nothing dropped. */
  public RawPage rawPage(int pageNumber) {
    return read(handle -> new RawPage(ReadNative.documentRawPage(handle, pageNumber)));
  }

  /** The laid-out pages, one at a time. */
  public Cursor<LayoutPage> pages() {
    return pages(CursorOptions.DEFAULT);
  }

  /**
   * The laid-out pages that {@code selection} picks, one at a time. Throws {@link
   * PdfException.InvalidArgument} naming the field for a bad selection.
   */
  public Cursor<LayoutPage> pages(CursorOptions selection) {
    return cursor(Schema.Kind.LAYOUT, null, selection, (c, out) -> out.accept(new LayoutPage(c)));
  }

  /** Every page with nothing dropped, one at a time. */
  public Cursor<RawPage> rawPages() {
    return rawPages(CursorOptions.DEFAULT);
  }

  /** The pages {@code selection} picks, with nothing dropped, one at a time. */
  public Cursor<RawPage> rawPages(CursorOptions selection) {
    return cursor(Schema.Kind.RAW, null, selection, (c, out) -> out.accept(new RawPage(c)));
  }

  /**
   * The text, fonts and digit styles of each page. Only distinct (font, text, size) glyphs cross
   * from native code, not every glyph.
   */
  public Cursor<PageText> pageTexts() {
    return pageTexts(CursorOptions.DEFAULT);
  }

  /** The text, fonts and digit styles of the pages {@code selection} picks. */
  public Cursor<PageText> pageTexts(CursorOptions selection) {
    return cursor(
        Schema.Kind.PAGE_TEXT, null, selection, (c, out) -> out.accept(Decode.pageText(c)));
  }

  public Cursor<PageSummary> pageSummaries() {
    return pageSummaries(CursorOptions.DEFAULT);
  }

  /** A summary of each page {@code selection} picks. */
  public Cursor<PageSummary> pageSummaries(CursorOptions selection) {
    return cursor(Schema.Kind.SUMMARY, null, selection, (c, out) -> out.accept(Decode.summary(c)));
  }

  public Cursor<Table> tables() {
    return tables(TableOptions.DEFAULT);
  }

  /** Every table of every page, one at a time. */
  public Cursor<Table> tables(TableOptions options) {
    return tables(options, CursorOptions.DEFAULT);
  }

  /** Every table of the pages {@code selection} picks, one at a time. */
  public Cursor<Table> tables(TableOptions options, CursorOptions selection) {
    return this.<Table>cursor(Schema.Kind.TABLES, options, selection, Decode::tables);
  }

  public Cursor<PageTableRows> tableRows() {
    return tableRows(TableOptions.DEFAULT);
  }

  /** The raw table rows of each page, as the pdfplumber-compatible pipeline emits them. */
  public Cursor<PageTableRows> tableRows(TableOptions options) {
    return tableRows(options, CursorOptions.DEFAULT);
  }

  /** The raw table rows of the pages {@code selection} picks. */
  public Cursor<PageTableRows> tableRows(TableOptions options, CursorOptions selection) {
    return cursor(
        Schema.Kind.TABLE_ROWS, options, selection, (c, out) -> out.accept(Decode.tableRows(c)));
  }

  /** Free the document once calls in progress finish. Idempotent. */
  @Override
  public void close() {
    try {
      resource.close();
    } finally {
      Reference.reachabilityFence(this);
    }
  }
}
