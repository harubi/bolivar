(ns ^:no-doc sa.ingenious.pdf.internal
  "Shared anomaly translation, error handling, and option conformance for `sa.ingenious.pdf`
  and `sa.ingenious.pdf.typst`. Not part of the public API."
  (:require [clojure.string :as str])
  (:import [java.io File UncheckedIOException]
           [java.nio.file InvalidPathException Path]
           [sa.ingenious.pdf Diagnostic Diagnostic$Severity PdfException PdfException$CompileError]))

(set! *warn-on-reflection* true)

(def failures
  "Each Java PdfException subclass, by simple name, as [error-kw anomaly-category]."
  {"InvalidPath"        [:invalid-path         :cognitect.anomalies/incorrect]
   "InvalidArgument"    [:invalid-argument     :cognitect.anomalies/incorrect]
   "IoNotFound"         [:io-not-found         :cognitect.anomalies/not-found]
   "IoPermissionDenied" [:io-permission-denied :cognitect.anomalies/forbidden]
   "IoError"            [:io-error             :cognitect.anomalies/fault]
   "SyntaxError"        [:syntax-error         :cognitect.anomalies/incorrect]
   "EncryptionError"    [:encryption-error     :cognitect.anomalies/forbidden]
   "MalformedPdf"       [:malformed-pdf        :cognitect.anomalies/incorrect]
   "DecodeError"        [:decode-error         :cognitect.anomalies/incorrect]
   "Cancelled"          [:cancelled            :cognitect.anomalies/interrupted]
   "RuntimeError"       [:runtime-error        :cognitect.anomalies/fault]
   "Unsupported"        [:unsupported          :cognitect.anomalies/unsupported]
   "NativeError"        [:native-error         :cognitect.anomalies/fault]
   "CompileError"       [:compile-error        :cognitect.anomalies/incorrect]})

(defn anomaly
  [error category message]
  {:sa.ingenious.pdf/error       error
   :cognitect.anomalies/category category
   :cognitect.anomalies/message  message})

(defn invalid!
  "Throw an `:invalid-argument` ex-info before calling into Java/native code."
  [key message value]
  (throw (ex-info message
                  (assoc (anomaly :invalid-argument :cognitect.anomalies/incorrect message)
                         :sa.ingenious.pdf/key   key
                         :sa.ingenious.pdf/value value))))

(defn option-key
  "A native option name (`snap_tolerance`) as its Clojure key (`:snap-tolerance`)."
  [field]
  (case field
    "font_size_pt" :font-size
    ("margin_top" "margin_right" "margin_bottom" "margin_left") :margin
    (keyword (str/replace field "_" "-"))))

(defn diagnostic-map
  [^Diagnostic d]
  {:severity (if (= (.severity d) Diagnostic$Severity/WARNING) :warning :error)
   :message  (.message d)
   :hints    (vec (.hints d))
   :file     (.file d)
   :line     (.line d)
   :column   (.column d)})

(defn translate
  "The ex-info for a Bolivar failure, or nil for any other exception."
  [^Throwable e]
  (cond
    (instance? PdfException$CompileError e)
    (let [^PdfException$CompileError e e]
      (ex-info (.getMessage e)
               (assoc (anomaly :compile-error :cognitect.anomalies/incorrect (.getMessage e))
                      :sa.ingenious.pdf/code        (.code e)
                      :sa.ingenious.pdf/diagnostics (mapv diagnostic-map (.diagnostics e)))
               e))

    (instance? PdfException e)
    (let [^PdfException e e
          [error category] (failures (.getSimpleName (class e))
                                     [:native-error :cognitect.anomalies/fault])]
      (ex-info (.getMessage e)
               (cond-> (assoc (anomaly error category (.getMessage e))
                              :sa.ingenious.pdf/code (.code e))
                 (.field e) (assoc :sa.ingenious.pdf/key (option-key (.field e))))
               e))

    (instance? UncheckedIOException e)
    (ex-info (or (.getMessage e) "I/O error")
             (anomaly :io-error :cognitect.anomalies/fault (or (.getMessage e) "I/O error"))
             e)

    ;; A closed document/compiler, or a jar and native library from different builds.
    (instance? IllegalStateException e)
    (ex-info (.getMessage e)
             (anomaly :illegal-state :cognitect.anomalies/conflict (.getMessage e))
             e)

    :else nil))

(defmacro bolivar
  "Run a Bolivar call, rethrowing its failures as ex-info. Wrap Bolivar calls only, so that a
  caller's own exceptions pass through unchanged."
  [& body]
  `(try
     ~@body
     (catch clojure.lang.ExceptionInfo e# (throw e#))
     (catch RuntimeException e# (throw (or (translate e#) e#)))))

(defn int32? [v]
  (and (integer? v) (<= Integer/MIN_VALUE v Integer/MAX_VALUE)))

(defn int64? [v]
  (and (integer? v) (<= Long/MIN_VALUE v Long/MAX_VALUE)))

(defn ->path ^Path [k v]
  (cond
    (instance? Path v) v
    (instance? File v) (try
                         (.toPath ^File v)
                         (catch InvalidPathException e
                           (invalid! k (.getMessage e) v)))
    (string? v)        (try
                         (Path/of ^String v (make-array String 0))
                         (catch InvalidPathException e
                           (invalid! k (.getMessage e) v)))
    :else              (invalid! k (str k " must be a path string, File or Path") v)))

(defn conform
  "Check map `m` against `spec` (key -> type) using `coerce-fn` (fn [type key val]).
  Drops nil values (nil leaves an option unset)."
  [spec what coerce-fn m]
  (when-not (or (nil? m) (map? m))
    (invalid! nil (str what " must be a map") m))
  (reduce-kv (fn [out k v]
               (let [type (or (spec k) (invalid! k (str "Unknown " what " " k) m))]
                 (cond-> out (some? v) (assoc k (coerce-fn type k v)))))
             {}
             m))
