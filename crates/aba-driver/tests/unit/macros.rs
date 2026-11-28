//! Macros: templates that turn a form into other forms before it is
//! checked. `when`, `let`, `defn`, `and` and the rest are macros too.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run, run_steps};

const TWICE: &str = r#"(defmacro twice "Run a form two times." [x] `(do ,x ,x))"#;
const ALL: &str = r#"(defmacro all
  ([] true)
  ([x] x)
  ([x & rest] `(if ,x (all ,@rest) false)))"#;

fn text(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

#[test]
fn a_macro_call_becomes_its_template() {
    assert_eq!(
        text(&format!("{TWICE}\n(twice (println \"hi\"))")),
        "(defmacro twice)\nhi\nhi"
    );
    assert!(text(&format!("{ALL}\n(all true true false)")).ends_with("false:bool"));
    assert!(text(&format!("{ALL}\n(all)")).ends_with("true:bool"));
    let swap = r#"(defmacro swap [[a b]] `[,b ,a])"#;
    assert!(text(&format!("{swap}\n(swap [1 2])")).ends_with("[2 1]:Vector<i64>"));
    let runs = run_steps(&[TWICE, "(doc twice)", "(doc when)"]);
    assert_eq!(runs[1].text, "Run a form two times.");
    assert_eq!(
        runs[2].text,
        "Run forms when a condition is true; gives nil."
    );
}

#[test]
fn a_custom_annotation_supplies_built_ins_to_a_macro_generated_contract() {
    let source = r#"
(defannotation properties :on [struct-contract] [& traits] `[(derive ,@traits)])
(defmacro point-contract [] `(contract Point (struct [x:i64]) "A point."))
@(properties Copy Equal)
(point-contract)
(def p (Point :x 7))
(def q p)
(== p q)
"#;
    assert!(text(source).ends_with("true:bool"));
}

#[test]
fn annotation_errors_report_the_effective_entry() {
    let convention = "(defannotation smoke :on [function-contract] [] `[test])";
    let cases = [
        (format!("{convention}\n@[test smoke]\n(contract smoke-test [] nil)"), "duplicate test annotation"),
        (format!("{convention}\n@smoke\n(contract Smoke (struct [x:i64]))"), "expects function-contract"),
        ("(defannotation nested :on [contract] [] `[another])\n@nested (contract sample [] nil)".to_string(), "only built-in annotation entries"),
        ("(defannotation source :on [contract] [] `(contract sample [] nil))\n@source (contract sample [] nil)".to_string(), "must produce a vector of built-in entries"),
        ("(defannotation test :on [contract] [] `[test])".to_string(), "already defined"),
        ("@(derive Copy Copy) (contract Point (struct [x:i64]))".to_string(), "duplicate derived trait"),
        (format!("{convention}\n@smoke\n(contract takes-argument [i64] i64)"), "cannot be a test"),
    ];
    for (source, expected) in cases {
        let result = run(&source);
        assert_eq!(result.outcome, Outcome::Failed, "{source}");
        assert!(result.text.contains(expected), "{}", result.text);
        if expected == "duplicate test annotation" || expected == "cannot be a test" {
            assert!(
                result.text.contains("macro template at input:1:"),
                "{}",
                result.text
            );
        }
    }
}

#[test]
fn macro_mistakes_are_errors_before_anything_runs() {
    let cases = [
        (format!("{TWICE}\n(twice 1 2)"), Code::BadForm),
        (
            "(defmacro on [x] `(on ,x))\n(on 1)".to_string(),
            Code::BadForm,
        ),
        (
            "(defmacro m [x] `(do ,y))\n(m 1)".to_string(),
            Code::BadForm,
        ),
        (
            "(defmacro m [x] `(do ,x))\n(m 1)\n`(+ 1 2)".to_string(),
            Code::BadForm,
        ),
        ("(do (defmacro m [x] x))".to_string(), Code::BadForm),
        ("(defmacro Big [x] x)".to_string(), Code::BadForm),
        ("(defmacro if [x] x)".to_string(), Code::AlreadyDefined),
        (
            "(contract f [] i64 \"F.\")\n(defmacro f [x] x)".to_string(),
            Code::AlreadyDefined,
        ),
        (format!("{TWICE}\n(def twice 1)"), Code::AlreadyDefined),
    ];
    for (source, code) in cases {
        assert_eq!(failure(&source).kind, Kind::Error(code), "{source}");
    }
}

#[test]
fn expansions_inside_one_another_stay_under_the_nesting_limit() {
    // each call nests its argument 4,985 deeper: well under the limit
    // alone, far past it ten inside one another, 9,900 forms down
    let (template, calls, outer) = (4985, 10, 9900);
    let source = format!(
        "(defmacro deep [x] `{}{}{})\n(println (show {}{}1{}{}))",
        "(do ".repeat(template),
        ",x",
        ")".repeat(template),
        "(do ".repeat(outer),
        "(deep ".repeat(calls),
        ")".repeat(calls),
        ")".repeat(outer),
    );
    assert_eq!(failure(&source).kind, Kind::Error(Code::TooDeep));
}

#[test]
fn a_round_pattern_takes_apart_a_call() {
    let thread = r#"(defmacro ->
  "Thread a value through calls as their first argument."
  ([x] x)
  ([x (f & args) & more] `(-> (,f ,x ,@args) ,@more))
  ([x f & more] `(-> (,f ,x) ,@more)))"#;
    assert!(
        text(&format!("{thread}\n(-> 5 (+ 1) (* 2) (- 3))")).ends_with("9:i64"),
        "{thread}"
    );
    // each pattern matches only its own brackets
    let shape = r#"(defmacro shape ([(a b)] "round") ([[a b]] "square"))"#;
    assert!(text(&format!("{shape}\n(shape (1 2))")).ends_with("\"round\":str"));
    assert!(text(&format!("{shape}\n(shape [1 2])")).ends_with("\"square\":str"));
}
