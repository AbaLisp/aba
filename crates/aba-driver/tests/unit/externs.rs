//! Extern: contracts bound to C functions in a library, and to native
//! functions in Rust.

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
fn aliases_work_in_aba_and_c_struct_fields() {
    let source = r#"(contract Count (alias i32) "A count.")
(contract AlsoCount (alias Count) "Another name for a count.")
@(extern "C" :size 4)
(contract Counter (struct [value:AlsoCount]) "A C counter.")
(contract identity [AlsoCount] Count "The same count.")
(def identity (fn [n] n))
(identity (get (Counter :value 7) :value))"#;
    assert_eq!(last(source), "7:i32");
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
        "@(extern \"Rust\" \"strsim 0.11\" \"strsim::levenshtein\") (contract edits [str str] usize)",
    ] {
        assert_eq!(failure(unsaid).kind, Kind::Error(Code::BadForm), "{unsaid}");
    }
}

#[test]
fn c_function_imports_require_header_contracts() {
    for annotation in [
        r#"@(extern "C")"#,
        r#"@(extern "C" "libm")"#,
        r#"@[unsafe (extern "C" "libm" "cos")]"#,
        r#"@[unsafe (extern "C" math "cos")]"#,
    ] {
        let source = format!("{annotation}\n(contract cos [f64] f64)");
        let error = failure(&source);
        assert_eq!(error.kind, Kind::Error(Code::BadForm));
        assert_eq!(
            error.headline,
            "a C import needs a named dependency and a header contract"
        );
    }
}

#[test]
fn an_unknown_foreign_language_is_rejected() {
    let error = failure(r#"@(extern "Cobol") (contract f [] i64)"#);
    assert_eq!(error.kind, Kind::Error(Code::BadForm));
    assert!(error.headline.contains("Cobol"));
}

#[test]
fn c_extern_rejects_unknown_options() {
    let error = failure(
        r#"@[unsafe (extern "C" native "absolute" :blocking)]
(contract c-abs (c-function))"#,
    );
    assert_eq!(error.kind, Kind::Error(Code::BadForm));
    assert_eq!(error.headline, "unknown extern option `:blocking`");
}
