(ns sa.ingenious.pdf.typst
  "Create PDFs from Typst, Markdown, HTML, or Hiccup via Bolivar's embedded Typst engine.

  One-shot compilation uses a shared process-wide compiler with bundled + system fonts:

      (typst/compile \"= Hello *Bolivar*!\")
      (typst/compile \"#let d = json(\\\"data.json\\\")\\n= #d.title\" {:data {:title \"Q4 Report\"}})
      (typst/compile-markdown \"# Report\\n\\nBody.\" {:style {:paper :us-letter}})
      (typst/render [:doc {:title \"Invoice\"} [:h1 \"Invoice\"] [:p \"Total: \" [:strong \"$42\"]]])

  For custom fonts or explicit resource lifecycle, create a reusable `Compiler` with `compiler`
  and pass it as the first argument inside `with-open`:

      (with-open [c (typst/compiler {:system-fonts false})]
        (typst/compile c \"= Bundled only\"))

  All failures throw `ex-info` using the `:sa.ingenious.pdf/*` anomaly keys (including
  `:sa.ingenious.pdf/diagnostics` on `:compile-error`)."
  (:refer-clojure :exclude [compile])
  (:require [clojure.string :as str]
            [sa.ingenious.pdf.internal :as impl])
  (:import [java.math BigDecimal]
           [java.nio.charset StandardCharsets]
           [java.nio.file Path]
           [java.util HashSet LinkedHashMap List Locale Map]
           [sa.ingenious.pdf CompileOptions CompileResult DocumentStyle PdfStandard Source]))

(set! *warn-on-reflection* true)

;;;; Zero-dependency EDN -> JSON encoder (for :data)

(def ^:private ^String hex-digits "0123456789abcdef")

(defn- append-json-string! [^StringBuilder sb ^String s]
  (.append sb \")
  (let [n (.length s)]
    (loop [i 0]
      (when (< i n)
        (let [c (.charAt s i)]
          (case c
            \" (do (.append sb "\\\"") (recur (unchecked-inc-int i)))
            \\ (do (.append sb "\\\\") (recur (unchecked-inc-int i)))
            \backspace (do (.append sb "\\b") (recur (unchecked-inc-int i)))
            \formfeed (do (.append sb "\\f") (recur (unchecked-inc-int i)))
            \newline (do (.append sb "\\n") (recur (unchecked-inc-int i)))
            \return (do (.append sb "\\r") (recur (unchecked-inc-int i)))
            \tab (do (.append sb "\\t") (recur (unchecked-inc-int i)))
            (let [ci (int c)]
              (cond
                (< ci 0x20)
                (do
                  (.append sb "\\u00")
                  (.append sb (.charAt hex-digits (bit-and (unsigned-bit-shift-right ci 4) 0xF)))
                  (.append sb (.charAt hex-digits (bit-and ci 0xF)))
                  (recur (unchecked-inc-int i)))

                (Character/isHighSurrogate c)
                (if (and (< (unchecked-inc-int i) n)
                         (Character/isLowSurrogate (.charAt s (unchecked-inc-int i))))
                  (do
                    (.append sb c)
                    (.append sb (.charAt s (unchecked-inc-int i)))
                    (recur (+ i 2)))
                  (impl/invalid! :data "unpaired UTF-16 high surrogate in JSON string" s))

                (Character/isLowSurrogate c)
                (impl/invalid! :data "unpaired UTF-16 low surrogate in JSON string" s)

                :else
                (do (.append sb c) (recur (unchecked-inc-int i))))))))))
  (.append sb \"))

(defn- edn-key->string ^String [key-ctx k]
  (cond
    (string? k)  k
    (keyword? k) (if-let [ns (namespace k)] (str ns "/" (name k)) (name k))
    (symbol? k)  (if-let [ns (namespace k)] (str ns "/" (name k)) (name k))
    :else        (impl/invalid! key-ctx (str key-ctx " keys must be strings, keywords or symbols") k)))

(defn- write-json! [^StringBuilder sb v]
  (cond
    (nil? v)                 (.append sb "null")
    (boolean? v)             (.append sb (if v "true" "false"))
    (string? v)              (append-json-string! sb v)
    (keyword? v)             (append-json-string! sb (edn-key->string :data v))
    (symbol? v)              (append-json-string! sb (edn-key->string :data v))
    (integer? v)             (.append sb (str v))
    (instance? BigDecimal v) (.append sb (.toPlainString ^BigDecimal v))
    (number? v)              (let [d (double v)]
                               (when-not (Double/isFinite d)
                                 (impl/invalid! :data "numbers in :data must be finite" v))
                               (.append sb (Double/toString d)))
    (map? v)                 (do
                               (.append sb \{)
                               (let [seen   (HashSet.)
                                     first? (volatile! true)]
                                 (reduce-kv (fn [_ k val]
                                              (let [sk (edn-key->string :data k)]
                                                (when-not (.add seen sk)
                                                  (impl/invalid! :data (str "duplicate JSON key in :data: " sk) v))
                                                (if @first?
                                                  (vreset! first? false)
                                                  (.append sb \,))
                                                (append-json-string! sb sk)
                                                (.append sb \:)
                                                (write-json! sb val)
                                                nil))
                                            nil
                                            v))
                               (.append sb \}))
    (or (sequential? v) (set? v))
    (do
      (.append sb \[)
      (let [first? (volatile! true)]
        (run! (fn [item]
                (if @first?
                  (vreset! first? false)
                  (.append sb \,))
                (write-json! sb item))
              v))
      (.append sb \]))
    :else
    (impl/invalid! :data (str "unsupported value type in :data: " (.getName (class v))) v)))

(defn- edn->json-bytes ^bytes [v]
  (let [sb (StringBuilder. 128)]
    (write-json! sb v)
    (.getBytes (.toString sb) StandardCharsets/UTF_8)))

;;;; Option specs & coercion

(def ^:private length-units ["pt" "mm" "cm" "in" "em" "%"])

(defn- validate-typst-length
  "Validate and canonicalize a Typst length string/keyword (matching Rust `validate_length`)."
  ^String [key raw allow-auto?]
  (let [s (cond
            (string? raw)  raw
            (keyword? raw) (name raw)
            :else          (impl/invalid! key (str key " must be a length string or keyword") raw))
        trimmed (str/trim s)
        lower   (.toLowerCase trimmed Locale/ROOT)]
    (if (and allow-auto? (= lower "auto"))
      "auto"
      (let [^String unit (some #(when (str/ends-with? lower %) %) length-units)]
        (when-not unit
          (impl/invalid! key
                         (str "invalid length '" s "'; expected number with unit (pt, mm, cm, in, em, %)"
                              (when allow-auto? " or 'auto'"))
                         raw))
        (let [num-str (str/trim (subs lower 0 (- (.length lower) (.length unit))))
              val     (try (Double/parseDouble num-str)
                           (catch NumberFormatException _
                             (impl/invalid! key (str "invalid numeric length '" s "'") raw)))]
          (when (or (not (Double/isFinite val)) (neg? val))
            (impl/invalid! key (str "length '" s "' must be a non-negative finite number") raw))
          (let [norm (if (zero? val) 0.0 val)]
            (str (if (== norm (Math/rint norm)) (long norm) norm) unit)))))))

(defn- ->pdf-standard ^PdfStandard [k v]
  (cond
    (instance? PdfStandard v) v
    (or (keyword? v) (string? v))
    (try (PdfStandard/parse (name v))
         (catch IllegalArgumentException e (impl/invalid! k (.getMessage e) v)))
    :else (impl/invalid! k (str k " must be a PdfStandard, keyword or string (e.g. :1.7, :a-2b, :ua-1)") v)))

(defn- coerce-create [type key v]
  (letfn [(want [what] (impl/invalid! key (str key " must be " what) v))]
    (case type
      :string     (if (string? v) v (want "a string"))
      :str-or-kw  (cond
                    (string? v)  v
                    (keyword? v) (name v)
                    :else        (want "a string or keyword"))
      :boolean    (if (boolean? v) v (want "true or false"))
      :long       (if (impl/int64? v) (Long/valueOf (long v)) (want "a 64-bit integer"))
      :pos-double (if (and (number? v) (Double/isFinite (double v)) (pos? (double v)))
                    (Double/valueOf (double v))
                    (want "a finite positive number"))
      :font-size  (cond
                    (number? v)
                    (let [d (double v)]
                      (when-not (and (Double/isFinite d) (pos? d))
                        (want "a finite positive number or length"))
                      (str d "pt"))
                    (or (string? v) (keyword? v))
                    (validate-typst-length key v false)
                    :else (want "a finite positive number or length (e.g. 11 or :11pt)"))
      :path       (impl/->path key v)
      :paths      (if (sequential? v)
                    (mapv #(impl/->path key %) v)
                    (want "a sequence of paths"))
      :byte-list  (if (and (sequential? v) (every? bytes? v))
                    (vec v)
                    (want "a sequence of byte arrays"))
      :strings    (if (and (sequential? v) (every? string? v))
                    (vec v)
                    (want "a sequence of strings"))
      :str-map    (if (map? v)
                    (let [m (LinkedHashMap.)]
                      (doseq [[ik iv] v]
                        (let [sk (cond
                                   (string? ik)  ik
                                   (keyword? ik) (edn-key->string key ik)
                                   :else         (want "a map of string/keyword keys to string values"))]
                          (when-not (string? iv)
                            (want "a map of string/keyword keys to string values"))
                          (when (.containsKey m sk)
                            (impl/invalid! key (str "duplicate normalized key in " key ": " sk) v))
                          (.put m sk iv)))
                      m)
                    (want "a map of string keys to string values"))
      :files      (if (map? v)
                    (let [m (LinkedHashMap.)]
                      (doseq [[fk fv] v]
                        (when-not (string? fk)
                          (want "a map of filename strings to byte arrays or strings"))
                        (.put m fk (cond
                                     (bytes? fv)  fv
                                     (string? fv) (.getBytes ^String fv StandardCharsets/UTF_8)
                                     :else        (want "a map of filename strings to byte arrays or strings"))))
                      m)
                    (want "a map of filename strings to byte arrays or strings"))
      :standards  (let [xs (if (sequential? v) v [v])]
                    (mapv #(->pdf-standard key %) xs))
      :paper-size (if (and (sequential? v) (= 2 (count v))
                           (every? #(and (number? %) (Double/isFinite (double %)) (pos? (double %))) v))
                    (mapv double v)
                    (want "[width-pt height-pt] of finite positive numbers"))
      :margin     (cond
                    (or (string? v) (keyword? v)) {:all (validate-typst-length key v true)}
                    (map? v)     (reduce-kv
                                  (fn [acc mk mv]
                                    (when-not (#{:top :right :bottom :left} mk)
                                      (impl/invalid! mk (str "Unknown margin key " mk) v))
                                    (if (nil? mv)
                                      acc
                                      (assoc acc mk (validate-typst-length mk mv true))))
                                  {}
                                  v)
                    :else        (want "a length string/keyword or {:top :right :bottom :left} map"))
      :doc-margin (cond
                    (or (string? v) (keyword? v)) {:all (validate-typst-length key v true)}
                    (map? v)     (reduce-kv
                                  (fn [acc mk mv]
                                    (when-not (#{:top :right :bottom :left :x :y :rest} mk)
                                      (impl/invalid! mk (str "Unknown margin key " mk) v))
                                    (if (nil? mv)
                                      acc
                                      (assoc acc mk (validate-typst-length mk mv true))))
                                  {}
                                  v)
                    :else        (want "a length string/keyword or margin map {:top :right :bottom :left :x :y :rest}"))
      :data       v
      :style      v)))

(def ^:private font-spec
  {:system-fonts   :boolean
   :embedded-fonts :boolean
   :font-paths     :paths
   :font-bytes     :byte-list})

(def ^:private style-spec
  {:title          :string
   :authors        :strings
   :description    :string
   :keywords       :strings
   :paper          :str-or-kw
   :paper-size     :paper-size
   :landscape      :boolean
   :margin         :margin
   :font           :string
   :font-size      :pos-double
   :lang           :str-or-kw
   :header         :string
   :footer         :string
   :page-numbering :string})

(def ^:private doc-style-spec
  (assoc style-spec
         :author    :string
         :margin    :doc-margin
         :font-size :font-size))

(def ^:private compile-spec
  {:root               :path
   :package-root       :path
   :inputs             :str-map
   :files              :files
   :data               :data
   :pdf-standards      :standards
   :tagged             :boolean
   :page-ranges        :string
   :creator            :string
   :ident              :string
   :creation-timestamp :long
   :style              :style})

(defn- ->document-style ^DocumentStyle [m]
  (if (nil? m)
    (DocumentStyle/defaults)
    (let [o (impl/conform style-spec "document style" coerce-create m)]
      (when (and (:paper o) (:paper-size o))
        (impl/invalid! :paper "cannot set both :paper and :paper-size" m))
      (let [^DocumentStyle s (DocumentStyle/defaults)
            s (if-some [v (:title o)] (.withTitle s ^String v) s)
            s (if-some [v (:authors o)] (.withAuthors s ^List v) s)
            s (if-some [v (:description o)] (.withDescription s ^String v) s)
            s (if-some [v (:keywords o)] (.withKeywords s ^List v) s)
            s (if-some [v (:paper o)] (.withPaper s ^String v) s)
            s (if-some [[w h] (:paper-size o)] (.withPaperSizePt s (double w) (double h)) s)
            s (if-some [v (:landscape o)] (.withLandscape s ^Boolean v) s)
            s (if-some [mg (:margin o)]
                (if-some [all (:all mg)]
                  (.withMargin s ^String all)
                  (.withMargin s ^String (:top mg) ^String (:right mg)
                               ^String (:bottom mg) ^String (:left mg)))
                s)
            s (if-some [v (:font o)] (.withFont s ^String v) s)
            s (if-some [v (:font-size o)] (.withFontSizePt s ^Double v) s)
            s (if-some [v (:lang o)] (.withLang s ^String v) s)
            s (if-some [v (:header o)] (.withHeader s ^String v) s)
            s (if-some [v (:footer o)] (.withFooter s ^String v) s)
            s (if-some [v (:page-numbering o)] (.withPageNumbering s ^String v) s)]
        s))))

(defn- compile-options-and-style
  "Return `[CompileOptions DocumentStyle]` from `opts`, merging optional `extra-files`.
  `:data` is always serialized to virtual `\"data.json\"`."
  [opts allow-style? extra-files]
  (let [o (impl/conform compile-spec "compile option" coerce-create opts)]
    (when (and (not allow-style?) (contains? o :style))
      (impl/invalid! :style ":style applies only to compile-markdown and compile-html" opts))
    (let [^DocumentStyle style (when allow-style? (->document-style (:style o)))
          merged-files (when (or (seq extra-files) (contains? o :data) (:files o))
                         (let [m (LinkedHashMap.)]
                           (when (seq extra-files)
                             (doseq [[k v] extra-files]
                               (.put m k v)))
                           (when (contains? o :data)
                             (.put m "data.json" (edn->json-bytes (:data o))))
                           (when-let [^Map fs (:files o)]
                             (.putAll m fs))
                           m))
          ^CompileOptions co (CompileOptions/defaults)
          co (if-some [v (:root o)] (.withRoot co ^Path v) co)
          co (if-some [v (:package-root o)] (.withPackageRoot co ^Path v) co)
          co (if-some [v (:inputs o)] (.withInputs co ^Map v) co)
          co (if-some [v merged-files] (.withFiles co ^Map v) co)
          co (if-some [v (:pdf-standards o)] (.withStandards co ^List v) co)
          co (if-some [v (:tagged o)] (.withTagged co ^Boolean v) co)
          co (if-some [v (:page-ranges o)] (.withPageRanges co ^String v) co)
          co (if-some [v (:creator o)] (.withCreator co ^String v) co)
          co (if-some [v (:ident o)] (.withIdent co ^String v) co)
          co (if-some [v (:creation-timestamp o)] (.withCreationTimestamp co ^Long v) co)]
      [co style])))

(defn- result-map [^CompileResult r]
  {:pdf        (.pdf r)
   :page-count (.pageCount r)
   :warnings   (mapv impl/diagnostic-map (.warnings r))})

(defn- run-compile [^sa.ingenious.pdf.Compiler c ^Source src ^CompileOptions co]
  (impl/bolivar
   (result-map (if c (.compile c src co) (sa.ingenious.pdf.Compiler/render src co)))))

;;;; Compiler & compilation entry points

(defn compiler
  "Create a reusable, thread-safe Typst `Compiler` holding cached fonts. Close with `with-open`.

  `font-opts`:
    :system-fonts   boolean (default true)
    :embedded-fonts boolean (default true)
    :font-paths     seq of path strings, Files, or Paths
    :font-bytes     seq of TTF/OTF/TTC byte arrays"
  (^sa.ingenious.pdf.Compiler [] (compiler nil))
  (^sa.ingenious.pdf.Compiler [font-opts]
   (let [o (impl/conform font-spec "font option" coerce-create font-opts)
         ^sa.ingenious.pdf.Compiler$Builder b (sa.ingenious.pdf.Compiler/builder)]
     (when (contains? o :system-fonts) (.systemFonts b (boolean (:system-fonts o))))
     (when (contains? o :embedded-fonts) (.embeddedFonts b (boolean (:embedded-fonts o))))
     (when-let [^List ps (:font-paths o)] (.fontPaths b ps))
     (when-let [^List bs (:font-bytes o)] (.fontBytesList b bs))
     (impl/bolivar (.build b)))))

(defn- split-compiler-args
  "Disambiguate 2-arity `(fn [arg1 opts])` vs `(fn [compiler arg1])`, and 3-arity `(fn [compiler arg1 opts])`."
  [a b c has-c?]
  (if (instance? sa.ingenious.pdf.Compiler a)
    [a b (when has-c? c)]
    (if has-c?
      (impl/invalid! :compiler "3-arity calls require a Compiler as the first argument" a)
      [nil a b])))

(defn- do-compile-typst [comp src opts]
  (when-not (string? src) (impl/invalid! :source ":source must be a string" src))
  (let [[^CompileOptions co _] (compile-options-and-style opts false nil)]
    (run-compile comp (Source/typst ^String src) co)))

(defn compile
  "Compile a Typst markup string to PDF. Returns `{:pdf byte[] :page-count int :warnings [...]}`.

  Accepts optional `compiler` as first argument and optional `opts` map:
    :data               EDN value serialized to virtual `data.json`
    :inputs             map of string/keyword -> string (`sys.inputs`)
    :files              map of filename -> byte[] or UTF-8 string
    :root               filesystem root path
    :package-root       Typst package root path
    :pdf-standards      keyword/string or seq (e.g. :1.7, :2.0, :a-2b, :ua-1)
    :tagged             boolean (defaults to false with :page-ranges and true otherwise)
    :page-ranges        string (e.g. \"1-3,5\")
    :creator            PDF creator metadata
    :ident              deterministic PDF identifier seed
    :creation-timestamp Unix epoch seconds (64-bit integer)"
  ([source] (do-compile-typst nil source nil))
  ([a b] (let [[c src opts] (split-compiler-args a b nil false)]
           (do-compile-typst c src opts)))
  ([a b c] (let [[comp src opts] (split-compiler-args a b c true)]
             (do-compile-typst comp src opts))))

(defn- do-compile-file [comp path opts]
  (let [^Path p                (impl/->path :path path)
        [^CompileOptions co _] (compile-options-and-style opts false nil)]
    (run-compile comp (Source/file p) co)))

(defn compile-file
  "Compile a `.typ` file on disk to PDF. Accepts optional `compiler` and `opts` (see `compile`)."
  ([path] (do-compile-file nil path nil))
  ([a b] (let [[c path opts] (split-compiler-args a b nil false)]
           (do-compile-file c path opts)))
  ([a b c] (let [[comp path opts] (split-compiler-args a b c true)]
             (do-compile-file comp path opts))))

(defn- do-compile-markdown [comp md opts]
  (when-not (string? md) (impl/invalid! :markdown ":markdown must be a string" md))
  (let [[^CompileOptions co ^DocumentStyle st] (compile-options-and-style opts true nil)]
    (run-compile comp (Source/markdown ^String md st) co)))

(defn compile-markdown
  "Compile CommonMark + GFM Markdown to PDF. Accepts optional `compiler` and `opts` (including
  `:style {:title :authors :paper :paper-size :landscape :margin :font :font-size :lang
  :header :footer :page-numbering}`)."
  ([markdown] (do-compile-markdown nil markdown nil))
  ([a b] (let [[c md opts] (split-compiler-args a b nil false)]
           (do-compile-markdown c md opts)))
  ([a b c] (let [[comp md opts] (split-compiler-args a b c true)]
             (do-compile-markdown comp md opts))))

(defn- do-compile-html [comp html opts]
  (when-not (string? html) (impl/invalid! :html ":html must be a string" html))
  (let [[^CompileOptions co ^DocumentStyle st] (compile-options-and-style opts true nil)]
    (run-compile comp (Source/html ^String html st) co)))

(defn compile-html
  "Compile semantic HTML to PDF. Accepts optional `compiler` and `opts` (including `:style`)."
  ([html] (do-compile-html nil html nil))
  ([a b] (let [[c h opts] (split-compiler-args a b nil false)]
           (do-compile-html c h opts)))
  ([a b c] (let [[comp h opts] (split-compiler-args a b c true)]
             (do-compile-html comp h opts))))

;;;; Pure-Clojure Hiccup -> Typst compiler

(def ^:private typst-ident-re #"^[A-Za-z_][A-Za-z0-9_.-]*$")
(def ^:private typst-token-re #"^[A-Za-z0-9._%+-]+$")
(def ^:private allowed-image-exts #{"png" "jpg" "jpeg" "gif" "webp" "svg"})

(defn- escape-typst-string ^String [^String s]
  (let [n  (.length s)
        sb (StringBuilder. (+ 2 n))]
    (.append sb \")
    (dotimes [i n]
      (let [c (.charAt s i)]
        (case c
          \\ (.append sb "\\\\")
          \" (.append sb "\\\"")
          \newline (.append sb "\\n")
          \return (.append sb "\\r")
          \tab (.append sb "\\t")
          (let [ci (int c)]
            (if (< ci 0x20)
              (do
                (.append sb "\\u{")
                (.append sb (.charAt hex-digits (bit-and (unsigned-bit-shift-right ci 4) 0xF)))
                (.append sb (.charAt hex-digits (bit-and ci 0xF)))
                (.append sb \}))
              (.append sb c))))))
    (.append sb \")
    (.toString sb)))

(defn- escape-typst-content ^String [^String s]
  ;; Injection-proof content literal: Typst evaluates #"..."; as plain text with zero markup parsing.
  (str "#" (escape-typst-string s) ";"))

(defn- safe-url ^String [url]
  (when-not (string? url)
    (impl/invalid! :href ":href must be a string" url))
  (let [trimmed (str/trim ^String url)
        bytes-len (alength (.getBytes trimmed StandardCharsets/UTF_8))]
    (when (or (empty? trimmed) (> bytes-len 8000))
      (impl/invalid! :href ":href must be non-empty and at most 8000 UTF-8 bytes" url))
    (dotimes [i (.length trimmed)]
      (let [ci (int (.charAt trimmed i))]
        (when (or (< ci 0x20) (== ci 0x7F))
          (impl/invalid! :href ":href must not contain control characters" url))))
    (let [lower (.toLowerCase trimmed Locale/ROOT)]
      (if (or (str/starts-with? lower "http://")
              (str/starts-with? lower "https://")
              (str/starts-with? lower "mailto:")
              (str/starts-with? lower "tel:"))
        trimmed
        (impl/invalid! :href "URL scheme must be http, https, mailto, or tel" url)))))

(defn- sniff-image-ext [^bytes data]
  (let [n (alength data)
        b (fn [i] (bit-and 0xFF (aget data i)))]
    (cond
      (and (>= n 8) (= 0x89 (b 0)) (= 0x50 (b 1)) (= 0x4E (b 2)) (= 0x47 (b 3))) "png"
      (and (>= n 3) (= 0xFF (b 0)) (= 0xD8 (b 1)) (= 0xFF (b 2))) "jpg"
      (and (>= n 6) (= 0x47 (b 0)) (= 0x49 (b 1)) (= 0x46 (b 2))) "gif"
      (and (>= n 12) (= 0x52 (b 0)) (= 0x49 (b 1)) (= 0x46 (b 2)) (= 0x46 (b 3))
           (= 0x57 (b 8)) (= 0x45 (b 9)) (= 0x42 (b 10)) (= 0x50 (b 11))) "webp"
      :else "svg")))

(defn- typst-key-name [k]
  (let [s (cond
            (keyword? k) (name k)
            (string? k)  k
            :else        (impl/invalid! k (str "Typst argument name must be keyword or string: " k) k))]
    (when-not (re-matches typst-ident-re s)
      (impl/invalid! k (str "invalid Typst argument name: " s) k))
    s))

(defn- format-typst-val [v]
  (cond
    (nil? v)     "none"
    (boolean? v) (if v "true" "false")
    (integer? v) (str v)
    (number? v)  (let [d (double v)]
                   (when-not (Double/isFinite d)
                     (impl/invalid! :hiccup "Typst numeric argument must be finite" v))
                   (Double/toString d))
    (string? v)  (escape-typst-string v)
    (keyword? v) (let [tok (name v)]
                   (when-not (re-matches typst-token-re tok)
                     (impl/invalid! :hiccup (str "invalid Typst token keyword: " v) v))
                   tok)
    (sequential? v)
    (let [items (mapv format-typst-val v)]
      (case (count items)
        0 "()"
        1 (str "(" (first items) ",)")
        (str "(" (str/join ", " items) ")")))
    (map? v)
    (if (empty? v)
      "(:)"
      (str "("
           (str/join ", " (map (fn [[k val]] (str (typst-key-name k) ": " (format-typst-val val))) v))
           ")"))
    :else
    (impl/invalid! :hiccup (str "unsupported Typst argument value: " (pr-str v)) v)))

(defn- format-named-args [m]
  (str/join ", " (map (fn [[k v]] (str (typst-key-name k) ": " (format-typst-val v))) m)))

(defn- check-attrs! [tag attrs allowed]
  (when (seq attrs)
    (doseq [k (keys attrs)]
      (when-not (allowed k)
        (impl/invalid! k (str "unsupported attribute " k " on " tag) attrs)))))

(defn- emit-doc-preamble [^StringBuilder sb raw-style]
  (when (seq raw-style)
    (let [o (impl/conform doc-style-spec ":doc option" coerce-create raw-style)]
      (when (and (:paper o) (:paper-size o))
        (impl/invalid! :paper "cannot set both :paper and :paper-size on :doc" raw-style))
      (let [{:keys [title author authors description keywords paper paper-size landscape
                    margin font font-size lang header footer page-numbering]} o
            all-authors (cond-> (vec (or authors [])) author (conj author))
            doc-args (cond-> []
                       title (conj (str "title: " (escape-typst-string title)))
                       (seq all-authors) (conj (str "author: " (format-typst-val all-authors)))
                       description (conj (str "description: " (escape-typst-string description)))
                       (seq keywords) (conj (str "keywords: " (format-typst-val keywords))))
            page-args (cond-> []
                        paper (conj (str "paper: " (escape-typst-string paper)))
                        paper-size (conj (str "width: " (first paper-size) "pt")
                                         (str "height: " (second paper-size) "pt"))
                        (some? landscape) (conj (str "flipped: " (if landscape "true" "false")))
                        margin (conj (str "margin: "
                                          (if-some [all (:all margin)]
                                            all
                                            (str "("
                                                 (str/join ", "
                                                           (map (fn [[k v]] (str (name k) ": " v))
                                                                margin))
                                                 ")"))))
                        header (conj (str "header: [" (escape-typst-content header) "]"))
                        footer (conj (str "footer: [" (escape-typst-content footer) "]"))
                        page-numbering (conj (str "numbering: " (escape-typst-string page-numbering))))
            text-args (cond-> []
                        font (conj (str "font: " (escape-typst-string font)))
                        font-size (conj (str "size: " font-size))
                        lang (conj (str "lang: " (escape-typst-string lang))))]
        (when (seq doc-args)
          (.append sb "#set document(")
          (.append sb (str/join ", " doc-args))
          (.append sb ")\n"))
        (when (seq page-args)
          (.append sb "#set page(")
          (.append sb (str/join ", " page-args))
          (.append sb ")\n"))
        (when (seq text-args)
          (.append sb "#set text(")
          (.append sb (str/join ", " text-args))
          (.append sb ")\n"))))))

(declare emit-node!)

(defn- emit-children! [^StringBuilder sb children state]
  (run! #(emit-node! sb % state) children))

(defn- split-hiccup [node]
  (let [tag (first node)
        rest-nodes (next node)]
    (if (and rest-nodes (map? (first rest-nodes)))
      [tag (first rest-nodes) (next rest-nodes)]
      [tag nil rest-nodes])))

(defn- hiccup-element? [x]
  (and (vector? x) (keyword? (first x))))

(defn- emit-list! [^StringBuilder sb fn-name attrs items state]
  (.append sb \#)
  (.append sb fn-name)
  (.append sb "(")
  (let [first? (volatile! true)]
    (when (seq attrs)
      (.append sb (format-named-args attrs))
      (vreset! first? false))
    (run! (fn [item]
            (when (some? item)
              (if @first? (vreset! first? false) (.append sb ", "))
              (.append sb \[)
              (if (and (vector? item) (= :li (first item)))
                (let [[_ li-attrs kids] (split-hiccup item)]
                  (check-attrs! :li li-attrs #{})
                  (emit-children! sb kids state))
                (emit-node! sb item state))
              (.append sb \])))
          items))
  (.append sb ")\n"))

(defn- emit-grid-or-stack! [^StringBuilder sb fn-name attrs children state]
  (.append sb \#)
  (.append sb fn-name)
  (.append sb "(")
  (let [first? (volatile! true)]
    (when (seq attrs)
      (.append sb (format-named-args attrs))
      (vreset! first? false))
    (run! (fn [child]
            (when (some? child)
              (if @first? (vreset! first? false) (.append sb ", "))
              (.append sb \[)
              (emit-node! sb child state)
              (.append sb \])))
          children))
  (.append sb ")\n"))

(defn- emit-table! [^StringBuilder sb attrs children state]
  (let [headers (:headers attrs)]
    (when (and (some? headers) (not (sequential? headers)))
      (impl/invalid! :headers ":table :headers must be a sequence" headers))
    (let [rows (if (and (= 1 (count children))
                        (sequential? (first children))
                        (not (hiccup-element? (first children))))
                 (first children)
                 children)
          first-row (some identity rows)
          inferred-cols (cond
                          (:columns attrs) (:columns attrs)
                          (seq headers)    (count headers)
                          (and (vector? first-row) (= :tr (first first-row)))
                          (let [[_ _ ks] (split-hiccup first-row)]
                            (count (filter some? ks)))
                          (and (sequential? first-row) (not (hiccup-element? first-row)))
                          (count first-row)
                          :else 1)
          table-args (merge {:columns inferred-cols} (dissoc attrs :headers))]
      (.append sb "#table(")
      (.append sb (format-named-args table-args))
      (when (seq headers)
        (.append sb ", table.header(")
        (let [first? (volatile! true)]
          (run! (fn [h]
                  (if @first? (vreset! first? false) (.append sb ", "))
                  (.append sb "[#strong[")
                  (emit-node! sb h state)
                  (.append sb "]]"))
                headers))
        (.append sb ")"))
      (run! (fn [row]
              (cond
                (nil? row) nil

                (and (vector? row) (= :tr (first row)))
                (let [[_ tr-attrs cells] (split-hiccup row)]
                  (check-attrs! :tr tr-attrs #{})
                  (run! (fn [cell]
                          (when (some? cell)
                            (.append sb ", ")
                            (if (and (vector? cell) (#{:th :td} (first cell)))
                              (let [[ctag cattrs ckids] (split-hiccup cell)]
                                (if (seq cattrs)
                                  (do
                                    (.append sb "table.cell(")
                                    (.append sb (format-named-args cattrs))
                                    (.append sb ")[")
                                    (when (= :th ctag) (.append sb "#strong["))
                                    (emit-children! sb ckids state)
                                    (when (= :th ctag) (.append sb "]"))
                                    (.append sb "]"))
                                  (do
                                    (.append sb "[")
                                    (when (= :th ctag) (.append sb "#strong["))
                                    (emit-children! sb ckids state)
                                    (when (= :th ctag) (.append sb "]"))
                                    (.append sb "]"))))
                              (do
                                (.append sb "[")
                                (emit-node! sb cell state)
                                (.append sb "]")))))
                        cells))

                (hiccup-element? row)
                (do
                  (.append sb ", [")
                  (emit-node! sb row state)
                  (.append sb "]"))

                (sequential? row)
                (run! (fn [cell]
                        (.append sb ", [")
                        (emit-node! sb cell state)
                        (.append sb "]"))
                      row)

                :else
                (do
                  (.append sb ", [")
                  (emit-node! sb row state)
                  (.append sb "]"))))
            rows)
      (.append sb ")\n"))))

(defn- normalize-img-ext [raw-ext ^bytes data]
  (if (nil? raw-ext)
    (sniff-image-ext data)
    (let [s (cond
              (string? raw-ext)  raw-ext
              (keyword? raw-ext) (name raw-ext)
              :else (impl/invalid! :ext ":img :ext must be a string or keyword (e.g. :png, :jpg, :svg)" raw-ext))
          lower (.toLowerCase (str/trim s) Locale/ROOT)]
      (if (allowed-image-exts lower)
        lower
        (impl/invalid! :ext (str "unsupported image extension '" s "'; expected one of png, jpg, jpeg, gif, webp, svg") raw-ext)))))

(defn- emit-image! [^StringBuilder sb attrs state]
  (let [src (:src attrs)
        path (cond
               (string? src)
               (do
                 (when (str/blank? src)
                   (impl/invalid! :src ":img :src path must not be blank" src))
                 src)

               (bytes? src)
               (let [^bytes data src]
                 (when (zero? (alength data))
                   (impl/invalid! :src ":img :src byte array must not be empty" src))
                 (let [idx   (swap! (:img-idx state) inc)
                       ext   (normalize-img-ext (:ext attrs) data)
                       fname (str "__bolivar_img_" idx "." ext)]
                   (swap! (:files state) assoc fname data)
                   fname))

               :else (impl/invalid! :src ":img :src must be a path string or byte array" src))
        img-args (dissoc attrs :src :ext :caption)
        img-call (str "image(" (escape-typst-string path)
                      (when (seq img-args) (str ", " (format-named-args img-args)))
                      ")")]
    (if-let [cap (:caption attrs)]
      (do
        (.append sb "#figure(")
        (.append sb img-call)
        (.append sb ", caption: [")
        (emit-node! sb cap state)
        (.append sb "])\n"))
      (do
        (.append sb \#)
        (.append sb img-call)
        (.append sb "\n")))))

(def ^:private heading-levels
  {:h1 1 :h2 2 :h3 3 :h4 4 :h5 5 :h6 6})

(def ^:private inline-wrappers
  {:strong "#strong["
   :b      "#strong["
   :em     "#emph["
   :i      "#emph["
   :strike "#strike["
   :u      "#underline["})

(defn- emit-heading! [^StringBuilder sb lvl attrs children state]
  (.append sb "#heading(level: ")
  (.append sb (long lvl))
  (when (seq attrs)
    (.append sb ", ")
    (.append sb (format-named-args attrs)))
  (.append sb ")[")
  (emit-children! sb children state)
  (.append sb "]\n"))

(defn- emit-code! [^StringBuilder sb attrs children]
  (check-attrs! :code attrs #{:lang :block})
  (let [body   (apply str children)
        lang   (:lang attrs)
        lang-s (when (some? lang)
                 (cond
                   (string? lang)  lang
                   (keyword? lang) (name lang)
                   :else (impl/invalid! :lang ":code :lang must be a string or keyword" lang)))
        block? (if (some? (:block attrs))
                 (boolean (:block attrs))
                 (or (some? lang-s) (str/includes? body "\n")))]
    (.append sb "#raw(")
    (.append sb (escape-typst-string body))
    (when block? (.append sb ", block: true"))
    (when lang-s (.append sb ", lang: ") (.append sb (escape-typst-string lang-s)))
    (.append sb ")")
    (.append sb (if block? "\n" ";"))))

(defn- emit-quote! [^StringBuilder sb attrs children state]
  (check-attrs! :quote attrs #{:block :attribution})
  (let [block? (if (some? (:block attrs)) (boolean (:block attrs)) true)
        attr   (:attribution attrs)]
    (.append sb "#quote(block: ")
    (.append sb (if block? "true" "false"))
    (when attr
      (.append sb ", attribution: [")
      (emit-node! sb attr state)
      (.append sb "]"))
    (.append sb ")[")
    (emit-children! sb children state)
    (.append sb "]\n")))

(defn- emit-open-tag! [^StringBuilder sb tag attrs children node state]
  (let [fn-name (name tag)]
    (when-not (re-matches typst-ident-re fn-name)
      (impl/invalid! :hiccup (str "invalid Typst tag name: " tag) node))
    (.append sb \#)
    (.append sb fn-name)
    (when (seq attrs)
      (.append sb "(")
      (.append sb (format-named-args attrs))
      (.append sb ")"))
    (when (seq children)
      (.append sb "[")
      (emit-children! sb children state)
      (.append sb "]"))
    (when (and (empty? attrs) (empty? children))
      (.append sb "();"))))

(defn- emit-node! [^StringBuilder sb node state]
  (cond
    (nil? node)    nil
    (string? node) (.append sb (escape-typst-content node))
    (number? node) (.append sb (escape-typst-content (str node)))
    (vector? node)
    (let [[tag attrs children] (split-hiccup node)]
      (when-not (keyword? tag)
        (impl/invalid! :hiccup "Hiccup element vector must start with a keyword tag" node))
      (if-let [lvl (heading-levels tag)]
        (emit-heading! sb (long lvl) attrs children state)
        (if-let [^String prefix (inline-wrappers tag)]
          (do
            (check-attrs! tag attrs #{})
            (.append sb prefix)
            (emit-children! sb children state)
            (.append sb "]"))
          (case tag
            :doc       (do (emit-doc-preamble sb attrs) (emit-children! sb children state))
            :raw       (do
                         (check-attrs! :raw attrs #{})
                         (doseq [s children]
                           (when-not (string? s)
                             (impl/invalid! :raw "[:raw ...] children must be strings" s))
                           (.append sb ^String s)))
            :p         (do
                         (check-attrs! :p attrs #{:align})
                         (if-let [al (:align attrs)]
                           (do (.append sb "#align(") (.append sb (format-typst-val al)) (.append sb ")[")
                               (emit-children! sb children state) (.append sb "]\n"))
                           (do (emit-children! sb children state) (.append sb "\n\n"))))
            :br        (do (check-attrs! :br attrs #{}) (.append sb "#linebreak();"))
            :span      (do (.append sb "#text(") (.append sb (format-named-args (or attrs {})))
                           (.append sb ")[") (emit-children! sb children state) (.append sb "]"))
            :a         (do
                         (check-attrs! :a attrs #{:href})
                         (let [href (safe-url (:href attrs))]
                           (.append sb "#link(") (.append sb (escape-typst-string href)) (.append sb ")[")
                           (emit-children! sb children state) (.append sb "]")))
            :code      (emit-code! sb attrs children)
            :ul        (emit-list! sb "list" attrs children state)
            :ol        (emit-list! sb "enum" attrs children state)
            :grid      (emit-grid-or-stack! sb "grid" attrs children state)
            :stack     (emit-grid-or-stack! sb "stack" attrs children state)
            :table     (emit-table! sb attrs children state)
            :columns   (let [cnt (or (:count attrs) 2)
                             rest-attrs (dissoc attrs :count)]
                         (.append sb "#columns(") (.append sb (format-typst-val cnt))
                         (when (seq rest-attrs) (.append sb ", ") (.append sb (format-named-args rest-attrs)))
                         (.append sb ")[") (emit-children! sb children state) (.append sb "]\n"))
            :img       (emit-image! sb (or attrs {}) state)
            :quote     (emit-quote! sb attrs children state)
            :hr        (do (check-attrs! :hr attrs #{}) (.append sb "#line(length: 100%, stroke: 0.5pt + luma(180))\n"))
            :pagebreak (do
                         (check-attrs! :pagebreak attrs #{:weak :to})
                         (.append sb "#pagebreak(")
                         (when (seq attrs) (.append sb (format-named-args attrs)))
                         (.append sb ")\n"))
            (emit-open-tag! sb tag attrs children node state)))))

    (sequential? node)
    (emit-children! sb node state)

    :else
    (impl/invalid! :hiccup (str "unsupported Hiccup node: " (pr-str node)) node)))

(defn emit
  "Purely compile Hiccup `doc` to `[typst-source files-map]` without calling native code.
  Inline `byte[]` images in `[:img {:src bytes}]` are extracted into `files-map`."
  [doc]
  (when (nil? doc)
    (impl/invalid! :hiccup "Hiccup document must not be nil" doc))
  (let [sb    (StringBuilder. 256)
        state {:files (atom {}) :img-idx (atom 0)}]
    (emit-node! sb doc state)
    [(.toString sb) @(:files state)]))

(defn- do-render [comp doc opts]
  (let [[^String src extra-files] (emit doc)
        [^CompileOptions co _]    (compile-options-and-style opts false extra-files)]
    (run-compile comp (Source/typst src) co)))

(defn render
  "Compile Hiccup `doc` to PDF. Accepts optional `compiler` and `opts` (see `compile`)."
  ([doc] (do-render nil doc nil))
  ([a b] (let [[c doc opts] (split-compiler-args a b nil false)]
           (do-render c doc opts)))
  ([a b c] (let [[comp doc opts] (split-compiler-args a b c true)]
             (do-render comp doc opts))))
