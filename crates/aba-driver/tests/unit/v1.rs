//! v1: everything in the syntax notes, on a resolved tree-walker.

use std::time::{Duration, Instant};

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::{Outcome, with_big_stack};

use crate::support::{failure, run};

/// The last line a source printed, after checking it ran.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(
        result.outcome,
        Outcome::Ran,
        "source: {source}\n{}",
        result.text
    );
    result.text.lines().last().unwrap_or("").to_string()
}

fn assert_values(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        assert_eq!(last(source), *expected, "source: {source}");
    }
}

fn assert_codes(cases: &[(&str, Code)]) {
    for (source, code) in cases {
        let error = failure(source);
        assert_eq!(
            error.kind,
            Kind::Error(*code),
            "source: {source}\n{error:?}"
        );
    }
}

#[test]
fn the_outcome_session_prints_four_and_a_half() {
    let source = r#"(contract Point (struct [x:f64 y:f64]) "A point.")
(contract shift! [mut Point f64] nil "Move a point right.")
(defn shift! [p dx] (put! p :x (+ (get p :x) dx)))

(var p (Point :x 0.0 :y 0.0))
(var i 0)
(while (< i 3)
  (shift! p 1.5)
  (set! i (+ i 1)))
(match (get [p] 0)
  (Some q) (get q :x)
  None     0.0)"#;
    assert_eq!(last(source), "4.5:f64");
}

#[test]
fn ten_thousand_nested_calls_run_quickly() {
    // the calls take microseconds compiled; most of the budget is
    // starting the built program, which runs the entries before it again
    const BUDGET: Duration = Duration::from_millis(50);
    const TRIES: usize = 10;
    let best = with_big_stack(|| {
        let mut session = crate::support::session();
        let setup = r#"(contract down [i64] i64 "Count down to zero.")
(defn down [n] (if (== n 0) 0 (down (- n 1))))"#;
        session.run(setup, &mut |_| {});
        (0..TRIES)
            .map(|_| {
                let start = Instant::now();
                let outcome = session.run("(down 9999)", &mut |_| {});
                assert_eq!(outcome, Outcome::Ran);
                start.elapsed()
            })
            .min()
            .unwrap()
    });
    assert!(best < BUDGET, "10,000 calls took {best:?}");
}

#[test]
fn contracts_have_no_arrow() {
    assert_codes(&[("(contract double [i64] -> i64 \"D.\")", Code::BadForm)]);
}

#[test]
fn base_types_and_their_literals() {
    assert_values(&[
        ("'a'", "'a':char"),
        ("'\\n'", "'\\n':char"),
        ("(def x:u64 42)", "x:u64"),
        ("(def x:u64 1) (+ x 1)", "2:u64"),
        ("(def x:u64 18446744073709551615)", "x:u64"),
        ("(do nil)", ""),
        ("(u64 5)", "(Ok 5):Result<u64 str>"),
        (
            "(u64 -1)",
            "(Err \"-1 does not fit in u64\"):Result<u64 str>",
        ),
        ("(f64 3)", "(Ok 3.0):Result<f64 str>"),
        ("(i64 2.0)", "(Ok 2):Result<i64 str>"),
    ]);
    assert_codes(&[
        ("(def x:u64 -1)", Code::LiteralOutOfRange),
        ("(def a 1) (def b:u64 2) (+ a b)", Code::WrongArgumentType),
        ("(if nil 1 2)", Code::TypeMismatch),
    ]);
}

#[test]
fn operators_work_on_one_type_and_and_or_stop_early() {
    assert_values(&[
        ("(% 7 3)", "1:i64"),
        ("(!= 1 2)", "true:bool"),
        ("(<= 2 2)", "true:bool"),
        ("(>= 1 2)", "false:bool"),
        ("(not true)", "false:bool"),
        ("(and true false)", "false:bool"),
        ("(or false true)", "true:bool"),
        ("(or true (panic \"never runs\"))", "true:bool"),
        ("(and false (panic \"never runs\"))", "false:bool"),
        // the remainder of floats, as Rust's `%`
        ("(% 7.0 2.0)", "1.0:f64"),
        ("(< 'a' 'b')", "true:bool"),
        ("(== \"a\" \"a\")", "true:bool"),
    ]);
    assert_codes(&[
        ("(= 1 1)", Code::UnknownName),
        ("(% 7 2.0)", Code::WrongArgumentType),
        // text compares, as Rust's String does; a vector does not
        ("(< [1] [2])", Code::MissingTrait),
    ]);
}

#[test]
fn do_when_and_unless_group_and_choose() {
    assert_values(&[
        ("(do 1 2 3)", "3:i64"),
        ("(when true (println \"yes\"))", "yes"),
        ("(unless false (println \"no\"))", "no"),
        ("(do (def n 2) (* n n))", "4:i64"),
    ]);
}

#[test]
fn loops_repeat_and_break_and_continue_steer_them() {
    assert_values(&[
        (
            "(var s 0) (var i 0) (while (< i 5) (set! s (+ s i)) (set! i (+ i 1))) s",
            "10:i64",
        ),
        (
            "(var i 0) (while true (when (== i 3) (break)) (set! i (+ i 1))) i",
            "3:i64",
        ),
        ("(var s 0) (for [i 0 5] (set! s (+ s i))) s", "10:i64"),
        (
            "(var s 0) (for [i 0 5] (when (== (% i 2) 0) (continue)) (set! s (+ s i))) s",
            "4:i64",
        ),
        ("(var s 0) (each [x [1 2 3]] (set! s (+ s x))) s", "6:i64"),
    ]);
    assert_codes(&[("(break)", Code::OutsideLoop)]);
}

#[test]
fn return_leaves_a_function_early() {
    let source = r#"(contract first-even [Vector<i64>] i64 "The first even item, or -1.")
(defn first-even [items]
  (each [x items] (when (== (% x 2) 0) (return x)))
  -1)
(first-even [1 3 4 5])"#;
    assert_eq!(last(source), "4:i64");
    assert_codes(&[(
        "(contract f [i64] i64 \"F.\") (defn f [n] (return n))",
        Code::ReturnAtEnd,
    )]);
}

#[test]
fn match_opens_options_results_and_values() {
    let divide = r#"(contract safe-div [i64 i64] Result<i64 str> "Divide, or fail on 0.")
(defn safe-div [n d] (if (== d 0) (Err "divide by zero") (Ok (/ n d))))"#;
    assert_values(&[
        ("(match (get [1 2] 5) (Some x) x None 0)", "0:i64"),
        ("(match (get [1 2] 1) (Some x) x None 0)", "2:i64"),
        ("(match true true 1 false 0)", "1:i64"),
        ("(match 3 1 \"one\" _ \"other\")", "\"other\":str"),
        (
            &format!("{divide}\n(match (safe-div 10 0) (Ok n) n (Err e) -1)"),
            "-1:i64",
        ),
        (
            &format!("{divide}\n(safe-div 10 2)"),
            "(Ok 5):Result<i64 str>",
        ),
    ]);
    assert_codes(&[
        ("(match (get [1] 0) (Some x) x)", Code::MatchNotExhaustive),
        ("(match 3 1 \"one\")", Code::MatchNotExhaustive),
        (
            "(match (get [1] 0) (Some x) x None \"no\")",
            Code::TypeMismatch,
        ),
    ]);
}

#[test]
fn arrays_vectors_and_their_operations() {
    assert_values(&[
        (
            "(def pos:Array<f64 3> [1.0 2.0 3.0]) pos",
            "[1.0 2.0 3.0]:Array<f64 3>",
        ),
        ("(var v [1 2]) (pop! v)", "(Some 2):Option<i64>"),
        ("(var v [1 2]) (put! v 0 9) v", "[9 2]:Vector<i64>"),
        ("(Some 1)", "(Some 1):Option<i64>"),
        ("(def x:Option<i64> None) x", "None:Option<i64>"),
    ]);
    assert_codes(&[
        ("(def pos:Array<f64 3> [1.0 2.0])", Code::TypeMismatch),
        (
            "(var pos:Array<f64 2> [1.0 2.0]) (push! pos 3.0)",
            Code::WrongArgumentType,
        ),
    ]);
    let panic = failure("(var v [1 2]) (put! v 5 9)");
    assert_eq!(panic.kind, Kind::Panic);
    assert_eq!(panic.headline, "index 5 is out of range: the len is 2");
}

#[test]
fn structs_live_in_their_contracts() {
    let point = r#"(contract Point (struct [x:f64 y:f64]) "A point.")"#;
    assert_values(&[
        (point, "(contract Point (struct [x:f64 y:f64]))"),
        (
            &format!("{point}\n(Point :x 1.0 :y 2.0)"),
            "(Point :x 1.0 :y 2.0):Point",
        ),
        (
            &format!("{point}\n(get (Point :y 2.0 :x 1.0) :y)"),
            "2.0:f64",
        ),
        (
            &format!("{point}\n(var p (Point :x 1.0 :y 2.0)) (put! p :x 5.0) (get p :x)"),
            "5.0:f64",
        ),
    ]);
    assert_codes(&[
        (
            &format!("{point}\n(get (Point :x 1.0 :y 2.0) :z)"),
            Code::UnknownField,
        ),
        (&format!("{point}\n(Point :x 1.0)"), Code::BadForm),
        (
            &format!("{point}\n(def p (Point :x 1.0 :y 2.0)) (put! p :x 5.0)"),
            Code::MutArgumentNotVar,
        ),
    ]);
}

#[test]
fn copy_makes_a_struct_copy_and_own_moves_everything_else() {
    let eat = r#"(contract eat [own Vector<i64>] usize "Use up a vector.")
(defn eat [v] (len v))"#;
    assert_values(&[
        (
            "@(derive Copy) (contract P (struct [x:f64]) \"P.\") (var a (P :x 1.0)) (def b a) (get a :x)",
            "1.0:f64",
        ),
        (
            "(contract keep [own i64] i64 \"K.\") (defn keep [n] n) (var n 1) (keep n) n",
            "1:i64",
        ),
        (&format!("{eat}\n(var v [1 2]) (eat v)"), "2:usize"),
        ("(var v [1]) (def w v) (set! v [2]) (len v)", "1:usize"),
    ]);
    assert_codes(&[
        (
            "@(derive Copy) (contract P (struct [items:Vector<i64>]) \"P.\")",
            Code::CopyNotAllowed,
        ),
        (
            &format!("{eat}\n(var v [1 2]) (eat v) (len v)"),
            Code::UseAfterMove,
        ),
        ("(var v [1]) (def w v) (len v)", Code::UseAfterMove),
        (
            &format!("{eat}\n(var v [1]) (var i 0) (while (< i 2) (eat v) (set! i (+ i 1)))"),
            Code::UseAfterMove,
        ),
    ]);
}

const POINT: &str = r#"(contract Point (struct [x:f64 y:f64]) "A point.")"#;

const FIRST: &str = r#"(contract first [Vector<i64>] Ref<i64> "The first item, not copied.")
(defn first [v] (get v 0))"#;

#[test]
fn a_function_can_return_a_borrow_of_its_argument() {
    let person = r#"(contract Person (struct [name:str age:i64]) "A person.")
(contract name-of [Person] Ref<str> "The name, not copied.")
(defn name-of [p] (get p :name))"#;
    let x_of = r#"(contract x-of! [mut Point] Ref<mut f64> "The x field, to change.")
(defn x-of! [p] (get p :x))"#;
    let at = r#"(contract at! [mut Vector<Point> usize] Ref<mut Point> "Item i, to change in place.")
(defn at! [items i] (get items i))"#;
    assert_values(&[
        (
            &format!("{person}\n(name-of (Person :name \"Ada\" :age 36))"),
            "\"Ada\":Ref<str>",
        ),
        (&format!("{FIRST}\n(var v [4 5]) (first v)"), "4:Ref<i64>"),
        (
            &format!(
                "{POINT}\n{x_of}\n(var p (Point :x 1.0 :y 2.0)) (do (def r (x-of! p)) (set! r 9.0)) (get p :x)"
            ),
            "9.0:f64",
        ),
        (
            &format!(
                "{POINT}\n{at}\n(var ps [(Point :x 1.0 :y 1.0)]) (do (def q (at! ps 0)) (put! q :x 7.0)) (len ps)"
            ),
            "1:usize",
        ),
        (
            &format!(
                "{POINT}\n{at}\n(var ps [(Point :x 1.0 :y 1.0)]) (do (def q (at! ps 0)) (put! q :x 7.0)) (match (get ps 0) (Some p) (get p :x) None 0.0)"
            ),
            "7.0:f64",
        ),
    ]);
    // a borrow of a value written out is Rust's `&5`, a constant: rustc
    // takes it
    assert_eq!(
        last("(contract five [i64] Ref<i64> \"F.\") (defn five [n] 5) (five 1)"),
        "5:Ref<i64>"
    );
    assert_codes(&[(
        &format!("{POINT}\n(contract x-of [Point] Ref<mut f64> \"X.\")"),
        Code::MutWithoutBang,
    )]);
}

#[test]
fn what_a_borrow_points_into_cannot_change_while_it_is_in_use() {
    let pick = r#"(contract pick-first [^a Vector<i64> Vector<i64>] Ref<^a i64> "The first of the first.")
(defn pick-first [a b] (get a 0))"#;
    let larger = r#"(contract larger [Vector<i64> Vector<i64>] Ref<i64> "The first item of either.")
(defn larger [a b] (get a 0))"#;
    assert_values(&[
        (
            &format!(
                "{FIRST}\n(var v [1 2]) (do (def a (first v)) (println (show a)) (push! v 3) (len v))"
            ),
            "3:usize",
        ),
        (
            &format!("{pick}\n(var x [1]) (var y [2]) (do (def r (pick-first x y)) (push! y 3) r)"),
            "1:Ref<i64>",
        ),
    ]);
    assert_codes(&[
        (
            &format!("{FIRST}\n(var v [1 2]) (do (def a (first v)) (push! v 3) a)"),
            Code::BorrowConflict,
        ),
        (
            &format!("{FIRST}\n(var v [1 2]) (do (def a (first v)) (set! v [9]) a)"),
            Code::BorrowConflict,
        ),
        (
            &format!("{pick}\n(var x [1]) (var y [2]) (do (def r (pick-first x y)) (push! x 3) r)"),
            Code::BorrowConflict,
        ),
        (
            &format!("{larger}\n(var x [1]) (var y [2]) (do (def r (larger x y)) (push! y 3) r)"),
            Code::BorrowConflict,
        ),
    ]);
}

#[test]
fn a_struct_holding_a_borrow_names_its_source() {
    let token = r#"(contract Token<^src> (struct [text:Ref<^src str> line:i64]) "One word.")
(contract whole [str] Ref<str> "All of a text, not copied.")
(defn whole [s] s)"#;
    assert_values(&[
        (
            r#"(contract Token<^src> (struct [text:Ref<^src str> line:i64]) "One word.")"#,
            "(contract Token<^src> (struct [text:Ref<^src str> line:i64]))",
        ),
        (
            &format!(
                "{token}\n(var code \"a b\") (do (def t (Token :text (whole code) :line 1)) (get t :line))"
            ),
            "1:i64",
        ),
    ]);
    assert_codes(&[
        (
            r#"(contract Token (struct [text:Ref<str>]) "T.")"#,
            Code::BadForm,
        ),
        (
            &format!(
                "{token}\n(var code \"a b\") (do (def t (Token :text (whole code) :line 1)) (set! code \"x\") (get t :line))"
            ),
            Code::BorrowConflict,
        ),
    ]);
}
