//! Generics: type parameters on functions, structs and variants, with
//! bounds, worked out at each call.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

const FIRST: &str = r#"(contract first<T> [Vector<T>] Option<Ref<T>> "The first item.")
(defn first [v] (get v 0))"#;
const INDEX_OF: &str = r#"(contract index-of<T:Equal> [Vector<T> T] Option<usize> "Where an item is.")
(defn index-of [items x]
  (for [i 0 (len items)]
    (match (get items i)
      (Some item) (when (== item x) (return (Some i)))
      None nil))
  None)"#;
const POINT: &str = r#"(contract Point (struct [x:f64 y:f64]) "A point.")"#;
const STACK: &str = r#"(contract Stack<T> (struct [items:Vector<T>]) "A stack.")
(contract top<T> [Stack<T>] Option<Ref<T>> "The last item.")
(defn top [s]
  (def n (len (get s :items)))
  (if (== n 0) None (get (get s :items) (- n 1))))"#;
const TREE: &str = r#"(contract Tree<T> (variant (Leaf T) Empty) "A value or nothing.")"#;

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

fn with(parts: &[&str]) -> String {
    parts.join("\n")
}

fn assert_values(cases: &[(String, &str)]) {
    for (source, expected) in cases {
        assert_eq!(last(source), *expected, "{source}");
    }
}

fn assert_codes(cases: &[(String, Code)]) {
    for (source, code) in cases {
        let error = failure(source);
        assert_eq!(error.kind, Kind::Error(*code), "{source}\n{error:?}");
    }
}

#[test]
fn a_generic_call_works_out_its_types_from_its_arguments() {
    assert_values(&[
        (with(&[FIRST, "(first [1 2])"]), "(Some 1):Option<i64>"),
        (
            with(&[FIRST, r#"(first ["a"])"#]),
            r#"(Some "a"):Option<Ref<str>>"#,
        ),
        (
            with(&[FIRST, "(first [1]) (first [1.5])"]),
            "(Some 1.5):Option<f64>",
        ),
        (
            with(&[INDEX_OF, "(index-of [3 4 5] 5)"]),
            "(Some 2):Option<usize>",
        ),
        (
            with(&[INDEX_OF, r#"(index-of ["a" "b"] "c")"#]),
            "None:Option<usize>",
        ),
        (
            with(&[
                r#"(contract empty<T> [] Vector<T> "Nothing yet.")"#,
                "(defn empty [] [])",
                "(def v:Vector<i64> (empty))",
                "(len v)",
            ]),
            "0:usize",
        ),
    ]);
}

#[test]
fn generic_functions_call_themselves_and_each_other() {
    let count = r#"(contract count<T> [Vector<T> usize] i64 "Items from i on.")
(defn count [v i] (if (>= i (len v)) 0 (+ 1 (count v (+ i 1)))))"#;
    let both = r#"(contract both<T> [Vector<T>] Vector<Option<Ref<T>>> "First, twice.")
(defn both [v] [(first v) (first v)])"#;
    assert_values(&[
        (with(&[count, "(count [1 2 3] 0)"]), "3:i64"),
        (
            with(&[FIRST, both, "(both [7])"]),
            "[(Some 7) (Some 7)]:Vector<Option<i64>>",
        ),
    ]);
}

#[test]
fn bounds_say_what_a_body_may_do_and_what_a_call_must_give() {
    let describe = r#"(contract describe<T:Show> [T] str "Its text.")
(defn describe [x] (show x))"#;
    let show = r#"(impl Show Point (defn show [p] "a point"))"#;
    let twice_copy = r#"(contract twice<T:Copy> [T] Vector<T> "Two of it.")
(defn twice [x] [x x])"#;
    let say = r#"(contract say<T:Show> [T] nil "Print it.")
(defn say [x] (println (show x)))"#;
    assert_values(&[
        (
            with(&[POINT, show, describe, "(describe (Point :x 1.0 :y 2.0))"]),
            r#""a point":str"#,
        ),
        (with(&[twice_copy, "(twice 3)"]), "[3 3]:Vector<i64>"),
        (with(&[say, r#"(say "hi")"#]), "hi"),
    ]);
    assert_codes(&[
        (
            with(&[
                POINT,
                INDEX_OF,
                "(index-of [(Point :x 1.0 :y 2.0)] (Point :x 1.0 :y 2.0))",
            ]),
            Code::MissingTrait,
        ),
        (
            r#"(contract same?<T> [T T] bool "Equal?")
(defn same? [a b] (== a b))"#
                .to_string(),
            Code::MissingTrait,
        ),
        (
            r#"(contract twice<T> [T] Vector<T> "Two of it.")
(defn twice [x] [x x])"#
                .to_string(),
            Code::UseAfterMove,
        ),
        // every value but a function is Show
        (
            with(&[
                describe,
                "(contract one [] i64 \"One.\")\n(defn one [] 1)\n(describe one)",
            ]),
            Code::MissingTrait,
        ),
        (
            r#"(contract f<T:Nope> [T] T "Bad bound.")"#.to_string(),
            Code::UnknownName,
        ),
    ]);
}

#[test]
fn generic_structs_and_variants_are_made_for_their_types() {
    assert_values(&[
        (
            with(&[STACK, "(Stack :items [1 2])"]),
            "(Stack :items [1 2]):Stack<i64>",
        ),
        (
            with(&[STACK, "(top (Stack :items [1 2]))"]),
            "(Some 2):Option<i64>",
        ),
        (
            with(&[STACK, "(def s:Stack<str> (Stack :items []))", "(top s)"]),
            "None:Option<Ref<str>>",
        ),
        (with(&[TREE, "(Tree/Leaf 1)"]), "(Tree/Leaf 1):Tree<i64>"),
        (
            with(&[TREE, "(def t:Tree<str> Tree/Empty)", "t"]),
            "Tree/Empty:Tree<str>",
        ),
        (
            with(&[
                TREE,
                "(match (Tree/Leaf 4) (Tree/Leaf n) (* n 2) Tree/Empty 0)",
            ]),
            "8:i64",
        ),
    ]);
    assert_codes(&[
        (with(&[TREE, "Tree/Empty"]), Code::UnknownItemType),
        (with(&[FIRST, "(def f first)"]), Code::BadForm),
        (with(&[FIRST, "(first)"]), Code::WrongArgumentCount),
        (
            with(&[STACK, "(def s:Stack<i64 i64> (Stack :items []))"]),
            Code::UnknownType,
        ),
        (
            r#"(contract Ranked<T:Comp> (struct [v:T]) "Ranked.")
(Ranked :v [1])"#
                .to_string(),
            Code::MissingTrait,
        ),
        (
            r#"(contract Level<T> (enum [Low High]) "No.")"#.to_string(),
            Code::BadForm,
        ),
    ]);
}

#[test]
fn a_function_that_doubles_its_types_each_call_is_stopped() {
    let source = r#"(contract grow<T> [own T i64] i64 "Calls itself with a doubled type.")
(defn grow [x n]
  (def r:Result<T T> (Ok x))
  (if (== n 0) 0 (grow r (- n 1))))
(grow 1 3)"#;
    let failed = failure(source);
    assert_eq!(failed.kind, Kind::Error(Code::BadForm), "{failed:?}");
}

/// What each step printed last, run in one session.
fn last_of_each(steps: &[&str]) -> Vec<String> {
    crate::support::run_steps(steps)
        .into_iter()
        .map(|ran| ran.text.lines().last().unwrap_or("").to_string())
        .collect()
}

#[test]
fn a_copy_calls_the_new_definition_of_a_name_cleared_and_given_again() {
    let shown = last_of_each(&[
        r#"(contract helper [i64] i64 "H.")
(defn helper [x] 1)
(contract inner<T> [T] i64 "Calls helper.")
(defn inner [x] (helper 1))
(contract outer<T> [T] i64 "Calls inner, which calls helper.")
(defn outer [x] (inner x))
(println (show (outer 5)))"#,
        "(clear helper)",
        r#"(contract helper [i64] i64 "H.")
(defn helper [x] 2)
(println (show (inner 5)))"#,
        "(println (show (outer 5)))",
    ]);
    assert_eq!(shown[0], "1");
    assert_eq!(shown[2], "2", "the copy of inner is made again");
    assert_eq!(shown[3], "2", "and so is the copy of outer, which calls it");
}

#[test]
fn a_copy_is_checked_again_after_a_type_its_body_names_is_cleared() {
    let ran = crate::support::run_steps(&[
        r#"(contract P (struct [x:i64]) "P.")
(contract x-of<T> [T] i64 "Builds a P.")
(defn x-of [t] (get (P :x 1) :x))
(println (show (x-of 5)))"#,
        "(clear P)",
        r#"(contract P (struct [x:str]) "P again.")"#,
        "(x-of 5)",
    ]);
    assert_eq!(ran[0].outcome, Outcome::Ran, "{}", ran[0].text);
    assert_eq!(ran[3].outcome, Outcome::Failed, "{}", ran[3].text);
    assert!(ran[3].text.contains("expected `str`"), "{}", ran[3].text);
}
