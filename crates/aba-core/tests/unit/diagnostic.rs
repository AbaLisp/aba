use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Call, Colour, Diagnostic};
use aba_core::errors::span::{Sources, Span};

#[test]
fn an_error_renders_in_rusts_layout() {
    let mut sources = Sources::new();
    let id = sources.add(r#"(double "a")"#);
    let error = Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
        .at(Span::new(id, 8, 11))
        .label("expected `i64`, found `String`")
        .note("`double` is (contract double [i64] -> i64)")
        .help("pass a number: (double 2)");
    let expected = concat!(
        "error[E0001]: wrong argument type\n",
        " --> input:1:9\n",
        "  |\n",
        "1 | (double \"a\")\n",
        "  |         ^^^ expected `i64`, found `String`\n",
        "  |\n",
        "  = note: `double` is (contract double [i64] -> i64)\n",
        "  = help: pass a number: (double 2)\n",
    );
    assert_eq!(error.render(&sources, Colour::Off), expected);
}

#[test]
fn the_position_counts_lines_and_columns_from_one() {
    let mut sources = Sources::new();
    sources.add("(+ 1 2)");
    let id = sources.add("(def a 1)\n(+ a \"x\")");
    let error = Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
        .at(Span::new(id, 15, 18))
        .help("pass a number");
    let text = error.render(&sources, Colour::Off);
    assert!(text.contains(" --> input:2:6\n"), "{text}");
    assert!(text.contains("2 | (+ a \"x\")\n"), "{text}");
    assert!(text.contains("  |      ^^^\n"), "{text}");
}

#[test]
fn an_error_with_no_place_has_no_source_lines() {
    let sources = Sources::new();
    let error = Diagnostic::error(Code::UnknownCode, "unknown error code `E9999`")
        .help("codes look like E0001");
    let expected = concat!(
        "error[E0021]: unknown error code `E9999`\n",
        " = help: codes look like E0001\n",
    );
    assert_eq!(error.render(&sources, Colour::Off), expected);
}

#[test]
fn a_panic_lists_at_most_five_calls_newest_first() {
    let mut sources = Sources::new();
    let id = sources.add("(f1)\n(f2)\n(f3)\n(f4)\n(f5)\n(f6)\n(f7)");
    let calls = (1..=7)
        .map(|n| Call {
            function: format!("g{n}"),
            span: Span::new(id, (n - 1) * 5, (n - 1) * 5 + 4),
        })
        .collect();
    let panic = Diagnostic::panic("division by zero")
        .at(Span::new(id, 0, 4))
        .calls(calls);
    let text = panic.render(&sources, Colour::Off);
    assert!(text.starts_with("panic: division by zero\n"), "{text}");
    let called: Vec<&str> = text.lines().filter(|l| l.contains("called from")).collect();
    assert_eq!(
        called,
        [
            "  = note: called from g1 (input:1:1)",
            "  = note: called from g2 (input:2:1)",
            "  = note: called from g3 (input:3:1)",
            "  = note: called from g4 (input:4:1)",
            "  = note: called from g5 (input:5:1)",
        ]
    );
}

#[test]
fn colour_codes_appear_only_when_colour_is_on() {
    let mut sources = Sources::new();
    let id = sources.add("(+ 1 \"a\")");
    let error = Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
        .at(Span::new(id, 5, 8))
        .help("pass a number");
    assert!(error.render(&sources, Colour::On).contains("\x1b["));
    assert!(!error.render(&sources, Colour::Off).contains("\x1b["));
}

#[test]
fn every_code_has_a_unique_id_and_an_explanation_with_a_fix() {
    let all = Code::all();
    assert_eq!(Code::WrongArgumentType.id(), "E0001");
    assert_eq!(Code::UnknownCode.id(), "E0021");
    assert_eq!(Code::TypeMismatch.id(), "E0014");
    assert_eq!(Code::parse("E0013"), None);
    for code in all {
        assert_eq!(Code::parse(&code.id()), Some(*code));
        let text = code.explanation();
        assert!(
            text.contains("Wrong:") && text.contains("Fixed:"),
            "{code:?}: {text}"
        );
    }
    assert_eq!(Code::parse("E9999"), None);
    assert_eq!(Code::parse("hello"), None);
}
