//! `replace!`, as Rust's `std::mem::replace`: puts a new value in a var,
//! or where a `Ref<mut>` points, and gives back the old one, owned.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Says when it goes.")
(impl Drop Noisy (def drop! (fn [n] (do (print "drop ") (println (get n :name))))))"#;

fn ran(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

#[test]
fn replace_puts_a_new_value_in_a_var_and_gives_the_old() {
    let text = ran("(var v [1])\n(def old (replace! v [2]))\n[old v]");
    assert!(text.ends_with("[[1] [2]]:Vector<Vector<i64>>"), "{text}");
}

#[test]
fn replace_through_a_ref_mut_changes_what_it_points_at() {
    let text = ran(
        r#"(contract row! [mut Vector<Vector<i64>> usize] Ref<mut Vector<i64>> "Row i, to change.")
(def row! (fn [rows i] (get rows i)))
(contract f [] Vector<Vector<i64>> "Takes row 0 out.")
(def f (fn []
  (var rows [[1] [2]])
  (def r (row! rows 0))
  (def old (replace! r [9]))
  (push! rows old)
  rows))
(f)"#,
    );
    assert!(
        text.ends_with("[[9] [2] [1]]:Vector<Vector<i64>>"),
        "{text}"
    );
}

#[test]
fn the_value_replace_gives_back_is_owned_and_dropped_once() {
    let text = ran(&format!(
        r#"{NOISY}
(contract f [] nil "Swaps a Noisy out.")
(def f (fn []
  (var a (Noisy :name "old"))
  (def b (replace! a (Noisy :name "new")))
  (println "swapped")))
(f)"#
    ));
    assert!(text.ends_with("swapped\ndrop old\ndrop new"), "{text}");
}

#[test]
fn replace_follows_the_rules_set_does() {
    let at = r#"(contract at! [mut Vector<i64> usize] Ref<mut i64> "Item i.")
(def at! (fn [v i] (get v i)))"#;
    let cases = [
        // rustc's verdict on `std::mem::replace(&mut x, 2)` for a `let x`:
        // it is lent to change, which a def cannot be
        (
            "(def x 1)\n(replace! x 2)".to_string(),
            Code::MutArgumentNotVar,
        ),
        (
            "(var x 1)\n(replace! x \"a\")".to_string(),
            Code::TypeMismatch,
        ),
        (
            format!(
                "{at}\n(contract f [] nil \"r borrows v.\")\n(def f (fn [] (var v [1]) (def r (at! v 0)) (replace! v [2]) (set! r 1) nil))"
            ),
            Code::BorrowConflict,
        ),
    ];
    for (source, code) in cases {
        let diagnostic = failure(&source);
        assert_eq!(
            diagnostic.kind,
            Kind::Error(code),
            "{source}\n{}",
            diagnostic.headline
        );
    }
}

// A part of a value: a field of a struct, or an item of a vector. As
// Rust's `mem::replace(&mut bag.items, new)`

fn printed(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    crate::support::printed_lines(&result.events)
}

#[test]
fn replace_takes_a_field_out_and_puts_a_new_value_in() {
    let lines = printed(
        r#"(contract Bag (struct [name:str items:Vector<i64>]) "A name and its items.")
(var b (Bag :name "b" :items [1 2]))
(var items (replace! b :items []))
(push! items 3)
(println (show b))
(put! b :items items)
(println (show b))
(def old (replace! b :name "c"))
(println old)
(println (show b))"#,
    );
    assert_eq!(
        lines,
        [
            r#"(Bag :name "b" :items [])"#,
            r#"(Bag :name "b" :items [1 2 3])"#,
            "b",
            r#"(Bag :name "c" :items [1 2 3])"#,
        ]
    );
}

#[test]
fn replace_takes_an_item_out_and_puts_a_new_one_in() {
    let lines = printed(
        r#"(var rows [[1] [2 3]])
(var row (replace! rows 1 []))
(push! row 4)
(println (show rows))
(put! rows 1 row)
(println (show rows))
(contract take-first! [mut Vector<str>] str "Takes item 0, leaving an empty text.")
(def take-first! (fn [v] (replace! v (- 1 1) "")))
(var names ["ada" "bo"])
(println (take-first! names))
(println (show names))"#,
    );
    assert_eq!(lines, ["[[1] []]", "[[1] [2 3 4]]", "ada", r#"["" "bo"]"#]);
}

#[test]
fn replace_of_a_part_checks_the_part_and_the_value() {
    let bag = r#"(contract Bag (struct [name:str items:Vector<i64>]) "A name and its items.")"#;
    let cases = [
        (
            format!("{bag}\n(var b (Bag :name \"b\" :items []))\n(replace! b :size 1)"),
            Code::UnknownField,
        ),
        (
            format!("{bag}\n(var b (Bag :name \"b\" :items []))\n(replace! b :items 1)"),
            Code::TypeMismatch,
        ),
        (
            "(var v [1 2])\n(replace! v \"x\" 3)".to_string(),
            Code::WrongArgumentType,
        ),
    ];
    for (source, code) in cases {
        assert_eq!(failure(&source).kind, Kind::Error(code), "{source}");
    }
    // a place that is not there panics, as an index does in Rust
    assert_eq!(failure("(var v [1 2])\n(replace! v 5 3)").kind, Kind::Panic);
    // and a def cannot change
    assert!(matches!(
        failure("(def v [1 2])\n(replace! v 0 3)").kind,
        Kind::Error(_)
    ));
}

// Two items of a vector changed over, as Rust's `v.swap(i, j)`: nothing is
// copied and nothing is dropped

#[test]
fn swap_changes_two_items_over() {
    let lines = printed(&format!(
        r#"{NOISY}
(var names ["ada" "bo" "cy"])
(swap! names 0 2)
(println (show names))
(swap! names 1 1)
(println (show names))
(contract ends! [mut Vector<i64>] nil "Changes the first and last over.")
(def ends! (fn [v] (swap! v 0 (- (len v) 1))))
(var xs [1 2 3 4])
(ends! xs)
(println (show xs))
(var loud [(Noisy :name "a") (Noisy :name "b")])
(swap! loud 0 1)
(println "swapped")
(match (pop! loud) (Some n) (println (get n :name)) None nil)
(match (pop! loud) (Some n) (println (get n :name)) None nil)"#
    ));
    assert_eq!(
        lines,
        [
            r#"["cy" "bo" "ada"]"#,
            r#"["cy" "bo" "ada"]"#,
            "[4 2 3 1]",
            "swapped",
            "a",
            "drop a",
            "b",
            "drop b"
        ]
    );
}

#[test]
fn swap_checks_the_vector_and_its_places() {
    assert_eq!(failure("(var v [1 2])\n(swap! v 0 5)").kind, Kind::Panic);
    let cases = [
        ("(var v [1 2])\n(swap! v 0 \"x\")", Code::WrongArgumentType),
        ("(var n 5)\n(swap! n 0 1)", Code::WrongArgumentType),
        ("(var v [1 2])\n(swap! v 0)", Code::WrongArgumentCount),
    ];
    for (source, code) in cases {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
    assert!(matches!(
        failure("(def v [1 2])\n(swap! v 0 1)").kind,
        Kind::Error(_)
    ));
}
