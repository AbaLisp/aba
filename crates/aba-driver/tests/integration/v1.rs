use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Scripts(PathBuf);

impl Scripts {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("aba-v1-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, source: &str) {
        let file = self.0.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, source).unwrap();
    }

    fn aba(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aba"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn runs(&self, source: &str, expected: &str) {
        self.write("main.aba", source);
        assert_output(self.aba(&["main.aba"]), expected);
    }

    fn refuses(&self, source: &str, reason: &str) {
        self.write("main.aba", source);
        let checked = self.aba(&["check", "main.aba"]);
        let errors = String::from_utf8_lossy(&checked.stderr);
        assert_eq!(checked.status.code(), Some(1), "{errors}");
        assert!(checked.stdout.is_empty());
        assert!(errors.contains(reason), "{errors}");
        assert!(errors.contains("main.aba:"), "{errors}");
    }
}

impl Drop for Scripts {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_output(output: Output, expected: &str) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn ten_thousand_nested_calls_run_quickly() {
    const BUDGET: Duration = Duration::from_millis(50);
    const TRIES: usize = 10;
    let scripts = Scripts::new();
    scripts.write(
        "countdown.aba",
        r#"(contract down [i64] i64)
(def down (fn [n] (if (== n 0) 0 (down (- n 1)))))
@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(println (show (down 9999)))"#,
    );
    assert_output(scripts.aba(&["build", "--offline", "countdown.aba"]), "");

    // Each attempt launches the same executable and runs one countdown.
    let program = scripts
        .0
        .join(format!("countdown{}", std::env::consts::EXE_SUFFIX));
    let best = (0..TRIES)
        .map(|_| {
            let start = Instant::now();
            let output = Command::new(&program).output().expect("run the countdown");
            let elapsed = start.elapsed();
            assert_output(output, "0\n");
            elapsed
        })
        .min()
        .expect("at least one attempt");
    assert!(best < BUDGET, "10,000 calls took {best:?}");
}

#[test]
fn eval_uses_file_script_rules_and_prints_types() {
    let scripts = Scripts::new();
    assert_output(
        scripts.aba(&["--eval", "1 1.0 [1 2] ![1 2]"]),
        "1:i32\n1.0:f64\n[1 2]:Array<i32 2>\n[1 2]:Vector<i32>\n",
    );

    for (source, reason) in [
        ("(var view \"text\") (push! view \"!\")", "read-only text"),
        (
            "(contract pick [Vector<str> Vector<str>] Ref<str>)",
            "name the source",
        ),
    ] {
        scripts.refuses(source, reason);
        let output = scripts.aba(&["--eval", source]);
        let diagnostics = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(1), "{diagnostics}");
        assert!(diagnostics.contains(reason), "{diagnostics}");
    }
}

#[test]
fn eval_imports_definitions_without_running_module_actions() {
    let scripts = Scripts::new();
    scripts.write(
        "helper.aba",
        r#"(use aba/io)
@public (contract answer i32)
(def answer 42)
(println "module action")"#,
    );
    assert_output(
        scripts.aba(&["--eval", "(import helper) helper/answer"]),
        "42:i32\n",
    );

    scripts.write("helper.aba", "(var state 1)");
    let output = scripts.aba(&["--eval", "(import helper)"]);
    let diagnostics = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{diagnostics}");
    assert!(
        diagnostics.contains("imported module values must be compile-time constants"),
        "{diagnostics}"
    );
}

#[test]
fn library_path_modules_use_v1_rules() {
    let scripts = Scripts::new();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_aba"))
            .args(args)
            .current_dir(&scripts.0)
            .env("ABA_PATH", scripts.0.join("library"))
            .output()
            .unwrap()
    };
    scripts.write(
        "library/aba/sample.aba",
        r#"@public (contract fixed [] Array<i32 2>)
(def fixed (fn [] [1 2]))
@public (contract growable [] Vector<i32>)
(def growable (fn [] ![1 2]))"#,
    );
    scripts.write(
        "main.aba",
        r#"(import aba/sample :as sample)
@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(println (show (len (sample/fixed))))
(println (show (len (sample/growable))))"#,
    );
    assert_output(run(&["main.aba"]), "2\n2\n");
    assert_output(
        run(&[
            "--eval",
            "(import aba/sample :as sample) (sample/fixed) (sample/growable)",
        ]),
        "[1 2]:Array<i32 2>\n[1 2]:Vector<i32>\n",
    );

    scripts.write("main.aba", "(import aba/sample)");
    for (source, reason) in [
        (
            "(contract growable [] Vector<i32>) (def growable (fn [] [1 2]))",
            "expected `Vector<i32>`",
        ),
        ("(contract change! [mut str] nil)", "read-only text"),
        ("(var state 1)", "must be compile-time constants"),
    ] {
        scripts.write("library/aba/sample.aba", source);
        let checked = run(&["check", "main.aba"]);
        let evaluated = run(&["--eval", "(import aba/sample)"]);
        for (output, diagnostics) in [(&checked, &checked.stderr), (&evaluated, &evaluated.stdout)]
        {
            let diagnostics = String::from_utf8_lossy(diagnostics);
            assert_eq!(output.status.code(), Some(1), "{diagnostics}");
            assert!(diagnostics.contains(reason), "{diagnostics}");
        }
    }
}

#[test]
fn named_helpers_use_contracts_and_evaluate_arguments_in_order() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(use aba/def)
(contract even? [i64] bool)
(contract odd? [i64] bool)
(def even? (fn [n] (if (== n 0) true (odd? (- n 1)))))
(def odd? (fn [n] (if (== n 0) false (even? (- n 1)))))
(contract both? [bool bool] bool)
(def both? (fn [a b] (if a b false)))
(def n:i64 4)
(println (show (both? (do (println "left") (even? n))
                      (do (println "right") (odd? 5)))))
(var count:i64 0)
(set! count 7)
(println (show count))"#,
        "left\nright\ntrue\n7\n",
    );
    scripts.refuses(
        r#"(use aba/def)
(contract count [] i64)
(def count (fn [] true))"#,
        "bool",
    );
    scripts.refuses("(def n:i64 1)\n(set! n 2)", "cannot change");
}

#[test]
fn conditions_support_actions_and_checked_value_branches() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(if true (println "action"))
(if false (println "skipped"))
(println (if true "chosen" "ignored"))"#,
        "action\nchosen\n",
    );
    scripts.refuses("(if 3 nil)", "bool");
    scripts.refuses("(if true 3 false)", "bool");
}

#[test]
fn imports_do_not_run_actions_and_contract_files_control_exports() {
    let scripts = Scripts::new();
    scripts.write(
        "sub/helper.contracts.aba",
        "@public (contract setup [] nil)
@public (contract limit i32)",
    );
    scripts.write(
        "sub/helper.aba",
        r#"(use aba/io)
(use aba/def)
(contract message [] str)
(def message (fn [] "explicit"))
(def setup (fn [] (println (message))))
(def limit 9)
(println "module action")"#,
    );
    scripts.write(
        "sub/main.aba",
        r#"(import helper)
(use aba/io)
(helper/setup)
(println (show helper/limit))"#,
    );
    assert_output(scripts.aba(&["sub/main.aba"]), "explicit\n9\n");
    assert_output(scripts.aba(&["sub/helper.aba"]), "module action\n");

    scripts.write("sub/helper.aba", "@public (contract extra [] nil)");
    let output = scripts.aba(&["check", "sub/main.aba"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("contract file"), "{errors}");
    assert!(errors.contains("helper.aba:1:"), "{errors}");

    scripts.write("sub/a.aba", "(import b)");
    scripts.write("sub/b.aba", "(import a)");
    scripts.write("sub/main.aba", "(import a)");
    let output = scripts.aba(&["check", "sub/main.aba"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("a imports b imports a"), "{errors}");
}

#[test]
fn library_loops_and_macro_hygiene_work_in_files() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(use aba/flow)
(defmacro with-one [body] `(do (def n 1) (+ n ,body)))
(def n 9)
(println (show (with-one n)))
(var counter 0)
(while (< counter 2) (set! counter (+ counter 1)))
(for [i 0 counter] (println (show i)))"#,
        "10\n0\n1\n",
    );
    scripts.write("main.aba", "(defmacro bad [] `(if 42 nil nil))\n(bad)");
    let output = scripts.aba(&["check", "main.aba"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("main.aba:2:1"), "{errors}");
    assert!(errors.contains("macro template"), "{errors}");
    assert!(errors.contains("main.aba:1:"), "{errors}");
}

#[test]
fn script_numbers_default_to_i32_and_check_overflow() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(use aba/def)
(contract squared [i32] i32)
(def squared (fn [n] (* n n)))
(def n 7)
(println (show (squared n)))
(def x:u8 255)
(println (show (wrapping-add x 1)))
(def largest:u128 340282366920938463463374607431768211455)
(println (show (wrapping-add largest 1)))
(match (u8 256) (Ok _) (println "unexpected") (Err _) (println "out of range"))"#,
        "49\n0\n0\nout of range\n",
    );
    scripts.refuses("(def n:i32 1) (def m:i64 2) (+ n m)", "wrong argument type");
    let source = "(def n 2147483647)\n(+ n 1)";
    scripts.write("main.aba", source);
    let ran = scripts.aba(&["main.aba"]);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{errors}");
    assert!(errors.contains("i32 overflow"), "{errors}");
    assert!(errors.contains("main.aba:2:"), "{errors}");
    assert_output(scripts.aba(&["build", "main.aba"]), "");
    let program = scripts
        .0
        .join(format!("main{}", std::env::consts::EXE_SUFFIX));
    let ran = Command::new(program).output().unwrap();
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert!(!ran.status.success(), "{errors}");
    assert!(errors.contains("i32 overflow"), "{errors}");
}

#[test]
fn collections_distinguish_vectors_and_checked_indexing() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(use aba/def)
(contract fixed [Array<i32 2>] i32)
(def fixed (fn [items] (at items 1)))
(def a [6 7])
(var v:Vector<i32> ![])
(push! v (fixed a))
(println (show (at v 0)))
(match (get v 9) (Some _) (println "unexpected") None (println "missing"))"#,
        "7\nmissing\n",
    );
    scripts.refuses("(def v ![])", "give it a type");
    scripts.refuses("(def a [])", "give it a type");
    scripts.refuses("(def v:Vector<i32> [6])", "Vector");
    scripts.refuses("(def a:Array<i32 1> ![6])", "Array");
    scripts.write("main.aba", "(at ![1] 2)");
    let ran = scripts.aba(&["main.aba"]);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{errors}");
    assert!(errors.contains("out of range"), "{errors}");
    assert!(errors.contains("main.aba:1:"), "{errors}");
}

#[test]
fn matching_destructures_tuples_records_and_exhaustive_variants() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(contract Place (struct [name:str number:i32]))
(contract Lookup (variant (Found Place) Missing))
(def p:Tuple<str i32> (tuple "one" 1))
(match p (tuple text number) (do (print text) (println (show number))))
(match (Lookup/Found (Place :number 9 :name "nine"))
  (Lookup/Found place) (match place (Place :name text :number number)
                          (do (print text) (println (show number))))
  Lookup/Missing (println "missing"))"#,
        "one1\nnine9\n",
    );
    scripts.refuses("(match (tuple 1 true) (tuple one) one)", "positions");
    scripts.refuses(
        r#"(contract Choice (variant Empty (Value i32)))
(match (Choice/Value 1) (Choice/Value n) n)"#,
        "misses a case",
    );
}

#[test]
fn utf8_views_are_read_only_and_owned_text_can_grow() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/utf8)
(use aba/io)
(var message (own-text "é"))
(append! message "🙂")
(println (text-view message))
(append! message "é")
(println (show (split-text (text-view message) "é")))
(println (show '🙂'))"#,
        "é🙂\n[\"\" \"🙂\" \"\"]\n🙂\n",
    );
    scripts.refuses(
        "(var view \"résumé\")\n(push! view \"!\")",
        "read-only text",
    );
}

#[test]
fn contracts_check_borrow_sources_ownership_and_suffixes() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(use aba/def)
(contract first [Vector<str>] Ref<str>)
(def first (fn [items] (at items 0)))
(contract pick [^left Vector<str> Vector<str>] Ref<^left str>)
(def pick (fn [left right] (first left)))
(contract append-one! [mut Vector<str>] bool)
(def append-one! (fn [items] (push! items "third") true))
(var left !["first"])
(def right !["second"])
(println (pick left right))
(println (show (append-one! left)))
(println (first left))"#,
        "first\ntrue\nfirst\n",
    );
    scripts.refuses(
        r#"(contract pick [Vector<str> Vector<str>] Ref<str>)"#,
        "name the source",
    );
    scripts.refuses(
        r#"(use aba/def)
(contract take-all [own Vector<i32>] usize)
(def take-all (fn [items] (len items)))
(def v ![1])
(take-all v)
(len v)"#,
        "moved",
    );
    scripts.refuses(
        "(contract change [mut Vector<i32>] nil)",
        "changes an argument",
    );
    scripts.refuses("(contract value? [] i32)", "must return `bool`");
    scripts.refuses(
        r#"(use aba/def)
(contract bad [Vector<str>] Ref<str>)
(def bad (fn [source] (def local !["gone"]) (at local 0)))"#,
        "borrow",
    );
}

#[test]
fn callbacks_and_traits_work_with_ordinary_library_collections() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"(use aba/io)
(use aba/def)
(use aba/flow)
(import aba/collections/map)
(contract count-when<T:Equal> [Vector<T> T (fn [T] bool)] usize)
(def count-when (fn [items wanted predicate]
  (var count:usize 0)
  (each [item items]
    (if (if (predicate item) (== item wanted) false)
      (set! count (+ count 1))))
  count))
(contract offset [i32] (fn [i32] i32))
(def offset (fn [amount] (fn own [n] (+ amount n))))
(contract Window<T> (struct [values:Vector<T>]))
(contract contains?<T:Equal> [Window<T> T] bool)
(def contains? (fn [set wanted]
  (each [item (get set :values)] (when (== item wanted) (return true)))
  false))
(contract insert-once!<T:Equal> [mut Window<T> own T] bool)
(def insert-once! (fn [set value]
  (if (contains? set value) false
    (do (push! (get set :values) value) true))))
(println (show (count-when ![1 2 2] 2 (fn [n] (< n 3)))))
(println (show (count-when !['a' 'b'] 'a' (fn [c:char] (== c 'a')))))
(do (def add (offset 7)) (println (show (add 4))))
(var set (Window :values ![1 2]))
(println (show (insert-once! set 1)))
(println (show (insert-once! set 3)))
(var counts:map/Map<str i32> (map/new))
(map/insert! counts "a" 2)
(println (show (map/has? counts "a")))"#,
        "2\n1\n11\nfalse\ntrue\ntrue\n",
    );
    scripts.refuses(
        r#"(use aba/def)
(contract matches?<T:Equal> [T T] bool)
(def matches? (fn [a b] (== a b)))
(contract Uncomparable (struct [value:i32]))
(matches? (Uncomparable :value 1) (Uncomparable :value 1))"#,
        "Equal",
    );
    scripts.refuses(
        r#"(use aba/def)
(contract dangling [] (fn [] usize))
(def dangling (fn []
  (def items ![1])
  (def callback (fn [] (len items)))
  (len items)
  callback))"#,
        "borrow",
    );
}

#[test]
fn imports_resolve_each_files_own_relative_module() {
    let scripts = Scripts::new();
    scripts.write(
        "left/data.aba",
        "@public (contract value i32) (def value 4)",
    );
    scripts.write(
        "right/data.aba",
        "@public (contract value i32) (def value 8)",
    );
    for branch in ["left", "right"] {
        scripts.write(
            &format!("{branch}/entry.aba"),
            r#"(import data)
(use aba/def)
@public (contract read [] i32)
(def read (fn [] data/value))"#,
        );
    }
    scripts.runs(
        r#"(import left/entry :as left)
(import right/entry :as right)
(use aba/io)
(println (show (+ (left/read) (right/read))))"#,
        "12\n",
    );
}

#[test]
fn sister_macro_expansions_keep_their_own_template_locations() {
    let scripts = Scripts::new();
    scripts.write("main.aba", "(defmacro bad [] `(if 42 nil nil))\n(defmacro good [] `nil)\n(defmacro outer [] `(do (bad) (good)))\n(outer)");
    let output = scripts.aba(&["check", "main.aba"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("main.aba:4:1"), "{errors}");
    assert!(errors.contains("macro template at main.aba:1:"), "{errors}");
}

#[test]
fn rust_externs_cannot_mutate_read_only_text() {
    Scripts::new().refuses(
        r#"@(extern "Rust" std "string::String::clear")
(contract clean! [mut str] nil)
(var text "a")
(clean! text)"#,
        "read-only text",
    );
}

#[test]
fn skipped_module_actions_do_not_consume_generic_instances() {
    let scripts = Scripts::new();
    scripts.write(
        "helper.aba",
        r#"(use aba/def)
(use aba/io)
@public (contract same?<T:Equal> [T T] bool)
(def same? (fn [a b] (== a b)))
(println (show (same? 7 8)))"#,
    );
    scripts.runs(
        r#"(import helper)
(use aba/io)
(println (show (helper/same? 7 7)))"#,
        "true\n",
    );
}

#[test]
fn named_struct_literals_use_the_expected_type() {
    let scripts = Scripts::new();
    let declarations = "(contract Point (struct [x:i32 y:i32]))\n\
        (contract x-of [Point] i32) (def x-of (fn [p] (get p :x)))";
    let source = format!(
        "{declarations}\n(var p:Point {{:y 20 :x 10}})\n\
         (put! p :x (x-of {{:x 30 :y 40}})) (get p :x) (get (Point :x 5 :y 6) :y)"
    );
    let output = scripts.aba(&["--eval", &source]);
    assert!(output.status.success(), "{:?}", output);
    let shown = String::from_utf8_lossy(&output.stdout);
    assert!(shown.ends_with("30:i32\n6:i32\n"), "{shown}");

    for (literal, reason) in [
        ("{:x 1}", "missing field"),
        ("{:z 1 :y 2}", "has no field"),
        ("{:x 1 :x 2 :y 3}", "is given twice"),
        ("{:x \"wrong\" :y 2}", "i32"),
    ] {
        scripts.refuses(&format!("{declarations}\n(def p:Point {literal})"), reason);
    }
}

#[test]
fn anonymous_struct_literals_infer_their_ordered_type() {
    let scripts = Scripts::new();
    assert_output(
        scripts.aba(&[
            "--eval",
            "(var p {:x 1 :y \"east\"}) (set! p {:x 2 :y \"west\"}) \
             (put! p :x 3) (get p :x) (get p :y)",
        ]),
        "p:{:x i32 :y str}\n3:i32\n\"west\":str\n",
    );
    scripts.refuses("(var p {:x 1 :y 2}) (set! p {:y 2 :x 1})", "expected");
    scripts.refuses("(def p {:x 1 :x 2})", "is given twice");
    assert_output(
        scripts.aba(&["--eval", "(defmacro one [] `1) {:a-b (one) :a_b 2}"]),
        "(defmacro one)\n{:a-b 1 :a_b 2}:{:a-b i32 :a_b i32}\n",
    );
}

#[test]
fn field_based_contracts_read_unrelated_structs_across_modules() {
    let scripts = Scripts::new();
    scripts.write(
        "fields.aba",
        "@public (contract x-of [(struct [x:i32])] i32)\n(def x-of (fn [p] (get p :x)))",
    );
    let declarations = "(import fields) (contract A (struct [x:i32]))\n\
        (contract B (struct [label:str x:i32]))";
    let source = format!(
        "{declarations}\n(fields/x-of (A :x 1))\n\
         (fields/x-of (B :label \"p\" :x 2)) (fields/x-of {{:x 3 :y 4}})"
    );
    let output = scripts.aba(&["--eval", &source]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).ends_with("1:i32\n2:i32\n3:i32\n"),
        "{output:?}"
    );
    scripts.refuses(
        &format!("{declarations} (fields/x-of {{:y 3}})"),
        "required field",
    );
    scripts.refuses(
        &format!("{declarations} (fields/x-of {{:x true}})"),
        "required field",
    );
    scripts.refuses(
        "(contract x-of [(struct [x:i32])] i32) (def x-of (fn [p] (get p :y)))",
        "has no field",
    );
}

#[test]
fn mutable_field_based_contracts_update_the_caller() {
    let scripts = Scripts::new();
    let function = "(contract move-x! [mut (struct [x:i32]) i32] nil)\n\
        (def move-x! (fn [p dx] (put! p :x (+ (get p :x) dx))))";
    let source = format!(
        "{function}\n(contract Point (struct [y:i32 x:i32]))\n\
         (var a:Point {{:x 1 :y 7}}) (var b {{:x 2 :label \"b\"}})\n\
         (move-x! a 10) (move-x! b 20) (get a :x) (get b :x)"
    );
    let output = scripts.aba(&["--eval", &source]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("11:i32\n22:i32\n"));
    scripts.refuses(
        &format!("{function} (def p {{:x 1}}) (move-x! p 3)"),
        "cannot change",
    );
    scripts.refuses(
        "(contract change [(struct [x:i32])] nil) (def change (fn [p] (put! p :x 3)))",
        "cannot change",
    );
}

#[test]
fn dictionary_literals_infer_types_and_look_up_keys() {
    let scripts = Scripts::new();
    assert_output(
        scripts.aba(&[
            "--eval",
            r#"(def d !{"one" 1 "two" 2}) (get d "two") (get d "missing")
               (def empty:Dict<str i32> !{}) (get empty "missing")"#,
        ]),
        "d:Dict<str i32>\n(Some 2):Option<i32>\nNone:Option<i32>\nempty:Dict<str i32>\nNone:Option<i32>\n",
    );
    for (source, reason) in [
        ("!{}", "type"),
        ("!{1}", "key and value"),
        ("!{\"a\" 1 \"b\" true}", "wrong type"),
        ("!{1.5 1}", "Hash"),
        ("!{\"a\" 1 \"a\" 2}", "duplicate dictionary key"),
        ("!{[1 2] 1 [1 2] 2}", "duplicate dictionary key"),
    ] {
        scripts.refuses(source, reason);
    }
}

#[test]
fn dictionary_writes_and_removals_preserve_owned_values() {
    let scripts = Scripts::new();
    let source = r#"(var d !{"a" ![1]})
       (put! d "a" ![2]) (put! d "b" ![3])
       (get d "a") (remove! d "b") (get d "b") (remove! d "missing")
       (match (remove! d "a")
         (Some item) (do (var owned item) (push! owned 9) (len owned))
         None 0)"#;
    assert_output(
        scripts.aba(&["--eval", source]),
        "d:Dict<str Vector<i32>>\n(Some [2]):Option<Ref<Vector<i32>>>\n(Some [3]):Option<Vector<i32>>\nNone:Option<Ref<Vector<i32>>>\nNone:Option<Vector<i32>>\n2:usize\n",
    );
    scripts.refuses(r#"(def d !{"a" 1}) (put! d "a" 2)"#, "cannot change");
    scripts.refuses(r#"(var d !{"a" 1}) (put! d "a" true)"#, "wrong type");
}

#[test]
fn dictionary_iteration_preserves_insertion_order_and_lends_entries() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(var d !{"a" 1 "b" 2})
(put! d "a" 10)
(put! d "c" 3)
(remove! d "b")
(put! d "b" 20)
(var it (iter d))
(println (show (next! it)))
(println (show (next! it)))
(println (show (next! it)))
(println (show (next! it)))
(put! d "d" 4)"#,
        "(Some (tuple \"a\" 10))\n(Some (tuple \"c\" 3))\n(Some (tuple \"b\" 20))\nNone\n",
    );
    for source in [
        r#"(var d !{"a" ![1]}) (var it (iter d)) (put! d "a" ![2]) (next! it)"#,
        r#"(var d !{"a" ![1]}) (def item (get d "a")) (remove! d "a") (show item)"#,
        r#"(var d !{"a" ![1]}) (var it (iter d)) (def entry (next! it)) (put! d "a" ![2]) (show entry)"#,
    ] {
        scripts.refuses(source, "borrow");
    }
}

#[test]
fn dictionary_equality_compares_entries_independently_of_order() {
    let scripts = Scripts::new();
    assert_output(
        scripts.aba(&[
            "--eval",
            r#"(== !{"a" 1 "b" 2} !{"b" 2 "a" 1})
               (== !{"a" 1 "b" 2} !{"a" 1 "b" 3})
               (== !{"a" 1} !{"b" 1}) (== !{"a" 1} !{"a" 1 "b" 2})"#,
        ]),
        "true:bool\nfalse:bool\nfalse:bool\nfalse:bool\n",
    );
    scripts.refuses(
        "(contract Value (struct [x:i32])) (def d !{1 (Value :x 1)}) (== d d)",
        "Equal",
    );
}

#[test]
fn dictionaries_support_variants_contextual_literals_and_module_values() {
    let scripts = Scripts::new();
    scripts.write(
        "settings.aba",
        r#"@public (contract defaults Dict<str i32>)
(def defaults !{"retries" 3})"#,
    );
    scripts.runs(
        r#"(import settings)
@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(contract Setting (variant (Count i32) (Text str)))
(contract missing? [Dict<str Setting>] bool)
(def missing? (fn [map] (match (get map "missing") (Some _) false None true)))
(def values !{"retries" (Setting/Count 3) "theme" (Setting/Text "dark")})
(match (get values "theme")
  (Some setting) (match setting
    (Setting/Count n) (println (show n))
    (Setting/Text s) (println s))
  None (println "missing"))
(println (show (missing? !{})))
(println (show (get settings/defaults "retries")))"#,
        "dark\ntrue\n(Some 3)\n",
    );
    scripts.refuses(r#"(def d:Dict<f64 i32> !{})"#, "Hash");
    scripts.refuses(r#"(def d !{"a" 1}) (get d false)"#, "wrong type");
    assert_output(
        scripts.aba(&[
            "--eval",
            r#"(def s "a") (var d:Dict<Ref<str> i32> !{s 1}) (get d s) (remove! d s)"#,
        ]),
        "s:str\nd:Dict<Ref<str> i32>\n(Some 1):Option<i32>\n(Some 1):Option<i32>\n",
    );
}

#[test]
fn dictionary_literals_report_duplicate_computed_keys_at_runtime() {
    let scripts = Scripts::new();
    let source = r#"(contract key [i32] i32)
(def key (fn [n] (+ n 1)))
!{(key 1) "first" 2 "second"}"#;
    scripts.write("main.aba", source);
    assert_output(scripts.aba(&["check", "main.aba"]), "");
    let output = scripts.aba(&["main.aba"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("duplicate dictionary key"), "{errors}");
    assert!(errors.contains("main.aba:3"), "{errors}");
}

#[test]
fn named_struct_literals_run_fields_in_written_order_and_keep_identity() {
    let scripts = Scripts::new();
    scripts.runs(
        r#"@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(contract Point (struct [x:i32 y:i32]))
(def p:Point {:y (do (println "y") 2) :x (do (println "x") 1)})
(println (show (get p :x)))"#,
        "y\nx\n1\n",
    );
    let declarations = r#"(contract A (struct [x:i32])) (contract B (struct [x:i32]))
(contract x-of [A] i32) (def x-of (fn [p] (get p :x)))"#;
    scripts.refuses(
        &format!("{declarations} (x-of (B :x 1))"),
        "wrong argument type",
    );
    scripts.refuses(
        &format!("{declarations} (def b {{:x 1}}) (x-of b)"),
        "wrong argument type",
    );
}

#[test]
fn field_based_mutation_respects_live_borrows() {
    let scripts = Scripts::new();
    scripts.refuses(
        r#"(contract change! [mut (struct [x:Vector<Vector<i32>>])] nil)
(def change! (fn [p] (put! p :x ![![2]])))
(var point {:x ![![1]]})
(def item (at (get point :x) 0))
(change! point)
(show item)"#,
        "borrow",
    );
    scripts.refuses(
        "(contract change! [mut (struct [x:i32])] nil) (def change! (fn [p] (put! p :y 3)))",
        "has no field",
    );
}
