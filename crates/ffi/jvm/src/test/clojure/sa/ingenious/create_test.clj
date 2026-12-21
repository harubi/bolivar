(ns sa.ingenious.create-test
  (:require [clojure.string :as str]
            [clojure.test :refer [deftest is testing use-fixtures]]
            [clojure.test.check :as tc]
            [clojure.test.check.generators :as gen]
            [clojure.test.check.properties :as prop]
            [sa.ingenious.pdf :as pdf]
            [sa.ingenious.pdf.typst :as typst])
  (:import [java.io File]
           [java.nio.charset StandardCharsets]
           [java.nio.file Files OpenOption]
           [java.nio.file.attribute FileAttribute]
           [sa.ingenious.pdf.internal Native]))

;; One-shot compiles share a default compiler and the bundled font pack, both made on the first
;; compile and kept for the process. Make them before any test counts live handles.
(use-fixtures :once (fn [run] (typst/compile "= Warm up") (run)))

(deftest compile-typst-with-edn-data-and-roundtrip
  (let [before (Native/liveHandles)
        res    (typst/compile
                "= Hello #sys.inputs.target\n#let d = json(\"data.json\")\nValue: #d.v — #d.items.join(\", \")"
                {:inputs  {:target "Clojure"}
                 :data    {:v 42 :items ["Alpha" "Beta"]}
                 :creator "bolivar-clj"})]
    (is (= 1 (:page-count res)))
    (is (bytes? (:pdf res)))
    (is (vector? (:warnings res)))
    (let [txt (pdf/extract-text (:pdf res))]
      (is (str/includes? txt "Hello Clojure"))
      (is (str/includes? txt "Value: 42"))
      (is (str/includes? txt "Alpha, Beta")))
    (is (= before (Native/liveHandles)))))

(deftest data-always-mounts-data-json-and-handles-big-numbers
  (let [before (Native/liveHandles)
        ;; A map whose keys happen to end in .json still mounts at data.json!
        res    (typst/compile
                "#let d = json(\"data.json\")\n= #d.at(\"schema.json\") / #d.big"
                {:data {"schema.json" "v2"
                        :big          12345678901234567890.123456789M}})
        txt    (pdf/extract-text (:pdf res))]
    (is (str/includes? txt "v2"))
    ;; BigInt > Double/MAX_VALUE encodes cleanly as JSON number (no overflow error)
    (let [huge-res (typst/compile
                    "#let raw = read(\"data.json\")\n#raw"
                    {:data {:huge 1000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000N}})]
      (is (= 1 (:page-count huge-res))))
    ;; Duplicate normalized JSON keys are rejected
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/compile "= Hi" {:data {:a 1 "a" 2}})))
    ;; Duplicate normalized :inputs keys are rejected
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/compile "= Hi" {:inputs {:a "1" "a" "2"}})))
    (is (= before (Native/liveHandles)))))

(deftest reusable-compiler-markdown-html-file-and-hiccup
  (let [before (Native/liveHandles)
        tmp    (Files/createTempFile "bolivar-clj-" ".typ" (make-array FileAttribute 0))]
    (try
      (Files/writeString tmp "= From File\n" StandardCharsets/UTF_8 (make-array OpenOption 0))
      (with-open [comp (typst/compiler {:system-fonts false})]
        (let [file-res (typst/compile-file comp tmp)]
          (is (= 1 (:page-count file-res)))
          (is (str/includes? (pdf/extract-text (:pdf file-res)) "From File")))

        ;; 1-arity with Compiler must throw, never silently compile empty PDF
        (is (thrown? clojure.lang.ExceptionInfo (typst/render comp)))
        (is (thrown? clojure.lang.ExceptionInfo (typst/compile comp)))

        (let [md-res (typst/compile-markdown
                      comp
                      "# Clojure Markdown\n\nBody text."
                      {:style {:title "MD" :paper :a4 :margin {:top :20mm :bottom :20mm}}})]
          (is (= 1 (:page-count md-res)))
          (is (str/includes? (pdf/extract-text (:pdf md-res)) "Clojure Markdown")))

        (let [html-res (typst/compile-html comp "<h1>Clojure HTML</h1><p>Works</p>")]
          (is (str/includes? (pdf/extract-text (:pdf html-res)) "Clojure HTML")))

        ;; Hiccup emit + render with nested inlines, columns, grid, table, inline SVG bytes, PDF/A-2b
        (let [svg-bytes (.getBytes "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><rect width=\"20\" height=\"20\" fill=\"blue\"/></svg>"
                                   StandardCharsets/UTF_8)
              hiccup    [:doc {:title "Quarterly Report"
                               :author "Bolivar"
                               :paper :a4
                               :margin {:top "20mm" :bottom "20mm"}
                               :font-size "11pt"
                               :lang :en}
                         [:h1 "Overview"]
                         [:p "Revenue grew " [:strong "24%"] " with " [:em "zero"] " regressions. "
                          [:a {:href "  https://example.com  "} "Details"]]
                         [:ul
                          [:li "Fast " [:code {:lang :clojure :block false} "(typst/render)"]]
                          [:li "Pure " [:code "typst/emit"]]]
                         [:table {:headers ["Quarter" "Revenue"]
                                  :columns [:1fr :1fr]}
                          [:tr nil [:td "Q1"] [:td "$1.2M"]]
                          [:tr [:td "Q2"] [:td "$1.5M"]]]
                         [:table {:columns 2}
                          [:p "Cell A"]
                          [:p "Cell B"]]
                         [:columns {:count 2 :gutter :12pt}
                          [:p "Left column"]
                          [:p "Right column"]]
                         [:grid {:columns [:1fr :1fr]}
                          [:p "Grid A"]
                          [:p "Grid B"]]
                         [:img {:src svg-bytes :ext :svg :width :10mm :caption "Badge"}]
                         [:code {:lang :clojure} "(typst/render [:h1 \"Hi\"])"]
                         [:quote {:block nil :attribution "Team"} "Built with Typst."]
                         [:hr]
                         [:pagebreak]
                         [:h2 "End"]]
              [typ-src files] (typst/emit hiccup)]
          (is (str/includes? typ-src "#heading(level: 1)"))
          (is (str/includes? typ-src "margin: (top: 20mm, bottom: 20mm)"))
          (is (str/includes? typ-src "size: 11pt"))
          ;; :grid emits separate cell blocks, not one merged block
          (is (str/includes? typ-src "#grid(columns: (1fr, 1fr), [#\"Grid A\";"))
          (is (str/includes? typ-src "], [#\"Grid B\";"))
          ;; inline :code with :block false does not emit block: true
          (is (str/includes? typ-src "#raw(\"(typst/render)\", lang: \"clojure\");"))
          ;; :quote with {:block nil} defaults to block: true
          (is (str/includes? typ-src "#quote(block: true"))
          (is (= 1 (count files)))
          (is (contains? files "__bolivar_img_1.svg"))
          (let [res (typst/render comp hiccup
                                  {:pdf-standards      [:a-2b]
                                   :creation-timestamp 1700000000
                                   :ident              "clj-stable"})]
            (with-open [doc (pdf/open (:pdf res))]
              (is (= 2 (pdf/page-count doc)))
              (let [txt (pdf/text doc)]
                (is (str/includes? txt "Overview"))
                (is (str/includes? txt "Revenue grew 24%"))
                (is (str/includes? txt "Cell A"))
                (is (str/includes? txt "Grid A"))
                (is (str/includes? txt "Grid B"))
                (is (str/includes? txt "End")))))))
      (finally
        (Files/deleteIfExists tmp)))
    (is (= before (Native/liveHandles)))))

(deftest hiccup-escapes-markup-and-control-chars
  (let [nasty "#let x = 1; *bold* _em_ $math$ [brackets] // comment /* block */ \\ \"quotes\"\u0000\u000b\u001b"
        [src _] (typst/emit [:p nasty])]
    (is (str/includes? src "\\u{00}"))
    (is (str/includes? src "\\u{0b}"))
    (is (str/includes? src "\\u{1b}"))
    ;; Printable subset compiles cleanly
    (let [res (typst/render [:p "#let x = 1; *bold* _em_ $math$ [brackets] \\ \"quotes\""])]
      (is (str/includes? (pdf/extract-text (:pdf res)) "#let x = 1;")))))

(deftest compile-errors-report-anomalies-and-diagnostics
  (let [before (Native/liveHandles)]
    (try
      (typst/compile "= Good\n#let x = nonexistent_var\n")
      (is false "expected ex-info")
      (catch clojure.lang.ExceptionInfo e
        (let [d (ex-data e)]
          (is (= :compile-error (::pdf/error d)))
          (is (= :cognitect.anomalies/incorrect (:cognitect.anomalies/category d)))
          (is (= 14 (::pdf/code d)))
          (is (seq (::pdf/diagnostics d)))
          (is (= 2 (:line (first (::pdf/diagnostics d))))))))
    (is (= before (Native/liveHandles)))))

(deftest invalid-options-and-hiccup-always-throw-ex-info
  (testing "unknown compile option throws ex-info with ::pdf/key"
    (let [ex (is (thrown? clojure.lang.ExceptionInfo
                          (typst/compile "= Hi" {:bogus-opt 1})))]
      (is (= :invalid-argument (::pdf/error (ex-data ex))))
      (is (= :bogus-opt (::pdf/key (ex-data ex))))))

  (testing ":style is rejected on typst/compile"
    (let [ex (is (thrown? clojure.lang.ExceptionInfo
                          (typst/compile "= Hi" {:style {:title "No"}})))]
      (is (= :invalid-argument (::pdf/error (ex-data ex))))
      (is (= :style (::pdf/key (ex-data ex))))))

  (testing "strict validation of timestamps, paths, URLs, :doc preamble, :img, :table, and attrs"
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/compile "= Hi" {:creation-timestamp 99999999999999999999N})))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/compile-file "bad\u0000path.typ")))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/compile-file (File. "bad\u0000path.typ"))))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:a {:href "javascript:alert(1)"} "Bad"])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:a {:href "https://example.com/\nfoo"} "Bad"])))
    ;; :doc preamble injection & type safety
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:doc {:paper-size ["100pt); #eval()" "100"]}])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:doc {:font-size -5}])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:doc {:title 123}])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:doc {:bogus 1}])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:doc {:paper :a4 :paper-size [400 600]}])))
    ;; :img :ext path traversal and empty bytes
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:img {:src (byte-array [1 2 3]) :ext "png/../../evil"}])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:img {:src (byte-array 0)}])))
    ;; :table bad headers & unsupported attributes on built-in tags
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:table {:headers "NotASeq"} ["a"]])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/emit [:strong {:fill :red} "x"])))
    (is (thrown? clojure.lang.ExceptionInfo
                 (typst/compile-markdown "# Hi" {:style {:paper :a4 :paper-size [400 600]}}))))

  (testing ":pdf-1-7 and PDF/A-2b without explicit creation-timestamp succeed"
    (is (bytes? (:pdf (typst/compile "= V17" {:pdf-standards [:pdf-1-7]}))))
    (is (bytes? (:pdf (typst/compile "#set document(title: \"A2B\")\n= Arch" {:pdf-standards [:a-2b]})))))

  (testing "property: arbitrary bad hiccup throws ex-info anomalies, never NPE/ClassCast"
    (let [res (tc/quick-check
               40
               (prop/for-all [bad (gen/one-of [gen/keyword
                                               gen/boolean
                                               (gen/return nil)
                                               (gen/vector gen/int 1 3)])]
                 (try
                   (typst/emit bad)
                   true
                   (catch clojure.lang.ExceptionInfo e
                     (contains? (ex-data e) ::pdf/error)))))]
      (is (:pass? res) (pr-str res)))))
