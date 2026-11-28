//! Text: the conversions to and from text, and aba/text, written in Aba.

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
fn calling_str_char_and_i64_converts_text() {
    let cases = [
        ("(str 1.5)", r#"(Ok "1.5"):Result<str str>"#),
        ("(str -7)", r#"(Ok "-7"):Result<str str>"#),
        ("(str 'a')", r#"(Ok "a"):Result<str str>"#),
        ("(str true)", r#"(Ok "true"):Result<str str>"#),
        (
            "(def v:Vector<char> ['h' 'i']) (str v)",
            r#"(Ok "hi"):Result<str str>"#,
        ),
        ("(i64 'a')", "(Ok 97):Result<i64 str>"),
        ("(char 98)", "(Ok 'b'):Result<char str>"),
        (
            "(char -1)",
            r#"(Err "not a char's code point"):Result<char str>"#,
        ),
        ("(def n:u64 5) (u64 n)", "(Ok 5):Result<u64 str>"),
    ];
    for (source, expected) in cases {
        assert_eq!(last(source), expected, "{source}");
    }
    for source in ["(str [1 2])", "(char 'a')", "(i64 \"1\")"] {
        assert_eq!(
            failure(source).kind,
            Kind::Error(Code::WrongArgumentType),
            "{source}"
        );
    }
}

#[test]
fn aba_text_joins_splits_and_changes_case() {
    let cases = [
        (r#"(text/concat "ab" "cd")"#, r#""abcd":str"#),
        (r#"(text/repeat "ha" 3)"#, r#""hahaha":str"#),
        (
            r#"(text/split "a,b,,c" ',')"#,
            r#"["a" "b" "" "c"]:Vector<str>"#,
        ),
        (
            r#"(text/join (text/split "a,b" ',') " - ")"#,
            r#""a - b":str"#,
        ),
        (r#"(text/upper "Hi there")"#, r#""HI THERE":str"#),
        (r#"(text/lower "Hi THERE")"#, r#""hi there":str"#),
        (r#"(text/starts-with? "hello" "he")"#, "true:bool"),
        (r#"(text/starts-with? "he" "hello")"#, "false:bool"),
        ("(text/digit? '7')", "true:bool"),
        ("(text/letter? '7')", "false:bool"),
        ("(text/space? '\\t')", "true:bool"),
        (r#"(len (text/chars "abc"))"#, "3:usize"),
    ];
    for (source, expected) in cases {
        let source = format!("(import aba/text)\n{source}");
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn unwrap_and_expect_take_the_value_out_of_a_conversion() {
    use aba_driver::session::Outcome;
    assert_eq!(crate::support::run("(unwrap (f64 3))").text, "3.0:f64");
    let failed = crate::support::run("(unwrap (u64 -1))");
    assert_eq!(failed.outcome, Outcome::Failed);
    assert!(
        failed.text.contains("-1 does not fit in u64"),
        "{}",
        failed.text
    );
    let failed = crate::support::run("(expect (u64 -1) \"a size\")");
    assert!(failed.text.contains("a size"), "{}", failed.text);
}

// \r is a carriage return, byte 13, as in Rust, in a str and in a char.
#[test]
fn a_carriage_return_is_written_with_backslash_r() {
    assert_eq!(last("(get \"a\\rb\" 1)"), "(Some 13):Option<u8>");
    assert_eq!(last("(i64 '\\r')"), "(Ok 13):Result<i64 str>");
    assert_eq!(last("(len \"\\r\\n\")"), "2:usize");
}
