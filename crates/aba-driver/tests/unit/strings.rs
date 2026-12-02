//! Text is one type, `str`. Held by a `var`, it grows in place, as a
//! Vector does; held by a `def`, it never changes. Copies share it until
//! one changes.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn text_a_var_holds_grows_in_place() {
    let cases = [
        (
            "(var s \"\") (push! s \"ab\") (push! s 'c') s",
            r#""abc":str"#,
        ),
        ("(var s \"x\") (var t \"y\") (push! s t) s", r#""xy":str"#),
        // len counts bytes, as Rust's does: é is two
        ("(var s \"héllo\") (push! s \"!\") (len s)", "7:usize"),
        ("(var s \"a\") (push! s \"b\") (== s \"ab\")", "true:bool"),
        (
            "(var s \"a\") (push! s \"b\") (== (hash s) (hash \"ab\"))",
            "true:bool",
        ),
        (
            "(var s \"h\") (push! s 'i') (var n 0) (each [c s] (set! n (+ n 1))) n",
            "2:i64",
        ),
        // a copy taken before a push keeps the text it had
        (
            "(var s \"a\") (def t (unwrap (str s))) (push! s \"b\") t",
            r#""a":str"#,
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(last(source), expected, "{source}");
    }
    let built = r#"(var out "")
(for [i 0 10000] (push! out "ab"))
(len out)"#;
    assert_eq!(last(built), "20000:usize");
}

#[test]
fn text_changes_only_through_a_var_or_a_mut_parameter() {
    let cases = [
        ("(def s \"\") (push! s \"a\")", Code::MutArgumentNotVar),
        ("(var s \"\") (push! s 1)", Code::WrongArgumentType),
    ];
    for (source, code) in cases {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
    let shout = "(contract shout! [mut str] nil \"Add a !.\")
(def shout! (fn [s] (push! s \"!\")))
(var t \"hi\")
(shout! t)
t";
    assert_eq!(last(shout), r#""hi!":str"#);
}

#[test]
fn owned_strings_require_explicit_conversion() {
    assert_eq!(
        failure("(def s:String \"x\")").kind,
        Kind::Error(Code::TypeMismatch)
    );
    assert_eq!(failure("(String)").kind, Kind::Error(Code::UnknownName));
}

#[test]
fn text_that_grows_past_the_short_size_keeps_every_char() {
    // short text is kept inline and moves out once it grows: é is 2 bytes
    let grown = "(var s \"\")\n(for [i 0 30] (push! s 'é') (push! s \"a\"))";
    let built = "(var t \"\")\n(for [i 0 30] (push! t \"éa\"))";
    // len counts bytes, as Rust's does: 30 é of 2 bytes and 30 a
    let length = crate::support::run(&format!("{grown}\n(len s)"));
    assert!(length.text.ends_with("90:usize"), "{}", length.text);
    let same = crate::support::run(&format!("{grown}\n{built}\n(== s t)"));
    assert!(same.text.ends_with("true:bool"), "{}", same.text);
    let edge = crate::support::run("(var s \"0123456789012345678901\")\n(push! s 'é')\ns");
    assert!(
        edge.text.ends_with("\"0123456789012345678901é\":str"),
        "{}",
        edge.text
    );
}
