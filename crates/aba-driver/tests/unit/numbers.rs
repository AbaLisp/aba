//! Numbers: Rust's widths, each Rust's own type in the Rust Aba writes.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

/// What the last line of a run printed, after checking it ran.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn every_width_holds_its_own_numbers_and_adds_in_its_own_type() {
    for (source, printed) in [
        ("(def a:i8 -128) a", "-128:i8"),
        ("(def a:i16 300) (+ a a)", "600:i16"),
        ("(def a:i32 7) (* a 6)", "42:i32"),
        (
            "(def a:i128 9223372036854775807) (* a 4)",
            "36893488147419103228:i128",
        ),
        ("(def a:isize -3) a", "-3:isize"),
        ("(def a:u8 200) (+ a 55)", "255:u8"),
        ("(def a:u16 65535) a", "65535:u16"),
        ("(def a:u32 4294967295) a", "4294967295:u32"),
        (
            "(def a:u128 18446744073709551615) (+ a 1)",
            "18446744073709551616:u128",
        ),
        ("(def a:usize 5) a", "5:usize"),
        ("(def a:f32 1.5) (* a 2.0)", "3.0:f32"),
        ("(def a:f64 5.5) (% a 2.0)", "1.5:f64"),
    ] {
        assert_eq!(last(source), printed, "{source}");
    }
}

#[test]
fn a_number_that_does_not_fit_its_type_is_refused_before_it_runs() {
    for source in [
        "(def a:u8 256)",
        "(def a:i8 -129)",
        "(def a:u32 -1)",
        "(def a:usize -1)",
        "(get [1 2] -1)",
        "(Bytes -1)",
    ] {
        let found = failure(source);
        assert_eq!(
            found.kind,
            Kind::Error(Code::LiteralOutOfRange),
            "{source}: {}",
            found.headline
        );
    }
}

#[test]
fn an_overflow_panics_in_every_width() {
    let found = failure("(def a:u8 255) (+ a 1)");
    assert!(found.headline.contains("u8 overflow"), "{}", found.headline);
}

#[test]
fn widths_never_mix() {
    let found = failure("(def a:u8 1) (def b:i64 2) (+ a b)");
    assert_eq!(found.kind, Kind::Error(Code::WrongArgumentType));
}

#[test]
fn calling_a_width_converts_to_it_as_a_result() {
    for (source, printed) in [
        (
            "(u8 300)",
            r#"(Err "300 does not fit in u8"):Result<u8 str>"#,
        ),
        ("(u8 255)", "(Ok 255):Result<u8 str>"),
        ("(i8 -1.5)", "(Ok -1):Result<i8 str>"),
        (
            "(u8 256.0)",
            r#"(Err "256.0 does not fit in u8"):Result<u8 str>"#,
        ),
        ("(f32 2)", "(Ok 2.0):Result<f32 str>"),
        ("(u32 'é')", "(Ok 233):Result<u32 str>"),
        ("(u8 'é')", "(Ok 233):Result<u8 str>"),
        (
            "(u8 '€')",
            r#"(Err "8364 does not fit in u8"):Result<u8 str>"#,
        ),
        ("(def n:u8 97) (char n)", "(Ok 'a'):Result<char str>"),
    ] {
        assert_eq!(last(source), printed, "{source}");
    }
}

// As Rust: v.len() is a usize, and so is an index.
#[test]
fn len_gives_a_usize_and_an_index_takes_one() {
    for (source, printed) in [
        ("(len [1 2 3])", "3:usize"),
        ("(len \"héllo\")", "6:usize"),
        ("(get [10 20] 1)", "(Some 20):Option<i64>"),
        ("(get [10 20] (- 2 1))", "(Some 20):Option<i64>"),
        ("(Bytes 2)", "(Bytes [0 0]):Bytes"),
        ("(get \"hé\" 1)", "(Some 195):Option<u8>"),
    ] {
        assert_eq!(last(source), printed, "{source}");
    }
    let found = failure("(def i:i64 0) (get [1] i)");
    assert_eq!(found.kind, Kind::Error(Code::WrongArgumentType));
}

// As Rust's `let mut i = 0; while i < v.len()`: the later use says what
// i is, and a number nothing says more of is an i64.
#[test]
fn a_number_with_no_type_is_what_a_later_use_in_its_block_says() {
    for (source, printed) in [
        (
            "(contract f [str] usize \"F.\") (def f (fn [s] (var i 0) (loop (if (< i (len s)) (set! i (+ i 1)) (break))) i)) (f \"abc\")",
            "3:usize",
        ),
        (
            "(contract f [Vector<i64>] i64 \"F.\") (def f (fn [v] (def stop 2) (var i 0) (var total 0) (loop (if (< i stop) (do (match (get v i) (Some n) (set! total (+ total n)) None nil) (set! i (+ i 1))) (break))) total)) (f [4 5 6])",
            "9:i64",
        ),
        (
            "(contract f [] usize \"F.\") (def f (fn [] (var v [1]) (push! v (len \"ab\")) (len v))) (f)",
            "2:usize",
        ),
        (
            "(contract f [] i64 \"F.\") (def f (fn [] (var k 0) (set! k (+ k 2)) k)) (f)",
            "2:i64",
        ),
    ] {
        assert_eq!(last(source), printed, "{source}");
    }
}

#[test]
fn a_c_call_uses_the_width_declared_in_the_header() {
    let dependency = crate::support::c_fixture_dependency();
    let source = format!(
        r#"{dependency}
@[unsafe (extern "C" native "absolute")]
(contract c-abs (c-function))
(unsafe (c-abs -5))"#
    );
    assert_eq!(last(&source), "5:i32");
    let found = failure(&format!("{source}\n(unsafe (c-abs 9999999999))"));
    assert_eq!(found.kind, Kind::Error(Code::LiteralOutOfRange));
}
