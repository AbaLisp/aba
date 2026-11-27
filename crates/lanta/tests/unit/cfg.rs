//! `@(cfg ...)`: a top-level form for some systems only, as Rust's
//! `#[cfg]`. On any other system the form is skipped whole: never
//! expanded or checked, so it may name what only its own system has.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use lanta::session::Outcome;

use crate::support::{failure, run};

/// The system the tests run on, as Rust names it.
const HOST: &str = std::env::consts::OS;
const ARCH: &str = std::env::consts::ARCH;
const FAMILY: &str = std::env::consts::FAMILY;

/// A system the tests do not run on.
fn other_os() -> &'static str {
    if HOST == "windows" {
        "linux"
    } else {
        "windows"
    }
}

/// An architecture the tests do not run on.
fn other_arch() -> &'static str {
    if ARCH == "aarch64" {
        "x86_64"
    } else {
        "aarch64"
    }
}

/// The last line a source printed, after checking it ran.
fn last(source: &str) -> String {
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    ran.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn a_form_for_this_system_runs_and_one_for_another_is_skipped() {
    let other = other_os();
    let source = format!(
        r#"@(cfg :os "{other}")
(def n 2)
@(cfg :os "{HOST}")
(def n 1)
n"#
    );
    assert_eq!(last(&source), "1:i64");
}

#[test]
fn a_skipped_form_is_never_checked() {
    let other = other_os();
    let source = format!(
        r#"@(cfg :os "{other}")
(only-on-that-system 1 2)
@(cfg :os "{other}")
(contract broken [Nope] Nowhere "Never read here.")
"kept""#
    );
    assert_eq!(last(&source), r#""kept":str"#);
}

#[test]
fn each_system_can_have_its_own_contract_by_one_name() {
    let other = other_os();
    let source = format!(
        r#"@[(cfg :os "{other}") (extern "C" :size 4)]
(contract Pair (struct [a:u16 b:u16]) "That system's.")
@[(cfg :os "{HOST}") (extern "C" :size 8)]
(contract Pair (struct [a:i32 b:i32]) "This system's.")
(len (unwrap (Bytes (Pair :a 1 :b 2))))"#
    );
    assert_eq!(last(&source), "8:usize");
}

#[test]
fn a_macro_call_and_a_function_can_be_for_one_system() {
    let source = format!(
        r#"@(cfg :os "{HOST}")
(contract twice [i64] i64 "Doubled.")
@(cfg :os "{HOST}")
(defn twice [n] (* n 2))
(twice 4)"#
    );
    assert_eq!(last(&source), "8:i64");
}

#[test]
fn every_key_must_match_and_a_vector_is_any_of_its_names() {
    let other = other_os();
    let other_arch = other_arch();
    let cases = [
        // all keys must match
        (format!(r#"(cfg :os "{HOST}" :arch "{ARCH}")"#), "1:i64"),
        (
            format!(r#"(cfg :os "{HOST}" :arch "{other_arch}")"#),
            "0:i64",
        ),
        // any name in a vector
        (format!(r#"(cfg :os ["{other}" "{HOST}"])"#), "1:i64"),
        (format!(r#"(cfg :os ["{other}"])"#), "0:i64"),
        (format!(r#"(cfg :family "{FAMILY}")"#), "1:i64"),
    ];
    for (cfg, expected) in cases {
        let source = format!("(var n 0)\n@{cfg}\n(set! n 1)\nn");
        assert_eq!(last(&source), expected, "{cfg}");
    }
}

#[test]
fn a_cfg_that_could_never_match_is_an_error() {
    for (source, code) in [
        // a misspelled name would skip the form everywhere, unseen
        (
            r#"@(cfg :os "linx")
(def n 1)"#,
            Code::BadForm,
        ),
        (
            r#"@(cfg :arch "x86-64")
(def n 1)"#,
            Code::BadForm,
        ),
        (
            r#"@(cfg :colour "red")
(def n 1)"#,
            Code::BadForm,
        ),
        ("@(cfg)\n(def n 1)", Code::BadForm),
        (
            r#"@(cfg :os)
(def n 1)"#,
            Code::BadForm,
        ),
        // only a top-level form is for some systems
        (r#"(do @(cfg :os "linux") (def n 1) n)"#, Code::BadForm),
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
fn target_environment_and_pointer_width_select_contracts() {
    let environment = if cfg!(target_env = "gnu") {
        "gnu"
    } else if cfg!(target_env = "musl") {
        "musl"
    } else if cfg!(target_env = "msvc") {
        "msvc"
    } else {
        ""
    };
    let width = usize::BITS;
    assert_eq!(
        last(&format!(
            r#"@(cfg :env "{environment}" :pointer-width "{width}")
(contract Word (alias usize))
(def n:Word 7)
(+ n 0)"#
        )),
        "7:usize"
    );
}

#[test]
fn required_target_reports_an_error_instead_of_skipping() {
    let other = other_os();
    let source = format!(r#"@(requires :os "{other}") (def n 1)"#);
    assert_eq!(failure(&source).kind, Kind::Error(Code::BadForm));
    assert_eq!(
        last(&format!(r#"@(requires :os "{HOST}") (def n 1) (+ n 0)"#)),
        "1:i64"
    );
}
