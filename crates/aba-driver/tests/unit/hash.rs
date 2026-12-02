//! The Hash trait: a u64 for a value, equal for equal values, as a map
//! needs.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

const POINT: &str = r#"@(derive Equal Hash)
(contract Point (struct [x:i64 y:i64]) "A point.")"#;

#[test]
fn equal_values_hash_the_same() {
    let cases = [
        ("(== (hash 1) (hash 1))", "true:bool"),
        ("(== (hash 1) (hash 2))", "false:bool"),
        (r#"(== (hash "ab") (hash "ab"))"#, "true:bool"),
        ("(== (hash [1 2]) (hash [1 2]))", "true:bool"),
        ("(== (hash [1 2]) (hash [2 1]))", "false:bool"),
        ("(== (hash (Some 'a')) (hash (Some 'a')))", "true:bool"),
    ];
    for (source, expected) in cases {
        assert_eq!(last(source), expected, "{source}");
    }
    let point = format!("{POINT}\n(== (hash (Point :x 1 :y 2)) (hash (Point :x 1 :y 2)))");
    assert_eq!(last(&point), "true:bool");
    let own = r#"(contract Id (struct [n:i64 note:str]) "An id; the note is not part of it.")
(impl Hash Id (def hash (fn [id] (hash (get id :n)))))
(== (hash (Id :n 1 :note "a")) (hash (Id :n 1 :note "b")))"#;
    assert_eq!(last(own), "true:bool");
    let generic = r#"(contract same-hash?<T:Hash> [T T] bool "Whether two hash alike.")
(def same-hash? (fn [a b] (== (hash a) (hash b))))
(same-hash? "x" "x")"#;
    assert_eq!(last(generic), "true:bool");
}

#[test]
fn hash_is_never_assumed() {
    let cases = [
        ("(hash 1.5)", Code::MissingTrait),
        (
            r#"(contract P (struct [x:i64]) "P.")
(hash (P :x 1))"#,
            Code::MissingTrait,
        ),
        (
            r#"@(derive Hash)
(contract P (struct [x:f64]) "P.")"#,
            Code::MissingTrait,
        ),
        (
            "(impl Hash i64 (def hash (fn [n] 0)))",
            Code::AlreadyDefined,
        ),
    ];
    for (source, code) in cases {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
}

/// A type that holds itself, with a field whose type has impls by hand.
const MONEY_LIST: &str = r#"(contract Money (struct [amount:f64]) "An amount; every one is alike.")
(impl Hash Money (def hash (fn [m] 7)))
(impl Equal Money (def == (fn [a b] true)))
(impl Repr Money (def repr (fn [m] "money")))
@(derive Equal Hash)
(contract Node (struct [m:Money next:Option<Node>]) "A list of money.")
(contract two [f64 f64] Node "A list of two amounts.")
(def two (fn [a b]
  (Node :m (Money :amount a) :next (Some (Node :m (Money :amount b) :next None)))))"#;

#[test]
fn a_type_that_holds_itself_uses_a_users_impl_at_every_level() {
    let cases = [
        (
            "(== (hash (two 1.0 2.0)) (hash (two 1.0 3.0)))",
            "true:bool",
        ),
        ("(== (two 1.0 2.0) (two 1.0 3.0))", "true:bool"),
        ("(!= (two 1.0 2.0) (two 1.0 3.0))", "false:bool"),
        (
            "(two 1.0 2.0)",
            "(Node :m money :next (Some (Node :m money :next None))):Node",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(
            last(&format!("{MONEY_LIST}\n{source}")),
            expected,
            "{source}"
        );
    }
    let tree = r#"(contract Money (struct [amount:f64]) "An amount; every one is alike.")
(impl Hash Money (def hash (fn [m] 7)))
@(derive Hash)
(contract Tree (variant (Leaf Money) (Node Vector<Tree>)) "A tree of money.")
(== (hash (Tree/Node [(Tree/Node [(Tree/Leaf (Money :amount 1.0))])]))
    (hash (Tree/Node [(Tree/Node [(Tree/Leaf (Money :amount 2.0))])])))"#;
    assert_eq!(last(tree), "true:bool");
}
