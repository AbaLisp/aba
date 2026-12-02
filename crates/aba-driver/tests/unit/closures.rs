//! Closures: a fn keeps the names it uses from around it, read-only, as
//! they are when it is made.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn a_fn_captures_the_names_around_it() {
    let adder = r#"(contract adder [i64] (fn [i64] i64) "Adds n.")
(def adder (fn [n] (fn [x:i64] (+ x n))))"#;
    let apply = r#"(contract apply [(fn [i64] i64) i64] i64 "f of x.")
(def apply (fn [f x] (f x)))"#;
    let map = r#"(contract map<T U> [Vector<T> (fn [T] U)] Vector<U> "Each item changed.")
(def map (fn [items f]
  (var out:Vector<U> [])
  (each [x items] (push! out (f x)))
  out))"#;
    let cases = [
        (format!("{adder}\n((adder 2) 3)"), "5:i64"),
        (
            "(let [n 2] (let [f (fn [x:i64] (* x n))] (f 5)))".to_string(),
            "10:i64",
        ),
        (
            "(let [a 1] (let [f (fn [x:i64] (fn [y:i64] (+ a x y)))] ((f 2) 3)))".to_string(),
            "6:i64",
        ),
        (
            "(let [v [1 2]] (let [f (fn [] (len v))] (+ (f) (len v))))".to_string(),
            "4:usize",
        ),
        (
            "(let [v [1 2]] ((fn [] (clone v))))".to_string(),
            "[1 2]:Vector<i64>",
        ),
        (
            "(do (var n 1) (def f (fn [x:i64] (+ x n))) (set! n 5) (f 0))".to_string(),
            "1:i64",
        ),
        (format!("{apply}\n(apply (fn [x] (* x x)) 4)"), "16:i64"),
        (
            format!("{map}\n(let [k 3] (map [\"a\" \"bc\"] (fn [s] (+ k (len s)))))"),
            "[4 5]:Vector<usize>",
        ),
        ("(fn [x:i64] x)".to_string(), "<fn>:(fn [i64] i64)"),
    ];
    for (source, expected) in cases {
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn a_fn_cannot_change_a_def_or_outlive_a_var_it_changes() {
    let cases = [
        // rustc's verdicts: a change to a def, as to Rust's `let n`
        (
            "(let [n 1] (def f (fn [] (set! n 2))) (f))",
            Code::SetNotVar,
        ),
        // and a fn that changes what it captured, given where a plain fn
        // is asked for
        ("(let [n 1] (fn [] (set! n 2)))", Code::BadBorrow),
        // the fn borrows v to change it, and v ends with the block
        ("(do (var v [1]) (fn [] (push! v 2)))", Code::BorrowConflict),
        (
            "(do (def v [1]) (def w v) (fn [] (len v)))",
            Code::UseAfterMove,
        ),
    ];
    for (source, code) in cases {
        assert_eq!(
            crate::support::borrow_class(failure(source).kind),
            crate::support::borrow_class(Kind::Error(code)),
            "{source}"
        );
    }
}

#[test]
fn a_fn_gives_back_a_number_it_changes() {
    // the name stands for the number around the fn, as the `n` of Rust's
    // `|| { n += 1; n }` does
    let result = run(r#"(contract f [] nil "Counts with a fn.")
(def f (fn []
  (var n 0)
  (def count (fn [] (set! n (+ n 1)) n))
  (println (show (count)))
  (println (show (count)))
  (def twice (* (count) 2))
  (println (show [twice n]))))
(f)"#);
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(
        crate::support::printed_lines(&result.events),
        ["1", "2", "[6 3]"]
    );
}

// A fn made with `own` takes the names it uses, as Rust's `move` closure
// does. One that changes what it took is a `(fn mut ..)`, Rust's `FnMut`

const COUNTER: &str = r#"(contract Counter (alias (fn mut [] i64)) "A fn that counts.")
(contract make-counter [] Counter "A counter that owns its count.")
(def make-counter (fn [] (var n 0) (fn own [] (set! n (+ n 1)) n)))
(contract f [] nil "Runs.")
"#;

fn lines(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    crate::support::printed_lines(&result.events)
}

#[test]
fn a_fn_made_with_own_keeps_what_it_changes_between_calls() {
    let printed = lines(&format!(
        r#"{COUNTER}
(contract Stop (alias (fn mut [bool] i64)) "Counts, or leaves early.")
(contract Point (struct [x:i64 y:i64]) "A point.")
(contract Holder (struct [count:Counter label:str]) "Holds a counter.")
(contract twice! [mut Counter] i64 "Calls it two times.")
(def twice! (fn [c] (c) (c)))
(contract thrice [own Counter] i64 "Takes it, and calls it three times.")
(def thrice (fn [c] (c) (c) (c)))
(def f (fn []
  (var c (make-counter))
  (var d (make-counter))
  (println (show [(c) (c) (d) (c)]))
  (println (show [(twice! c) (thrice c)]))
  (var n 0)
  (var stop:Stop (fn own [now] (set! n (+ n 1)) (when now (return (* n 100))) (set! n (+ n 1)) n))
  (println (show [(stop true) (stop false) (stop true) n]))
  (var seen:Vector<i64> [])
  (var add (fn own [x:i64] (push! seen x) (len seen)))
  (println (show [(add 5) (add 6)]))
  (var p (Point :x 0 :y 0))
  (var step (fn own [dx:i64] (put! p :x (+ (get p :x) dx)) (put! p :y (- (get p :y) 1)) (+ (get p :x) (get p :y))))
  (println (show [(step 5) (step 5)]))
  (var h (Holder :count (make-counter) :label "h"))
  (println (show [((get h :count)) ((get h :count))]))
  (def r:Ref<mut Counter> d)
  (println (show [(r) (r)]))
  (var plain:Counter (fn [] 7))
  (println (show (plain)))
  (def words ["a" "b"])
  (def count (fn own [] (len words)))
  (println (show (count)))
  (var late 0)
  (def job (dread (fn own [] (set! late (+ late 1)) (yield) (set! late (+ late 10)) late)))
  (println (show [(resume job) (resume job)]))))
(f)"#
    ));
    assert_eq!(
        printed,
        [
            "[1 2 1 3]",
            "[5 8]",
            "[100 3 400 0]",
            "[1 2]",
            "[4 8]",
            "[1 2]",
            "[2 3]",
            "7",
            "2",
            "[None (Some 11)]"
        ]
    );
}

#[test]
fn a_fn_that_owns_what_it_changes_has_one_holder_that_may_change() {
    let cases = [
        // called through a name made with def
        (
            "(def f (fn [] (def c (make-counter)) (c) nil))",
            Code::MutArgumentNotVar,
        ),
        // or a parameter only lent to read
        (
            "(contract peek [Counter] i64 \"Calls it.\")\n(def peek (fn [c] (c)))",
            Code::MutArgumentNotVar,
        ),
        // or a field of a struct made with def
        (
            "(contract Holder (struct [count:Counter]) \"H.\")\n(def f (fn [] (def h (Holder :count (make-counter))) ((get h :count)) nil))",
            Code::MutArgumentNotVar,
        ),
        // given where a fn that changes nothing of its own is asked for
        (
            "(contract Plain (alias (fn [] i64)) \"P.\")\n(def f (fn [] (var n 0) (def c:Plain (fn own [] (set! n (+ n 1)) n)) nil))",
            Code::TypeMismatch,
        ),
        // given to another name, it is gone
        (
            "(def f (fn [] (var c (make-counter)) (var d c) (d) (c) nil))",
            Code::UseAfterMove,
        ),
        // so is one a dread took
        (
            "(def f (fn [] (var c (make-counter)) (def job (dread c)) (c) nil))",
            Code::UseAfterMove,
        ),
        // and it is not copied
        (
            "(def f (fn [] (var c (make-counter)) (var d (clone c)) (d) nil))",
            Code::UseAfterMove,
        ),
        // a name it took is gone from around it
        (
            "(def f (fn [] (var seen:Vector<i64> []) (var add (fn own [x:i64] (push! seen x) (len seen))) (add 1) (len seen) nil))",
            Code::UseAfterMove,
        ),
        // a def cannot be taken to change
        (
            "(def f (fn [] (def n 0) (var c (fn own [] (set! n (+ n 1)) n)) (c) nil))",
            Code::SetNotVar,
        ),
        // what it owns stays in it: it is not given away
        (
            "(def f (fn [] (var seen:Vector<i64> []) (var take (fn own [] (push! seen 1) seen)) nil))",
            Code::UseAfterMove,
        ),
        // nor is a borrow of it given back
        (
            "(contract Lends (alias (fn mut [] Ref<Vector<i64>>)) \"L.\")\n(def f (fn [] (var seen:Vector<i64> []) (var lend:Lends (fn own [] (push! seen 1) seen)) nil))",
            Code::BorrowConflict,
        ),
        // what it changes keeps no borrow of what it owns, as Rust
        // refuses `move || { refs.push(&a); refs.len() }`
        (
            "(def f (fn [] (def a \"a\") (var refs:Vector<Ref<str>> []) (var keep (fn own [] (push! refs a) (len refs))) nil))",
            Code::BadBorrow,
        ),
    ];
    for (case, code) in cases {
        let source = format!("{COUNTER}{case}");
        assert_eq!(
            crate::support::borrow_class(failure(&source).kind),
            crate::support::borrow_class(Kind::Error(code)),
            "{case}\n{}",
            run(&source).text
        );
    }
}

#[test]
fn a_fn_that_owns_what_it_changes_is_not_called_with_its_holder() {
    // the place it is in is lent to the call to change, as Rust's `FnMut`
    // is called through a `&mut`: no argument is that place
    for mode in ["", "mut "] {
        let source = format!(
            r#"(contract W (struct [f:Hook n:i64]) "Holds a fn that takes its holder.")
(contract Hook (alias (fn mut [{mode}W] i64)) "Takes the holder.")
(contract f [] nil "Calls the fn with what holds it.")
(def f (fn []
  (var total 0)
  (var w (W :f (fn own [me] (set! total (+ total 1)) total) :n 0))
  ((get w :f) w)
  nil))
(f)"#
        );
        assert_eq!(
            failure(&source).kind,
            Kind::Error(Code::BorrowConflict),
            "{}",
            run(&source).text
        );
    }
}

#[test]
fn a_fn_with_no_contract_may_return_early() {
    // its result type is worked out from its last form, or from what it
    // returns, as Rust works out a closure's
    let printed = lines(
        r#"(contract f [] nil "Runs.")
(def f (fn []
  (def limit 3)
  (def over (fn [x:i64] (when (> x 100) (return false)) (> x limit)))
  (def find (fn [v:Vector<i64>] (each [x v] (when (> x limit) (return (Some x)))) None))
  (println (show [(over 5) (over 500)]))
  (println (show (find [1 9 3])))))
(f)"#,
    );
    assert_eq!(printed, ["[true false]", "(Some 9)"]);
    // what it returns early is of that type too
    let source = r#"(contract f [] nil "Runs.")
(def f (fn [] (def over (fn [x:i64] (when (> x 100) (return "big")) (> x 3))) nil))"#;
    assert_eq!(failure(source).kind, Kind::Error(Code::TypeMismatch));
}

// A fn made with once may give away what it captured, as Rust's
// `FnOnce` may; a call takes it, so it runs at most once.
#[test]
fn a_fn_made_with_once_gives_away_what_it_captured_and_runs_once() {
    const SETUP: &str = r#"(contract Noisy (struct [name:str]) "Says when it is dropped.")
(impl Drop Noisy (def drop! (fn [n] (println (get n :name)) nil)))
(contract eat [own Noisy] nil "Takes it; it drops here.")
(def eat (fn [n] nil))
(contract run-once [(fn once [] nil)] nil "Calls f, once.")
(def run-once (fn [f] (f)))"#;
    let result = crate::support::run(&format!(
        r#"{SETUP}
(contract main [] nil "Runs.")
(def main (fn []
  (def n (Noisy :name "eaten"))
  (run-once (fn once [] (eat n)))
  (println "after")))
(main)"#
    ));
    assert_eq!(
        crate::support::printed_lines(&result.events),
        ["eaten", "after"],
        "{}",
        result.text
    );
    // called a second time, it has been given away
    let twice = format!(
        "{SETUP}\n(contract twice [(fn once [] nil)] nil \"Calls f twice.\")\n(def twice (fn [f] (f) (f)))"
    );
    assert_eq!(
        crate::support::borrow_class(failure(&twice).kind),
        crate::support::borrow_class(Kind::Error(Code::UseAfterMove)),
    );
    // a plain fn cannot give away what it captured
    let plain = format!(
        "{SETUP}\n(contract f [] nil \"F.\")\n(def f (fn [] (def n (Noisy :name \"n\")) (def g (fn [] (eat n))) (g) (g) nil))"
    );
    assert!(matches!(failure(&plain).kind, Kind::Error(_)));
}
