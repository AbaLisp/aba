//! Any value as text: `(show x)` is the text `print` writes, and `(repr x)`
//! the text batch evaluation shows. Every type but a function has both: a struct,
//! variant or enum's own impl when it has one, else the text Aba makes for
//! it. So a library can turn any value into text, as `print` does.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{core_only, failure, run};

const POINT: &str = r#"(contract Point (struct [x:f64 y:f64]) "A point.")
(def p (Point :x 1.0 :y 2.0))
"#;
const SHOW: &str = r#"(impl Show Point (def show (fn [p] "a point")))
"#;
const REPR: &str = r#"(impl Repr Point (def repr (fn [p] "P")))
"#;

/// The last line a source printed, after checking it ran.
fn last(source: &str) -> String {
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    ran.text.lines().last().unwrap_or("").to_string()
}

fn assert_values(cases: &[(String, &str)]) {
    for (source, expected) in cases {
        assert_eq!(last(source), *expected, "{source}");
    }
}

#[test]
fn show_is_the_text_print_writes_for_any_value() {
    assert_values(&[
        ("(show 42)".to_string(), r#""42":str"#),
        ("(show 1.5)".to_string(), r#""1.5":str"#),
        ("(show true)".to_string(), r#""true":str"#),
        ("(show 'c')".to_string(), r#""c":str"#),
        (r#"(show "hi")"#.to_string(), r#""hi":str"#),
        ("(show nil)".to_string(), r#""nil":str"#),
        ("(show [1 2])".to_string(), r#""[1 2]":str"#),
        (r#"(show ["a" "b"])"#.to_string(), r#""[\"a\" \"b\"]":str"#),
        (r#"(show (Some "a"))"#.to_string(), r#""(Some \"a\")":str"#),
        (format!("{POINT}(show p)"), r#""(Point :x 1.0 :y 2.0)":str"#),
    ]);
}

// An iterator shows as what it is, not what is left, at the top level as
// in a value that holds one.
#[test]
fn an_iterator_at_the_top_level_shows_as_items() {
    let over_vector = last("(def v [1 2])\n(iter v)");
    assert!(over_vector.starts_with("<items>:Items<"), "{over_vector}");
    let over_channel = last("(def ch:Chan<i64> (chan 1))\n(iter ch)");
    assert_eq!(over_channel, "<items>:Items<i64>");
}

#[test]
fn repr_is_the_text_the_repl_shows_for_any_value() {
    assert_values(&[
        ("(repr 42)".to_string(), r#""42":str"#),
        ("(repr 'c')".to_string(), r#""'c'":str"#),
        (r#"(repr "hi")"#.to_string(), r#""\"hi\"":str"#),
        ("(repr nil)".to_string(), r#""nil":str"#),
        (
            format!("{POINT}(repr [p])"),
            r#""[(Point :x 1.0 :y 2.0)]":str"#,
        ),
    ]);
}

#[test]
fn a_types_own_impl_wins_as_it_does_for_print() {
    assert_values(&[
        (format!("{POINT}{SHOW}(show p)"), r#""a point":str"#),
        (
            format!("{POINT}{SHOW}(repr p)"),
            r#""(Point :x 1.0 :y 2.0)":str"#,
        ),
        (format!("{POINT}{REPR}(repr p)"), r#""P":str"#),
        // with no Show, print and show use Repr
        (format!("{POINT}{REPR}(show p)"), r#""P":str"#),
        // items inside a vector go by their Repr
        (format!("{POINT}{SHOW}{REPR}(show [p])"), r#""[P]":str"#),
    ]);
}

#[test]
fn the_core_alone_can_build_text_from_any_value() {
    let ran = core_only(r#"(var out "n=") (push! out (show [1 2])) out"#);
    assert_eq!(ran.outcome, Outcome::Ran, "{}", ran.text);
    assert_eq!(ran.text.lines().last(), Some(r#""n=[1 2]":str"#));
}

#[test]
fn a_bound_of_show_or_repr_takes_any_type() {
    let describe = r#"(contract describe<T:Show> [T] str "Its text.")
(def describe (fn [x] (show x)))
"#;
    let all = r#"(contract all<T:Repr> [Vector<T>] str "Their text.")
(def all (fn [v] (repr v)))
"#;
    let shown = r#"(contract Shown<T:Show> (struct [v:T]) "Shown.")
"#;
    assert_values(&[
        (format!("{describe}(describe 1)"), r#""1":str"#),
        (
            format!("{POINT}{describe}(describe p)"),
            r#""(Point :x 1.0 :y 2.0)":str"#,
        ),
        (
            format!("{POINT}{SHOW}{describe}(describe p)"),
            r#""a point":str"#,
        ),
        (format!(r#"{all}(all ["a"])"#), r#""[\"a\"]":str"#),
        (format!("{shown}(get (Shown :v 1) :v)"), "1:i64"),
    ]);
}

#[test]
fn a_function_has_no_text_and_a_parameter_needs_its_bound() {
    for (source, code) in [
        (
            "(contract one [] i64 \"One.\")\n(def one (fn [] 1))\n(show one)".to_string(),
            Code::MissingTrait,
        ),
        (
            "(contract one [] i64 \"One.\")\n(def one (fn [] 1))\n(repr one)".to_string(),
            Code::MissingTrait,
        ),
        (
            "(contract d<T> [T] str \"No bound.\")\n(def d (fn [x] (show x)))".to_string(),
            Code::MissingTrait,
        ),
        ("(show 1 2)".to_string(), Code::WrongArgumentCount),
    ] {
        let found = failure(&source);
        assert_eq!(
            found.kind,
            Kind::Error(code),
            "{source}\n{}",
            found.headline
        );
    }
}

#[test]
fn a_value_that_needs_dropping_is_only_shown_from_a_name() {
    let noisy = r#"(contract Noisy (struct [name:str]) "Says when it goes.")
(impl Drop Noisy (def drop! (fn [n] (println "drop"))))
"#;
    assert_values(&[(
        format!(
            r#"{noisy}(def n (Noisy :name "a"))
(show n)"#
        ),
        r#""(Noisy :name \"a\")":str"#,
    )]);
    // one made in place is kept while it is shown, and dropped once
    let result = crate::support::run(&format!(
        r#"{noisy}(println (show (Noisy :name "a")))
(println "after")"#
    ));
    assert_eq!(
        crate::support::printed_lines(&result.events),
        [r#"(Noisy :name "a")"#, "drop", "after"],
        "{}",
        result.text
    );
}
