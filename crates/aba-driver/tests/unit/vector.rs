//! aba/vector, written in Aba on generics and closures.

use aba_driver::session::Outcome;

use crate::support::run;

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn aba_vector_maps_filters_folds_and_searches() {
    let cases = [
        (
            "(vector/map [1 2 3] (fn [x] (* x x)))",
            "[1 4 9]:Vector<i64>",
        ),
        (
            r#"(vector/map [1 2] (fn [x] (unwrap (str x))))"#,
            r#"["1" "2"]:Vector<str>"#,
        ),
        (
            r#"(vector/filter ["a" "bb" "cc"] (fn [s] (> (len s) 1)))"#,
            r#"["bb" "cc"]:Vector<str>"#,
        ),
        ("(vector/fold [1 2 3] 0 (fn [t x] (+ t x)))", "6:i64"),
        (
            "(vector/find [1 5 9] (fn [x] (> x 3)))",
            "(Some 5):Option<Ref<^items i64>>",
        ),
        ("(vector/any? [1 2] (fn [x] (> x 1)))", "true:bool"),
        ("(vector/all? [1 2] (fn [x] (> x 1)))", "false:bool"),
        (
            r#"(vector/index-of ["a" "b"] "b")"#,
            "(Some 1):Option<usize>",
        ),
        (r#"(vector/contains? ["x"] "y")"#, "false:bool"),
        ("(vector/last [1 2])", "(Some 2):Option<i64>"),
        ("(vector/reverse [1 2 3])", "[3 2 1]:Vector<i64>"),
    ];
    for (source, expected) in cases {
        let source = format!("(import aba/vector)\n{source}");
        assert_eq!(last(&source), expected, "{source}");
    }
}

// A value made where it is changed is changed where it is made, as Rust's
// `make().push(3)` changes a temporary
#[test]
fn a_value_made_here_may_be_changed_where_it_is() {
    let ran = crate::support::run(
        r#"(contract make [] Vector<i64> "A new vector.")
(def make (fn [] [1 2]))
(push! (make) 3)
(println "pushed")"#,
    );
    assert_eq!(crate::support::printed_lines(&ran.events), ["pushed"]);
}
