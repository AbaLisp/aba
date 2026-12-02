//! Passing errors: (try x) gives what an Ok or Some holds, or returns the
//! Err or None from the function at once.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

const HALF: &str = r#"(contract half [i64] Result<i64 str> "Half, or an error for an odd number.")
(def half (fn [n] (if (== (% n 2) 0) (Ok (/ n 2)) (Err "odd"))))
(contract quarter [i64] Result<i64 str> "Half of half.")
(def quarter (fn [n] (half (try (half n)))))"#;
const SECOND: &str = r#"(contract second [Vector<i64>] Option<i64> "The second item.")
(def second (fn [v]
  (try (get v 0))
  (get v 1)))"#;

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn try_returns_an_err_or_none_at_once() {
    let cases = [
        (format!("{HALF}\n(quarter 8)"), "(Ok 2):Result<i64 str>"),
        (
            format!("{HALF}\n(quarter 7)"),
            r#"(Err "odd"):Result<i64 str>"#,
        ),
        (format!("{SECOND}\n(second [1 2])"), "(Some 2):Option<i64>"),
        (format!("{SECOND}\n(second [])"), "None:Option<i64>"),
    ];
    for (source, expected) in cases {
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn try_needs_a_function_that_can_return_what_it_passes() {
    let cases = [
        ("(try (Some 1))".to_string(), Code::BadForm),
        (
            "(contract f [own Option<i64>] i64 \"F.\")\n(def f (fn [x] (try x)))".to_string(),
            Code::TypeMismatch,
        ),
        (
            format!(
                "{HALF}\n(contract g [i64] Result<i64 i64> \"G.\")\n(def g (fn [n] (Ok (try (half n)))))"
            ),
            Code::TypeMismatch,
        ),
        (
            "(contract h [i64] Option<i64> \"H.\")\n(def h (fn [n] (try n)))".to_string(),
            Code::TypeMismatch,
        ),
    ];
    for (source, code) in cases {
        assert_eq!(failure(&source).kind, Kind::Error(code), "{source}");
    }
}
