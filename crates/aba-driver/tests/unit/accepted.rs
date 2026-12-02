//! Programs the checker accepts, which it once rejected: each is ordinary
//! code that means one thing and runs.

use aba_driver::session::Outcome;

use crate::support::{printed_lines, run};

fn ran(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

#[test]
fn a_read_only_borrow_passes_where_its_value_is_wanted() {
    let text = ran(
        r#"(contract first [Vector<str>] Ref<str> "The first text, borrowed.")
(def first (fn [items] (get items 0)))
(contract twice [str] Vector<str> "The text, and a copy.")
(def twice (fn [s] [(clone s) "again"]))
(def words ["hi" "there"])
(println (show (twice (first words))))
(println (show (len (first words))))"#,
    );
    assert!(text.contains(r#"["hi" "again"]"#), "{text}");
    assert!(text.ends_with('2'), "{text}");
}

#[test]
fn a_read_only_borrow_passes_to_a_generic_and_to_a_fn_parameter() {
    let text = ran(r#"(import aba/vector)
(contract first [Vector<i64>] Ref<i64> "The first number, borrowed.")
(def first (fn [items] (get items 0)))
(contract apply [(fn [i64] i64) i64] i64 "f of n.")
(def apply (fn [f n] (f n)))
(def nums [3 4])
(println (show (vector/contains? [1 3] (first nums))))
(println (show (apply (fn [n:i64] (* n 2)) (first nums))))"#);
    assert!(text.contains("true"), "{text}");
    assert!(text.ends_with('6'), "{text}");
}

#[test]
fn arithmetic_with_a_break_or_a_return_inside_checks() {
    let text = ran(r#"(contract count [Vector<i64>] i64 "Adds until a zero.")
(def count (fn [items]
  (var total 0)
  (each [x items]
    (set! total (+ total (if (== x 0) (break) x))))
  (while true (set! total (+ 1 (break))))
  (for [i 0 1] (set! total (+ 1 2 (break))))
  total))
(println (show (count [1 2 0 5])))
(contract first-or [Vector<i64> i64] i64 "The first item, or the fallback.")
(def first-or (fn [items fallback]
  (+ 0 (match (get items 0) (Some x) x None (return fallback)))))
(println (show (first-or [] 9)))
(println (show (first-or [4] 9)))"#);
    assert!(text.contains("3\n"), "{text}");
    assert!(text.contains("9\n"), "{text}");
    assert!(text.ends_with('4'), "{text}");
}

#[test]
fn a_name_a_form_makes_at_its_end_is_given_to_a_borrow() {
    // Rust's `println(&match t { Ok(s) => s, Err(e) => e })`: the match
    // gives what its arm's name holds, and that value is lent.
    let result = run(
        r#"(each [c "hi"] (println (match (str [c]) (Ok s) s (Err e) e)))
(println (match (str 5) (Ok s) s (Err e) e))
(contract say [i64] nil "Prints the number as text.")
(def say (fn [n] (println (match (str n) (Ok s) s (Err e) e))))
(say 6)
(def a "x")
(println (match (str 7) (Ok s) s (Err _) a))
(println (do (def copied (clone a)) copied))
(def waiting:Chan<str> (chan 1))
(send! waiting "sent")
(println (select [s (take! waiting)] s _ a))
(def kept:Ref<str> (match (str 9) (Ok s) s (Err e) e))
(println kept)
(contract twice [Ref<i64>] i64 "Doubles the number.")
(def twice (fn [x] (* 2 x)))
(println (show (twice (match (Some 4) (Some k) k None 0))))
(println a)"#,
    );
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    let lines = printed_lines(&result.events);
    assert_eq!(lines, ["h", "i", "5", "6", "7", "x", "sent", "9", "8", "x"]);
}
