//! Iterators: the core's `Iter<T>` trait, whose `next!` gives each item in
//! turn and then `None`; `(iter xs)`, which gives one for a collection; and
//! `each`, a library macro over `loop` and `next!`.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::{Event, Outcome};

use crate::support::{core_only, failure, run};

/// The value and type of a run's last form.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

/// The last `n` lines a core-only run printed.
fn core_lines(source: &str, n: usize) -> Vec<String> {
    let ran = core_only(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    let lines: Vec<String> = ran.text.lines().map(str::to_string).collect();
    lines[lines.len() - n..].to_vec()
}

const COUNTER: &str = r#"(contract Counter (struct [n:i64 end:i64])
  "Counts up to end.")

(impl Iter<i64> Counter
  (def next! (fn [c]
    (if (< (get c :n) (get c :end))
      (do (put! c :n (+ (get c :n) 1)) (Some (get c :n)))
      None))))
"#;

#[test]
fn next_gives_each_item_then_none() {
    assert_eq!(
        core_lines(
            "(var it (iter [10 20]))\n(next! it)\n(next! it)\n(next! it)",
            3
        ),
        [
            "(Some 10):Option<i64>",
            "(Some 20):Option<i64>",
            "None:Option<i64>"
        ]
    );
    assert_eq!(
        core_lines(
            "(var it (iter \"hé\"))\n(next! it)\n(next! it)\n(next! it)",
            3
        ),
        [
            "(Some 'h'):Option<char>",
            "(Some 'é'):Option<char>",
            "None:Option<char>"
        ]
    );
    assert_eq!(
        core_lines(
            "(var it (iter (match (Bytes \"A\") (Ok b) b (Err _) (Bytes))))\n(next! it)\n(next! it)",
            2
        ),
        ["(Some 65):Option<u8>", "None:Option<u8>"]
    );
    // a channel is its own iterator: None once it is closed and empty
    assert_eq!(
        core_lines(
            "(def ch:Chan<i64> (chan 1))\n(send! ch 7)\n(close! ch)\n(next! ch)\n(next! ch)",
            2
        ),
        ["(Some 7):Option<i64>", "None:Option<i64>"]
    );
}

// A top-level iterator over a top-level vector borrows it, as one in
// Rust's `main` does: next! gives each item as it does in a function
#[test]
fn an_iterator_over_a_top_level_vector_gives_each_item() {
    assert_eq!(
        core_lines(
            "(def xs [1 2])\n(var it (iter xs))\n(next! it)\n(next! it)\n(next! it)",
            3
        ),
        [
            "(Some 1):Option<i64>",
            "(Some 2):Option<i64>",
            "None:Option<i64>"
        ]
    );
    // an item read out of what next! gave
    assert_eq!(
        core_lines(
            "(def xs [5])\n(var it (iter xs))\n(match (next! it) (Some x) (+ x 1) None 0)",
            1
        ),
        ["6:i64"]
    );
    // a fn made at the top level that takes the next item
    assert_eq!(
        core_lines(
            "(def xs [1 2])\n(var it (iter xs))\n(do (var step (fn [] (next! it))) (step) (step))",
            1
        ),
        ["(Some 2):Option<i64>"]
    );
    // each entry of a session is built with the ones before it
    let runs = crate::support::run_steps(&[
        "(var xs [3 4])",
        "(var it (iter xs))",
        "(next! it)",
        "(next! it)",
    ]);
    let shown: Vec<&str> = runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(
        shown,
        [
            "xs:Vector<i64>",
            "it:Items<i64>",
            "(Some 3):Option<i64>",
            "(Some 4):Option<i64>"
        ]
    );
}

#[test]
fn each_is_not_in_the_core() {
    let ran = core_only("(each [x [1 2]] nil)");
    assert_eq!(ran.outcome, Outcome::Failed, "{}", ran.text);
    let code = ran.events.iter().find_map(|e| match e {
        Event::Failure(d) => Some(d.kind),
        _ => None,
    });
    assert_eq!(code, Some(Kind::Error(Code::UnknownName)), "{}", ran.text);
}

#[test]
fn library_each_goes_over_collections_channels_and_your_types() {
    for (source, value) in [
        ("(var s 0)\n(each [x [1 2 3]] (set! s (+ s x)))\ns", "6:i64"),
        (
            "(var s 0)\n(each [x [1 2 3 4]] (if (== x 2) (continue) nil) (if (== x 4) (break) nil) (set! s (+ s x)))\ns",
            "4:i64",
        ),
        (
            "(var n 0)\n(each [c \"héllo\"] (set! n (+ n 1)))\nn",
            "5:i64",
        ),
        (
            "(def ch:Chan<i64> (chan 3))\n(send! ch 1)\n(send! ch 2)\n(close! ch)\n(var s 0)\n(each [x ch] (set! s (+ s x)))\ns",
            "3:i64",
        ),
        (
            &format!(
                "{COUNTER}(var c (Counter :n 0 :end 3))\n(var s 0)\n(each [x c] (set! s (+ s x)))\ns"
            ),
            "6:i64",
        ),
        // a copy made for the loop is the loop's, so the vector can change
        (
            "(var v [1 2])\n(var n 0)\n(each [x (clone v)] (push! v x) (set! n (+ n 1)))\n(len v)",
            "4:usize",
        ),
    ] {
        assert_eq!(last(source), value, "{source}");
    }
    // the vector itself is lent to the loop, and cannot change inside it
    let changed = "(var v [1 2])\n(var n 0)\n(each [x v] (push! v x) (set! n (+ n 1)))\n(len v)";
    assert_eq!(
        crate::support::failure(changed).kind,
        aba_core::errors::diagnostic::Kind::Error(aba_core::errors::codes::Code::BorrowConflict)
    );
}

#[test]
fn a_bound_takes_the_cores_iterators_and_yours() {
    let total = r#"(contract total!<I:Iter<i64>> [mut I] i64 "The sum of every item.")
(def total! (fn [items]
  (var sum 0)
  (loop (match (next! items)
          (Some x) (set! sum (+ sum x))
          None (break)))
  sum))
"#;
    assert_eq!(
        last(&format!("{total}(var it (iter [1 2 3]))\n(total! it)")),
        "6:i64"
    );
    assert_eq!(
        last(&format!(
            "{COUNTER}{total}(var c (Counter :n 0 :end 4))\n(total! c)"
        )),
        "10:i64"
    );
}

#[test]
fn iterator_mistakes_are_errors() {
    for (source, code) in [
        ("(iter 5)", Code::WrongArgumentType),
        ("(def it (iter [1]))\n(next! it)", Code::MutArgumentNotVar),
        (
            "(trait Iter<T> \"Mine.\" (contract step [Self] T \"S.\"))",
            Code::AlreadyDefined,
        ),
    ] {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
}

// `(iter! rows)` lends each item to change in its turn, as Rust's
// `iter_mut` does: items of one iterator are apart, so one may be kept
// while the next is taken
#[test]
fn iter_bang_lends_each_item_to_change() {
    let result = run(r#"(contract main [] nil "Runs.")
(def main (fn []
  (var v [1 2 3 4])
  (var it (iter! v))
  (def a (next! it))
  (def b (next! it))
  (match a
    (Some x) (match b (Some y) (do (def t (+ x 0)) (set! x (+ y 0)) (set! y t)) None nil)
    None nil)
  (loop (match (next! it) (Some x) (set! x (* x 10)) None (break)))
  (println (show v))
  (var rows:Vector<Vector<usize>> [[1] [2] [3]])
  (var last:Option<Ref<mut Vector<usize>>> None)
  (each! [row rows]
    (match last (Some prev) (push! prev (len row)) None nil)
    (set! last (Some row)))
  (match last (Some row) (push! row 9) None nil)
  (push! rows [4])
  (println (show rows))))
(main)"#);
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    let printed: Vec<&str> = result
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Printed(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(printed.concat(), "[2 1 30 40]\n[[1 1] [2 1] [3 9] [4]]\n");
}

#[test]
fn iter_bang_holds_its_vector_to_change() {
    let refused = |body: &str, code: Code| {
        let source = format!("(contract main [] nil \"Runs.\")\n(def main (fn [] {body}))");
        assert_eq!(failure(&source).kind, Kind::Error(code), "{source}");
    };
    // only a vector held by a var is lent to change
    refused(
        "(def v [[1]]) (var it (iter! v)) (match (next! it) (Some x) (push! x 1) None nil)",
        Code::MutArgumentNotVar,
    );
    refused(
        "(var s \"ab\") (var it (iter! s)) nil",
        Code::WrongArgumentType,
    );
    // nothing else touches the vector while the iterator is used
    refused(
        "(var v [[1]]) (var it (iter! v)) (push! v [2]) (match (next! it) (Some x) (push! x 1) None nil)",
        Code::BorrowConflict,
    );
    // or while an item it gave is
    refused(
        "(var v [[1]]) (var it (iter! v)) (def a (next! it)) (println (show v)) (match a (Some x) (push! x 1) None nil)",
        Code::BorrowConflict,
    );
    // and the iterator is not copied
    refused(
        "(var v [[1]]) (var it (iter! v)) (var jt (clone it)) nil",
        Code::UseAfterMove,
    );
}
