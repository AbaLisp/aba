//! Types that hold themselves, and aba/value's Value: a value whose shape is
//! known only when the program runs, as one from Python or JSON is.

use aba_driver::session::Outcome;

use crate::support::run;

const TREE: &str = r#"@(derive Equal)
(contract Tree (variant Leaf (Node i64 Vector<Tree>)) "A tree of numbers.")
(contract total [Tree] i64 "Every number in it, added.")
(def total (fn [t]
  (match t
    Tree/Leaf 0
    (Tree/Node n kids) (do
      (var sum n)
      (each [k kids] (set! sum (+ sum (total k))))
      sum))))"#;

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn a_struct_or_variant_may_hold_itself() {
    let tree = "(Tree/Node 1 [(Tree/Node 2 []) Tree/Leaf (Tree/Node 3 [Tree/Leaf])])";
    let list = r#"(contract Cell (struct [value:i64 next:Option<Cell>]) "A list cell.")"#;
    let cases = [
        (format!("{TREE}\n(total {tree})"), "6:i64"),
        (format!("{TREE}\n(== {tree} {tree})"), "true:bool"),
        (
            format!("{list}\n(Cell :value 1 :next (Some (Cell :value 2 :next None)))"),
            "(Cell :value 1 :next (Some (Cell :value 2 :next None))):Cell",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn a_struct_may_hold_itself_through_a_generic_type() {
    let types = r#"(contract Stack<T> (struct [items:Vector<T>]) "A stack.")
(contract Node (struct [name:str kids:Stack<Node>]) "A tree.")"#;
    let leaf = r#"(Node :name "leaf" :kids (Stack :items []))"#;
    let root = format!(r#"(Node :name "root" :kids (Stack :items [{leaf}]))"#);
    let cases = [
        (format!("{types}\n{root}"), format!("{root}:Node")),
        (
            format!("{types}\n(def root {root})\n(len (get (get root :kids) :items))"),
            "1:usize".to_string(),
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn aba_dyn_takes_apart_a_value_of_any_shape() {
    let value = r#"(value/Value/Fields ["name" "age" "tags"] [(value/Value/Str "ada") (value/Value/Int 36) (value/Value/List [(value/Value/Str "math")])])"#;
    let cases = [
        (format!("(value/kind {value})"), r#""fields":str"#),
        (
            format!("(match (value/field {value} \"age\") (Some d) (value/as-int d) None None)"),
            "(Some 36):Option<i64>",
        ),
        (
            format!("(value/field {value} \"height\")"),
            "None:Option<Ref<^value aba/value/Value>>",
        ),
        (
            "(value/as-str (value/Value/Int 1))".to_string(),
            "None:Option<Ref<str>>",
        ),
        (
            "(value/as-bool (value/Value/Bool true))".to_string(),
            "(Some true):Option<bool>",
        ),
        (
            "(== (value/Value/Int 1) (value/Value/Int 1))".to_string(),
            "true:bool",
        ),
    ];
    for (source, expected) in cases {
        let source = format!("(import aba/value)\n{source}");
        assert_eq!(last(&source), expected, "{source}");
    }
}
