//! Top-level names and functions, as Rust has them. A top-level `def` or
//! `var` is the top-level code's own, as a `let` in `main`: no function's
//! body can name it, so nothing a call runs can change it under a borrow.
//! A `@static` def is a Rust `static`: every function may read it, it lasts
//! as long as the program, and it is never given away. A fn made at the
//! top level captures what is around it, as a closure in `main` does.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run, run_steps};

const AT: &str = r#"(contract at! [mut Vector<i64> usize] Ref<mut i64> "Item i, to change.")
(defn at! [v i] (get v i))"#;

const EAT: &str = r#"(contract eat-all [own Vector<i64>] usize "Takes a vector for good.")
(defn eat-all [w] (len w))"#;

const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Has a drop! of its own.")"#;

fn rejected(source: &str, code: Code) {
    let diagnostic = failure(source);
    assert_eq!(
        crate::support::borrow_class(diagnostic.kind),
        crate::support::borrow_class(Kind::Error(code)),
        "{source}\n{}",
        run(source).text
    );
}

fn ran(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

// A function's body cannot name a top-level var

#[test]
fn a_function_cannot_name_a_top_level_var() {
    // a fn made at the top level and run there reads it where it is
    let text = ran("(var v [1 2 3])\n(def n ((fn [] (len v))))\n(println (show n))");
    assert!(text.ends_with('3'), "{text}");
    // one a dread keeps takes it, as Rust's `move` does: rustc refuses a
    // use of it after
    rejected(
        "(var v [1 2 3])\n(def d (dread (fn [] (push! v 4) nil)))\n(len v)",
        Code::UseAfterMove,
    );
    let cases = [
        // to read it
        r#"(contract total [] usize "Reads v.")
(defn total [] (len v))"#,
        // to give it a new value
        r#"(contract reset! [] nil "Empties v.")
(defn reset! [] (set! v []) nil)"#,
        // to change it in place
        r#"(contract grow! [] nil "Adds to v.")
(defn grow! [] (push! v 4) nil)"#,
        // to swap its value out
        r#"(contract empty! [] Vector<i64> "Takes what v held.")
(defn empty! [] (replace! v []))"#,
        // to lend it and borrow from it
        r#"(contract poke! [] nil "Changes item 0 of v.")
(defn poke! [] (def r (at! v 0)) (set! r 9) nil)"#,
        // in a fn inside a function
        r#"(contract later [] (fn [] usize) "A fn that reads v.")
(defn later [] (fn [] (len v)))"#,
        // in an impl's function
        r#"(contract Noisy (struct [name:str]) "Has a drop! of its own.")
(impl Drop Noisy (defn drop! [n] (pop! v) nil))"#,
    ];
    for case in cases {
        rejected(
            &format!("{AT}\n(var v [1 2 3])\n{case}"),
            Code::VarInFunction,
        );
    }
}

#[test]
fn a_generic_function_cannot_name_a_top_level_var() {
    rejected(
        r#"(var v [1 2 3])
(contract shrink-any<T> [T] nil "Pops v.")
(defn shrink-any [x] (pop! v) nil)
(shrink-any 1)"#,
        Code::VarInFunction,
    );
}

#[test]
fn a_var_inside_a_function_is_its_own() {
    // a local var, a parameter and a name a block of top-level code made
    let text = ran(r#"(contract count-to [i64] i64 "Counts up to n.")
(defn count-to [n] (var i 0) (while (< i n) (set! i (+ i 1))) i)
(println (show (count-to 3)))
(do (var w [1 2]) (push! w 3) (println (show w)))"#);
    assert!(text.ends_with("3\n[1 2 3]"), "{text}");
}

#[test]
fn top_level_code_changes_a_var_and_passes_it_in() {
    let text = ran(r#"(var count 0)
(contract bump! [mut i64] nil "Counts one more.")
(defn bump! [n] (set! n (+ n 1)) nil)
(bump! count)
(set! count (+ count 10))
(for [i 0 2] (bump! count))
(println (show count))"#);
    assert!(text.ends_with("13"), "{text}");
}

// A function may read a @static def

#[test]
fn a_function_reads_a_static() {
    let text = ran(r#"@static
(def limits [10 20])
(contract first-ref [Vector<i64>] Ref<i64> "Item 0, borrowed.")
(defn first-ref [w] (get w 0))
@static
(def low (first-ref limits))
(contract over? [i64] bool "Whether n is past the lowest limit.")
(defn over? [n] (> n low))
(contract count [] usize "How many limits.")
(defn count [] (len limits))
(println (show (over? 11)))
(println (show (count)))"#);
    assert!(text.ends_with("true\n2"), "{text}");
}

#[test]
fn a_function_cannot_name_a_top_level_ref_mut() {
    rejected(
        &format!(
            r#"{AT}
(var v [1 2 3])
(def r (at! v 2))
(contract poke! [] nil "Changes item 2 of v through r.")
(defn poke! [] (set! r 9) nil)"#
        ),
        Code::VarInFunction,
    );
}

// A @static keeps its value: it is read through a borrow, as a Rust
// static is

#[test]
fn a_static_cannot_be_given_away() {
    let cases = [
        // a function
        r#"(contract f [] usize "Reads x.")
(defn f [] (len x))
(eat-all x)"#,
        // a fn kept by a dread
        "(def d (dread (fn [] (len x))))\n(eat-all x)",
        // a fn the same form makes, wherever the move is written
        "(do (def k (fn [] (len x))) (eat-all x) (k))",
        "(do (eat-all x) (def k (fn [] (len x))) (k))",
        // a fn inside a function
        r#"(contract later [] (fn [] usize) "A fn that reads x.")
(defn later [] (fn [] (len x)))
(eat-all x)"#,
        // an impl's function
        r#"(contract Noisy (struct [name:str]) "Has a drop! of its own.")
(impl Drop Noisy (defn drop! [n] (println (show (len x))) nil))
(eat-all x)"#,
        // a copy of a generic function
        r#"(contract len-with<T> [T] usize "The length of x.")
(defn len-with [t] (len x))
(len-with 1)
(eat-all x)"#,
    ];
    for case in cases {
        rejected(
            &format!("{EAT}\n@static\n(def x [1 2 3])\n{case}"),
            Code::UseAfterMove,
        );
    }
}

#[test]
fn a_top_level_def_that_is_not_static_can_be_given_away() {
    let text = ran(&format!(
        r#"{EAT}
(def x [1 2 3])
@static
(def y [4 5])
(contract f [] usize "Reads y.")
(defn f [] (len y))
(println (show (eat-all x)))
(println (show (f)))"#
    ));
    assert!(text.ends_with("3\n2"), "{text}");
}

#[test]
fn a_function_cannot_name_a_top_level_def() {
    // rustc's verdict, as on a Rust fn that names a `let` of main
    rejected(
        &format!(
            r#"{EAT}
(def x [1 2 3])
(contract f [] usize "Reads x.")
(defn f [] (len x))"#
        ),
        Code::VarInFunction,
    );
}

#[test]
fn clearing_a_function_leaves_the_static_it_read() {
    let steps = run_steps(&[
        "@static\n(def x [1 2 3])",
        r#"(contract f [] usize "Reads x.")
(defn f [] (len x))"#,
        "(f)",
        "(clear f)",
        "(len x)",
    ]);
    for step in &steps {
        assert_eq!(step.outcome, Outcome::Ran, "{}", step.text);
    }
    assert_eq!(steps[4].text, "3:usize");
}

// Each way a call once reached a top-level var its caller had borrowed.
// All were accepted, and stopped only by a panic as they ran

#[test]
fn no_call_reaches_a_top_level_var_a_borrow_holds() {
    let shrink = r#"(contract shrink [] nil "Pops v twice.")
(defn shrink [] (pop! v) (pop! v) nil)"#;
    let cases = [
        // a function called before its defn
        r#"(contract shrink [] nil "Pops v twice.")
(contract f! [] nil "Borrows v, then calls shrink.")
(defn f! [] (def r (at! v 2)) (shrink) (set! r 9) nil)
(defn shrink [] (pop! v) (pop! v) nil)
(f!)"#
            .to_string(),
        // a function that calls itself
        r#"(contract f! [bool] nil "Borrows v and calls itself, or shrinks v.")
(defn f! [first]
  (if first
    (do (def r (at! v 2)) (f! false) (set! r 9) nil)
    (do (pop! v) (pop! v) nil)))
(f! true)"#
            .to_string(),
        // a function passed as a value
        format!(
            r#"{shrink}
(contract run [(fn [] nil)] nil "Calls its argument.")
(defn run [k] (k))
(def r (at! v 2))
(run shrink)
(set! r 9)"#
        ),
        // a fn made in the function that borrows
        r#"(contract f! [] nil "Makes a fn, borrows v, calls the fn.")
(defn f! [] (def k (fn [] (pop! v) (pop! v) nil)) (def r (at! v 2)) (k) (set! r 9) nil)
(f!)"#
            .to_string(),
        // a fn parameter
        format!(
            r#"{shrink}
(contract run! [(fn [] nil)] nil "Borrows v, then calls its argument.")
(defn run! [k] (def r (at! v 2)) (k) (set! r 9) nil)
(run! shrink)"#
        ),
        // the function its own argument borrows from
        r#"(contract f! [Ref<mut i64>] nil "Shrinks v, then writes through r.")
(defn f! [r] (pop! v) (pop! v) (set! r 9) nil)
(f! (at! v 2))"#
            .to_string(),
        // a drop! run when a block ends
        format!(
            r#"{NOISY}
(impl Drop Noisy (defn drop! [n] (pop! v) (pop! v) nil))
(def r (at! v 2))
(do (def n (Noisy :name "n")) nil)
(set! r 9)"#
        ),
        // a dread resumed by a function it is passed to, which borrows v
        r#"(contract go! [Dread<nil>] nil "Borrows v, resumes d.")
(defn go! [d] (def r (at! v 2)) (resume d) (set! r 9) nil)
(def d (dread (fn [] (pop! v) (pop! v) nil)))
(go! d)"#
            .to_string(),
    ];
    for case in cases {
        rejected(
            &format!("{AT}\n(var v [1 2 3])\n{case}"),
            Code::VarInFunction,
        );
    }
    // a dread resumed here: its fn borrows v, and may outlive it, which
    // rustc refuses
    rejected(
        &format!(
            r#"{AT}
(var v [1 2 3])
(def d (dread (fn [] (pop! v) (pop! v) nil)))
(def r (at! v 2))
(resume d)
(set! r 9)"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_borrow_of_a_top_level_var_lives_across_calls() {
    // nothing a call runs can name v, so the borrow is safe across it
    let text = ran(&format!(
        r#"{AT}
(var v [1 2 3])
(contract double [i64] i64 "Twice n.")
(defn double [n] (* n 2))
(contract run [(fn [i64] i64) i64] i64 "Calls its argument.")
(defn run [k n] (k n))
(def r (at! v 2))
(set! r (run double 4))
(clear r)
(println (show v))"#
    ));
    assert!(text.ends_with("[1 2 8]"), "{text}");
}

// A @static is made where it is written; a @[static lazy] the first time
// it is read, once, as Rust's LazyLock is

#[test]
fn a_static_is_made_where_it_is_written_and_a_lazy_one_when_first_read() {
    let source = r#"(contract make [str] str "Says when it makes one.")
(defn make [s] (print "make ") (println s) (clone s))
@static
(def greeting (make "eager"))
@[static lazy]
(def config (make "lazy"))
(contract hello [] nil "Reads both.")
(defn hello [] (println greeting) (println config))
(println "start")
(hello)
(hello)"#;
    ran(source);
    let lines = crate::support::printed_lines(&run(source).events);
    assert_eq!(
        lines,
        [
            "make eager",
            "start",
            "eager",
            "make lazy",
            "lazy",
            "eager",
            "lazy"
        ]
    );
}

#[test]
fn static_and_lazy_go_on_a_top_level_def() {
    for case in [
        // a static cannot change, as a Rust static cannot
        "@static\n(var n 0)",
        // lazy is a way to make a static
        "@lazy\n(def n 0)",
        // a def inside a form ends with it
        "(do @static (def n 0) n)",
        // a function is reachable from every function already
        "@static\n(def f (fn [x:i64] x))",
        // and nothing else takes it
        "@static\n(contract f [] i64 \"F.\")",
    ] {
        rejected(case, Code::BadForm);
    }
}

// The help says what each can do: a var is passed in, and a def may be a
// static instead
#[test]
fn the_help_for_a_name_a_function_cannot_reach_fits_the_name() {
    let var = failure(
        "(var count 0)\n(contract bump! [] nil \"B.\")\n(defn bump! [] (set! count 1) nil)",
    );
    let help = var.help.unwrap_or_default();
    assert!(help.contains("mut parameter"), "{help}");
    assert!(!help.contains("@static"), "{help}");
    let def = failure("(def rate 3)\n(contract tax [i64] i64 \"T.\")\n(defn tax [n] (* n rate))");
    let help = def.help.unwrap_or_default();
    assert!(help.contains("@static (def rate ...)"), "{help}");
}
