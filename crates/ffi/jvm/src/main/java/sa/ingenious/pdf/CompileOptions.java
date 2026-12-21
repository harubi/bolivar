package sa.ingenious.pdf;

import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import org.jspecify.annotations.Nullable;
import sa.ingenious.pdf.internal.JsonWriter;

/**
 * Immutable per-compilation options: filesystem root, virtual files, {@code sys.inputs}, PDF
 * standards, tagging, page ranges, and deterministic metadata.
 *
 * <p>Fonts belong to {@link Compiler} (see {@link Compiler#builder()}), not to per-call options.
 * Start from {@link #defaults()} and refine with {@code with*} methods.
 */
public final class CompileOptions {
  private static final CompileOptions DEFAULTS =
      new CompileOptions(null, null, null, null, null, null, null, null, null, null);

  private final @Nullable Path root;
  private final @Nullable Path packageRoot;
  private final @Nullable Map<String, String> inputs;
  private final @Nullable Map<String, byte[]> files;
  private final @Nullable List<PdfStandard> standards;
  private final @Nullable Boolean tagged;
  private final @Nullable String pageRanges;
  private final @Nullable String creator;
  private final @Nullable String ident;
  private final @Nullable Long creationTimestamp;

  private CompileOptions(
      @Nullable Path root,
      @Nullable Path packageRoot,
      @Nullable Map<String, String> inputs,
      @Nullable Map<String, byte[]> files,
      @Nullable List<PdfStandard> standards,
      @Nullable Boolean tagged,
      @Nullable String pageRanges,
      @Nullable String creator,
      @Nullable String ident,
      @Nullable Long creationTimestamp) {
    this.root = root;
    this.packageRoot = packageRoot;
    this.inputs = inputs;
    this.files = files;
    this.standards = standards;
    this.tagged = tagged;
    this.pageRanges = pageRanges;
    this.creator = creator;
    this.ident = ident;
    this.creationTimestamp = creationTimestamp;
  }

  /** Default compile options. */
  public static CompileOptions defaults() {
    return DEFAULTS;
  }

  public @Nullable Path root() {
    return root;
  }

  public @Nullable Path packageRoot() {
    return packageRoot;
  }

  public @Nullable Map<String, String> inputs() {
    return inputs;
  }

  /** Virtual files mapped by path, with defensively copied byte arrays. */
  public @Nullable Map<String, byte[]> files() {
    return files == null ? null : copyFiles(files);
  }

  @Nullable Map<String, byte[]> rawFiles() {
    return files;
  }

  public @Nullable List<PdfStandard> standards() {
    return standards;
  }

  public @Nullable Boolean tagged() {
    return tagged;
  }

  public @Nullable String pageRanges() {
    return pageRanges;
  }

  public @Nullable String creator() {
    return creator;
  }

  public @Nullable String ident() {
    return ident;
  }

  public @Nullable Long creationTimestamp() {
    return creationTimestamp;
  }

  public CompileOptions withRoot(@Nullable Path root) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withRoot(@Nullable String root) {
    return withRoot(root == null ? null : Path.of(root));
  }

  public CompileOptions withPackageRoot(@Nullable Path packageRoot) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withPackageRoot(@Nullable String packageRoot) {
    return withPackageRoot(packageRoot == null ? null : Path.of(packageRoot));
  }

  /** Add or override a single {@code sys.inputs} entry. */
  public CompileOptions withInput(String key, String value) {
    Objects.requireNonNull(key, "key");
    Objects.requireNonNull(value, "value");
    Map<String, String> next = new LinkedHashMap<>();
    if (inputs != null) {
      next.putAll(inputs);
    }
    next.put(key, value);
    return new CompileOptions(
        root,
        packageRoot,
        Collections.unmodifiableMap(next),
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  /** Replace all {@code sys.inputs} entries. */
  public CompileOptions withInputs(@Nullable Map<String, String> inputs) {
    Map<String, String> copied = null;
    if (inputs != null) {
      Map<String, String> copy = LinkedHashMap.newLinkedHashMap(inputs.size());
      for (var entry : inputs.entrySet()) {
        copy.put(
            Objects.requireNonNull(entry.getKey(), "input key"),
            Objects.requireNonNull(entry.getValue(), "input value"));
      }
      copied = Collections.unmodifiableMap(copy);
    }
    return new CompileOptions(
        root,
        packageRoot,
        copied,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  /**
   * Add or override a virtual file (readable in Typst via {@code json(...)}, {@code image(...)},
   * etc.).
   */
  public CompileOptions withFile(String name, byte[] bytes) {
    Objects.requireNonNull(name, "name");
    Objects.requireNonNull(bytes, "bytes");
    Map<String, byte[]> next = new LinkedHashMap<>();
    if (files != null) {
      next.putAll(files);
    }
    next.put(name, bytes.clone());
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        Collections.unmodifiableMap(next),
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  /** Add or override a UTF-8 text virtual file (e.g. {@code data.json}). */
  public CompileOptions withFile(String name, String utf8Content) {
    Objects.requireNonNull(utf8Content, "utf8Content");
    return withFile(name, utf8Content.getBytes(StandardCharsets.UTF_8));
  }

  /** Replace all virtual files. */
  public CompileOptions withFiles(@Nullable Map<String, byte[]> files) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files == null ? null : copyFiles(files),
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withStandards(PdfStandard... standards) {
    Objects.requireNonNull(standards, "standards");
    return withStandards(List.of(standards));
  }

  public CompileOptions withStandards(@Nullable List<PdfStandard> standards) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards == null ? null : List.copyOf(standards),
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  /** Tag full documents by default. Page ranges require false or null. */
  public CompileOptions withTagged(@Nullable Boolean tagged) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withPageRanges(@Nullable String pageRanges) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withCreator(@Nullable String creator) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withIdent(@Nullable String ident) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  public CompileOptions withCreationTimestamp(@Nullable Long creationTimestamp) {
    return new CompileOptions(
        root,
        packageRoot,
        inputs,
        files,
        standards,
        tagged,
        pageRanges,
        creator,
        ident,
        creationTimestamp);
  }

  /**
   * Serialize non-default options (plus optional {@code style}) to UTF-8 JSON for {@code
   * bolivar_compile}, or return {@code null} when every option and style is default so the native
   * side skips JSON parsing entirely.
   */
  byte @Nullable [] toJson(@Nullable DocumentStyle style) {
    boolean hasStyle = style != null && !style.isDefault();
    if (!hasStyle
        && root == null
        && packageRoot == null
        && inputs == null
        && standards == null
        && tagged == null
        && pageRanges == null
        && creator == null
        && ident == null
        && creationTimestamp == null) {
      return null;
    }
    JsonWriter w = new JsonWriter().beginObject();
    if (root != null) {
      w.field("root", root.toString());
    }
    if (packageRoot != null) {
      w.field("package_root", packageRoot.toString());
    }
    if (inputs != null) {
      w.fieldStringMap("inputs", inputs);
    }
    if (standards != null) {
      w.key("pdf_standards").beginArray();
      for (PdfStandard std : standards) {
        w.string(std.value());
      }
      w.endArray();
    }
    if (tagged != null) {
      w.field("tagged", tagged);
    }
    if (pageRanges != null) {
      w.field("page_ranges", pageRanges);
    }
    if (creator != null) {
      w.field("creator", creator);
    }
    if (ident != null) {
      w.field("ident", ident);
    }
    if (creationTimestamp != null) {
      w.field("creation_timestamp", creationTimestamp);
    }
    if (style != null && !style.isDefault()) {
      w.key("style");
      style.writeJson(w);
    }
    return w.endObject().toUtf8Bytes();
  }

  private static Map<String, byte[]> copyFiles(Map<String, byte[]> source) {
    Map<String, byte[]> copy = LinkedHashMap.newLinkedHashMap(source.size());
    for (var entry : source.entrySet()) {
      String key = Objects.requireNonNull(entry.getKey(), "file name");
      byte[] value = Objects.requireNonNull(entry.getValue(), "file bytes");
      copy.put(key, value.clone());
    }
    return Collections.unmodifiableMap(copy);
  }

  @Override
  public boolean equals(@Nullable Object obj) {
    if (this == obj) {
      return true;
    }
    if (!(obj instanceof CompileOptions other)) {
      return false;
    }
    return Objects.equals(root, other.root)
        && Objects.equals(packageRoot, other.packageRoot)
        && Objects.equals(inputs, other.inputs)
        && filesEqual(files, other.files)
        && Objects.equals(standards, other.standards)
        && Objects.equals(tagged, other.tagged)
        && Objects.equals(pageRanges, other.pageRanges)
        && Objects.equals(creator, other.creator)
        && Objects.equals(ident, other.ident)
        && Objects.equals(creationTimestamp, other.creationTimestamp);
  }

  @Override
  public int hashCode() {
    int result =
        Objects.hash(
            root,
            packageRoot,
            inputs,
            standards,
            tagged,
            pageRanges,
            creator,
            ident,
            creationTimestamp);
    result = 31 * result + filesHash(files);
    return result;
  }

  @Override
  public String toString() {
    return "CompileOptions[root="
        + root
        + ", standards="
        + standards
        + ", tagged="
        + tagged
        + ", pageRanges="
        + pageRanges
        + ", files="
        + (files == null ? 0 : files.size())
        + "]";
  }

  private static boolean filesEqual(
      @Nullable Map<String, byte[]> a, @Nullable Map<String, byte[]> b) {
    if (a == null && b == null) {
      return true;
    }
    if (a == null || b == null || a.size() != b.size()) {
      return false;
    }
    for (var entry : a.entrySet()) {
      byte[] other = b.get(entry.getKey());
      if (other == null || !Arrays.equals(entry.getValue(), other)) {
        return false;
      }
    }
    return true;
  }

  private static int filesHash(@Nullable Map<String, byte[]> map) {
    if (map == null) {
      return 0;
    }
    int hash = 0;
    for (var entry : map.entrySet()) {
      hash += entry.getKey().hashCode() ^ Arrays.hashCode(entry.getValue());
    }
    return hash;
  }
}
