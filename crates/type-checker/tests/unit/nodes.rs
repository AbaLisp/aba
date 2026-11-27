//! The types on the resolved tree: every node says the type of its value,
//! so a back end need not check the code again to know it.

use aba_core::lower::lower;
use aba_core::reader::read;
use aba_core::trees::resolved::{Node, NodeKind};
use type_checker::{Checker, Plan};

const DOUBLE: &str = r#"(contract double [i64] i64 "Double a number.")
(def double (fn [n] (* n 2)))"#;
const POINT: &str = r#"(contract Point (struct [x:f64 y:f64]) "A point.")"#;

/// Checks each form of `source` in turn, as a session would, and gives the
/// node of the last form that has one.
fn node_of(source: &str) -> Node {
    let mut checker = Checker::default();
    let mut last = None;
    for form in read(source, 0).expect("the source reads") {
        let expr = lower(&form).expect("the form lowers");
        let checked = checker
            .check_top(&expr)
            .unwrap_or_else(|error| panic!("{source}: {}", error.headline));
        checker.apply(&checked);
        if let Plan::Value { node, .. } | Plan::Define { node, .. } = checked.plan {
            last = Some(node);
        }
    }
    last.unwrap_or_else(|| panic!("{source}: no form with a value"))
}

#[test]
fn a_node_gives_the_type_of_its_value() {
    let cases = [
        ("(+ 1 2)", "i64"),
        ("(+ 1.0 2.0)", "f64"),
        ("(< 1 2)", "bool"),
        ("(if true 1 2)", "i64"),
        (r#"(do 1 "a")"#, "str"),
        ("[1 2]", "Vector<i64>"),
        ("(def x 1.5)", "f64"),
        // a form run for what it does gives nil
        ("(loop (break))", "nil"),
        (&format!("{DOUBLE}\n(double 4)"), "i64"),
        (&format!("{POINT}\n(Point :x 1.0 :y 2.0)"), "Point"),
        (&format!("{POINT}\n(get (Point :x 1.0 :y 2.0) :x)"), "f64"),
    ];
    for (source, ty) in cases {
        assert_eq!(node_of(source).ty.to_string(), ty, "{source}");
    }
}

#[test]
fn the_nodes_inside_a_node_give_their_types_too() {
    let NodeKind::If(cond, then, other) = node_of("(if (< 1 2) 1.5 2.5)").kind else {
        panic!("an if checks to an if");
    };
    let types = [&cond, &then, &other].map(|node| node.ty.to_string());
    assert_eq!(types, ["bool", "f64", "f64"]);

    let NodeKind::Builtin { args, .. } = node_of("(+ 1 2)").kind else {
        panic!("+ checks to a built-in");
    };
    let types: Vec<String> = args.iter().map(|node| node.ty.to_string()).collect();
    assert_eq!(types, ["i64", "i64"]);
}

/// The function a `def` of a `fn` checks to.
fn function_of(source: &str) -> std::rc::Rc<aba_core::trees::resolved::FnNode> {
    match node_of(source).kind {
        NodeKind::Function(function) => function,
        other => panic!("{source}: not a function: {other:?}"),
    }
}

/// A function's locals as text: each slot and the type it holds.
fn locals_of(source: &str) -> Vec<(u32, String)> {
    let function = function_of(source);
    let listed = function.locals.iter();
    listed
        .map(|bound| (bound.slot, bound.ty.to_string()))
        .collect()
}

#[test]
fn a_function_lists_what_it_binds_and_the_type_it_gives() {
    let area = r#"(contract area [f64 i64] f64 "A width, counted out.")
(def area (fn [w n] (do (def twice (* w 2.0)) twice)))"#;
    let held = |slot: u32, ty: &str| (slot, ty.to_string());
    // parameters first, then each name in the order it is made
    assert_eq!(
        locals_of(area),
        [held(0, "f64"), held(1, "i64"), held(2, "f64")]
    );
    assert_eq!(function_of(area).ret.to_string(), "f64");
}

#[test]
fn a_later_block_does_not_use_an_earlier_blocks_slot_again() {
    // a name and its slot stand for one binding in a function: the borrow
    // checker tells two names spelled the same apart by their slots
    let both = r#"(contract both [] str "Two blocks, one after the other.")
(def both (fn [] (do (do (def a 1) a) (do (def b "x") b))))"#;
    let held = |slot: u32, ty: &str| (slot, ty.to_string());
    assert_eq!(locals_of(both), [held(0, "i64"), held(1, "str")]);
}

/// Checks each form of `source`, and gives the checker and the struct the
/// last contract defines.
fn struct_of(source: &str) -> (Checker, std::rc::Rc<aba_core::types::StructDef>) {
    let mut checker = Checker::default();
    let mut last = None;
    for form in read(source, 0).expect("the source reads") {
        let expr = lower(&form).expect("the form lowers");
        let checked = checker
            .check_top(&expr)
            .unwrap_or_else(|error| panic!("{source}: {}", error.headline));
        checker.apply(&checked);
        if let Plan::Contract(_, _, Some(type_checker::NewType::Struct(def))) = checked.plan {
            last = Some(def);
        }
    }
    let def = last.unwrap_or_else(|| panic!("{source}: no struct"));
    (checker, def)
}

#[test]
fn what_a_struct_holds_is_in_the_table_under_its_number() {
    let (checker, point) = struct_of(POINT);
    assert_eq!(point.fields, ["x", "y"]);
    let types = checker.types.borrow();
    let held: Vec<String> = types
        .fields(&point)
        .expect("it is checked")
        .iter()
        .map(|ty| ty.to_string())
        .collect();
    assert_eq!(held, ["f64", "f64"]);
}

#[test]
fn a_struct_that_holds_itself_does_not_point_back_at_itself() {
    let tree = r#"(contract Tree (struct [kids:Vector<Tree>]) "A tree of trees.")"#;
    let (checker, def) = struct_of(tree);
    let held: Vec<String> = {
        let types = checker.types.borrow();
        let fields = types.fields(&def).expect("it is checked");
        fields.iter().map(|ty| ty.to_string()).collect()
    };
    assert_eq!(held, ["Vector<Tree>"]);
    // with the checker gone, nothing but this test still holds the struct:
    // a struct that pointed back at itself would keep itself alive
    drop(checker);
    assert_eq!(std::rc::Rc::strong_count(&def), 1);
}

#[test]
fn a_use_of_a_name_says_whether_the_value_is_given_away() {
    let keep = r#"(contract keep [] usize "How many it keeps.")
(def keep (fn [] (def v [1 2]) (def w v) (len w)))"#;
    let function = function_of(keep);
    let NodeKind::Do(forms) = &function.body.kind else {
        panic!("a body checks to its forms");
    };
    // (def w v): a vector is not Copy, so naming it again gives it away
    let NodeKind::Def(_, value, _) = &forms[1].kind else {
        panic!("a def checks to a def: {:?}", forms[1].kind);
    };
    let NodeKind::Use { named, gives, .. } = &value.kind else {
        panic!("a name checks to a use: {:?}", value.kind);
    };
    assert_eq!((&*named.written, *gives), ("v", true));
    // (len w) only reads w
    let NodeKind::Builtin { args, .. } = &forms[2].kind else {
        panic!("len checks to a built-in: {:?}", forms[2].kind);
    };
    let NodeKind::Use { named, gives, .. } = &args[0].kind else {
        panic!("a name checks to a use: {:?}", args[0].kind);
    };
    assert_eq!((&*named.written, *gives), ("w", false));
    // and the function lists the two names it made
    let names: Vec<&str> = function.locals.iter().map(|bound| &*bound.name).collect();
    assert_eq!(names, ["v", "w"]);
}
