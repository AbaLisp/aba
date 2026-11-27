//! Extern: contracts bound to C functions in a library, and to native
//! functions in Rust.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use lanta::session::Outcome;

use crate::support::{failure, run};

const COS: &str = r#"@(extern "C" "libm")
(contract cos [f64] f64 "Cosine.")"#;
const FREXP: &str = r#"@(extern "C" "libm" "frexp")
(contract split-float! [f64 mut i32] f64 "A fraction and a power of two.")"#;
const LIBC: &str = r#"@(extern "C")
(contract strlen [str] usize "Length of a C string.")
@(extern "C")
(contract abs [i32] i32 "Distance from zero.")
@(extern "C")
(contract malloc [usize] Ptr "Some memory.")
@(extern "C")
(contract free [Ptr] nil "Give memory back.")"#;

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn a_c_contract_calls_the_function_in_its_library() {
    let cases = [
        (format!("{COS}\n(cos 0.0)"), "1.0:f64"),
        (format!("{LIBC}\n(strlen \"hello\")"), "5:usize"),
        (format!("{LIBC}\n(abs -4)"), "4:i32"),
        (
            format!("{LIBC}\n(def p (malloc 16))\n(free p)\n(== p p)"),
            "true:bool",
        ),
        (
            format!("{FREXP}\n(var e:i32 0)\n(split-float! 8.0 e)"),
            "0.5:f64",
        ),
        (
            format!("{FREXP}\n(var e:i32 0)\n(split-float! 8.0 e)\ne"),
            "e:i32",
        ),
    ];
    for (source, expected) in &cases[..5] {
        assert_eq!(last(source), *expected, "{source}");
    }
    let (source, _) = &cases[5];
    let result = run(&format!("{source}\n(+ e 0)"));
    assert!(result.text.ends_with("4:i32"), "{}", result.text);
}

#[test]
fn a_c_contract_is_checked_against_what_c_can_take() {
    let cases = [
        (
            "@(extern \"C\" \"libnowhere\")\n(contract f [] i64 \"F.\")".to_string(),
            Code::UnknownName,
        ),
        (
            "@(extern \"C\")\n(contract no-such-function [] i64 \"F.\")".to_string(),
            Code::UnknownName,
        ),
        (
            "@(extern \"C\")\n(contract strlen [Vector<i64>] usize \"F.\")".to_string(),
            Code::UnknownType,
        ),
        (
            "@(extern \"C\")\n(contract strlen [str] Option<i64> \"F.\")".to_string(),
            Code::UnknownType,
        ),
        (
            "@(extern \"C\")\n(contract pi f64 \"F.\")".to_string(),
            Code::BadForm,
        ),
        (format!("{COS}\n(defn cos [x] x)"), Code::AlreadyDefined),
        (
            "@(extern \"Cobol\")\n(contract f [] i64 \"F.\")".to_string(),
            Code::BadForm,
        ),
    ];
    for (source, code) in cases {
        assert_eq!(failure(&source).kind, Kind::Error(code), "{source}");
    }
    // an i32 parameter takes an i32, so a literal too big for one is the
    // checker's error, as rustc refuses it
    assert_eq!(
        failure(&format!("{LIBC}\n(abs 5000000000)")).kind,
        Kind::Error(Code::LiteralOutOfRange)
    );
}

#[test]
fn aliases_preserve_c_types_in_contracts() {
    let source = r#"(contract CInt (alias i32) "C int.")
(contract Size (alias usize) "C size.")
@(extern "C")
(contract abs [CInt] CInt "Absolute value.")
@(extern "C")
(contract strlen [str] Size "String length.")
(do (abs -4) (strlen "hello"))"#;
    assert_eq!(last(source), "5:usize");
}

#[test]
fn aliases_work_in_aba_and_c_struct_fields() {
    let source = r#"(contract Count (alias i32) "A count.")
(contract AlsoCount (alias Count) "Another name for a count.")
@(extern "C" :size 4)
(contract Counter (struct [value:AlsoCount]) "A C counter.")
(contract identity [AlsoCount] Count "The same count.")
(defn identity [n] n)
(identity (get (Counter :value 7) :value))"#;
    assert_eq!(last(source), "7:i32");
}

#[test]
fn variadic_calls_promote_arguments_and_work_when_blocking() {
    for blocking in ["", ":blocking"] {
        let source = format!(
            r#"@(extern "C" "" "snprintf" :variadic 3 {blocking})
(contract format! [mut Bytes usize str i8 f32] i32 "Format numbers.")
(var b (Bytes 32))
(format! b 32 "%d/%.1f" 7 2.5)"#
        );
        assert_eq!(last(&source), "5:i32");
    }
}

// A Rust extern says where its function comes from: Aba's runtime is the
// crate "rt", with no version, and the path names the function.
#[test]
fn a_rust_extern_names_the_runtime_function_it_binds() {
    let bound = "@(extern \"Rust\" \"rt\" \"rt::read_line\")\n(contract next-line [] Option<str> \"A line.\")\n(next-line)";
    assert_eq!(last(bound), "None:Option<str>");
    for unsaid in [
        "@(extern \"Rust\") (contract println [str] nil)",
        "@(extern \"Rust\" \"println\") (contract println [str] nil)",
        "@(extern \"Rust\" \"rt\" \"println\") (contract println [str] nil)",
        "@(extern \"Rust\" \"rt\" \"rt::\") (contract println [str] nil)",
    ] {
        assert_eq!(failure(unsaid).kind, Kind::Error(Code::BadForm), "{unsaid}");
    }
}

#[test]
fn invalid_variadic_contracts_are_rejected() {
    for source in [
        "@(extern \"C\" :variadic 0) (contract f [i32] i32)",
        "@(extern \"C\" :variadic 2) (contract f [i32] i32)",
        "@(extern \"Rust\" :variadic 1) (contract f [i64] i64)",
        "@(extern \"C\" :variadic 1) (contract S (struct [x:i32]))",
        "@(extern \"C\" :variadic -1) (contract f [i32] i32)",
    ] {
        assert_eq!(failure(source).kind, Kind::Error(Code::BadForm), "{source}");
    }
}

#[test]
fn variadic_promotions_keep_narrow_range_checks_and_accept_bool() {
    let source = r#"@(extern "C" "" "snprintf" :variadic 3)
(contract format! [mut Bytes usize str i8] i32)
(var b (Bytes 32))
(format! b 32 "%d" 128)"#;
    // 128 does not fit the i8 it is passed as: the checker's error now
    assert_eq!(failure(source).kind, Kind::Error(Code::LiteralOutOfRange));
    assert_eq!(
        last(
            r#"@(extern "C" "" "snprintf" :variadic 3)
(contract format! [mut Bytes usize str bool] i32)
(var b (Bytes 32))
(format! b 32 "%d" true)"#
        ),
        "1:i32"
    );
}

#[test]
fn null_pointer_results_can_be_tested_without_dereferencing_them() {
    assert_eq!(
        last(
            r#"@(extern "C")
(contract memchr [Bytes i32 usize] Ptr)
(null? (memchr (unwrap (Bytes "abc")) 120 3))"#
        ),
        "true:bool"
    );
    assert_eq!(failure("(null? 0)").kind, Kind::Error(Code::TypeMismatch));
}
