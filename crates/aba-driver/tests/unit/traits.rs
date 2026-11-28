//! Traits, enums and variants, as the syntax notes set them out.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run, run_steps};

const POINT: &str = r#"(contract Point (struct [x:f64 y:f64]) "A point.")"#;
const AREA: &str = r#"(trait Area "Things with an area."
  (contract area [Self] f64 "How much space it covers."))"#;
const DIRECTION: &str = r#"(contract Direction (enum [North East South West]) "A compass point.")"#;
const LEVEL: &str = r#"(contract Level (enum [Low 1 Medium 5 High 10]) "How loud.")"#;
const SHAPE: &str = r#"(contract Shape (variant (Circle f64) (Rect f64 f64) Empty) "A shape.")"#;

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

fn with(parts: &[&str]) -> String {
    parts.join("\n")
}

fn assert_values(cases: &[(String, &str)]) {
    for (source, expected) in cases {
        assert_eq!(last(source), *expected, "source: {source}");
    }
}

fn assert_codes(cases: &[(String, Code)]) {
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
fn a_trait_call_goes_to_the_impl_for_its_argument_type() {
    let square = r#"(contract Square (struct [side:f64]) "A square.")"#;
    let impls = r#"(impl Area Point (defn area [p] (* (get p :x) (get p :y))))
(impl Area Square (defn area [s] (* (get s :side) (get s :side))))"#;
    assert_values(&[
        (
            with(&[POINT, square, AREA, impls, "(area (Point :x 2.0 :y 3.0))"]),
            "6.0:f64",
        ),
        (
            with(&[
                POINT,
                square,
                AREA,
                impls,
                "(+ (area (Point :x 2.0 :y 3.0)) (area (Square :side 2.0)))",
            ]),
            "10.0:f64",
        ),
    ]);
}

#[test]
fn an_impl_must_match_its_trait() {
    let wrong_return = r#"(impl Area Point (defn area [p] "big"))"#;
    let missing = "(impl Area Point)";
    let extra = r#"(impl Area Point (defn area [p] 0.0) (defn size [p] 0.0))"#;
    let arity = "(impl Area Point (defn area [p q] 0.0))";
    assert_codes(&[
        (with(&[POINT, AREA, wrong_return]), Code::TypeMismatch),
        (with(&[POINT, AREA, missing]), Code::ContractMismatch),
        (with(&[POINT, AREA, extra]), Code::ContractMismatch),
        (with(&[POINT, AREA, arity]), Code::ContractMismatch),
    ]);
}

#[test]
fn trait_rules_are_checked_before_anything_runs() {
    let impl_point = "(impl Area Point (defn area [p] 0.0))";
    assert_codes(&[
        (with(&[POINT, AREA, "(area 1.0)"]), Code::MissingTrait),
        (
            with(&[POINT, AREA, "(area (Point :x 1.0 :y 1.0))"]),
            Code::MissingTrait,
        ),
        (
            r#"(trait Make "Made from nothing." (contract make [] Self "Make one."))"#.to_string(),
            Code::BadForm,
        ),
        (
            with(&[POINT, AREA, impl_point, impl_point]),
            Code::AlreadyDefined,
        ),
        (
            with(&[AREA, r#"(contract area [i64] f64 "Another area.")"#]),
            Code::AlreadyDefined,
        ),
        (
            with(&[POINT, "(impl Nope Point (defn area [p] 0.0))"]),
            Code::UnknownName,
        ),
        (with(&[POINT, "(impl Copy Point)"]), Code::BadForm),
        (
            with(&[POINT, AREA, impl_point, "(clear Area)"]),
            Code::ClearWhileUsed,
        ),
    ]);
}

#[test]
fn doc_prints_a_trait_and_its_contracts() {
    let runs = run_steps(&[AREA, "(doc Area)", "(doc area)"]);
    assert_eq!(runs[1].text, "Things with an area.");
    assert_eq!(runs[2].text, "How much space it covers.");
}

#[test]
fn equal_comes_from_an_impl_or_from_at_equal() {
    let impl_equal = "(impl Equal Point (defn == [a b] (== (get a :x) (get b :x))))";
    let pair = r#"@(derive Equal)
(contract Pair (struct [a:i64 b:i64]) "Two numbers.")"#;
    let both = r#"@(derive Copy Equal)
(contract Pair (struct [a:i64 b:i64]) "Two numbers.")"#;
    assert_values(&[
        (
            with(&[
                POINT,
                impl_equal,
                "(== (Point :x 1.0 :y 2.0) (Point :x 1.0 :y 9.0))",
            ]),
            "true:bool",
        ),
        (
            with(&[
                POINT,
                impl_equal,
                "(!= (Point :x 1.0 :y 2.0) (Point :x 1.0 :y 9.0))",
            ]),
            "false:bool",
        ),
        (
            with(&[
                POINT,
                impl_equal,
                "(== [(Point :x 1.0 :y 2.0)] [(Point :x 1.0 :y 5.0)])",
            ]),
            "true:bool",
        ),
        (
            with(&[pair, "(== (Pair :a 1 :b 2) (Pair :a 1 :b 2))"]),
            "true:bool",
        ),
        (
            with(&[pair, "(!= (Pair :a 1 :b 2) (Pair :a 1 :b 3))"]),
            "true:bool",
        ),
        (
            with(&[both, "(def p (Pair :a 1 :b 2))", "(def q p)", "(== p q)"]),
            "true:bool",
        ),
    ]);
}

#[test]
fn equal_is_never_assumed() {
    let held = r#"@(derive Equal)
(contract Held (struct [p:Point]) "Holds a point.")"#;
    let impl_equal = "(impl Equal Pair (defn == [a b] true))";
    let pair = r#"@(derive Equal)
(contract Pair (struct [a:i64 b:i64]) "Two numbers.")"#;
    assert_codes(&[
        (
            with(&[POINT, "(== (Point :x 1.0 :y 2.0) (Point :x 1.0 :y 2.0))"]),
            Code::MissingTrait,
        ),
        (with(&[POINT, held]), Code::MissingTrait),
        (with(&[pair, impl_equal]), Code::AlreadyDefined),
        (
            "(impl Equal i64 (defn == [a b] true))".to_string(),
            Code::AlreadyDefined,
        ),
    ]);
}

#[test]
fn comp_is_built_from_compare() {
    let impl_comp = "(impl Comp Point (defn compare [a b] (compare (get a :x) (get b :x))))";
    let small = "(Point :x 1.0 :y 9.0)";
    let big = "(Point :x 2.0 :y 0.0)";
    // <= and >= are "less, or equal", so they need Equal too, as Rust's
    // PartialOrd needs PartialEq
    let equal_point = format!("@(derive Equal) {POINT}");
    assert_values(&[
        ("(compare 1 2)".to_string(), "Order/Less:Order"),
        ("(compare 'b' 'a')".to_string(), "Order/Greater:Order"),
        ("Order/Equal".to_string(), "Order/Equal:Order"),
        (
            with(&[POINT, impl_comp, &format!("(< {small} {big})")]),
            "true:bool",
        ),
        (
            with(&[&equal_point, impl_comp, &format!("(>= {small} {big})")]),
            "false:bool",
        ),
        (
            with(&[&equal_point, impl_comp, &format!("(<= {small} {small})")]),
            "true:bool",
        ),
    ]);
    assert_codes(&[
        (
            with(&[POINT, "(< (Point :x 1.0 :y 2.0) (Point :x 1.0 :y 2.0))"]),
            Code::MissingTrait,
        ),
        ("(clear Order)".to_string(), Code::BadForm),
    ]);
}

#[test]
fn show_and_repr_change_how_a_type_prints() {
    let show = r#"(impl Show Point (defn show [p] "a point"))"#;
    let repr = r#"(impl Repr Point (defn repr [p] "P"))"#;
    let p = "(def p (Point :x 1.0 :y 2.0))";
    assert_values(&[
        (with(&[POINT, show, p, "(println (show p))"]), "a point"),
        (with(&[POINT, show, p, "p"]), "(Point :x 1.0 :y 2.0):Point"),
        (with(&[POINT, repr, p, "p"]), "P:Point"),
        (with(&[POINT, repr, p, "(println (show p))"]), "P"),
        (
            with(&[POINT, repr, p, "[p (Point :x 3.0 :y 4.0)]"]),
            "[P P]:Vector<Point>",
        ),
        (
            with(&[
                POINT,
                repr,
                p,
                "(do (print (show [p])) (print \" \") (println (show 1)))",
            ]),
            "[P] 1",
        ),
        (with(&[POINT, repr, show, p, "(show p)"]), "\"a point\":str"),
    ]);
}

#[test]
fn an_enum_is_a_name_with_a_fixed_number() {
    assert_values(&[
        (
            with(&[DIRECTION, "Direction/East"]),
            "Direction/East:Direction",
        ),
        (
            with(&[DIRECTION, "(i64 Direction/West)"]),
            "(Ok 3):Result<i64 str>",
        ),
        (
            with(&[LEVEL, "(i64 Level/Medium)"]),
            "(Ok 5):Result<i64 str>",
        ),
        (
            with(&[DIRECTION, "(== Direction/North Direction/North)"]),
            "true:bool",
        ),
        (with(&[LEVEL, "(< Level/High Level/Low)"]), "false:bool"),
        (
            with(&[LEVEL, "(compare Level/Low Level/High)"]),
            "Order/Less:Order",
        ),
        (
            with(&[DIRECTION, "(def a Direction/North)", "(def b a)", "a"]),
            "Direction/North:Direction",
        ),
        (
            with(&[
                DIRECTION,
                "(match Direction/East Direction/North 1 Direction/East 2 _ 0)",
            ]),
            "2:i64",
        ),
        (
            with(&[
                DIRECTION,
                "(match Direction/South Direction/North 1 Direction/East 2 Direction/South 3 Direction/West 4)",
            ]),
            "3:i64",
        ),
    ]);
    assert_codes(&[
        (
            r#"(contract L (enum [Low 1 Medium]) "Half numbered.")"#.to_string(),
            Code::BadForm,
        ),
        (
            r#"(contract L (enum [Low 1 High 1]) "Same number twice.")"#.to_string(),
            Code::BadForm,
        ),
        (
            r#"(contract L (enum [Low Low]) "Same name twice.")"#.to_string(),
            Code::BadForm,
        ),
        (with(&[DIRECTION, "Direction/Up"]), Code::UnknownName),
        (
            with(&[DIRECTION, "(match Direction/East Direction/North 1)"]),
            Code::MatchNotExhaustive,
        ),
    ]);
}

#[test]
fn a_variant_carries_data_in_its_cases() {
    let area = "(match s (Shape/Circle r) (* 3.0 r r) (Shape/Rect w h) (* w h) Shape/Empty 0.0)";
    let copy_shape = r#"@(derive Copy Equal)
(contract Shape (variant (Circle f64) (Rect f64 f64) Empty) "A shape.")"#;
    assert_values(&[
        (
            with(&[SHAPE, "(Shape/Rect 2.0 3.0)"]),
            "(Shape/Rect 2.0 3.0):Shape",
        ),
        (with(&[SHAPE, "Shape/Empty"]), "Shape/Empty:Shape"),
        (
            with(&[SHAPE, "(def s (Shape/Rect 2.0 3.0))", area]),
            "6.0:f64",
        ),
        (
            with(&[SHAPE, "(def s (Shape/Circle 1.0))", area]),
            "3.0:f64",
        ),
        (
            with(&[
                SHAPE,
                "(def s Shape/Empty)",
                "(match s (Shape/Rect _ h) h _ 1.0)",
            ]),
            "1.0:f64",
        ),
        (
            with(&[
                copy_shape,
                "(def s (Shape/Circle 1.0))",
                "(def t s)",
                "(== s t)",
            ]),
            "true:bool",
        ),
        (
            with(&[copy_shape, "(== (Shape/Circle 1.0) (Shape/Rect 1.0 1.0))"]),
            "false:bool",
        ),
    ]);
    assert_codes(&[
        (with(&[SHAPE, "(Shape/Rect 1.0)"]), Code::WrongArgumentCount),
        (with(&[SHAPE, "Shape/Rect"]), Code::WrongArgumentCount),
        (
            with(&[SHAPE, r#"(Shape/Circle "big")"#]),
            Code::TypeMismatch,
        ),
        (with(&[SHAPE, "(Shape/Square 1.0)"]), Code::UnknownName),
        (
            with(&[SHAPE, "(def s Shape/Empty)", "(match s (Shape/Circle r) r)"]),
            Code::MatchNotExhaustive,
        ),
        (
            with(&[
                SHAPE,
                "(def s Shape/Empty)",
                "(match s (Shape/Rect w) w _ 0.0)",
            ]),
            Code::BadForm,
        ),
        (
            with(&[
                SHAPE,
                DIRECTION,
                "(def s Shape/Empty)",
                "(match s Direction/North 1 _ 0)",
            ]),
            Code::TypeMismatch,
        ),
        (
            with(&[SHAPE, "(def s (Shape/Circle 1.0))", "(def t s)", "s"]),
            Code::UseAfterMove,
        ),
        (
            with(&[SHAPE, "(== Shape/Empty Shape/Empty)"]),
            Code::MissingTrait,
        ),
        (
            r#"@(derive Copy)
(contract Named (variant (Name Vector<i64>) Nobody) "A name.")"#
                .to_string(),
            Code::CopyNotAllowed,
        ),
    ]);
}

#[test]
fn a_token_reader_uses_all_three() {
    let source = r#"(contract Kind (enum [Digit Letter Other]) "What a character is.")
(contract Token (variant (Number i64) (Word char) Skip) "One piece of input.")
(trait Weight "Things that add up." (contract weight [Self] i64 "How much it counts."))
(impl Weight Token
  (defn weight [t]
    (match t
      (Token/Number n) n
      (Token/Word _) 1
      Token/Skip 0)))
(contract kind-of [char] Kind "Sort a character.")
(defn kind-of [c]
  (if (and (>= c '0') (<= c '9'))
    Kind/Digit
    (if (== c ' ') Kind/Other Kind/Letter)))
(contract total [str] i64 "Add up the weight of every character.")
(defn total [text]
  (var sum 0)
  (each [c text]
    (def token (match (kind-of c)
      Kind/Digit (Token/Number 2)
      Kind/Letter (Token/Word c)
      Kind/Other Token/Skip))
    (set! sum (+ sum (weight token))))
  sum)
(total "a 7 b2")"#;
    assert_eq!(last(source), "6:i64");
}

#[test]
fn an_impl_whose_bound_needs_itself_does_not_fit_instead_of_asking_without_end() {
    let needs_itself = r#"(trait Foo "Things with a foo." (contract foo [Self] i64 "A number."))
(impl Foo T [T:Foo] (defn foo [x] 1))
(foo 1)"#;
    let need_each_other = r#"(trait A "a" (contract a-of [Self] i64 "a"))
(trait B "b" (contract b-of [Self] i64 "b"))
(impl B T [T:A] (defn b-of [x] 1))
(impl A T [T:B] (defn a-of [x] 2))
(a-of 1)"#;
    for source in [needs_itself, need_each_other] {
        assert_eq!(
            failure(source).kind,
            Kind::Error(Code::MissingTrait),
            "{source}"
        );
    }
    // impls that need each other through a built-in trait still check
    let through_built_in = [
        r#"(trait Foo "f" (contract foo [Self] i64 "x"))
(impl Equal T [T:Foo] (defn == [x y] true))
(impl Foo T [T:Equal] (defn foo [x] 1))
(println (show (== 1 1)))"#,
        r#"(impl Show T [T:Show] (defn show [x] "s"))
(println (show true))"#,
    ];
    for source in through_built_in {
        let result = run(source);
        assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
        assert!(result.text.ends_with("true"), "{source}\n{}", result.text);
    }
}
