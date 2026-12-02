//! Impls: default bodies in a trait, an impl's functions calling each
//! other through the trait, and one impl for every instance of a generic
//! type.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

const POINT: &str = r#"(contract Point (struct [x:f64 y:f64]) "A point.")"#;
const DESCRIBE: &str = r#"(trait Describe "Things with a name."
  (contract name [Self] str "Its name.")
  (contract describe [Self] str "A line about it.")
  (def describe (fn [x] (name x))))"#;
const STACK: &str = r#"(contract Stack<T> (struct [items:Vector<T>]) "A stack.")"#;
const TOTAL: &str = r#"(trait Total "Things that add up." (contract total [Self] i64 "The sum."))
(impl Total i64 (def total (fn [n] n)))
(impl Total Stack<T> [T:Total]
  (def total (fn [s]
    (var sum 0)
    (each [x (get s :items)] (set! sum (+ sum (total x))))
    sum)))"#;

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

fn with(parts: &[&str]) -> String {
    parts.join("\n")
}

#[test]
fn a_trait_default_is_used_where_an_impl_leaves_it_out() {
    let point = r#"(impl Describe Point (def name (fn [p] "a point")))"#;
    let own = r#"(contract Square (struct [side:f64]) "A square.")
(impl Describe Square (def name (fn [s] "sq")) (def describe (fn [s] "a square")))"#;
    let cases = [
        (
            with(&[POINT, DESCRIBE, point, "(describe (Point :x 1.0 :y 2.0))"]),
            r#""a point":str"#,
        ),
        (
            with(&[DESCRIBE, own, "(describe (Square :side 1.0))"]),
            r#""a square":str"#,
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn an_impl_calls_its_own_functions_through_the_trait() {
    let size = r#"(trait Size "Sized." (contract size [Self] i64 "S.") (contract twice [Self] i64 "T.")
  (contract down [Self i64] i64 "D."))
(impl Size Point
  (def size (fn [p] 2))
  (def twice (fn [p] (* 2 (size p))))
  (def down (fn [p n] (if (== n 0) (size p) (down p (- n 1))))))"#;
    let p = "(Point :x 1.0 :y 1.0)";
    assert_eq!(
        last(&with(&[POINT, size, &format!("(twice {p})")])),
        "4:i64"
    );
    assert_eq!(
        last(&with(&[POINT, size, &format!("(down {p} 3)")])),
        "2:i64"
    );
}

#[test]
fn one_impl_serves_every_instance_of_a_generic_type() {
    let show =
        r#"(impl Show Stack<T> [T] (def show (fn [s] (unwrap (str (len (get s :items)))))))"#;
    let equal = r#"(impl Equal Stack<T> [T:Equal]
  (def == (fn [a b] (== (len (get a :items)) (len (get b :items))))))"#;
    let named = r#"(impl Describe Stack<T> [T] (def name (fn [s] "a stack")))"#;
    let cases = [
        (
            with(&[STACK, show, "(println (show (Stack :items [1 2])))"]),
            "2",
        ),
        (
            with(&[STACK, show, r#"(println (show (Stack :items ["a"])))"#]),
            "1",
        ),
        (
            with(&[STACK, TOTAL, "(total (Stack :items [1 2 3]))"]),
            "6:i64",
        ),
        (
            with(&[
                STACK,
                TOTAL,
                "(total (Stack :items [(Stack :items [1 2]) (Stack :items [4])]))",
            ]),
            "7:i64",
        ),
        (
            with(&[STACK, equal, "(== (Stack :items [1]) (Stack :items [5]))"]),
            "true:bool",
        ),
        (
            with(&[STACK, DESCRIBE, named, "(describe (Stack :items [1]))"]),
            r#""a stack":str"#,
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn impl_and_default_mistakes_are_errors() {
    let show = r#"(impl Show Stack<T> [T] (def show (fn [s] "s")))"#;
    let cases = [
        (
            r#"(trait Bad "B." (contract f [Self] i64 "F.") (def f (fn [x] "no")))"#.to_string(),
            Code::TypeMismatch,
        ),
        (
            r#"(trait Bad "B." (def g (fn [x] 1)))"#.to_string(),
            Code::BadForm,
        ),
        (
            with(&[STACK, TOTAL, r#"(total (Stack :items ["a"]))"#]),
            Code::MissingTrait,
        ),
        (
            with(&[
                STACK,
                r#"(impl Show Stack<i64> [T] (def show (fn [s] "s")))"#,
            ]),
            Code::BadForm,
        ),
        (
            with(&[
                STACK,
                show,
                r#"(impl Show Stack<i64> (def show (fn [s] "t")))"#,
            ]),
            Code::AlreadyDefined,
        ),
        (
            with(&[
                STACK,
                r#"(impl Show Stack<T> [T:Nope] (def show (fn [s] "s")))"#,
            ]),
            Code::UnknownName,
        ),
        (
            with(&[
                STACK,
                r#"(impl Show Stack<T> [T] (def show (fn [s] (show (get s :items)))))"#,
            ]),
            Code::MissingTrait,
        ),
    ];
    for (source, code) in cases {
        assert_eq!(failure(&source).kind, Kind::Error(code), "{source}");
    }
}

#[test]
fn a_generic_impl_whose_copy_cannot_be_made_is_an_error_not_a_crash() {
    let source = r#"(contract Box<T> (struct [v:T]) "A box.")
(contract g<T:Show> [T] nil "Prints it.")
(def g (fn [x] (println (show x))))
(contract deep<T> [own T i64] i64 "Wraps it deeper and deeper.")
(def deep (fn [x n] (if (> n 0) (deep (Box :v x) (- n 1)) 0)))
(impl Show Box<T> [T]
  (def show (fn [b]
    (when false (g b))
    (deep (clone b) 0)
    "box")))
(println (show (Box :v 1)))
(g (Box :v 1))"#;
    let failed = failure(source);
    assert_eq!(failed.kind, Kind::Error(Code::BadForm), "{failed:?}");
}
