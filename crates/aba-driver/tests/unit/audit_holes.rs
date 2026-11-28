//! Holes from the November 16 audit: each program here was accepted by the
//! checkers and then read a value that was gone, dropped one twice, or
//! changed one under a borrow. Each is refused now, or runs as it should.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, printed_lines, run};

const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Says when it is dropped.")
(impl Drop Noisy (defn drop! [n] (print "drop ") (println (get n :name)) nil))
(contract eat [own Noisy] nil "Takes a Noisy.")
(defn eat [n] nil)
(contract peek [Noisy] Ref<Noisy> "A look at it.")
(defn peek [n] n)"#;

const VECTORS: &str = r#"(contract whole [Vector<i64>] Ref<Vector<i64>> "All of it, borrowed.")
(defn whole [v] v)
(contract grab! [mut Vector<i64>] Ref<mut Vector<i64>> "All of it, to change.")
(defn grab! [v] v)
(contract eat-all [own Vector<i64>] usize "Takes a vector for good.")
(defn eat-all [v] (len v))"#;

fn rejected(source: &str, code: Code) {
    let diagnostic = failure(source);
    assert_eq!(
        crate::support::borrow_class(diagnostic.kind),
        crate::support::borrow_class(Kind::Error(code)),
        "{source}\n{}",
        run(source).text
    );
}

fn printed(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    printed_lines(&result.events)
}

// A name made in a branch of an `if` ends with the branch

#[test]
fn a_name_made_in_an_if_branch_ends_with_the_branch() {
    let cases = [
        r#"(contract f [bool] i64 "x is made in one branch only.")
(defn f [c] (if c (var x [1 2 3]) nil) (len x))"#,
        r#"(contract f [bool] i64 "x is made in the other branch only.")
(defn f [c] (if c nil (def x [1 2 3])) (len x))"#,
        r#"(contract f [bool] i64 "x is made by a when's test.")
(defn f [c] (when c (def x 1)) x)"#,
    ];
    for case in cases {
        rejected(case, Code::UnknownName);
    }
    // inside the branch the name is there, and what it holds is dropped
    // when the branch ends
    let lines = printed(&format!(
        r#"{NOISY}
(contract f [bool] nil "Makes a Noisy in a branch.")
(defn f [c] (if c (def n (Noisy :name "n")) nil) (println "after") nil)
(f true)
(f false)"#
    ));
    assert_eq!(lines, ["drop n", "after", "after"]);
}

// A match or an each on a borrow lends: nothing can be taken through it

#[test]
fn a_match_on_a_borrow_cannot_give_a_part_away() {
    let cases = [
        // a borrow a call gives
        r#"(contract slot-ref [Option<Noisy>] Ref<Option<Noisy>> "To read.")
(defn slot-ref [o] o)
(contract f [Option<Noisy>] nil "o is only lent.")
(defn f [o] (match (slot-ref o) (Some n) (eat n) None nil) nil)"#,
        // a name that holds one
        r#"(contract slot-ref [Option<Noisy>] Ref<Option<Noisy>> "To read.")
(defn slot-ref [o] o)
(contract f [] nil "r is a borrow of o.")
(defn f [] (def o (Some (Noisy :name "b"))) (def r (slot-ref o)) (match r (Some n) (eat n) None nil) nil)"#,
        // a Ref<mut>
        r#"(contract slot! [mut Option<Noisy>] Ref<mut Option<Noisy>> "To change.")
(defn slot! [o] o)
(contract f [] nil "The match is on a Ref<mut>.")
(defn f [] (var o (Some (Noisy :name "o"))) (match (slot! o) (Some n) (eat n) None (println "none")) nil)"#,
        // a struct pattern through one
        r#"(contract Pair (struct [left:Noisy right:Noisy]) "Two.")
(contract pair! [mut Pair] Ref<mut Pair> "To change.")
(defn pair! [p] p)
(contract f [] nil "A struct pattern through a Ref<mut>.")
(defn f [] (var p (Pair :left (Noisy :name "l") :right (Noisy :name "r"))) (def r (pair! p)) (match r (Pair :left a :right b) (eat a)) nil)"#,
        // a value with no drop, where the part would be a copy
        r#"(contract opt! [mut Option<Vector<i64>>] Ref<mut Option<Vector<i64>>> "To change.")
(defn opt! [o] o)
(contract f [] nil "mine would be a copy of what o holds.")
(defn f [] (var o (Some [1 2 3])) (def r (opt! o)) (var mine:Vector<i64> (match r (Some n) n None [0])) (push! mine 4) nil)"#,
        // an item lent by each
        r#"(contract Person (struct [name:str]) "Has a name.")
(contract names [Vector<Person>] Vector<str> "Every name.")
(defn names [people] (var out:Vector<str> []) (each [p people] (push! out (match p (Person :name n) n))) out)"#,
    ];
    for case in cases {
        rejected(&format!("{NOISY}\n{case}"), Code::UseAfterMove);
    }
    // read through the borrow, each part is lent and nothing is dropped
    let lines = printed(&format!(
        r#"{NOISY}
(contract slot-ref [Option<Noisy>] Ref<Option<Noisy>> "To read.")
(defn slot-ref [o] o)
(contract f [] nil "Reads a Noisy through a borrow.")
(defn f []
  (def o (Some (Noisy :name "o")))
  (match (slot-ref o) (Some n) (println (get n :name)) None nil)
  (println "after")
  nil)
(f)"#
    ));
    assert_eq!(lines, ["o", "after", "drop o"]);
}

#[test]
fn each_over_a_borrow_lends_its_items() {
    let rows = r#"(contract rows-ref [Vector<Vector<i64>>] Ref<Vector<Vector<i64>>> "To read.")
(defn rows-ref [r] r)"#;
    rejected(
        &format!(
            r#"{rows}
(contract f [] nil "Takes items out of a vector that still has them.")
(defn f [] (var rows [[1] [2]]) (var out:Vector<Vector<i64>> []) (each [x (rows-ref rows)] (push! out x)) nil)"#
        ),
        Code::UseAfterMove,
    );
    rejected(
        &format!(
            r#"{rows}
(contract f [] nil "Empties a vector under its iterator.")
(defn f [] (var rows [[1] [2]]) (var it (iter (rows-ref rows))) (set! rows []) (println (show (next! it))) nil)"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_match_on_a_block_takes_what_the_block_gives() {
    // the block gives `a` away, as Rust's `match { a }` does
    rejected(
        r#"(contract f [] nil "a went into the match.")
(defn f []
  (var a (Some [1 2 3]))
  (match (do a) (Some x) (println (show x)) None nil)
  (println (show a))
  nil)"#,
        Code::UseAfterMove,
    );
    let lines = printed(
        r#"(contract f [] nil "The block's value is the match's own.")
(defn f []
  (var a (Some [1 2 3]))
  (var b (Some [4]))
  (match (do a) (Some x) (println (show x)) None nil)
  (match (if true b (Some [5])) (Some x) (println (show x)) None nil)
  nil)
(f)"#,
    );
    assert_eq!(lines, ["[1 2 3]", "[4]"]);
}

// A function that gives back a borrow still drops what is its own

#[test]
fn a_function_that_gives_a_borrow_drops_its_own_values() {
    let lines = printed(&format!(
        r#"{NOISY}
(contract pass [own Noisy Noisy bool] Ref<Noisy> "Takes one, makes one, gives back the other.")
(defn pass [mine keep early]
  (def local (Noisy :name "local"))
  (if early (return keep) nil)
  keep)
(contract f [] nil "Calls pass twice.")
(defn f []
  (def k (Noisy :name "k"))
  (def r (pass (Noisy :name "mine-1") k false))
  (def s (pass (Noisy :name "mine-2") k true))
  (println "after pass")
  nil)
(f)
(println "end")"#
    ));
    assert_eq!(
        lines,
        [
            "drop local",
            "drop mine-1",
            "drop local",
            "drop mine-2",
            "after pass",
            "drop k",
            "end"
        ]
    );
}

// A fn kept in a top-level name still uses what it names

#[test]
fn a_name_a_kept_fn_uses_may_be_cleared() {
    // the name goes; the fn that was kept still works, as the Rust it is
    // keeps its function and the static it reads
    let cases = [
        // a fn sent on a top-level channel
        r#"(contract Thunk (alias (fn [] usize)) "A fn of nothing.")
@static
(def a [1 2 3])
(def jobs:Chan<Thunk> (chan 4))
(contract mk [] (fn [] usize) "A fn that reads a.")
(defn mk [] (fn [] (len a)))
(send! jobs (mk))
(clear mk)"#,
        // a named function pushed onto a top-level vector
        r#"(contract Thunk (alias (fn [] usize)) "A fn of nothing.")
@static
(def a [1 2 3])
(contract reads [] usize "Reads a.")
(defn reads [] (len a))
(var ks:Vector<Thunk> [])
(push! ks reads)
(clear reads)"#,
    ];
    for case in cases {
        printed(case);
    }
    // a name that holds no fn keeps nothing in use
    let lines = printed(
        r#"(contract one [] i64 "One.")
(defn one [] 1)
(var total 0)
(set! total (+ total (one)))
(clear one)
(println (show total))"#,
    );
    assert_eq!(lines, ["1"]);
}

// A value lent to change is the call's alone while the call runs

#[test]
fn a_value_lent_to_change_goes_to_no_other_argument() {
    let cases = [
        (
            r#"(contract both! [mut Vector<i64> Vector<i64>] usize "Empties a, then reads b.")
(defn both! [a b] (set! a []) (len b))
(contract f [] usize "v is lent to change and to read.")
(defn f [] (var v [1 2 3]) (both! v v))"#,
            Code::BorrowConflict,
        ),
        (
            r#"(contract borrowed! [mut Vector<i64> Ref<Vector<i64>>] usize "Empties a, then reads b.")
(defn borrowed! [a b] (set! a []) (len b))
(contract f [] usize "v is lent to change, and a borrow of it is passed.")
(defn f [] (var v [1 2 3]) (borrowed! v (whole v)))"#,
            Code::BorrowConflict,
        ),
        (
            r#"(contract run! [mut Vector<i64> (fn [] usize)] usize "Empties v, then calls k.")
(defn run! [v k] (set! v []) (k))
(contract f [] usize "v is lent to change, and a fn that reads it is passed.")
(defn f [] (var v [1 2 3]) (run! v (fn [] (len v))))"#,
            Code::BorrowConflict,
        ),
        (
            r#"(contract both! [mut Vector<i64> mut Vector<i64>] usize "Changes both.")
(defn both! [a b] (push! a 1) (push! b 2) (len a))
(contract f [] usize "v is lent to change twice.")
(defn f [] (var v [1 2 3]) (both! v v))"#,
            Code::BorrowConflict,
        ),
        (
            r#"(contract two! [mut Vector<i64> Ref<mut Vector<i64>>] nil "Changes both.")
(defn two! [a b] (push! a 1) (push! b 2) nil)
(contract f [] nil "v is lent to change, and a Ref<mut> of it is passed.")
(defn f [] (var v [1 2 3]) (two! v (grab! v)))"#,
            Code::BorrowConflict,
        ),
        (
            r#"(contract add-len! [mut Vector<i64> usize] nil "Pushes n.")
(defn add-len! [v n] (push! v (unwrap (i64 n))) nil)
(contract f [] nil "v is lent to change, and given away by a later argument.")
(defn f [] (var v [1 2 3]) (add-len! v (eat-all v)) nil)"#,
            Code::UseAfterMove,
        ),
    ];
    for (case, code) in cases {
        rejected(&format!("{VECTORS}\n{case}"), code);
    }
    // a later argument may still read it to a value of its own
    let lines = printed(
        r#"(contract add! [mut Vector<usize> usize] nil "Pushes n.")
(defn add! [v n] (push! v n) nil)
(var v:Vector<usize> [1 2])
(add! v (len v))
(println (show v))"#,
    );
    assert_eq!(lines, ["[1 2 2]"]);
}

// What a function gives back, by any way, is not a borrow of its own

#[test]
fn an_early_return_cannot_give_a_borrow_of_a_local() {
    rejected(
        &format!(
            r#"{NOISY}
(contract g [bool] Option<Ref<Noisy>> "An early return of a local's borrow.")
(defn g [c] (def w (Noisy :name "w")) (if c (return (Some (peek w))) nil) None)"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_fn_with_no_contract_cannot_give_a_borrow_of_its_own() {
    let cases = [
        // of a local it made
        "(def k (fn [] (var w [1 2 3]) (whole w))) (def r (k)) (len r)",
        // of a value that moved into a fn that ends with its block
        "(def r (do (var a [4 5 6]) (def k (fn [] (whole a))) (k))) (len r)",
        // of a value that moved into a dread that ends with its block
        "(def r (do (var b [7 8 9]) (def d (dread (fn [] (whole b)))) (resume d))) 0",
    ];
    for case in cases {
        rejected(
            &format!(
                "{VECTORS}\n(contract f [] usize \"Keeps a borrow of a value that is gone.\")\n(defn f [] {case})"
            ),
            Code::BorrowConflict,
        );
    }
    // a borrow of what the fn holds lasts as long as the fn does
    let lines = printed(&format!(
        r#"{VECTORS}
(contract f [] usize "Reads through a borrow a fn gives of what it took.")
(defn f [] (var a [4 5 6]) (def k (fn [] (whole a))) (def r (k)) (len r))
(contract g [] usize "Goes over a vector a fn captured.")
(defn g []
  (def words ["a" "bb"])
  (def count (fn [n:usize] (var total n) (each [w words] (set! total (+ total (len w)))) total))
  (+ (count 0) (len words)))
(println (show (f)))
(println (show (g)))"#
    ));
    assert_eq!(lines, ["3", "5"]);
}

#[test]
fn a_lent_value_cannot_keep_a_borrow_of_the_function_s_own() {
    let cases = [
        r#"(contract leak! [mut Vector<Ref<Vector<i64>>> Vector<i64>] Ref<Vector<i64>> "Pushes a borrow of a local onto out.")
(defn leak! [out keep] (var local [1 2 3]) (push! out (whole local)) keep)"#,
        r#"(contract leak! [mut Vector<Ref<Vector<i64>>> Vector<i64>] Option<Ref<Vector<i64>>> "The same, with an Option result.")
(defn leak! [out keep] (var local [4 5 6]) (push! out (whole local)) (Some (whole keep)))"#,
        r#"(contract leak! [mut Vector<Ref<Vector<i64>>> own Vector<i64>] nil "Pushes a borrow of a value it took.")
(defn leak! [out mine] (push! out (whole mine)) nil)"#,
    ];
    for case in cases {
        rejected(&format!("{VECTORS}\n{case}"), Code::BorrowConflict);
    }
}

#[test]
fn a_result_borrows_only_what_its_contract_names() {
    rejected(
        r#"(contract Token<^src> (struct [text:Ref<^src str> line:usize]) "One word.")
(contract wstr [str] Ref<str> "All of it.")
(defn wstr [s] s)
(contract tok [^a str str] Token<^a> "Says a, borrows b.")
(defn tok [a b] (Token :text (wstr b) :line 1))"#,
        Code::BadBorrow,
    );
    let lines = printed(
        r#"(contract Token<^src> (struct [text:Ref<^src str> line:usize]) "One word.")
(contract wstr [str] Ref<str> "All of it.")
(defn wstr [s] s)
(contract tok [^a str str] Token<^a> "Borrows a, as it says.")
(defn tok [a b] (Token :text (wstr a) :line (len b)))
(contract f [] usize "b is free while the token is used.")
(defn f [] (var x "xx") (var y "yy") (def t (tok x y)) (set! y "changed") (len (get t :text)))
(println (show (f)))"#,
    );
    assert_eq!(lines, ["2"]);
    // and the caller locks the argument the contract names
    rejected(
        r#"(contract Token<^src> (struct [text:Ref<^src str> line:usize]) "One word.")
(contract wstr [str] Ref<str> "All of it.")
(defn wstr [s] s)
(contract tok [^a str str] Token<^a> "Borrows a, as it says.")
(defn tok [a b] (Token :text (wstr a) :line (len b)))
(contract f [] usize "x changes while the token borrows it.")
(defn f [] (var x "xx") (var y "yy") (def t (tok x y)) (set! x "changed") (len (get t :text)))"#,
        Code::BorrowConflict,
    );
}

// A borrow goes nowhere it can outlast what it points into: not on a
// channel, and not in a fn that is given away for good or woven

const THUNK: &str = r#"(contract Thunk (alias (fn [] usize)) "A fn of nothing.")"#;

#[test]
fn a_channel_carries_no_borrow() {
    // as in Rust, a channel may carry a borrow within the code that has
    // what it points into
    for case in [
        "(def out:Chan<Ref<i64>> (chan 1))".to_string(),
        format!(
            "{NOISY}\n(contract f [] nil \"A channel of borrows in a function.\")\n(defn f [] (def ch:Chan<Ref<Noisy>> (chan 1)) nil)"
        ),
    ] {
        printed(&case);
    }
    // and a woven fn that takes one from it may outlive what it points
    // into, which rustc refuses
    rejected(
        r#"(contract first-ref [Vector<i64>] Ref<i64> "Item 0, borrowed.")
(defn first-ref [w] (get w 0))
(contract f [] nil "A woven fn takes borrows of a local.")
(defn f [] (var w [1 2]) (def ch:Chan<Ref<i64>> (chan 1)) (weave (fn [] (println (show (take! ch))))) (send! ch (first-ref w)) nil)"#,
        Code::BorrowConflict,
    );
    let lines = printed(&format!(
        r#"{THUNK}
@static
(def jobs:Chan<Thunk> (chan 1))
(contract f [] nil "Sends a fn that holds what it needs.")
(defn f [] (def words ["a" "b"]) (send! jobs (fn [] (len words))) nil)
(f)
(println (show ((take! jobs))))"#
    ));
    assert_eq!(lines, ["2"]);
}

// A fn given away for good may borrow for the length of the call, as
// Rust's `f: impl Fn()` may. One the function keeps past the call says
// it borrows nothing: `(fn ^static [] nil)`, Rust's `+ 'static`
#[test]
fn a_fn_given_away_to_be_kept_holds_no_borrow() {
    let spawn = r#"@static
(def done:Chan<usize> (chan 1))
(contract spawn [own (fn ^static [] nil)] nil "Weaves k.")
(defn spawn [k] (weave k) nil)"#;
    // one whose type does not say so cannot be woven: it may borrow
    rejected(
        r#"(contract spawn [own (fn [] nil)] nil "Weaves a fn that may borrow.")
(defn spawn [k] (weave k) nil)"#,
        Code::BadBorrow,
    );
    // the caller's fn borrows a local that changes and ends first
    rejected(
        &format!(
            r#"{spawn}
(contract f [] nil "Gives away a fn that borrows a local.")
(defn f [] (var w [7 8 9]) (spawn (fn [] (send! done (len w)) nil)) (set! w []) nil)"#
        ),
        Code::BadBorrow,
    );
    // one kept inside another fn is followed by the caller: what the
    // fn given back holds is what the fn given away held
    rejected(
        &format!(
            r#"{VECTORS}
(contract twice [own (fn [] usize)] (fn [] usize) "A fn that calls k twice.")
(defn twice [k] (fn [] (+ (k) (k))))
(contract g [] (fn [] usize) "A fn that reads a borrow of a local.")
(defn g [] (var w [7 8 9]) (def s (whole w)) (twice (fn [] (len s))))"#
        ),
        Code::BorrowConflict,
    );
    // a fn that is only lent cannot be woven: weave takes its fn, as
    // Rust's `thread::spawn` does, and a lent one is not this code's to
    // give
    rejected(
        r#"(contract spawn [(fn [] nil)] nil "Weaves a fn it was only lent.")
(defn spawn [k] (weave k) nil)"#,
        Code::UseAfterMove,
    );
    let lines = printed(&format!(
        r#"{spawn}
(contract f [] nil "Gives away a fn that took what it needs.")
(defn f [] (def w [7 8 9]) (spawn (fn [] (send! done (len w)) nil)) nil)
(f)
(println (show (take! done)))"#
    ));
    assert_eq!(lines, ["3"]);
}

#[test]
fn a_ref_mut_to_a_holder_of_borrows_keeps_what_a_call_puts_in() {
    rejected(
        &format!(
            r#"{NOISY}
(contract add! [Ref<mut Vector<Ref<Noisy>>> Ref<Noisy>] nil "Pushes r.")
(defn add! [rs r] (push! rs r) nil)
(contract all! [mut Vector<Ref<Noisy>>] Ref<mut Vector<Ref<Noisy>>> "The whole, to change.")
(defn all! [v] v)
(contract f [] nil "rs outlives what was pushed.")
(defn f []
  (var rs:Vector<Ref<Noisy>> [])
  (do (def w (Noisy :name "w")) (add! (all! rs) (peek w)))
  (println (show (len rs)))
  nil)"#
        ),
        Code::BorrowConflict,
    );
}

// A value that can hold a fn holds what the fn borrows

#[test]
fn a_struct_or_variant_that_holds_a_fn_holds_its_borrows() {
    let types = r#"(contract Thunk (alias (fn [] usize)) "A fn of nothing.")
(contract Job (struct [run:Thunk]) "Holds a fn.")
(contract Task (struct [d:Dread<usize>]) "Holds a dread.")
(contract Slot (variant (Full Dread<usize>) Gone) "Maybe a dread.")"#;
    let cases = [
        r#"(contract f [] usize "v changes while the fn in j borrows it.")
(defn f [] (var v [1 2 3]) (def j (Job :run (fn [] (len v)))) (set! v []) (+ ((get j :run)) (len v)))"#,
        r#"(contract mk [] Task "A task whose dread borrows a local.")
(defn mk [] (var w [7 8 9]) (def s (whole w)) (Task :d (dread (fn [] (len s)))))"#,
        r#"(contract mk [] Slot "A slot whose dread borrows a local.")
(defn mk [] (var w [7 8 9]) (def s (whole w)) (Slot/Full (dread (fn [] (len s)))))"#,
    ];
    for case in cases {
        rejected(&format!("{VECTORS}\n{types}\n{case}"), Code::BorrowConflict);
    }
}

#[test]
fn a_read_only_borrow_through_a_ref_mut_locks_it() {
    let helpers = r#"(contract slot! [mut Option<Vector<i64>>] Ref<mut Option<Vector<i64>>> "To change.")
(defn slot! [o] o)
(contract rows! [mut Vector<Vector<i64>>] Ref<mut Vector<Vector<i64>>> "To change.")
(defn rows! [r] r)"#;
    let cases = [
        "(var v [1 2 3]) (def r (grab! v)) (def x (whole r)) (set! r []) (len x)",
        "(var o (Some [1 2 3])) (def r (slot! o)) (match r (Some x) (do (set! r None) (len x)) None 0)",
        "(var rows [[1] [2]]) (def r (rows! rows)) (each [x r] (if (< (len r) 4) (push! r [7]) nil)) 0",
    ];
    for case in cases {
        rejected(
            &format!(
                "{VECTORS}\n{helpers}\n(contract f [] usize \"Changes through r what x reads.\")\n(defn f [] {case})"
            ),
            Code::BorrowConflict,
        );
    }
}

#[test]
fn a_set_that_may_not_run_keeps_what_the_name_borrowed() {
    let cases = [
        "(if c (set! r (whole w)) nil)",
        "(while c (set! r (whole w)) (break))",
        "(match (if c 1 0) 1 (set! r (whole w)) _ nil)",
    ];
    for case in cases {
        rejected(
            &format!(
                "{VECTORS}\n(contract f [bool] usize \"r may still point into v.\")\n(defn f [c] (var v [1]) (var w [2]) (var r (whole v)) {case} (set! v [9]) (len r))"
            ),
            Code::BorrowConflict,
        );
    }
}

#[test]
fn a_vector_cannot_change_while_it_is_gone_over() {
    let cases = [
        "(var xs [1 2 3]) (each [x xs] (push! xs x)) (len xs)",
        "(var xs:Vector<usize> [1 2 3]) (var it (iter xs)) (set! xs []) (match (next! it) (Some x) x None 0)",
        "(var s \"abc\") (var n 0) (each [c s] (push! s 'x') (set! n (+ n 1))) n",
    ];
    for case in cases {
        rejected(
            &format!(
                "(contract f [] usize \"Changes what an each goes over.\")\n(defn f [] {case})"
            ),
            Code::BorrowConflict,
        );
    }
    // one made for the each is its own, so another can change in the loop
    let lines = printed(
        r#"(contract f [] Vector<i64> "Goes over a copy while it changes the vector.")
(defn f [] (var xs [1 2 3]) (each [x (clone xs)] (push! xs (* x 10))) xs)
(println (show (f)))"#,
    );
    assert_eq!(lines, ["[1 2 3 10 20 30]"]);
}
