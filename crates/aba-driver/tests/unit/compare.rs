//! `!=`, `>`, `<=`, `>=` and `not` are library functions over the core's
//! `==`, `<` and `if`, so the core keeps one way to compare.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::{Event, Outcome};

use crate::support::{core_only, run};

/// The value and type of a run's last form.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn only_equal_and_less_are_in_the_core() {
    for source in ["(!= 1 2)", "(> 2 1)", "(<= 1 2)", "(>= 2 1)", "(not true)"] {
        let ran = core_only(source);
        assert_eq!(ran.outcome, Outcome::Failed, "{source}\n{}", ran.text);
        let code = ran.events.iter().find_map(|e| match e {
            Event::Failure(d) => Some(d.kind),
            _ => None,
        });
        assert_eq!(
            code,
            Some(Kind::Error(Code::UnknownName)),
            "{source}\n{}",
            ran.text
        );
    }
    for (source, value) in [("(== 1 1)", "true:bool"), ("(< 1 2)", "true:bool")] {
        let ran = core_only(source);
        assert_eq!(ran.text, value, "{source}");
    }
}

#[test]
fn the_library_compares_numbers_text_chars_and_your_types() {
    for (source, value) in [
        ("(> 2 1)", "true:bool"),
        ("(<= 2 2)", "true:bool"),
        ("(>= 1 2)", "false:bool"),
        ("(!= 1 2)", "true:bool"),
        ("(not false)", "true:bool"),
        ("(> 'b' 'a')", "true:bool"),
        ("(<= 1.5 0.5)", "false:bool"),
        ("(!= \"a\" \"a\")", "false:bool"),
        (
            "@(derive Equal) (contract P (struct [x:i64]) \"A point.\")\n(!= (P :x 1) (P :x 2))",
            "true:bool",
        ),
    ] {
        assert_eq!(last(source), value, "{source}");
    }
}

#[test]
fn an_operator_may_name_a_generic_function() {
    let source = "(contract <=<T:Comp> [T T] bool \"At most.\")
(def <= (fn [a b] (if (< b a) false true)))
(<= 1 2)";
    let ran = core_only(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{}", ran.text);
    assert!(ran.text.ends_with("true:bool"), "{}", ran.text);
}

#[test]
fn nan_is_not_less_equal_or_greater_than_anything() {
    // as Rust's f64: every comparison with NaN but != is false
    let source = "(def nan (/ 0.0 0.0))\n[(< nan 1.0) (> nan 1.0) (<= nan 1.0) (>= nan 1.0) (== nan 1.0) (!= nan 1.0) (<= nan nan) (>= 1.0 nan)]";
    assert_eq!(
        last(source),
        "[false false false false false true false false]:Vector<bool>"
    );
    // the rest still compare as before
    assert_eq!(
        last("[(<= 1.0 1.0) (>= 2.0 1.0) (<= 2 1) (>= 'a' 'b') (<= 1 2)]"),
        "[true true false false true]:Vector<bool>"
    );
}

// A struct or variant derives Comp, as Rust derives PartialOrd: field by
// field, and case by case in the order they are written

#[test]
fn a_struct_or_variant_that_derives_comp_compares_by_its_parts() {
    let ran = crate::support::run(
        r#"(use aba/compare)
@(derive Equal Comp)
(contract Version (struct [major:i64 minor:i64]) "A version.")
@(derive Equal Comp)
(contract List (variant Nil (Cons i64 List)) "A list.")
(println (show (< (Version :major 1 :minor 9) (Version :major 2 :minor 0))))
(println (show (> (Version :major 1 :minor 9) (Version :major 1 :minor 2))))
(println (show (< List/Nil (List/Cons 0 List/Nil))))
(println (show (< (List/Cons 2 List/Nil) (List/Cons 1 List/Nil))))"#,
    );
    assert_eq!(
        crate::support::printed_lines(&ran.events),
        ["true", "true", "true", "false"]
    );
}

#[test]
fn comp_is_derived_only_with_equal_and_from_parts_that_compare() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    for (source, code) in [
        // as Rust's PartialOrd needs PartialEq
        (
            r#"@(derive Comp) (contract V (struct [a:i64]) "V.")"#,
            Code::MissingTrait,
        ),
        // a vector does not compare
        (
            r#"@(derive Equal Comp) (contract V (struct [a:Vector<i64>]) "V.")"#,
            Code::MissingTrait,
        ),
        // only these four derive
        (
            r#"@(derive Show) (contract V (struct [a:i64]) "V.")"#,
            Code::BadForm,
        ),
        // the one-word annotations are gone: derive says it
        (r#"@copy (contract V (struct [a:i64]) "V.")"#, Code::BadForm),
        // and it goes on a struct or a variant
        (r#"@(derive Equal) (contract f [] i64 "F.")"#, Code::BadForm),
    ] {
        let found = crate::support::failure(source);
        assert_eq!(
            found.kind,
            Kind::Error(code),
            "{source}\n{}",
            found.headline
        );
    }
}
