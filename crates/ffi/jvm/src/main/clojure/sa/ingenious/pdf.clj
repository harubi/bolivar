(ns sa.ingenious.pdf
  "PDF text, layout and tables from Clojure.

  Open a document with `open` and close it with `with-open`:

      (with-open [doc (pdf/open \"report.pdf\")]
        (into [] (map :text) (pdf/pages doc)))

  For creating PDFs from Typst, Markdown, HTML, or Hiccup, see `sa.ingenious.pdf.typst`.

  Sources (`pages`, `raw-pages`, `page-texts`, `page-summaries`, `tables`, `table-rows`) are
  reducible, not seqs. They read one page at a time inside `reduce`, `transduce`, `into`, `run!`
  or `eduction`, and free their native cursor when the reduction ends, however it ends.

  Every source takes cursor options that narrow the document's pages, never widen them:
    :pages       the 1-based page numbers to keep ([] keeps none)
    :skip        how many of those to pass over first
    :max-pages   the most pages to read
    :read-ahead  how many pages may run ahead of the reader (default 50); it also caps the
                 parallelism and the pages that wait finished behind a slow one
  A first read with {:max-pages 2} and a second with {:skip 2} read every page once.

  Layout and raw pages are views: read-only maps over the page's columns, so a page of 4,000
  characters costs a few arrays, not 4,000 maps. A view keeps its whole page alive. To keep data
  past the page, copy it with `realize` (or `clojure.datafy/datafy`).

  Failures throw `ex-info` with:
    :cognitect.anomalies/category  e.g. :cognitect.anomalies/not-found
    :cognitect.anomalies/message   the message
    ::error                        e.g. :io-not-found, :invalid-argument
    ::code                         the native status, when there is one
    ::key                          the option at fault, when there is one

  The JVM must allow native access: `--enable-native-access=ALL-UNNAMED`."
  (:require [clojure.core.protocols :as protocols]
            [clojure.string :as str]
            [sa.ingenious.pdf.internal :as impl])
  (:import [clojure.lang APersistentVector$RSeq ArityException Associative Counted IFn IFn$OLO
            IHashEq IKVReduce IKeywordLookup ILookup ILookupThunk IMeta IObj IPersistentCollection
            IPersistentMap IPersistentVector IReduce IReduceInit Indexed MapEntry MapEquivalence
            Murmur3 PersistentArrayMap RT Seqable Sequential Util]
           [java.io File InputStream Writer]
           [java.lang.foreign MemorySegment]
           [java.nio.file Path]
           [java.util Collection Collections Iterator LinkedHashSet List Map
            NoSuchElementException Objects RandomAccess]
           [java.util.concurrent.atomic AtomicReferenceArray]
           [sa.ingenious.pdf BoundingBox Cursor CursorOptions DigitStyle Document LayoutOptions
            LayoutPage Metadata MetadataEntry Options PageSummary PageTableRows PageText
            PageTextBox PageTextLine RawPage RawTable RawTableBoundingBox RawTableCell Table
            TableCell TableOptions TableStrategy TextBox TextLine TextPage]))

(set! *warn-on-reflection* true)

;;;; Options
;;
;; Each option map has a spec: key -> type. `conform` checks keys and types and drops nil values
;; (nil leaves an option unset). Native code checks the values themselves and names the option
;; at fault, which arrives as ::key.

(declare layout-options)

(defn- coerce
  "`v` as the Java value an option of type `type` takes."
  [type key v]
  (letfn [(want [what] (impl/invalid! key (str key " must be " what) v))]
    (case type
      :string   (if (string? v) v (want "a string"))
      :boolean  (if (boolean? v) v (want "true or false"))
      :int      (if (impl/int32? v) (Integer/valueOf (int v)) (want "an integer"))
      :number   (if (number? v) (Double/valueOf (double v)) (want "a number"))
      :pages    (if (and (sequential? v) (every? impl/int32? v))
                  (mapv #(Integer/valueOf (int %)) v)
                  (want "a sequence of 1-based page numbers"))
      :numbers  (if (and (sequential? v) (every? number? v))
                  (mapv #(Double/valueOf (double %)) v)
                  (want "a sequence of numbers"))
      :box      (if (and (sequential? v) (= 4 (count v)) (every? number? v))
                  (let [[x0 y0 x1 y1] (map double v)] (BoundingBox. x0 y0 x1 y1))
                  (want "[x0 y0 x1 y1]"))
      :strategy (if (or (keyword? v) (string? v))
                  (try (TableStrategy/parse (str/replace (name v) "-" "_"))
                       (catch IllegalArgumentException e (impl/invalid! key (.getMessage e) v)))
                  (want "a keyword such as :lines"))
      :layout   (layout-options v))))

(defn- conform [spec what m]
  (impl/conform spec what coerce m))

(def ^:private layout-spec
  {:line-overlap    :number
   :char-margin     :number
   :line-margin     :number
   :word-margin     :number
   :boxes-flow      :number
   :detect-vertical :boolean
   :all-texts       :boolean})

(defn- layout-options ^LayoutOptions [m]
  (let [o (conform layout-spec "layout option" m)]
    (LayoutOptions. (:line-overlap o) (:char-margin o) (:line-margin o) (:word-margin o)
                    (:boxes-flow o)
                    ;; An explicit nil :boxes-flow turns box ordering off, as in pdfminer.
                    (and (contains? m :boxes-flow) (nil? (:boxes-flow m)))
                    (:detect-vertical o) (:all-texts o))))

(def ^:private document-spec
  {:password  :string
   :pages     :pages
   :max-pages :int
   :caching   :boolean
   :bidi      :boolean
   :layout    :layout})

(defn- options ^Options [m]
  (let [o (conform document-spec "option" m)]
    (Options. (:password o) (:pages o) (:max-pages o) (:caching o) (:bidi o) (:layout o))))

(def ^:private table-spec
  {:vertical-strategy         :strategy
   :horizontal-strategy       :strategy
   :snap-tolerance            :number
   :snap-x-tolerance          :number
   :snap-y-tolerance          :number
   :join-tolerance            :number
   :join-x-tolerance          :number
   :join-y-tolerance          :number
   :intersection-tolerance    :number
   :intersection-x-tolerance  :number
   :intersection-y-tolerance  :number
   :explicit-vertical-lines   :numbers
   :explicit-horizontal-lines :numbers
   :crop                      :box
   :first-page-crop           :box})

(defn- ->table-options
  "TableOptions from conformed table values. :max-pages is a cursor option, for every source."
  ^TableOptions [o]
  (TableOptions. (:vertical-strategy o) (:horizontal-strategy o)
                 (:snap-tolerance o) (:snap-x-tolerance o) (:snap-y-tolerance o)
                 (:join-tolerance o) (:join-x-tolerance o) (:join-y-tolerance o)
                 (:intersection-tolerance o) (:intersection-x-tolerance o)
                 (:intersection-y-tolerance o)
                 (:explicit-vertical-lines o) (:explicit-horizontal-lines o)
                 (:crop o) (:first-page-crop o)
                 nil))

(def ^:private cursor-spec
  {:pages      :pages
   :skip       :int
   :max-pages  :int
   :read-ahead :int})

(defn- ->cursor-options ^CursorOptions [o]
  (CursorOptions. (:pages o) (:skip o) (:max-pages o) (:read-ahead o)))

(defn- cursor-options ^CursorOptions [m]
  (->cursor-options (conform cursor-spec "cursor option" m)))

(defn- split-options
  "A table source's opts map, checked once, as [table options, cursor options]."
  [m]
  (let [o (conform (merge table-spec cursor-spec) "table option" m)]
    [(->table-options o) (->cursor-options o)]))

;;;; Views
;;
;; A view is a read-only map over one object of a page: a line, box, page, or column map (`View`),
;; or a direct index into a page's columnar arrays (`IndexedView`, allocating zero Java Glyph
;; wrappers). Its `Kind` precomputes per-key `ILookupThunk`s so polymorphic keyword call sites
;; allocate nothing. A view equals, and hashes like, the plain map `realize` makes of it.

(deftype Kind [name ks fns getters thunks miss-thunk realize])

(defprotocol ^:private Realize
  (-realize [x]))

(defn view?
  "Whether `x` is a view (see `realize`)."
  [x]
  (instance? sa.ingenious.pdf.Realize x))

(defn realize
  "Copy a view, and every view inside it, into plain maps and vectors that keep nothing of the
  page alive. Other values come back unchanged."
  [x]
  (if (view? x) (-realize x) x))

(defn- entries
  "A view's entries, in key order."
  ^clojure.lang.PersistentVector [^Kind kind obj ctx]
  (let [^List fns (.-fns kind)]
    (into [] (map-indexed (fn [i k] (MapEntry/create k ((.get fns i) obj ctx)))) (.-ks kind))))

(defn- indexed-entries
  "An indexed view's entries, in key order."
  ^clojure.lang.PersistentVector [^Kind kind page ^long idx]
  (let [^List fns (.-fns kind)]
    (into [] (map-indexed (fn [i k]
                            (let [^IFn$OLO f (.get fns i)]
                              (MapEntry/create k (.invokePrim f page idx)))))
          (.-ks kind))))

(defmacro ^:private flat-map
  "A map of the given keys and values, stored flat as Clojure stores small maps: one array, no
  hashing. Lookups scan it, which beats a hash trie at these sizes."
  [& kvs]
  (let [arr (gensym "arr")]
    `(let [~arr (object-array ~(count kvs))]
       ~@(map-indexed (fn [i form] `(aset ~arr ~i (RT/box ~form))) kvs)
       (PersistentArrayMap. ~arr))))

(defn- copy-entries
  "A plain map of a view's entries, each realized, in key order; a key in `overrides` takes the
  value given there instead, as is."
  [^Kind kind obj ctx overrides]
  (let [^List ks  (.-ks kind)
        ^List fns (.-fns kind)
        n         (.size ks)
        arr       (object-array (* 2 n))]
    (dotimes [i n]
      (let [k (.get ks i)]
        (aset arr (* 2 i) k)
        (aset arr (inc (* 2 i))
              (if (contains? overrides k) (get overrides k) (realize ((.get fns i) obj ctx))))))
    (PersistentArrayMap. arr)))

(defn- realize-as
  "A plain map of the view of `kind` over `obj`."
  [^Kind kind obj ctx]
  (if-let [realize-kind (.-realize kind)]
    (realize-kind obj ctx)
    (copy-entries kind obj ctx nil)))

(defn- realize-indexed
  [^Kind kind page ^long idx]
  (if-let [^IFn$OLO realize-kind (.-realize kind)]
    (.invokePrim realize-kind page idx)
    (let [^List ks  (.-ks kind)
          ^List fns (.-fns kind)
          n         (.size ks)
          arr       (object-array (* 2 n))]
      (dotimes [i n]
        (let [^IFn$OLO f (.get fns i)]
          (aset arr (* 2 i) (.get ks i))
          (aset arr (inc (* 2 i)) (realize (.invokePrim f page idx)))))
      (PersistentArrayMap. arr))))

(defn- view-equiv
  "Clojure value equality with any MapEquivalence map, scanning `ks`/`fns` without allocating."
  [^Kind kind obj ctx o]
  (and (instance? MapEquivalence o)
       (instance? Map o)
       (let [^List ks  (.-ks kind)
             ^List fns (.-fns kind)
             ^Map o    o
             n         (.size ks)]
         (and (== n (.size o))
              (loop [i 0]
                (if (>= i n)
                  true
                  (let [k (.get ks i)]
                    (if (and (.containsKey o k)
                             (Util/equiv ((.get fns i) obj ctx) (.get o k)))
                      (recur (unchecked-inc-int i))
                      false))))))))

(defn- view-equals
  "Java Map.equals semantics using Util/equals, without allocating intermediate entries."
  [^Kind kind obj ctx o]
  (and (instance? Map o)
       (let [^List ks  (.-ks kind)
             ^List fns (.-fns kind)
             ^Map o    o
             n         (.size ks)]
         (and (== n (.size o))
              (loop [i 0]
                (if (>= i n)
                  true
                  (let [k (.get ks i)]
                    (if (and (.containsKey o k)
                             (Util/equals ((.get fns i) obj ctx) (.get o k)))
                      (recur (unchecked-inc-int i))
                      false))))))))

(defn- view-hash-code
  "Java Map.hashCode (sum of keyHash ^ valHash), without allocating intermediate entries."
  ^long [^Kind kind obj ctx]
  (let [^List ks  (.-ks kind)
        ^List fns (.-fns kind)
        n         (.size ks)]
    (loop [i 0, h (int 0)]
      (if (>= i n)
        h
        (let [k (.get ks i)
              v ((.get fns i) obj ctx)]
          (recur (unchecked-inc-int i)
                 (unchecked-add-int h (bit-xor (Objects/hashCode k) (Objects/hashCode v)))))))))

(defn- indexed-view-equiv
  [^Kind kind page ^long idx o]
  (and (instance? MapEquivalence o)
       (instance? Map o)
       (let [^List ks  (.-ks kind)
             ^List fns (.-fns kind)
             ^Map o    o
             n         (.size ks)]
         (and (== n (.size o))
              (loop [i 0]
                (if (>= i n)
                  true
                  (let [k (.get ks i)
                        ^IFn$OLO f (.get fns i)]
                    (if (and (.containsKey o k)
                             (Util/equiv (.invokePrim f page idx) (.get o k)))
                      (recur (unchecked-inc-int i))
                      false))))))))

(defn- indexed-view-equals
  [^Kind kind page ^long idx o]
  (and (instance? Map o)
       (let [^List ks  (.-ks kind)
             ^List fns (.-fns kind)
             ^Map o    o
             n         (.size ks)]
         (and (== n (.size o))
              (loop [i 0]
                (if (>= i n)
                  true
                  (let [k (.get ks i)
                        ^IFn$OLO f (.get fns i)]
                    (if (and (.containsKey o k)
                             (Util/equals (.invokePrim f page idx) (.get o k)))
                      (recur (unchecked-inc-int i))
                      false))))))))

(defn- indexed-view-hash-code
  ^long [^Kind kind page ^long idx]
  (let [^List ks  (.-ks kind)
        ^List fns (.-fns kind)
        n         (.size ks)]
    (loop [i 0, h (int 0)]
      (if (>= i n)
        h
        (let [k (.get ks i)
              ^IFn$OLO f (.get fns i)
              v (.invokePrim f page idx)]
          (recur (unchecked-inc-int i)
                 (unchecked-add-int h (bit-xor (Objects/hashCode k) (Objects/hashCode v)))))))))

(defn- apply-map-fn [^ILookup m ^clojure.lang.ISeq args ^String type-name]
  (let [n (count args)]
    (case n
      1 (.valAt m (first args) nil)
      2 (.valAt m (first args) (second args))
      (throw (ArityException. n type-name)))))

(deftype View [^Kind kind obj ctx metadata]
  ILookup
  (valAt [this k] (.valAt this k nil))
  (valAt [_ k not-found]
    (if-let [getter (get (.-getters kind) k)] (getter obj ctx) not-found))

  IKeywordLookup
  (getLookupThunk [_ k]
    (or (get (.-thunks kind) k) (.-miss-thunk kind)))

  IFn
  (invoke [this k] (.valAt this k nil))
  (invoke [this k not-found] (.valAt this k not-found))
  (applyTo [this args] (apply-map-fn this args "sa.ingenious.pdf.View"))

  Counted
  (count [_] (count (.-ks kind)))

  Seqable
  (seq [_] (seq (entries kind obj ctx)))

  IKVReduce
  (kvreduce [_ f init]
    (let [^List fns (.-fns kind)]
      (reduce-kv (fn [acc i k] (f acc k ((.get fns i) obj ctx))) init (.-ks kind))))

  Associative
  (containsKey [_ k] (contains? (.-getters kind) k))
  (entryAt [this k] (when (.containsKey this k) (MapEntry/create k (.valAt this k nil))))
  (assoc [this k v] (assoc (realize this) k v))

  IPersistentMap
  (assocEx [this k v] (.assocEx ^IPersistentMap (realize this) k v))
  (without [this k] (dissoc (realize this) k))

  IPersistentCollection
  (cons [this o] (conj (realize this) o))
  (empty [_] (with-meta {} metadata))
  (equiv [this o] (or (identical? this o) (view-equiv kind obj ctx o)))

  MapEquivalence

  IHashEq
  (hasheq [this] (Murmur3/hashUnordered this))

  Iterable
  (iterator [_] (.iterator ^Iterable (entries kind obj ctx)))

  IMeta
  (meta [_] metadata)

  IObj
  (withMeta [_ m] (View. kind obj ctx m))

  Realize
  (-realize [_] (cond-> (realize-as kind obj ctx) metadata (with-meta metadata)))

  protocols/Datafiable
  (datafy [this] (realize this))

  Map
  (size [_] (count (.-ks kind)))
  (isEmpty [_] (empty? (.-ks kind)))
  (containsValue [_ v]
    (let [^List fns (.-fns kind)
          n (.size fns)]
      (loop [i 0]
        (cond
          (>= i n) false
          (Util/equals ((.get fns i) obj ctx) v) true
          :else (recur (unchecked-inc-int i))))))
  (get [this k] (.valAt this k nil))
  (keySet [_] (Collections/unmodifiableSet (LinkedHashSet. ^Collection (.-ks kind))))
  (values [this] (mapv val (seq this)))
  (entrySet [_] (Collections/unmodifiableSet (LinkedHashSet. ^Collection (entries kind obj ctx))))
  (put [_ _ _] (throw (UnsupportedOperationException.)))
  (remove [_ _] (throw (UnsupportedOperationException.)))
  (putAll [_ _] (throw (UnsupportedOperationException.)))
  (clear [_] (throw (UnsupportedOperationException.)))

  Object
  (equals [this o] (or (identical? this o) (view-equals kind obj ctx o)))
  (hashCode [_] (int (view-hash-code kind obj ctx)))
  (toString [this] (pr-str this)))

(deftype IndexedView [^Kind kind page ^int idx metadata]
  ILookup
  (valAt [this k] (.valAt this k nil))
  (valAt [_ k not-found]
    (if-let [^IFn$OLO getter (get (.-getters kind) k)]
      (.invokePrim getter page (long idx))
      not-found))

  IKeywordLookup
  (getLookupThunk [_ k]
    (or (get (.-thunks kind) k) (.-miss-thunk kind)))

  IFn
  (invoke [this k] (.valAt this k nil))
  (invoke [this k not-found] (.valAt this k not-found))
  (applyTo [this args] (apply-map-fn this args "sa.ingenious.pdf.IndexedView"))

  Counted
  (count [_] (count (.-ks kind)))

  Seqable
  (seq [_] (seq (indexed-entries kind page (long idx))))

  IKVReduce
  (kvreduce [_ f init]
    (let [^List fns (.-fns kind)]
      (reduce-kv (fn [acc i k]
                   (let [^IFn$OLO g (.get fns i)]
                     (f acc k (.invokePrim g page (long idx)))))
                 init
                 (.-ks kind))))

  Associative
  (containsKey [_ k] (contains? (.-getters kind) k))
  (entryAt [this k] (when (.containsKey this k) (MapEntry/create k (.valAt this k nil))))
  (assoc [this k v] (assoc (realize this) k v))

  IPersistentMap
  (assocEx [this k v] (.assocEx ^IPersistentMap (realize this) k v))
  (without [this k] (dissoc (realize this) k))

  IPersistentCollection
  (cons [this o] (conj (realize this) o))
  (empty [_] (with-meta {} metadata))
  (equiv [this o] (or (identical? this o) (indexed-view-equiv kind page (long idx) o)))

  MapEquivalence

  IHashEq
  (hasheq [this] (Murmur3/hashUnordered this))

  Iterable
  (iterator [_] (.iterator ^Iterable (indexed-entries kind page (long idx))))

  IMeta
  (meta [_] metadata)

  IObj
  (withMeta [_ m] (IndexedView. kind page idx m))

  Realize
  (-realize [_] (cond-> (realize-indexed kind page (long idx)) metadata (with-meta metadata)))

  protocols/Datafiable
  (datafy [this] (realize this))

  Map
  (size [_] (count (.-ks kind)))
  (isEmpty [_] (empty? (.-ks kind)))
  (containsValue [_ v]
    (let [^List fns (.-fns kind)
          n (.size fns)]
      (loop [i 0]
        (if (>= i n)
          false
          (let [^IFn$OLO g (.get fns i)]
            (if (Util/equals (.invokePrim g page (long idx)) v)
              true
              (recur (unchecked-inc-int i))))))))
  (get [this k] (.valAt this k nil))
  (keySet [_] (Collections/unmodifiableSet (LinkedHashSet. ^Collection (.-ks kind))))
  (values [this] (mapv val (seq this)))
  (entrySet [_]
    (Collections/unmodifiableSet (LinkedHashSet. ^Collection (indexed-entries kind page (long idx)))))
  (put [_ _ _] (throw (UnsupportedOperationException.)))
  (remove [_ _] (throw (UnsupportedOperationException.)))
  (putAll [_ _] (throw (UnsupportedOperationException.)))
  (clear [_] (throw (UnsupportedOperationException.)))

  Object
  (equals [this o] (or (identical? this o) (indexed-view-equals kind page (long idx) o)))
  (hashCode [_] (int (indexed-view-hash-code kind page (long idx))))
  (toString [this] (pr-str this)))

(defn- make-view-kind
  "Build a `Kind` for `View` with precomputed per-key and negative `ILookupThunk`s."
  [kind-name ks fns realize-fn]
  (let [getters (zipmap ks fns)
        k-ref   (volatile! nil)
        thunks  (into {}
                      (map (fn [[k getter]]
                             [k (reify ILookupThunk
                                  (get [thunk target]
                                    (if (and (instance? View target)
                                             (identical? @k-ref (.-kind ^View target)))
                                      (getter (.-obj ^View target) (.-ctx ^View target))
                                      thunk)))]))
                      getters)
        miss    (reify ILookupThunk
                  (get [thunk target]
                    (if (and (instance? View target)
                             (identical? @k-ref (.-kind ^View target)))
                      nil
                      thunk)))
        kind    (Kind. kind-name ks fns getters thunks miss realize-fn)]
    (vreset! k-ref kind)
    kind))

(defn- make-indexed-kind
  "Build a `Kind` for `IndexedView` with precomputed per-key and negative `ILookupThunk`s."
  [kind-name ks fns realize-fn]
  (let [getters (zipmap ks fns)
        k-ref   (volatile! nil)
        thunks  (into {}
                      (map (fn [[k ^IFn$OLO getter]]
                             [k (reify ILookupThunk
                                  (get [thunk target]
                                    (if (and (instance? IndexedView target)
                                             (identical? @k-ref (.-kind ^IndexedView target)))
                                      (.invokePrim getter
                                                   (.-page ^IndexedView target)
                                                   (long (.-idx ^IndexedView target)))
                                      thunk)))]))
                      getters)
        miss    (reify ILookupThunk
                  (get [thunk target]
                    (if (and (instance? IndexedView target)
                             (identical? @k-ref (.-kind ^IndexedView target)))
                      nil
                      thunk)))
        kind    (Kind. kind-name ks fns getters thunks miss realize-fn)]
    (vreset! k-ref kind)
    kind))

(defmacro ^:private defkind
  "Define a view kind over `(obj ctx)`. Leading options: `:extends kind` and `:realize expr`."
  [kind-name args & body]
  (let [options   (into {} (map vec) (take-while (comp #{:extends :realize} first)
                                                 (partition 2 body)))
        pairs     (drop (count options) (partition 2 body))
        [obj ctx] (if (= 2 (count args)) args [(first args) '_])
        parent    (:extends options)]
    `(def ~(vary-meta kind-name assoc :private true)
       (let [ks#  (into ~(if parent `(.-ks ~(with-meta parent {:tag `Kind})) []) ~(mapv first pairs))
             fns# (into ~(if parent `(.-fns ~(with-meta parent {:tag `Kind})) [])
                        ~(mapv (fn [[_ expr]] `(fn [~obj ~ctx] ~expr)) pairs))]
         (make-view-kind '~kind-name ks# fns#
                         ~(when-let [realize (:realize options)] `(fn [~obj ~ctx] ~realize)))))))

(defmacro ^:private defindexed-kind
  "Define an index-backed view kind over `(page ^long idx)`. Getters implement `IFn$OLO` so the
  index is passed unboxed."
  [kind-name [page idx] & body]
  (let [options (into {} (map vec) (take-while (comp #{:extends :realize} first)
                                               (partition 2 body)))
        pairs   (drop (count options) (partition 2 body))
        parent  (:extends options)
        idx-sym (with-meta idx {:tag 'long})]
    `(def ~(vary-meta kind-name assoc :private true)
       (let [ks#  (into ~(if parent `(.-ks ~(with-meta parent {:tag `Kind})) []) ~(mapv first pairs))
             fns# (into ~(if parent `(.-fns ~(with-meta parent {:tag `Kind})) [])
                        ~(mapv (fn [[_ expr]] `(fn [~page ~idx-sym] ~expr)) pairs))]
         (make-indexed-kind '~kind-name ks# fns#
                            ~(when-let [realize (:realize options)] `(fn [~page ~idx-sym] ~realize)))))))

(defn- index-of
  "`k` as an index into `n` items, or nil, as Clojure's vectors read keys (without BigInt mod 2^64)."
  [k ^long n]
  (when (Util/isInteger k)
    (if (or (instance? Long k) (instance? Integer k) (instance? Short k) (instance? Byte k))
      (let [i (long k)]
        (when (< -1 i n) i))
      (when (and (>= k 0) (< k n))
        (long k)))))

(deftype ViewIterator [source ^:unsynchronized-mutable ^int i ^int to ^IFn$OLO make-item]
  Iterator
  (hasNext [_] (< i to))
  (next [_]
    (if (< i to)
      (let [item (.invokePrim make-item source (long i))]
        (set! i (unchecked-inc-int i))
        item)
      (throw (NoSuchElementException.)))))

(defn- lazy-view-seq [source ^long i ^long to ^IFn$OLO make-item]
  (when (< i to)
    (lazy-seq
     (cons (.invokePrim make-item source i)
           (lazy-view-seq source (inc i) to make-item)))))

(deftype Views [source ^int from ^int to ^IFn$OLO make-item metadata]
  ;; A read-only index-backed vector of views over `[from, to)` of `source`. Zero intermediate
  ;; Java list or iterator wrappers; O(1) first/nth/subvec; lazy seq, equiv, equals, hashCode.
  Counted
  (count [_] (- to from))

  Indexed
  (nth [_ i]
    (let [n (- to from)]
      (if (and (>= i 0) (< i n))
        (.invokePrim make-item source (long (+ from i)))
        (throw (IndexOutOfBoundsException. (str i))))))
  (nth [_ i not-found]
    (let [n (- to from)]
      (if (and (>= i 0) (< i n))
        (.invokePrim make-item source (long (+ from i)))
        not-found)))

  ILookup
  (valAt [this k] (.valAt this k nil))
  (valAt [this k not-found]
    (if-some [i (index-of k (- to from))] (.nth this (int i)) not-found))

  IFn
  (invoke [this i] (.nth this (int i)))
  (applyTo [this args]
    (let [n (count args)]
      (if (== n 1)
        (.nth this (int (first args)))
        (throw (ArityException. n "sa.ingenious.pdf.Views")))))

  IPersistentVector
  (length [_] (- to from))
  (assocN [this i v] (assoc (realize this) i v))
  (containsKey [_ k] (some? (index-of k (- to from))))
  (entryAt [this k]
    (when-some [i (index-of k (- to from))] (MapEntry/create k (.nth this (int i)))))
  (assoc [this k v] (assoc (realize this) k v))
  (peek [this] (let [n (- to from)] (when (pos? n) (.nth this (dec n)))))
  (pop [this] (pop (realize this)))
  (rseq [this]
    (let [n (- to from)]
      (when (pos? n)
        (APersistentVector$RSeq. this (dec n)))))

  Sequential

  Seqable
  (seq [_] (lazy-view-seq source (long from) (long to) make-item))

  IReduceInit
  (reduce [_ f init]
    (loop [i from, acc init]
      (if (or (reduced? acc) (>= i to))
        (unreduced acc)
        (recur (unchecked-inc-int i) (f acc (.invokePrim make-item source (long i)))))))

  IReduce
  (reduce [_ f]
    (if (>= from to)
      (f)
      (loop [i (unchecked-inc-int from)
             acc (.invokePrim make-item source (long from))]
        (if (or (reduced? acc) (>= i to))
          (unreduced acc)
          (recur (unchecked-inc-int i) (f acc (.invokePrim make-item source (long i))))))))

  IKVReduce
  (kvreduce [_ f init]
    (let [n (- to from)]
      (loop [i 0, acc init]
        (if (or (reduced? acc) (>= i n))
          (unreduced acc)
          (recur (unchecked-inc-int i)
                 (f acc i (.invokePrim make-item source (long (+ from i)))))))))

  Comparable
  (compareTo [this o]
    (if (identical? this o)
      0
      (let [^IPersistentVector other o
            n (- to from)
            m (.count other)]
        (cond
          (< n m) -1
          (> n m) 1
          :else (loop [i 0]
                  (if (>= i n)
                    0
                    (let [c (Util/compare (.nth this i) (.nth other i))]
                      (if (zero? c) (recur (unchecked-inc-int i)) c))))))))

  IPersistentCollection
  (cons [this o] (conj (realize this) o))
  (empty [_] (with-meta [] metadata))
  (equiv [this o]
    (cond
      (identical? this o) true
      (or (sequential? o) (instance? List o))
      (let [n (- to from)]
        (cond
          (and (instance? List o) (instance? RandomAccess o))
          (let [^List l o]
            (and (== n (.size l))
                 (loop [i 0]
                   (if (>= i n)
                     true
                     (if (Util/equiv (.invokePrim make-item source (long (+ from i))) (.get l i))
                       (recur (unchecked-inc-int i))
                       false)))))

          (instance? Indexed o)
          (let [^Indexed idx-o o]
            (and (== n (count o))
                 (loop [i 0]
                   (if (>= i n)
                     true
                     (if (Util/equiv (.invokePrim make-item source (long (+ from i))) (.nth idx-o i))
                       (recur (unchecked-inc-int i))
                       false)))))

          (instance? List o)
          (let [^List l o]
            (and (== n (.size l))
                 (let [it (.iterator l)]
                   (loop [i from]
                     (if (>= i to)
                       true
                       (if (Util/equiv (.invokePrim make-item source (long i)) (.next it))
                         (recur (unchecked-inc-int i))
                         false))))))

          (and (counted? o) (not (== n (count o))))
          false

          :else
          (loop [i from, s (seq o)]
            (cond
              (>= i to) (nil? s)
              (nil? s)  false
              (Util/equiv (.invokePrim make-item source (long i)) (first s))
              (recur (unchecked-inc-int i) (next s))
              :else false))))
      :else false))

  IHashEq
  (hasheq [this] (Murmur3/hashOrdered this))

  Iterable
  (iterator [_] (ViewIterator. source from to make-item))

  IMeta
  (meta [_] metadata)

  IObj
  (withMeta [_ m] (Views. source from to make-item m))

  Realize
  (-realize [this] (cond-> (into [] (map realize) this) metadata (with-meta metadata)))

  protocols/Datafiable
  (datafy [this] (realize this))

  Object
  (equals [this o]
    ;; Match only Sequential / IPersistentVector (preserving Object.equals symmetry with java.util.List)
    ;; and compare elements using Util/equals (matching APersistentVector.doEquals on NaN).
    (cond
      (identical? this o) true
      (or (instance? IPersistentVector o) (instance? Sequential o))
      (let [n (- to from)]
        (cond
          (instance? Indexed o)
          (let [^Indexed idx-o o]
            (and (== n (count o))
                 (loop [i 0]
                   (if (>= i n)
                     true
                     (if (Util/equals (.invokePrim make-item source (long (+ from i))) (.nth idx-o i))
                       (recur (unchecked-inc-int i))
                       false)))))

          (and (counted? o) (not (== n (count o))))
          false

          :else
          (loop [i from, s (seq o)]
            (cond
              (>= i to) (nil? s)
              (nil? s)  false
              (Util/equals (.invokePrim make-item source (long i)) (first s))
              (recur (unchecked-inc-int i) (next s))
              :else false))))
      :else false))
  (hashCode [_]
    (loop [i from, h (int 1)]
      (if (>= i to)
        h
        (let [elem (.invokePrim make-item source (long i))]
          (recur (unchecked-inc-int i)
                 (unchecked-add-int (unchecked-multiply-int (int 31) h)
                                    (if (nil? elem) (int 0) (.hashCode ^Object elem))))))))
  (toString [this] (pr-str this)))

(defn- print-meta-prefix [v ^Writer w]
  (when (and *print-meta* (meta v))
    (.write w "^")
    (print-method (meta v) w)
    (.write w " ")))

(defn- print-view-map [v ^Writer w]
  (print-meta-prefix v w)
  (if (and *print-level* (<= (long *print-level*) 0))
    (.write w "#")
    (binding [*print-level* (when *print-level* (dec (long *print-level*)))]
      (.write w "{")
      (let [n     (count v)
            limit (if *print-length* (max 0 (min n (long *print-length*))) n)
            idx   (volatile! 0)]
        (reduce-kv (fn [_ k val]
                     (let [i (long @idx)]
                       (if (< i limit)
                         (do
                           (when (pos? i) (.write w ", "))
                           (print-method k w)
                           (.write w " ")
                           (print-method val w)
                           (vreset! idx (inc i))
                           nil)
                         (reduced nil))))
                   nil
                   v)
        (when (< limit n)
          (when (pos? limit) (.write w ", "))
          (.write w "...")))
      (.write w "}"))))

(defmethod print-method View [v ^Writer w] (print-view-map v w))
(defmethod print-method IndexedView [v ^Writer w] (print-view-map v w))
(defmethod print-method Views [v ^Writer w]
  (print-meta-prefix v w)
  (if (and *print-level* (<= (long *print-level*) 0))
    (.write w "#")
    (binding [*print-level* (when *print-level* (dec (long *print-level*)))]
      (.write w "[")
      (let [n     (count v)
            limit (if *print-length* (max 0 (min n (long *print-length*))) n)]
        (dotimes [i limit]
          (when (pos? i) (.write w " "))
          (print-method (nth v i) w))
        (when (< limit n)
          (when (pos? limit) (.write w " "))
          (.write w "...")))
      (.write w "]"))))

(defn- bbox [^BoundingBox b]
  {:x0 (.x0 b) :y0 (.y0 b) :x1 (.x1 b) :y1 (.y1 b)})

(defn- top-down-bbox [^RawTableBoundingBox b]
  {:x0 (.x0 b) :top (.top b) :x1 (.x1 b) :bottom (.bottom b)})

(defn- some-vec [xs] (some-> xs vec))

;;; Layout pages: boxes of lines of glyphs.

(defmacro ^:private indexed-glyph-map
  "The realized entries every glyph has, read directly from `page` at `i` with zero Glyph wrapper."
  [page i & more]
  `(let [x0# (Double/valueOf (.glyphX0 ~page ~i))
         y0# (Double/valueOf (.glyphY0 ~page ~i))
         x1# (Double/valueOf (.glyphX1 ~page ~i))
         y1# (Double/valueOf (.glyphY1 ~page ~i))]
     (flat-map :text (.glyphText ~page ~i)
               :bbox (flat-map :x0 x0# :y0 y0# :x1 x1# :y1 y1#)
               :x0 x0# :y0 y0# :x1 x1# :y1 y1#
               :font-name (.glyphFontName ~page ~i)
               :size (.glyphSize ~page ~i)
               :upright (.glyphUpright ~page ~i)
               ~@more)))

(defindexed-kind glyph [^TextPage p i]
  :realize (indexed-glyph-map p (int i))
  :text      (.glyphText p (int i))
  :bbox      (let [ii (int i)]
               (flat-map :x0 (.glyphX0 p ii) :y0 (.glyphY0 p ii)
                         :x1 (.glyphX1 p ii) :y1 (.glyphY1 p ii)))
  :x0        (.glyphX0 p (int i))
  :y0        (.glyphY0 p (int i))
  :x1        (.glyphX1 p (int i))
  :y1        (.glyphY1 p (int i))
  :font-name (.glyphFontName p (int i))
  :size      (.glyphSize p (int i))
  :upright   (.glyphUpright p (int i)))

(def ^:private ^IFn$OLO make-glyph
  (fn [^TextPage p ^long i] (IndexedView. glyph p (int i) nil)))

(defkind line [^TextLine l ^TextPage p]
  :bbox        (bbox (.bbox l))
  :orientation (.orientation l)
  :text        (.text l)
  :chars       (Views. p (.glyphStart l) (.glyphEnd l) make-glyph nil))

(def ^:private ^IFn$OLO make-line
  (fn [^TextPage p ^long i] (View. line (.line p (int i)) p nil)))

(defkind box [^TextBox b ^TextPage p]
  :bbox         (bbox (.bbox b))
  :writing-mode (.writingMode b)
  :text         (.text b)
  :lines        (Views. p (.lineStart b) (.lineEnd b) make-line nil))

(def ^:private ^IFn$OLO make-box
  (fn [^TextPage p ^long i] (View. box (.textBox p (int i)) p nil)))

(defn- realize-layout-page
  [page-kind ^TextPage page]
  (let [gc    (.glyphCount page)
        chars (loop [i 0, acc (transient [])]
                (if (< i gc)
                  (recur (unchecked-inc-int i) (conj! acc (indexed-glyph-map page i)))
                  (persistent! acc)))
        lc    (.lineCount page)
        lines (loop [i 0, acc (transient [])]
                (if (< i lc)
                  (let [l (.line page i)]
                    (recur (unchecked-inc-int i)
                           (conj! acc (copy-entries line l page
                                                    {:chars (subvec chars (.glyphStart l) (.glyphEnd l))}))))
                  (persistent! acc)))
        bc    (.textBoxCount page)
        boxes (loop [i 0, acc (transient [])]
                (if (< i bc)
                  (let [b (.textBox page i)]
                    (recur (unchecked-inc-int i)
                           (conj! acc (copy-entries box b page
                                                    {:lines (subvec lines (.lineStart b) (.lineEnd b))}))))
                  (persistent! acc)))]
    (copy-entries page-kind page nil {:text-boxes boxes :lines lines :chars chars})))

(declare layout-page)

(defkind layout-page [^LayoutPage p]
  :realize (realize-layout-page layout-page p)
  :page-number (.pageNumber p)
  :bbox        (bbox (.bbox p))
  :rotate      (.rotate p)
  :text        (.text p)
  :text-boxes  (Views. p 0 (.textBoxCount p) make-box nil)
  :lines       (Views. p 0 (.lineCount p) make-line nil)
  :chars       (Views. p 0 (.glyphCount p) make-glyph nil))

;;; Raw pages: the same layers, plus each glyph's graphics state, each line's raw text, the
;;; page's PDF identity and its tables.

(defn- glyph-matrix [^RawPage page ^long i]
  (let [ii (int i)]
    [(.glyphMatrix page ii 0) (.glyphMatrix page ii 1) (.glyphMatrix page ii 2)
     (.glyphMatrix page ii 3) (.glyphMatrix page ii 4) (.glyphMatrix page ii 5)]))

(defindexed-kind raw-glyph [^RawPage page i]
  :extends glyph
  :realize (let [ii (int i)]
             (indexed-glyph-map page ii
                                :advance (.glyphAdvance page ii)
                                :matrix (glyph-matrix page ii)
                                :marked-content-id (.glyphMarkedContentId page ii)
                                :tag (.glyphTag page ii)
                                :non-stroking-color-space (.glyphNonStrokingColorSpace page ii)
                                :stroking-color-space (.glyphStrokingColorSpace page ii)
                                :non-stroking-color (some-vec (.glyphNonStrokingColorList page ii))
                                :stroking-color (some-vec (.glyphStrokingColorList page ii))))
  :advance                  (.glyphAdvance page (int i))
  :matrix                   (glyph-matrix page (int i))
  :marked-content-id        (.glyphMarkedContentId page (int i))
  :tag                      (.glyphTag page (int i))
  :non-stroking-color-space (.glyphNonStrokingColorSpace page (int i))
  :stroking-color-space     (.glyphStrokingColorSpace page (int i))
  :non-stroking-color       (some-vec (.glyphNonStrokingColorList page (int i)))
  :stroking-color           (some-vec (.glyphStrokingColorList page (int i))))

(def ^:private ^IFn$OLO make-raw-glyph
  (fn [^RawPage p ^long i] (IndexedView. raw-glyph p (int i) nil)))

(defkind raw-line [^TextLine l ^RawPage p]
  :bbox        (bbox (.bbox l))
  :orientation (.orientation l)
  :raw-text    (.rawText l)
  :text        (.text l)
  :chars       (Views. p (.glyphStart l) (.glyphEnd l) make-raw-glyph nil))

(def ^:private ^IFn$OLO make-raw-line
  (fn [^RawPage p ^long i] (View. raw-line (.line p (int i)) p nil)))

(defkind raw-box [^TextBox b ^RawPage p]
  :bbox         (bbox (.bbox b))
  :writing-mode (.writingMode b)
  :text         (.text b)
  :lines        (Views. p (.lineStart b) (.lineEnd b) make-raw-line nil))

(def ^:private ^IFn$OLO make-raw-box
  (fn [^RawPage p ^long i] (View. raw-box (.textBox p (int i)) p nil)))

(defn- realize-raw-page
  "Realize a RawPage while sharing Clojure colour vectors across consecutive glyphs (even across
  nil colour gaps) that share identical pooled colour lists."
  [page-kind ^RawPage page]
  (let [gc    (.glyphCount page)
        chars (loop [i 0, acc (transient []), last-nc-l nil, last-nc-v nil, last-sc-l nil, last-sc-v nil]
                (if (< i gc)
                  (let [nc-l (.glyphNonStrokingColorList page i)
                        nc-v (cond
                               (nil? nc-l) nil
                               (identical? nc-l last-nc-l) last-nc-v
                               :else (vec nc-l))
                        sc-l (.glyphStrokingColorList page i)
                        sc-v (cond
                               (nil? sc-l) nil
                               (identical? sc-l last-sc-l) last-sc-v
                               :else (vec sc-l))
                        ch   (indexed-glyph-map page i
                                                :advance (.glyphAdvance page i)
                                                :matrix (glyph-matrix page i)
                                                :marked-content-id (.glyphMarkedContentId page i)
                                                :tag (.glyphTag page i)
                                                :non-stroking-color-space (.glyphNonStrokingColorSpace page i)
                                                :stroking-color-space (.glyphStrokingColorSpace page i)
                                                :non-stroking-color nc-v
                                                :stroking-color sc-v)]
                    (recur (unchecked-inc-int i)
                           (conj! acc ch)
                           (if nc-l nc-l last-nc-l)
                           (if nc-l nc-v last-nc-v)
                           (if sc-l sc-l last-sc-l)
                           (if sc-l sc-v last-sc-v)))
                  (persistent! acc)))
        lc    (.lineCount page)
        lines (loop [i 0, acc (transient [])]
                (if (< i lc)
                  (let [l (.line page i)]
                    (recur (unchecked-inc-int i)
                           (conj! acc (copy-entries raw-line l page
                                                    {:chars (subvec chars (.glyphStart l) (.glyphEnd l))}))))
                  (persistent! acc)))
        bc    (.textBoxCount page)
        boxes (loop [i 0, acc (transient [])]
                (if (< i bc)
                  (let [b (.textBox page i)]
                    (recur (unchecked-inc-int i)
                           (conj! acc (copy-entries raw-box b page
                                                    {:lines (subvec lines (.lineStart b) (.lineEnd b))}))))
                  (persistent! acc)))]
    (copy-entries page-kind page page {:text-boxes boxes :lines lines :chars chars})))

(defn- cell-map [row column row-span column-span bbox text]
  {:row-index    row
   :column-index column
   :row-span     row-span
   :column-span  column-span
   :bbox         bbox
   :text         text})

(defn- raw-table [^RawTable t]
  {:bbox         (top-down-bbox (.bbox t))
   :row-count    (.rowCount t)
   :column-count (.columnCount t)
   :cells        (mapv (fn [^RawTableCell c]
                         (cell-map (.rowIndex c) (.columnIndex c) (.rowSpan c) (.columnSpan c)
                                   (top-down-bbox (.bbox c)) (.text c)))
                       (.cells t))})

(defn- page-boxes [^RawPage p]
  (let [b (.boxes p)]
    {:media (some-vec (.media b))
     :crop  (some-vec (.crop b))
     :bleed (some-vec (.bleed b))
     :trim  (some-vec (.trim b))
     :art   (some-vec (.art b))}))

(declare raw-page-kind)

(defkind raw-page-kind [^RawPage p]
  :realize (realize-raw-page raw-page-kind p)
  :page-index  (.pageIndex p)
  :page-number (.pageNumber p)
  :object-id   (.objectId p)
  :label       (.label p)
  :rotation    (.rotation p)
  :user-unit   (.userUnit p)
  :boxes       (page-boxes p)
  :layout-bbox (bbox (.layoutBbox p))
  :text        (.text p)
  :text-boxes  (Views. p 0 (.textBoxCount p) make-raw-box nil)
  :lines       (Views. p 0 (.lineCount p) make-raw-line nil)
  :chars       (Views. p 0 (.glyphCount p) make-raw-glyph nil)
  :tables      (mapv raw-table (.tables p)))

(defn java-page
  "The Java page (`LayoutPage` or `RawPage`) a page view reads."
  [page]
  (if (and (instance? View page) (#{layout-page raw-page-kind} (.-kind ^View page)))
    (.-obj ^View page)
    (impl/invalid! nil "java-page takes a page from pages, raw-pages or raw-page" page)))

(defn- cached-col [^AtomicReferenceArray cache ^long slot make-fn]
  (let [v (.get cache (int slot))]
    (if (some? v)
      v
      (let [fresh (make-fn)]
        (if (.compareAndSet cache (int slot) nil fresh)
          fresh
          (.get cache (int slot)))))))

(defkind page-columns [^TextPage p ^AtomicReferenceArray cache]
  :x0        (cached-col cache 0 #(.glyphX0s p))
  :y0        (cached-col cache 1 #(.glyphY0s p))
  :x1        (cached-col cache 2 #(.glyphX1s p))
  :y1        (cached-col cache 3 #(.glyphY1s p))
  :size      (cached-col cache 4 #(.glyphSizes p))
  :upright   (cached-col cache 5 #(.glyphUprights p))
  :font-name (cached-col cache 6 #(.glyphFontNames p))
  :text      (cached-col cache 7 #(.glyphTexts p)))

(defkind raw-page-columns [^RawPage p ^AtomicReferenceArray cache]
  :extends page-columns
  :advance (cached-col cache 8 #(.glyphAdvances p))
  :matrix  (cached-col cache 9 #(.glyphMatrices p)))

(defn columns
  "A lazy view of a page's glyph columns as primitive arrays, cloning each column once on first
  read (so repeated reads, `=`, and `hash` on one columns map are stable): doubles for :x0 :y0
  :x1 :y1 :size (plus :advance and 6-stride :matrix on raw pages), booleans for :upright,
  strings for :font-name and :text."
  [page]
  (let [^TextPage p (java-page page)
        raw?        (instance? RawPage p)]
    (View. (if raw? raw-page-columns page-columns)
           p
           (AtomicReferenceArray. (int (if raw? 10 8)))
           nil)))

;;;; Small results, as plain maps

(defn- page-text-map [^PageText p]
  {:page-number  (.pageNumber p)
   :bbox         (bbox (.bbox p))
   :text-boxes   (mapv (fn [^PageTextBox b]
                         {:bbox              (bbox (.bbox b))
                          :text              (.text b)
                          :text-without-bidi (.textWithoutBidi b)
                          :lines             (mapv (fn [^PageTextLine l]
                                                     {:bbox              (bbox (.bbox l))
                                                      :text              (.text l)
                                                      :text-without-bidi (.textWithoutBidi l)})
                                                   (.lines b))})
                       (.textBoxes p))
   :fonts        (set (.fonts p))
   :digit-styles (into #{} (map (fn [^DigitStyle s] [(.fontName s) (long (.size s))]))
                       (.digitStyles p))})

(defn- summary-map [^PageSummary s]
  {:page-number (.pageNumber s)
   :text        (.text s)
   :bbox        (bbox (.bbox s))
   :rotate      (.rotate s)})

(defn- table-map [^Table t]
  {:page-number  (.pageNumber t)
   :bbox         (bbox (.bbox t))
   :row-count    (.rowCount t)
   :column-count (.columnCount t)
   :cells        (mapv (fn [^TableCell c]
                         (cell-map (.rowIndex c) (.columnIndex c) (.rowSpan c) (.columnSpan c)
                                   (bbox (.bbox c)) (.text c)))
                       (.cells t))})

(defn- table-rows-map [^PageTableRows r]
  {:page-number   (.pageNumber r)
   :cells         (vec (.cells r))
   :row-offsets   (vec (.rowOffsets r))
   :table-offsets (vec (.tableOffsets r))})

(defn- metadata-map [^Metadata m]
  (let [v (.version m)
        p (.permissions m)]
    {:document-info         (into {} (map (fn [^MetadataEntry e] [(.key e) (.value e)]))
                                  (.documentInfo m))
     :title                 (.title m)
     :author                (.author m)
     :subject               (.subject m)
     :keywords              (.keywords m)
     :creator               (.creator m)
     :producer              (.producer m)
     :creation-date-raw     (.creationDateRaw m)
     :creation-date-iso     (.creationDateIso m)
     :modification-date-raw (.modificationDateRaw m)
     :modification-date-iso (.modificationDateIso m)
     :version               {:header    (.header v)
                             :catalog   (.catalog v)
                             :effective (.effective v)}
     :file-size-bytes       (.fileSizeBytes m)
     :page-count            (.pageCount m)
     :encrypted             (.encrypted m)
     :permissions           {:printable   (.printable p)
                             :modifiable  (.modifiable p)
                             :extractable (.extractable p)}
     :linearized            (.linearized m)
     :tagged                (.tagged m)
     :user-properties       (.userProperties m)
     :suspects              (.suspects m)
     :form                  (.form m)
     :has-javascript        (.hasJavascript m)
     :has-metadata-stream   (.hasMetadataStream m)
     :xmp-metadata          (.xmpMetadata m)}))

;;;; Documents

(defn- require-doc ^Document [doc]
  (if (instance? Document doc)
    doc
    (impl/invalid! :doc "doc must be an open Document" (some-> doc class .getName))))

(defn open
  "Open a PDF; close it with `with-open`. `source` is a path string, java.nio.file.Path,
  java.io.File, java.io.InputStream (read to its end, then closed), java.lang.foreign.MemorySegment,
  or byte array. A file is memory-mapped: keep it unchanged while the document is open.

  `opts` (a nil value leaves an option unset):
    :password   the password
    :pages      the 1-based page numbers to read
    :max-pages  read at most this many pages
    :caching    cache decoded objects (default true)
    :bidi       reorder right-to-left text
    :layout     {:line-overlap :char-margin :line-margin :word-margin :detect-vertical
                 :all-texts :boxes-flow}; an explicit nil :boxes-flow turns box ordering off"
  (^Document [source] (open source nil))
  (^Document [source opts]
   (let [o (options opts)]
     (impl/bolivar
      (condp instance? source
        String        (Document/open ^String source o)
        Path          (Document/open ^Path source o)
        File          (Document/open ^File source o)
        InputStream   (Document/open ^InputStream source o)
        MemorySegment (Document/open ^MemorySegment source o)
        (if (bytes? source)
          (Document/open ^bytes source o)
          (impl/invalid! :source "source must be a path, File, InputStream, MemorySegment or byte array"
                         (some-> source class .getName))))))))

(defn text
  "The document's text, pages separated by form feeds."
  [doc]
  (let [^Document d (require-doc doc)]
    (impl/bolivar (.text d))))

(defn extract-text
  "Open `source`, read its text, and close it."
  ([source] (extract-text source nil))
  ([source opts]
   (with-open [doc (open source opts)]
     (text doc))))

(defn metadata
  "The document's metadata, as a map."
  [doc]
  (let [^Document d (require-doc doc)]
    (impl/bolivar (metadata-map (.metadata d)))))

(defn page-count
  "The number of pages the document's options select."
  [doc]
  (let [^Document d (require-doc doc)]
    (impl/bolivar (.pageCount d))))

(defn declared-page-count
  "The number of pages the file declares."
  [doc]
  (let [^Document d (require-doc doc)]
    (impl/bolivar (.declaredPageCount d))))

(defn raw-page
  "One 1-based page, with nothing dropped, as a view."
  [doc page-number]
  (let [^Document d (require-doc doc)
        ^Integer n  (coerce :int :page-number page-number)]
    (View. raw-page-kind (impl/bolivar (.rawPage d (.intValue n))) nil nil)))

(defn version
  "The Bolivar version."
  []
  (impl/bolivar (Document/version)))

(defn- source
  "A reducible over the cursor `open-cursor` opens. Each reduction opens its own cursor and closes
  it at the end, so a source can be reduced again."
  [what open-cursor item]
  (letfn [(run [f init]
            (let [^Cursor cursor (impl/bolivar (open-cursor))]
              (try
                (loop [acc init]
                  (cond
                    (reduced? acc)                   @acc
                    (impl/bolivar (.hasNext cursor)) (recur (f acc (item (impl/bolivar (.next cursor)))))
                    :else                            acc))
                (finally (.close cursor)))))]
    (reify
      IReduceInit
      (reduce [_ f init] (run f init))

      IReduce
      (reduce [_ f]
        (let [none   (Object.)
              result (run (fn [acc x] (if (identical? acc none) x (f acc x))) none)]
          (if (identical? result none) (f) result)))

      Object
      (toString [_]
        (str "#<sa.ingenious.pdf/" what
             ": reducible, not a seq; use into, transduce, run!, reduce or eduction>")))))

(defn pages
  "The laid-out pages, as views. A page has :page-number :bbox :rotate :text :text-boxes, and all
  its :lines and :chars. Boxes hold :lines, and lines hold :chars; a char has :text :bbox :x0
  :y0 :x1 :y1 :font-name :size :upright. `opts` takes the cursor options (see the namespace)."
  ([doc] (pages doc nil))
  ([doc opts]
   (let [c           (cursor-options opts)
         ^Document d (require-doc doc)]
     (source "pages" #(.pages d c) #(View. layout-page % nil nil)))))

(defn raw-pages
  "Every page with nothing dropped, as views: the page's PDF identity and :boxes, its
  :text-boxes, :lines with :raw-text, :chars with their graphics state, and :tables in
  pdfplumber's top-down space. `opts` takes the cursor options."
  ([doc] (raw-pages doc nil))
  ([doc opts]
   (let [c           (cursor-options opts)
         ^Document d (require-doc doc)]
     (source "raw-pages" #(.rawPages d c) #(View. raw-page-kind % nil nil)))))

(defn page-texts
  "Each page's boxes and lines with :text and :text-without-bidi, its :fonts, and the
  :digit-styles [font whole-size] of its digits. `opts` takes the cursor options."
  ([doc] (page-texts doc nil))
  ([doc opts]
   (let [c           (cursor-options opts)
         ^Document d (require-doc doc)]
     (source "page-texts" #(.pageTexts d c) page-text-map))))

(defn page-summaries
  "Each page's :page-number :text :bbox :rotate. `opts` takes the cursor options."
  ([doc] (page-summaries doc nil))
  ([doc opts]
   (let [c           (cursor-options opts)
         ^Document d (require-doc doc)]
     (source "page-summaries" #(.pageSummaries d c) summary-map))))

(defn tables
  "Every table of every page, with :page-number :bbox :row-count :column-count :cells.

  `opts` uses pdfplumber's names: :vertical-strategy and :horizontal-strategy (:lines
  :lines-strict :text :explicit); :snap-tolerance, :join-tolerance, :intersection-tolerance and
  their -x- and -y- forms; :explicit-vertical-lines and :explicit-horizontal-lines; :crop and
  :first-page-crop as [x0 y0 x1 y1]. It also takes the cursor options (see the namespace)."
  ([doc] (tables doc nil))
  ([doc opts]
   (let [[t c]       (split-options opts)
         ^Document d (require-doc doc)]
     (source "tables" #(.tables d t c) table-map))))

(defn table-rows
  "Each page's raw table rows, as the pdfplumber-compatible pipeline emits them: :cells (nil for
  an empty cell), :row-offsets into the cells, :table-offsets into the rows. Takes the options of
  `tables`."
  ([doc] (table-rows doc nil))
  ([doc opts]
   (let [[t c]       (split-options opts)
         ^Document d (require-doc doc)]
     (source "table-rows" #(.tableRows d t c) table-rows-map))))
