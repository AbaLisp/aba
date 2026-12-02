//! Borrow-checker holes from the November 14 audit: each program here was
//! accepted and then crashed, dropped a value twice, or read a moved name.
//! Each is refused now with the error rustc gives the same shape, or runs.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, printed_lines, run};

const AT: &str = r#"(contract at! [mut Vector<i64> usize] Ref<mut i64> "Item i, to change.")
(def at! (fn [v i] (get v i)))
(contract grab! [mut Vector<i64>] Ref<mut Vector<i64>> "The whole vector, to change.")
(def grab! (fn [v] v))"#;

const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Says when it is dropped.")
(impl Drop Noisy (def drop! (fn [n] (print "drop ") (println (get n :name)) nil)))
(contract eat [own Noisy] nil "Takes a Noisy.")
(def eat (fn [n] nil))"#;

const EAT_VECTOR: &str = r#"(contract eat-all [own Vector<i64>] usize "Takes a vector for good.")
(def eat-all (fn [v] (len v)))"#;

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

// A Ref<mut> given by a block that drops something, or by a select

#[test]
fn a_ref_mut_cannot_leave_its_owner_through_a_block_that_drops() {
    rejected(
        &format!(
            r#"{AT}
{NOISY}
(contract g [] i64 "w ends with the outer block.")
(def g (fn []
  (def b (do (var w [1 2 3]) (do (def n (Noisy :name "n")) (grab! w))))
  (push! b 4)
  0))
(g)"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_ref_mut_cannot_leave_its_owner_through_a_select() {
    rejected(
        &format!(
            r#"{AT}
(contract g [] i64 "w ends with the block.")
(def g (fn []
  (def ch:Chan<i64> (chan 1))
  (def b (do (var w [1 2 3]) (select [x (take! ch)] (grab! w) _ (grab! w))))
  (push! b 4)
  0))
(g)"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_ref_mut_from_a_block_that_drops_still_borrows() {
    rejected(
        &format!(
            r#"{AT}
{NOISY}
(contract g [] nil "r borrows v.")
(def g (fn []
  (var v [1 2 3])
  (def r (do (def n (Noisy :name "n")) (at! v 2)))
  (set! v [])
  (set! r 9)
  nil))
(g)"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_ref_mut_from_a_select_still_borrows() {
    rejected(
        &format!(
            r#"{AT}
(contract g [] nil "r borrows v.")
(def g (fn []
  (def ch:Chan<i64> (chan 1))
  (var v [1 2 3])
  (def r (select [x (take! ch)] (at! v 2) _ (at! v 2)))
  (set! v [])
  (set! r 9)
  nil))
(g)"#
        ),
        Code::BorrowConflict,
    );
}

// A borrow given away where a value that is dropped is wanted

#[test]
fn a_borrow_of_a_drop_value_cannot_be_given_away() {
    let cases = [
        r#"(contract peek [Noisy] Ref<Noisy> "A look at it.")
(def peek (fn [n] n))
(contract f [] nil "Gives away a read-only borrow.")
(def f (fn [] (def a (Noisy :name "a")) (def r (peek a)) (eat r) nil))"#,
        r#"(contract slot! [mut Noisy] Ref<mut Noisy> "To change.")
(def slot! (fn [n] n))
(contract f [] nil "Gives away a changeable borrow.")
(def f (fn [] (var a (Noisy :name "a")) (def r (slot! a)) (eat r) nil))"#,
        r#"(contract peek [Noisy] Ref<Noisy> "A look at it.")
(def peek (fn [n] n))
(contract f [] nil "Binds a borrow to a name of the value type.")
(def f (fn [] (def a (Noisy :name "a")) (def b:Noisy (peek a)) nil))"#,
    ];
    for case in cases {
        rejected(&format!("{NOISY}\n{case}"), Code::UseAfterMove);
    }
}

// Two borrows of one place in one call

#[test]
fn two_ref_muts_of_one_place_cannot_go_to_one_call() {
    let cases = [
        r#"(contract swap-in! [Ref<mut i64> Ref<mut i64>] nil "Adds a to b, zeroes a.")
(def swap-in! (fn [a b] (set! b (+ b a)) (set! a 0) nil))
(contract f [] nil "One item twice.")
(def f (fn [] (var v [5]) (swap-in! (at! v 0) (at! v 0)) nil))"#,
        r#"(contract both! [Ref<mut i64> Ref<mut Vector<i64>>] nil "Empties all, writes item.")
(def both! (fn [item all] (set! all []) (set! item 9) nil))
(contract f [] nil "An item and its vector.")
(def f (fn [] (var v [1 2 3]) (both! (at! v 0) (grab! v)) nil))"#,
    ];
    for case in cases {
        rejected(&format!("{AT}\n{case}"), Code::BorrowConflict);
    }
}

#[test]
fn a_reborrow_keeps_what_its_parent_borrows() {
    rejected(
        &format!(
            r#"{AT}
(contract f [] nil "item borrows r, which borrows v.")
(def f (fn []
  (var v [1 2 3])
  (def r (grab! v))
  (def item (at! r 2))
  (set! v [])
  (set! item 9)
  nil))
(f)"#
        ),
        Code::BorrowConflict,
    );
}

// Moves across select cases, loops and branches that leave

#[test]
fn a_set_in_a_select_case_that_may_not_run_does_not_restore() {
    rejected(
        &format!(
            r#"{EAT_VECTOR}
(contract f [] usize "x is moved unless the case runs.")
(def f (fn []
  (def ch:Chan<i64> (chan 1))
  (var x [1 2 3])
  (eat-all x)
  (select [n (take! ch)] (set! x [9]) _ nil)
  (len x)))
(f)"#
        ),
        Code::UseAfterMove,
    );
}

#[test]
fn each_select_case_may_move_the_same_name() {
    let text = ran(&format!(
        r#"{EAT_VECTOR}
(contract f [] usize "Only one case runs.")
(def f (fn []
  (def ch:Chan<i64> (chan 1))
  (var x [1 2 3])
  (select [n (take! ch)] (eat-all x) _ (eat-all x))))
(println (show (f)))"#
    ));
    assert!(text.contains('3'), "{text}");
}

#[test]
fn a_set_in_a_loop_body_does_not_restore_after_the_loop() {
    rejected(
        &format!(
            r#"{EAT_VECTOR}
(contract f [] usize "The loop breaks before the set!.")
(def f (fn []
  (var x [1 2 3])
  (eat-all x)
  (loop (break) (set! x [4]))
  (len x)))
(f)"#
        ),
        Code::UseAfterMove,
    );
}

#[test]
fn a_move_in_a_branch_that_returns_does_not_count_after_it() {
    let text = ran(&format!(
        r#"{EAT_VECTOR}
(contract f [bool] usize "x moves only where f returns.")
(def f (fn [c]
  (var x [1 2 3])
  (if c (return (eat-all x)) nil)
  (len x)))
(println (show (f false)))"#
    ));
    assert!(text.contains('3'), "{text}");
}

// A read-only borrow kept inside another value, or given back in one

const FIRST_REF: &str = r#"(contract first-ref [Vector<i64>] Ref<i64> "Item 0, borrowed.")
(def first-ref (fn [v] (get v 0)))"#;

#[test]
fn a_borrow_kept_in_a_vector_or_a_closure_still_borrows() {
    let cases = [
        "(var v [1 2 3]) (def rs [(first-ref v)]) (set! v [9]) (println (show rs))",
        "(var v [1 2 3]) (def r (first-ref v)) (def f (fn [] r)) (set! v [9]) (println (show (f)))",
        // set! points r at w, so w is what it borrows now
        "(var v [1]) (var w [2]) (var r (first-ref v)) (set! r (first-ref w)) (set! w [99]) (println (show r))",
    ];
    for body in cases {
        let source = format!(
            "{FIRST_REF}\n(contract f [] nil \"Keeps a borrow.\")\n(def f (fn [] {body} nil))"
        );
        rejected(&source, Code::BorrowConflict);
    }
}

#[test]
fn a_set_that_points_a_borrow_elsewhere_frees_what_it_borrowed() {
    let text = ran(&format!(
        r#"{FIRST_REF}
(contract f [] i64 "r moves from v to w.")
(def f (fn [] (var v [1]) (var w [2]) (var r (first-ref v)) (set! r (first-ref w)) (set! v [9]) r))
(println (show (f)))"#
    ));
    assert!(text.contains('2'), "{text}");
}

#[test]
fn a_function_cannot_give_back_a_borrow_of_its_own_local_inside_a_value() {
    let cases = [
        "(contract g [] Vector<Ref<i64>> \"In a vector.\")\n(def g (fn [] (var w [1 2]) [(first-ref w)]))",
        "(contract g [] (fn [] i64) \"In a closure.\")\n(def g (fn [] (var w [3 4]) (def r (first-ref w)) (fn [] r)))",
        "(contract g [] Option<Ref<i64>> \"In an Option.\")\n(def g (fn [] (var w [5 6]) (Some (first-ref w))))",
    ];
    for case in cases {
        rejected(&format!("{FIRST_REF}\n{case}"), Code::BorrowConflict);
    }
    // one of a parameter is fine, as in Rust
    let text = ran(&format!(
        "{FIRST_REF}\n(contract g [Vector<i64>] Option<Ref<i64>> \"In an Option.\")\n(def g (fn [w] (Some (first-ref w))))\n(println (show (g [7])))"
    ));
    assert!(text.contains("(Some 7)"), "{text}");
}

// A top-level name a function names cannot be given away; top_level.rs
// has the rest of what a function may name

#[test]
fn a_call_cannot_reach_a_top_level_name_that_was_given_away() {
    rejected(
        &format!(
            r#"{EAT_VECTOR}
@static
(def x [1 2 3])
(contract f [] usize "Reads x.")
(def f (fn [] (len x)))
(eat-all x)
(f)"#
        ),
        Code::UseAfterMove,
    );
}

// A `Ref<mut>` parameter changes what it points into, as a `mut` one
// changes its argument: the name says so with a `!`

#[test]
fn a_ref_mut_parameter_needs_a_name_that_ends_in_bang() {
    rejected(
        r#"(contract poke [Ref<mut i64>] nil "Changes its argument.")"#,
        Code::MutWithoutBang,
    );
    // behind a read parameter too
    rejected(
        r#"(contract poke [i64 Ref<mut Vector<i64>>] nil "Changes its second argument.")"#,
        Code::MutWithoutBang,
    );
    // a shared borrow changes nothing, so it needs no !
    let text = ran(&format!(
        r#"{AT}
(contract peek [Ref<i64>] i64 "Reads its argument.")
(def peek (fn [r] r))
(contract poke! [Ref<mut i64>] nil "Changes its argument.")
(def poke! (fn [r] (set! r 9) nil))
(contract f! [mut Vector<i64>] nil "Pokes item 0.")
(def f! (fn [v] (poke! (at! v 0)) nil))
(var v [1 2])
(f! v)
(println (show v))"#
    ));
    assert!(text.ends_with("[9 2]"), "{text}");
}

// A read-only borrow kept by something that outlives what it points into.
// Each ran, and read a copy; with one owner per value it would dangle

#[test]
fn a_function_cannot_give_back_a_borrow_of_its_own_local_by_any_way() {
    let cases = [
        // in a dread
        r#"(contract g [] Dread<i64> "A dread that reads a borrow of a local.")
(def g (fn [] (var w [7 8 9]) (def s (first-ref w)) (dread (fn [] (+ s 0)))))"#,
        // taken out of a vector of borrows
        r#"(contract g [] Option<Ref<i64>> "A borrow of a local, out of a vector.")
(def g (fn [] (var w [7 8 9]) (def rs [(first-ref w)]) (get rs 0)))"#,
        // taken out of an Option by match, into a fn
        r#"(contract g [] (fn [] i64) "A fn that reads a borrow of a local.")
(def g (fn [] (var w [7 8 9]) (match (Some (first-ref w)) (Some r) (fn [] (+ r 0)) None (fn [] 0))))"#,
    ];
    for case in cases {
        rejected(&format!("{FIRST_REF}\n{case}"), Code::BorrowConflict);
    }
}

#[test]
fn a_block_cannot_give_out_a_borrow_of_its_own_var() {
    let cases = [
        // kept in a top-level name
        "(def d (do (var w [7 8 9]) (def s (first-ref w)) (dread (fn [] (+ s 0)))))",
        // used at once, after the block has ended
        "(println (show (resume (do (var w [7 8 9]) (def s (first-ref w)) (dread (fn [] (+ s 0)))))))",
    ];
    for case in cases {
        rejected(&format!("{FIRST_REF}\n{case}"), Code::BorrowConflict);
    }
    // a number read through the borrow before the block ends is a copy,
    // as Rust's `{ let w = vec![7]; *first_ref(&w) }` is
    let text = ran(&format!(
        "{FIRST_REF}\n(println (show (do (var w [7 8 9]) (first-ref w))))"
    ));
    assert!(text.ends_with('7'), "{text}");
}

#[test]
fn a_top_level_name_takes_no_borrow_after_it_is_made() {
    let cases = [
        // a channel a function sends a borrow of its local to
        r#"@static
(def out:Chan<Ref<i64>> (chan 1))
(contract leak [] nil "Sends a borrow of a local.")
(def leak (fn [] (var w [7 8 9]) (send! out (first-ref w)) nil))"#,
        // a vector of borrows, pushed to or set from a block whose var
        // ends, and read after
        r#"(var rs:Vector<Ref<i64>> [])
(do (var w [7 8 9]) (push! rs (first-ref w)) nil)
(println (show rs))"#,
        r#"(var rs:Vector<Ref<i64>> [])
(do (var w [7 8 9]) (set! rs [(first-ref w)]) nil)
(println (show rs))"#,
        // and from a top-level var that changes before it is read
        r#"(var v [1 2 3])
(var rs:Vector<Ref<i64>> [])
(push! rs (first-ref v))
(set! v [])
(println (show rs))"#,
    ];
    for case in cases {
        rejected(&format!("{FIRST_REF}\n{case}"), Code::BadBorrow);
    }
    // the def that makes it may hold borrows, and they are followed
    rejected(
        &format!(
            "{FIRST_REF}\n(var v [1 2 3])\n(def rs [(first-ref v)])\n(set! v [])\n(println (show rs))"
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_woven_fn_holds_no_borrow() {
    rejected(
        &format!(
            r#"{FIRST_REF}
@static
(def done:Chan<i64> (chan))
(contract go [] nil "Weaves a fn that reads a borrow of a local.")
(def go (fn [] (var w [7 8 9]) (def s (first-ref w)) (weave (fn [] (send! done (+ s 0)))) nil))"#
        ),
        Code::BadBorrow,
    );
    // a copy of the value goes with the fn instead
    let text = ran(&format!(
        r#"{FIRST_REF}
@static
(def done:Chan<i64> (chan))
(contract go [] nil "Weaves a fn that reads a copy of item 0.")
(def go (fn [] (var w [7 8 9]) (def n (+ (first-ref w) 0)) (weave (fn [] (send! done n))) nil))
(go)
(println (show (take! done)))"#
    ));
    assert!(text.ends_with('7'), "{text}");
}

// What rs keeps is r's: the contract names it, as Rust's
// `fn add<'a>(rs: &mut Vec<&'a i64>, r: &'a i64)` does.
const ADD: &str = r#"(contract add!<^a> [mut Vector<Ref<^a i64>> Ref<^a i64>] nil "Pushes r.")
(def add! (fn [rs r] (push! rs r) nil))"#;

#[test]
fn a_value_cannot_take_a_borrow_that_ends_before_it() {
    let cases = [
        // pushed or set where the value is made
        "(do (var w [7 8 9]) (push! rs (first-ref w)) nil)",
        "(do (var w [7 8 9]) (set! rs [(first-ref w)]) nil)",
        // put in by a function the value is lent to
        "(do (var w [7 8 9]) (add! rs (first-ref w)))",
    ];
    for case in cases {
        rejected(
            &format!(
                r#"{FIRST_REF}
{ADD}
(contract g [] usize "Keeps a borrow of a var that has ended.")
(def g (fn [] (var rs:Vector<Ref<i64>> []) {case} (len rs)))"#
            ),
            Code::BorrowConflict,
        );
    }
}

#[test]
fn a_fn_given_back_cannot_hold_a_borrow_of_a_parameter() {
    // its type has nowhere to say what it points into, as `Ref<^a T>` has
    rejected(
        &format!(
            r#"{FIRST_REF}
(contract reader [Vector<i64>] (fn [] i64) "A fn that reads a borrow of its parameter.")
(def reader (fn [w] (def s (first-ref w)) (fn [] (+ s 0))))"#
        ),
        Code::BadBorrow,
    );
}

#[test]
fn a_value_that_holds_borrows_is_changed_and_used_where_it_is_made() {
    let result = run(&format!(
        r#"{FIRST_REF}
{ADD}
(contract firsts [Vector<i64> Vector<i64>] usize "How many first items.")
(def firsts (fn [a b]
  (var rs:Vector<Ref<i64>> [])
  (push! rs (first-ref a))
  (push! rs (first-ref b))
  (len rs)))
(contract lent [Vector<i64>] usize "How many borrows a function it lends to put in.")
(def lent (fn [a] (var rs:Vector<Ref<i64>> []) (add! rs (first-ref a)) (len rs)))
(contract adder [Vector<i64>] (fn [i64] i64) "A fn that adds item 0, which it copied.")
(def adder (fn [w] (def n (+ (first-ref w) 0)) (fn [x] (+ x n))))
(println (show (firsts [1] [2])))
(println (show (lent [5])))
(println (show ((adder [4]) 1)))"#
    ));
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(printed_lines(&result.events), ["2", "1", "5"]);
    // a dread's fn owns what it uses, as one given to Rust's
    // thread::spawn does: a borrow of a local cannot go in
    rejected(
        &format!(
            r#"{FIRST_REF}
(contract through-dread [] i64 "Reads a borrow of a local from a dread.")
(def through-dread (fn []
  (var w [7 8 9])
  (def s (first-ref w))
  (def d (dread (fn [] (+ s 0))))
  (match (resume d) (Some n) n None 0)))"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_borrow_of_a_value_made_in_the_call_cannot_be_kept() {
    let cases = [
        // kept, and used after the vector is gone
        "(def r (first-ref [7 8 9]))\n(println (show r))",
        r#"(contract g [] Option<Ref<i64>> "A borrow of a vector made in the call.")
(def g (fn [] (Some (first-ref [7 8 9]))))"#,
    ];
    for case in cases {
        rejected(&format!("{FIRST_REF}\n{case}"), Code::BorrowConflict);
    }
    // used in the form that makes it, the value lasts long enough
    let text = ran(&format!(
        "{FIRST_REF}\n(println (show (+ (first-ref [7 8 9]) 0)))"
    ));
    assert!(text.ends_with('7'), "{text}");
}

#[test]
fn a_borrow_of_a_field_borrows_the_struct() {
    rejected(
        &format!(
            r#"{FIRST_REF}
(contract Bag (struct [items:Vector<i64>]) "Holds items.")
(contract f [] i64 "Borrows a field, then replaces the struct.")
(def f (fn []
  (var p (Bag :items [7 8 9]))
  (def r (first-ref (get p :items)))
  (set! p (Bag :items []))
  (+ r 0)))"#
        ),
        Code::BorrowConflict,
    );
}

// A `Ref<mut>` reads as a `Ref`, as Rust's `&mut T` goes where a `&T` is
// asked for

#[test]
fn a_ref_mut_goes_where_a_ref_is_asked_for() {
    let text = ran(&format!(
        r#"{AT}
(contract peek [Ref<i64>] i64 "Reads its argument.")
(def peek (fn [r] (+ r 0)))
(contract both [Ref<Vector<i64>> usize] usize "The length, and a number.")
(def both (fn [r n] (+ (len r) n)))
(var v [1 2 3])
(println (show (peek (at! v 0))))
(do (def r (at! v 1)) (println (show (peek r))) (set! r 9))
(println (show (both (grab! v) 10)))
(println (show v))"#
    ));
    assert!(text.ends_with("1\n2\n13\n[1 9 3]"), "{text}");
    // not the other way: a Ref cannot change what it points at
    rejected(
        &format!(
            r#"{FIRST_REF}
(contract poke! [Ref<mut i64>] nil "Changes its argument.")
(def poke! (fn [r] (set! r 9) nil))
(var v [1 2 3])
(poke! (first-ref v))"#
        ),
        Code::WrongArgumentType,
    );
}

// A value read through a borrow, or from one of two names, is not made in
// the call: a borrow of it borrows what it was read from

#[test]
fn a_borrow_through_a_borrow_or_a_branch_borrows_what_it_reads() {
    const INNER: &str = r#"(contract inner [Vector<Vector<i64>>] Ref<Vector<i64>> "Row 0, borrowed.")
(def inner (fn [m] (get m 0)))"#;
    let result = run(&format!(
        r#"{FIRST_REF}
{AT}
{INNER}
(contract f [] i64 "Borrows through two calls.")
(def f (fn [] (var m [[7 8 9]]) (def r (first-ref (inner m))) (+ r 0)))
(contract g [bool] i64 "Borrows from one of two names.")
(def g (fn [c] (var a [1 2]) (var b [3 4]) (def r (first-ref (if c a b))) (+ r 0)))
(contract h [] i64 "Borrows through a changeable borrow.")
(def h (fn [] (var v [5 6]) (def r (first-ref (grab! v))) (+ r 0)))
(println (show (f)))
(println (show (g false)))
(println (show (h)))"#
    ));
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(printed_lines(&result.events), ["7", "3", "5"]);
    // and what it reads cannot change while the borrow is used
    let cases = [
        (
            "m",
            "(var m [[7 8 9]]) (def r (first-ref (inner m))) (set! m []) (+ r 0)",
        ),
        (
            "a",
            "(var a [1 2]) (var b [3 4]) (def r (first-ref (if true a b))) (set! a []) (+ r 0)",
        ),
        (
            "b",
            "(var a [1 2]) (var b [3 4]) (def r (first-ref (if true a b))) (set! b []) (+ r 0)",
        ),
    ];
    for (name, body) in cases {
        let failed = failure(&format!(
            "{FIRST_REF}\n{INNER}\n(contract f [] i64 \"Changes what r reads.\")\n(def f (fn [] {body}))"
        ));
        assert_eq!(failed.headline, format!("`{name}` is borrowed"), "{body}");
    }
}
