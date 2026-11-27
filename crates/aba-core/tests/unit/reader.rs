use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_core::errors::span::Span;
use aba_core::reader::{is_complete, read};
use aba_core::trees::form::{Form, FormKind};

/// A form as text, so a table row can say what was read in one string.
fn show(form: &Form) -> String {
    let join = |forms: &Vec<Form>| forms.iter().map(show).collect::<Vec<_>>().join(" ");
    match &form.kind {
        FormKind::List(forms) => format!("({})", join(forms)),
        FormKind::Vector(forms) => format!("[{}]", join(forms)),
        FormKind::GrowableVector(forms) => format!("![{}]", join(forms)),
        FormKind::Table(forms) => format!("{{{}}}", join(forms)),
        FormKind::Symbol(name) => name.clone(),
        FormKind::Keyword(name) => format!(":{name}"),
        FormKind::Int(n) => n.to_string(),
        FormKind::Float(x) => format!("{x}f"),
        FormKind::Str(text) => format!("{text:?}"),
        FormKind::Bool(b) => b.to_string(),
        FormKind::UInt(n) => format!("{n}u"),
        FormKind::Char(c) => format!("{c:?}"),
        FormKind::Quote(inner) => format!("`{}", show(inner)),
        FormKind::Unquote(inner) => format!(",{}", show(inner)),
        FormKind::Splice(inner) => format!(",@{}", show(inner)),
        FormKind::Annotated(names, inner) => {
            let names: Vec<String> = names.iter().map(show).collect();
            format!("@[{}] {}", names.join(" "), show(inner))
        }
    }
}

fn read_all(source: &str) -> String {
    let forms = read(source, 0).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    forms.iter().map(show).collect::<Vec<_>>().join(" ")
}

#[test]
fn reads_each_kind_of_form() {
    let cases = [
        ("42", "42"),
        ("-7", "-7"),
        ("1.5", "1.5f"),
        ("-0.5", "-0.5f"),
        (r#""hi\n""#, r#""hi\n""#),
        (r#""say \"x\"""#, r#""say \"x\"""#),
        ("true false", "true false"),
        ("name:i64", "name:i64"),
        (":key", ":key"),
        ("Vector<i64>", "Vector<i64>"),
        ("- push! empty? ^src", "- push! empty? ^src"),
        ("(+ 1 2)", "(+ 1 2)"),
        ("[1 [2]]", "[1 [2]]"),
        ("![1 ![2]]", "![1 ![2]]"),
        ("{:a 1}", "{:a 1}"),
        ("()", "()"),
        ("# a comment\n5", "5"),
        ("(+ 1 # inside\n 2)", "(+ 1 2)"),
        ("(def a 1) (def b 2)", "(def a 1) (def b 2)"),
        ("", ""),
        ("'a' '\\n'", "'a' '\\n'"),
        (
            "340282366920938463463374607431768211455",
            "340282366920938463463374607431768211455u",
        ),
        ("`(+ 1 ,x)", "`(+ 1 ,x)"),
        ("`(do ,@body)", "`(do ,@body)"),
        ("Result<i64 str>", "Result<i64 str>"),
        ("text:Ref<^src str>", "text:Ref<^src str>"),
        ("(< 1 2)", "(< 1 2)"),
        ("@copy (f)", "@[copy] (f)"),
        (
            "@[export (extern \"C\")] (f)",
            "@[export (extern \"C\")] (f)",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(read_all(source), expected, "source: {source:?}");
    }
}

#[test]
fn every_form_knows_where_it_came_from() {
    let forms = read("  (+ 1 22)", 3).unwrap();
    assert_eq!(forms[0].span, Span::new(3, 2, 10));
    let FormKind::List(items) = &forms[0].kind else {
        panic!("not a list: {:?}", forms[0]);
    };
    assert_eq!(items[2].span, Span::new(3, 7, 9));
}

#[test]
fn bad_input_is_an_error_at_the_problem() {
    let cases = [
        (")", Code::UnexpectedClose, 0..1),
        ("(+ 1 2))", Code::UnexpectedClose, 7..8),
        ("(1 ]", Code::UnexpectedClose, 3..4),
        ("(+ 1", Code::Unclosed, 0..1),
        ("[1 (2", Code::Unclosed, 3..4),
        (r#""abc"#, Code::Unclosed, 0..1),
        (
            "340282366920938463463374607431768211456",
            Code::BadLiteral,
            0..39,
        ),
        (r#""\q""#, Code::BadLiteral, 1..3),
    ];
    for (source, code, range) in cases {
        let error = read(source, 0).expect_err(source);
        assert_eq!(error.kind, Kind::Error(code), "source: {source:?}");
        assert_eq!(
            error.span,
            Some(Span::new(0, range.start, range.end)),
            "source: {source:?}"
        );
    }
}

#[test]
fn input_is_complete_once_every_bracket_and_string_closes() {
    let cases = [
        ("", true),
        ("(+ 1 2)", true),
        ("(+ 1", false),
        ("[1 {", false),
        (r#""abc"#, false),
        (r#""(""#, true),
        ("# (\n", true),
        ("(+ 1 2))", true),
        ("(f \"a\" (g", false),
    ];
    for (source, expected) in cases {
        assert_eq!(is_complete(source), expected, "source: {source:?}");
    }
}

#[test]
fn a_number_past_either_end_names_the_end_it_passed() {
    let cases = [
        (
            "340282366920938463463374607431768211456",
            "number too big for u128",
            "340282366920938463463374607431768211455",
        ),
        (
            "-170141183460469231731687303715884105729",
            "number too small for i128",
            "-170141183460469231731687303715884105728",
        ),
    ];
    for (source, headline, label) in cases {
        let error = read(source, 0).expect_err(source);
        assert_eq!(
            error.kind,
            Kind::Error(Code::BadLiteral),
            "source: {source:?}"
        );
        assert_eq!(error.headline, headline, "source: {source:?}");
        let shown = error.label.as_deref().unwrap_or_default();
        assert!(
            shown.contains(label),
            "source: {source:?}, label: {shown:?}"
        );
    }
}

#[test]
fn a_whole_number_can_be_written_in_hex_octal_or_binary() {
    let cases = [
        ("0xff", "255"),
        ("0xFF", "255"),
        ("0o644", "420"),
        ("0o170000", "61440"),
        ("0b1010", "10"),
        ("-0x10", "-16"),
        ("0x0", "0"),
        // _ between digits, as Rust allows, for reading long masks
        ("0b1111_0000", "240"),
        ("0xffff_ffff", "4294967295"),
        // Past i128, retain the full u128 value.
        (
            "0xffffffffffffffffffffffffffffffff",
            "340282366920938463463374607431768211455u",
        ),
        ("0x8000000000000000", "9223372036854775808"),
        ("-0x8000000000000000", "-9223372036854775808"),
        ("(bit-and mode 0o7777)", "(bit-and mode 4095)"),
    ];
    for (source, expected) in cases {
        assert_eq!(read_all(source), expected, "source: {source:?}");
    }
}

#[test]
fn a_bad_hex_octal_or_binary_number_is_an_error_at_it() {
    let cases = [
        // no digits after the prefix
        ("0x", "no digits after `0x`"),
        ("0b_", "no digits after `0b`"),
        // a digit the base does not have
        ("0b102", "`2` is not a binary digit"),
        ("0o8", "`8` is not an octal digit"),
        ("0xfg", "`g` is not a hex digit"),
        // the prefix is lower case, as in Rust
        ("0XFF", "`X` is not a decimal digit"),
        (
            "0x1_0000_0000_0000_0000_0000_0000_0000_0000",
            "number too big for u128",
        ),
        (
            "-0x80000000000000000000000000000001",
            "number too small for i128",
        ),
    ];
    for (source, headline) in cases {
        let error = read(source, 0).expect_err(source);
        assert_eq!(
            error.kind,
            Kind::Error(Code::BadLiteral),
            "source: {source:?}"
        );
        assert_eq!(error.headline, headline, "source: {source:?}");
        assert_eq!(
            error.span,
            Some(Span::new(0, 0, source.len())),
            "source: {source:?}"
        );
    }
}

#[test]
fn a_decimal_number_may_have_underscores_between_digits() {
    // as Rust reads 1_000_000 and 1_000.5; a leading _ makes a name
    let cases = [
        ("1_000", "1000"),
        ("1_000_000", "1000000"),
        ("-2_5", "-25"),
        ("1_000.25", "1000.25f"),
        ("18_446_744_073_709_551_615", "18446744073709551615"),
        ("_1", "_1"),
    ];
    for (source, expected) in cases {
        assert_eq!(read_all(source), expected, "source: {source:?}");
    }
}
