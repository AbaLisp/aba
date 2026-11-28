//! C structs: a struct marked `(extern "C")` is laid out as C lays it out,
//! and its fields hold plain C data only.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

/// A struct holding another and an array: C pads each field to its
/// alignment, then the whole to the largest.
const NESTED: &str = r#"@(extern "C" :size 16)
(contract Inner (struct [a:u8 b:i64]) "One byte, then 7 of padding, then 8.")
@(extern "C" :size 32)
(contract Outer (struct [c:u8 in:Inner arr:Array<u16 3>]) "c at 0, in at 8, arr at 24.")
(def o (Outer :c 1 :in (Inner :a 2 :b 3) :arr [4 5 6]))
"#;

/// The last line a source printed, after checking it ran.
fn last(source: &str) -> String {
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    ran.text.lines().last().unwrap_or("").to_string()
}

fn assert_values(cases: &[(String, &str)]) {
    for (source, expected) in cases {
        assert_eq!(last(source), *expected, "{source}");
    }
}

#[test]
fn a_struct_is_laid_out_as_c_lays_it_out() {
    assert_values(&[
        (format!("{NESTED}(len (unwrap (Bytes o)))"), "32:usize"),
        (
            format!("{NESTED}(get (unwrap (Bytes o)) 0)"),
            "(Some 1):Option<u8>",
        ),
        (
            format!("{NESTED}(get (unwrap (Bytes o)) 8)"),
            "(Some 2):Option<u8>",
        ),
        (
            format!("{NESTED}(get (unwrap (Bytes o)) 16)"),
            "(Some 3):Option<u8>",
        ),
        (
            format!("{NESTED}(get (unwrap (Bytes o)) 24)"),
            "(Some 4):Option<u8>",
        ),
        (
            format!("{NESTED}(get (unwrap (Bytes o)) 28)"),
            "(Some 6):Option<u8>",
        ),
    ]);
}

#[test]
fn a_struct_is_made_from_its_bytes_of_the_right_size() {
    assert_values(&[
        (
            format!(
                "{NESTED}(match (Outer (unwrap (Bytes o))) (Ok back) (get (get back :in) :b) (Err _) 0)"
            ),
            "3:i64",
        ),
        (
            format!("{NESTED}(match (Inner (Bytes 3)) (Ok _) \"ok\" (Err _) \"too short\")"),
            r#""too short":str"#,
        ),
    ]);
}

#[test]
fn a_number_too_big_for_its_c_field_is_refused() {
    // the field is a u8, so 300 never fits it: the checker refuses it, as
    // rustc refuses `let n: u8 = 300;`, before anything crosses
    let found = failure(
        r#"@(extern "C")
(contract Small (struct [n:u8]) "One byte.")
(Bytes (Small :n 300))"#,
    );
    assert_eq!(found.kind, Kind::Error(Code::LiteralOutOfRange));
    assert!(found.headline.contains("u8"), "{}", found.headline);
}

#[test]
fn only_plain_c_data_goes_in_a_c_struct() {
    for (source, code) in [
        // Aba's memory never reaches C
        (
            r#"@(extern "C")
(contract Named (struct [name:str]) "No.")"#,
            Code::UnknownType,
        ),
        (
            r#"@(extern "C")
(contract Many (struct [items:Vector<i32>]) "No.")"#,
            Code::UnknownType,
        ),
        // a struct inside must be a C struct too
        (
            r#"(contract Point (struct [x:f64 y:f64]) "Aba's.")
@(extern "C")
(contract Holds (struct [p:Point]) "No.")"#,
            Code::UnknownType,
        ),
        // the size check
        (
            r#"@(extern "C" :size 12)
(contract Pair (struct [a:i32 b:i64]) "16 bytes, not 12.")"#,
            Code::BadForm,
        ),
        // a struct binds to no library, and :size is for a struct
        (
            r#"@(extern "C" "libm")
(contract P (struct [a:i32]) "No.")"#,
            Code::BadForm,
        ),
        (
            r#"@(extern "C" :blocking)
(contract P (struct [a:i32]) "No.")"#,
            Code::BadForm,
        ),
        // plain data: wrap it in an Aba struct to own what it holds
        (
            r#"@(extern "C")
(contract Fd (struct [n:i32]) "No.")
(impl Drop Fd (defn drop! [f] nil))"#,
            Code::BadForm,
        ),
    ] {
        let found = failure(source);
        assert_eq!(
            found.kind,
            Kind::Error(code),
            "{source}\n{}",
            found.headline
        );
    }
}

#[test]
fn a_c_struct_too_big_for_memory_is_refused() {
    // as rustc refuses a type over isize::MAX bytes, rather than let its
    // size wrap to a small number
    let cases = [
        // 8 * (2^61 + 1) wraps to 8
        "(contract Huge (struct [a:Array<u64 2305843009213693953>]) \"Too big.\")",
        // each field fits, the whole does not
        "(contract Huge (struct [a:Array<u8 6917529027641081856> b:Array<u8 6917529027641081856>]) \"Too big.\")",
    ];
    for case in cases {
        let source = format!("@(extern \"C\")\n{case}\n(Huge (Bytes 8))");
        let diagnostic = failure(&source);
        assert_eq!(diagnostic.kind, Kind::Error(Code::BadForm), "{source}");
        assert!(
            diagnostic.headline.contains("too big"),
            "{}",
            diagnostic.headline
        );
    }
}
