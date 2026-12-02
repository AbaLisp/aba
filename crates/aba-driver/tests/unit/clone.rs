//! A value that is not `Copy` has one owner: it moves or it is lent, and
//! it is copied only where the code asks, with `clone`, as in Rust.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, printed_lines, run};

const EAT: &str = r#"(contract eat-all [own Vector<i64>] usize "Takes a vector for good.")
(def eat-all (fn [w] (len w)))"#;

const WHOLE: &str = r#"(contract whole [Vector<i64>] Ref<Vector<i64>> "All of a vector, borrowed.")
(def whole (fn [v] v))"#;

fn rejected(source: &str, code: Code) {
    let diagnostic = failure(source);
    assert_eq!(
        diagnostic.kind,
        Kind::Error(code),
        "{source}\n{}",
        run(source).text
    );
}

fn printed(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    printed_lines(&result.events)
}

// What looked like a move and made a copy

#[test]
fn a_lent_parameter_cannot_be_given_away() {
    let cases = [
        // a read parameter, given back
        r#"(contract keep [Vector<i64>] Vector<i64> "Gives back what it was lent.")
(def keep (fn [v] v))"#,
        // bound to a name of its own
        r#"(contract keep [Vector<i64>] usize "Takes what it was lent.")
(def keep (fn [v] (def mine v) (len mine)))"#,
        // put inside another value
        r#"(contract keep [Vector<i64>] Vector<Vector<i64>> "Wraps what it was lent.")
(def keep (fn [v] [v]))"#,
        // passed on to a function that takes it for good
        r#"(contract keep [Vector<i64>] usize "Hands on what it was lent.")
(def keep (fn [v] (eat-all v)))"#,
        // a mut parameter is lent too
        r#"(contract keep! [mut Vector<i64>] usize "Hands on what it was lent to change.")
(def keep! (fn [v] (eat-all v)))"#,
        // and so is a text
        r#"(contract keep [str] str "Gives back the text it was lent.")
(def keep (fn [s] s))"#,
    ];
    for case in cases {
        rejected(&format!("{EAT}\n{case}"), Code::UseAfterMove);
    }
}

#[test]
fn a_value_cannot_be_given_away_through_a_borrow() {
    let cases = [
        r#"(contract take [Vector<i64>] usize "Takes what a borrow points at.")
(def take (fn [v] (def r (whole v)) (eat-all r)))"#,
        r#"(contract take [Vector<i64>] Vector<i64> "Gives back what a borrow points at.")
(def take (fn [v] (whole v)))"#,
        r#"(contract take [] usize "Binds what a borrow points at.")
(def take (fn [] (var v [1 2 3]) (def r (whole v)) (def mine:Vector<i64> r) (len mine)))"#,
    ];
    for case in cases {
        rejected(&format!("{EAT}\n{WHOLE}\n{case}"), Code::UseAfterMove);
    }
}

#[test]
fn an_own_parameter_is_given_away_and_a_lent_one_is_read() {
    let lines = printed(&format!(
        r#"{EAT}
{WHOLE}
(contract keep [own Vector<i64>] Vector<i64> "Gives back what it took.")
(def keep (fn [v] v))
(contract count [Vector<i64>] usize "Reads what it was lent, twice.")
(def count (fn [v] (+ (len v) (len (whole v)))))
(def x [1 2 3])
(println (show (count x)))
(def y (keep x))
(println (show (eat-all y)))"#
    ));
    assert_eq!(lines, ["6", "3"]);
}

// `clone` is how a copy is asked for

#[test]
fn clone_gives_a_copy_with_an_owner_of_its_own() {
    let lines = printed(&format!(
        r#"{EAT}
{WHOLE}
(contract keep [Vector<i64>] Vector<i64> "A copy of what it was lent.")
(def keep (fn [v] (clone v)))
(contract twice! [mut Vector<i64>] usize "Hands on a copy, and keeps the vector.")
(def twice! (fn [v] (eat-all (clone v))))
(contract through [Vector<i64>] Vector<i64> "A copy of what a borrow points at.")
(def through (fn [v] (clone (whole v))))
(var x [1 2 3])
(def y (keep x))
(push! x 4)
(println (show y))
(println (show x))
(println (show (twice! x)))
(println (show x))
(var z (through x))
(push! z 5)
(println (show z))
(println (show x))"#
    ));
    assert_eq!(
        lines,
        [
            "[1 2 3]",
            "[1 2 3 4]",
            "4",
            "[1 2 3 4]",
            "[1 2 3 4 5]",
            "[1 2 3 4]"
        ]
    );
}

#[test]
fn clone_copies_a_value_of_any_shape() {
    let lines = printed(
        r#"(contract Bag (struct [name:str items:Vector<i64>]) "A name and its items.")
(contract Shape (variant (Circle f64) (Named str) Empty) "One of three.")
(var name "ada")
(var n (clone name))
(push! n '!')
(println (show [name n]))
(var bag (Bag :name "b" :items [1 2]))
(var other (clone bag))
(put! other :name "o")
(println (show bag))
(println (show other))
(var rows [[1] [2 3]])
(var more (clone rows))
(push! more [4])
(println (show [(len rows) (len more)]))
(def maybe (Some [7 8]))
(def also (clone maybe))
(println (show [maybe also]))
(def shape (Shape/Named "s"))
(def same (clone shape))
(println (show [shape same]))
(println (show (clone 5)))"#,
    );
    assert_eq!(
        lines,
        [
            r#"["ada" "ada!"]"#,
            r#"(Bag :name "b" :items [1 2])"#,
            r#"(Bag :name "o" :items [1 2])"#,
            "[2 3]",
            "[(Some [7 8]) (Some [7 8])]",
            r#"[(Shape/Named "s") (Shape/Named "s")]"#,
            "5",
        ]
    );
}

#[test]
fn clone_takes_one_value_and_none_with_a_drop() {
    rejected(
        r#"(contract Noisy (struct [name:str]) "Says when it is dropped.")
(impl Drop Noisy (def drop! (fn [n] (println (get n :name)) nil)))
(def n (Noisy :name "n"))
(def m (clone n))"#,
        Code::UseAfterMove,
    );
    rejected("(clone)", Code::WrongArgumentCount);
    rejected("(clone [1] [2])", Code::WrongArgumentCount);
}

#[test]
fn a_copy_type_is_copied_without_asking() {
    let lines = printed(
        r#"@(derive Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract same [Point] Point "Gives back the point it was lent.")
(def same (fn [p] p))
(contract twice [i64] i64 "Gives back the number it was lent, doubled.")
(def twice (fn [n] (def m n) (+ m n)))
(def p (Point :x 1 :y 2))
(println (show (same p)))
(println (show (twice 4)))"#,
    );
    assert_eq!(lines, ["(Point :x 1 :y 2)", "8"]);
}

// A fn type says what its fn takes for good, as a contract does

const WITH: &str = r#"(contract with [own Vector<i64> i64] Vector<i64> "The vector with one more.")
(def with (fn [w n] (var out w) (push! out n) out))"#;

#[test]
fn a_fn_type_says_own() {
    let lines = printed(&format!(
        r#"(import aba/vector)
{WITH}
(contract grown [Vector<i64> (fn [own Vector<i64> i64] Vector<i64>)] Vector<i64>
  "Every item put through f, onto a vector f takes and gives back.")
(def grown (fn [items f]
  (var out:Vector<i64> [])
  (each [x items] (set! out (f out x)))
  out))
(println (show (grown [1 2 3] (fn [acc x] (with acc (* x 2))))))
(println (show (grown [4 5] with)))
(println (show (vector/fold [1 2 3] [0] (fn [acc:Vector<i64> x:i64] (with acc x)))))
(doc grown)"#
    ));
    assert_eq!(lines[..3], ["[2 4 6]", "[4 5]", "[0 1 2 3]"]);
    let shown = run(&format!(
        "{WITH}\n(contract grown [Vector<i64> (fn [own Vector<i64> i64] Vector<i64>)] Vector<i64> \"G.\")"
    ));
    assert!(
        shown
            .text
            .contains("(fn [own Vector<i64> i64] Vector<i64>)"),
        "{}",
        shown.text
    );
}

#[test]
fn a_fn_fits_a_fn_type_when_it_takes_the_same() {
    // for a Copy type, taking and reading are one thing
    let lines = printed(
        r#"(import aba/vector)
(contract add [i64 i64] i64 "The sum.")
(def add (fn [a b] (+ a b)))
(println (show (vector/fold [1 2 3] 0 add)))"#,
    );
    assert_eq!(lines, ["6"]);
    // a fn that only reads a vector is not one that takes it, nor the
    // other way
    let cases = [
        r#"(contract longer [Vector<i64> i64] Vector<i64> "Reads w.")
(def longer (fn [w n] [n]))
(contract use-it [(fn [own Vector<i64> i64] Vector<i64>)] nil "Calls f.")
(def use-it (fn [f] nil))
(use-it longer)"#,
        r#"(contract eat [own Vector<i64> i64] Vector<i64> "Takes w.")
(def eat (fn [w n] w))
(contract use-it [(fn [Vector<i64> i64] Vector<i64>)] nil "Calls f.")
(def use-it (fn [f] nil))
(use-it eat)"#,
    ];
    for case in cases {
        rejected(case, Code::WrongArgumentType);
    }
}

#[test]
fn a_fn_type_says_mut_for_a_parameter_it_changes() {
    // as Rust's `impl Fn(&mut T)`: the fn is lent the value to change
    let lines = printed(
        r#"(contract for-each!<T> [mut Vector<T> (fn [mut T] nil)] nil "Calls f with each item.")
(def for-each! (fn [items f] (each! [x items] (f x))))
(contract Fix (alias (fn [mut str] nil)) "Changes a text.")
(contract f [] nil "Changes through fns.")
(def f (fn []
  (var nums [1 2 3])
  (for-each! nums (fn [n:i64] (set! n (* n 2)) nil))
  (println (show nums))
  (var t "a")
  (def fix!:Fix (fn [s] (push! s "!")))
  (fix! t)
  (fix! t)
  (println t)))
(f)"#,
    );
    assert_eq!(lines, ["[2 4 6]", "a!!"]);
    let types = r#"(contract Fix (alias (fn [mut str] nil)) "Changes a text.")
(contract Both (alias (fn [mut Vector<usize> Vector<usize>] nil)) "Changes one, reads one.")
(contract reads [str] nil "Reads.")
(def reads (fn [s] nil))
(contract f [] nil "F.")
"#;
    let cases = [
        // a name made with def cannot be lent to change
        (
            r#"(def f (fn [] (def t "a") (def fix!:Fix (fn [s] (push! s "!"))) (fix! t)))"#,
            Code::MutArgumentNotVar,
        ),
        // a fn that only reads is not one that changes
        (
            "(def f (fn [] (def fix!:Fix reads) nil))",
            Code::TypeMismatch,
        ),
        // lent to change, a value is no other argument of the call
        (
            "(def f (fn [] (var v:Vector<usize> [1]) (def both!:Both (fn [a b] (push! a (len b)))) (both! v v)))",
            Code::BorrowConflict,
        ),
        // a fn that changes a name it captured holds it while it is used
        (
            r#"(def f (fn [] (var t "a") (def fix!:Fix (fn [s] (push! t "?") (push! s "!"))) (fix! t)))"#,
            Code::BorrowConflict,
        ),
    ];
    for (case, code) in cases {
        rejected(&format!("{types}{case}"), code);
    }
    // nor can a value the function was only lent to read be lent to change
    rejected(
        r#"(contract g [(fn [mut str] nil) str] nil "Calls it.")
(def g (fn [fix t] (fix t)))"#,
        Code::MutArgumentNotVar,
    );
}

// An item read out of a vector is lent, as Rust's `v.get(i)` and
// `for x in &v` lend it. An item that is `Copy` is copied, as before

#[test]
fn get_lends_an_item_that_is_not_copy() {
    let lines = printed(
        r#"(contract f [] nil "Reads items where they are, then changes the vector.")
(def f (fn []
  (var names ["ada" "bo"])
  (match (get names 0) (Some n) (println n) None nil)
  (def first (get names 0))
  (println (show first))
  (def mine (match (get names 1) (Some n) (clone n) None ""))
  (push! names "cy")
  (println (show [(len mine) (len names)]))
  nil))
(f)"#,
    );
    assert_eq!(lines, ["ada", r#"(Some "ada")"#, "[2 3]"]);
    // the item is the vector's: it cannot be taken, and the vector cannot
    // change while the item is in use
    rejected(
        r#"(var names ["ada" "bo"])
(def mine:str (match (get names 1) (Some n) n None ""))"#,
        Code::UseAfterMove,
    );
    rejected(
        r#"(contract f [] usize "Changes a vector an item of it is lent from.")
(def f (fn [] (var names ["ada" "bo"]) (def first (get names 0)) (push! names "cy") (len (show first))))"#,
        Code::BorrowConflict,
    );
}

#[test]
fn each_lends_each_item_that_is_not_copy() {
    let lines = printed(
        r#"(def names ["ada" "bo"])
(var sizes:Vector<usize> [])
(var copies:Vector<str> [])
(each [n names] (push! sizes (len n)) (push! copies (clone n)))
(println (show [sizes]))
(println (show copies))
(println (show names))"#,
    );
    assert_eq!(lines, ["[[3 2]]", r#"["ada" "bo"]"#, r#"["ada" "bo"]"#]);
    rejected(
        r#"(def names ["ada" "bo"])
(var copies:Vector<str> [])
(each [n names] (push! copies n))"#,
        Code::UseAfterMove,
    );
    rejected(
        r#"(contract f [] nil "Changes a vector while going over it.")
(def f (fn [] (var names ["ada" "bo"]) (each [n names] (push! names "cy")) nil))"#,
        Code::BorrowConflict,
    );
}

#[test]
fn an_item_that_is_copy_is_copied_out() {
    let lines = printed(
        r#"(var xs [1 2 3])
(def first (get xs 0))
(push! xs 4)
(var out:Vector<i64> [])
(each [x xs] (push! out (* x 2)))
(println (show [first]))
(println (show out))"#,
    );
    assert_eq!(lines, ["[(Some 1)]", "[2 4 6 8]"]);
}

#[test]
fn a_generic_function_lends_items_of_any_type() {
    let lines = printed(
        r#"(contract last<T> [Vector<T>] Option<Ref<T>> "The last item, lent.")
(def last (fn [v] (get v (- (len v) 1))))
(def names ["ada" "bo"])
(println (show (last names)))
(def n:Option<i64> (last [1 2 3]))
(println (show n))"#,
    );
    assert_eq!(lines, [r#"(Some "bo")"#, "(Some 3)"]);
}

#[test]
fn iter_owns_a_value_made_for_it() {
    // nothing else has the vector, so its items are the loop's to keep
    let lines = printed(
        r#"(contract make [] Vector<str> "Two texts.")
(def make (fn [] ["ada" "bo"]))
(var out:Vector<str> [])
(each [w (make)] (push! out w))
(println (show out))"#,
    );
    assert_eq!(lines, [r#"["ada" "bo"]"#]);
}

// A field is read where it is. Given away, it would be a copy

const BAG: &str = r#"(contract Bag (struct [name:str items:Vector<i64>]) "A name and its items.")"#;

#[test]
fn a_field_is_given_away_as_rust_moves_part_of_a_struct() {
    let given = |case: &str| {
        format!(
            "{EAT}\n{BAG}\n(contract f [] nil \"Gives a field away.\")\n(def f (fn [] (var b (Bag :name \"b\" :items [1 2])) {case} nil))"
        )
    };
    // out of a name that owns its value, as Rust's `let mine = b.items;`
    for case in [
        "(def mine (get b :items))",
        "(def both [(get b :name)])",
        "(def n (eat-all (get b :items)))",
    ] {
        printed(&given(case));
    }
    // the rest is still there; the whole is not
    let rest = given("(def mine (get b :items)) (println (get b :name))");
    let rest = printed(&format!("{rest}\n(f)"));
    assert_eq!(rest, ["b"]);
    rejected(
        &given("(def mine (get b :items)) (println (show b))"),
        Code::UseAfterMove,
    );
    // not out of a value that is only lent
    rejected(
        &format!(
            "{BAG}\n(contract name-of [Bag] str \"Its name.\")\n(def name-of (fn [b] (get b :name)))"
        ),
        Code::UseAfterMove,
    );
}

#[test]
fn a_field_is_read_cloned_or_taken_out() {
    let lines = printed(&format!(
        r#"{EAT}
{BAG}
(contract f [] nil "Reads, copies and takes fields.")
(def f (fn []
  (var b (Bag :name "b" :items [1 2]))
  (println (show (len (get b :items))))
  (println (get b :name))
  (def copy (clone (get b :items)))
  (def taken (replace! b :items []))
  (println (show [(eat-all copy) (eat-all taken) (len (get b :items))]))
  nil))
(f)"#
    ));
    assert_eq!(lines, ["2", "b", "[2 2 0]"]);
}

// A match reads the value it takes apart, and its names are lent the
// parts. When an arm gives a part away, the match takes the value

#[test]
fn a_match_that_only_reads_leaves_the_value_where_it_is() {
    let lines = printed(
        r#"(contract size [Option<Vector<i64>>] usize "How many items, if any.")
(def size (fn [o] (match o (Some v) (len v) None 0)))
(contract f [] nil "Reads a local through a match, twice.")
(def f (fn []
  (var opt (Some [1 2 3]))
  (println (show (match opt (Some v) (len v) None 0)))
  (println (show (size opt)))
  (println (show opt))
  nil))
(f)"#,
    );
    assert_eq!(lines, ["3", "3", "(Some [1 2 3])"]);
}

#[test]
fn a_match_whose_arm_gives_a_part_away_takes_the_value() {
    let lines = printed(
        r#"(contract unwrap-or [own Option<Vector<i64>> own Vector<i64>] Vector<i64> "What it holds, or the other.")
(def unwrap-or (fn [o other] (match o (Some v) v None other)))
(contract f [] nil "Takes a local apart.")
(def f (fn []
  (def opt (Some [1 2 3]))
  (def v (match opt (Some v) v None []))
  (println (show v))
  (println (show (unwrap-or (Some [4]) [])))
  nil))
(f)"#,
    );
    assert_eq!(lines, ["[1 2 3]", "[4]"]);
    // the value has gone into the arm
    rejected(
        r#"(contract f [] nil "Uses a value a match took.")
(def f (fn []
  (def opt (Some [1 2 3]))
  (def v (match opt (Some v) v None []))
  (println (show opt))
  nil))"#,
        Code::UseAfterMove,
    );
    // a value that is only lent cannot be taken
    rejected(
        r#"(contract take [Option<Vector<i64>>] Vector<i64> "Takes what it was lent.")
(def take (fn [o] (match o (Some v) v None [])))"#,
        Code::UseAfterMove,
    );
}

#[test]
fn a_value_cannot_change_while_a_match_lends_a_part_of_it() {
    rejected(
        r#"(contract f [] usize "Empties a value while a part of it is lent.")
(def f (fn []
  (var opt (Some [1 2 3]))
  (match opt (Some v) (do (set! opt None) (len v)) None 0)))"#,
        Code::BorrowConflict,
    );
    // once the part is no longer used, the value is free
    let lines = printed(
        r#"(contract f [] usize "Empties a value after reading a part of it.")
(def f (fn []
  (var opt (Some [1 2 3]))
  (match opt (Some v) (do (def n (len v)) (set! opt None) n) None 0)))
(println (show (f)))"#,
    );
    assert_eq!(lines, ["3"]);
}

// A fn borrows what it captures. A name that is not used again moves
// into the fn, which can then leave

#[test]
fn a_fn_borrows_a_name_that_is_used_again() {
    let lines = printed(
        r#"(contract f [] nil "Makes a fn that reads a local, and reads the local too.")
(def f (fn []
  (var words ["ada" "bo"])
  (def k (fn [] (len words)))
  (println (show [(k) (len words)]))
  (push! words "cy")
  (println (show (len words)))
  nil))
(f)"#,
    );
    assert_eq!(lines, ["[2 2]", "3"]);
    // while the fn is in use, what it borrows cannot change
    rejected(
        r#"(contract f [] usize "Changes what a fn in use borrows.")
(def f (fn []
  (var words ["ada" "bo"])
  (def k (fn [] (len words)))
  (push! words "cy")
  (k)))"#,
        Code::BorrowConflict,
    );
    // and such a fn cannot outlive the name
    rejected(
        r#"(contract f [] (fn [] usize) "Gives back a fn that borrows a local.")
(def f (fn []
  (def words ["ada" "bo"])
  (def k (fn [] (len words)))
  (println (show (len words)))
  k))"#,
        Code::BorrowConflict,
    );
}

#[test]
fn a_fn_takes_a_name_that_is_not_used_again() {
    let lines = printed(
        r#"(contract counter [own Vector<str>] (fn [] usize) "A fn that counts the words it took.")
(def counter (fn [words] (fn [] (len words))))
(contract f [] (fn [usize] usize) "A fn that adds the size of a local it took.")
(def f (fn []
  (def words ["ada" "bo"])
  (fn [n] (+ n (len words)))))
(println (show ((counter ["a" "b" "c"]))))
(println (show ((f) 10)))"#,
    );
    assert_eq!(lines, ["3", "12"]);
    // a fn made each round of a loop cannot take a name from outside it
    rejected(
        r#"(contract Count (alias (fn [] usize)) "A fn that counts.")
(contract f [] Count "Makes a fn each round from one local.")
(def f (fn []
  (def words ["ada" "bo"])
  (var k:Count (fn [] 0))
  (for [i 0 2] (set! k (fn [] (len words))))
  k))"#,
        Code::BorrowConflict,
    );
}

#[test]
fn a_fn_keeps_what_it_captured() {
    rejected(
        r#"(contract f [] Vector<str> "Calls a fn that gives away what it captured.")
(def f (fn [] (def words ["ada" "bo"]) ((fn [] words))))"#,
        // rustc's verdict: the fn can run only once, and was not made so
        Code::BadBorrow,
    );
    let lines = printed(
        r#"(contract f [] Vector<str> "Calls a fn that gives a copy of what it captured.")
(def f (fn [] (def words ["ada" "bo"]) ((fn [] (clone words)))))
(println (show (f)))"#,
    );
    assert_eq!(lines, [r#"["ada" "bo"]"#]);
}

// `clone` of something lent gives the thing itself, owned: what was a
// `Ref` inside it is a value in the copy, as Rust's `.cloned()` gives

#[test]
fn clone_of_what_was_lent_is_owned() {
    let lines = printed(
        r#"(import aba/vector)
(contract f [] nil "Keeps a copy of a lent item while its vector changes.")
(def f (fn []
  (var words ["ada" "bo"])
  (def last (clone (vector/last words)))
  (def first (clone (get words 0)))
  (push! words "cy")
  (println (show [last first]))
  (def kept:Option<str> (clone (vector/last words)))
  (println (show kept))
  nil))
(f)
(clone (get ["x"] 0))"#,
    );
    assert_eq!(lines, [r#"[(Some "bo") (Some "ada")]"#, r#"(Some "cy")"#]);
    let shown = run(r#"(clone (get ["x"] 0))"#);
    assert_eq!(shown.text, r#"(Some "x"):Option<str>"#);
}
