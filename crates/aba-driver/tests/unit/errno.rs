//! `(errno)`: the error number the last C call left, as C's `errno`. It is
//! captured immediately after the call returns.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{c_fixture_dependency, core_only, failure};

/// What C's `open` sets errno to for a path that does not exist, on Linux
/// and macOS alike.
const NO_SUCH_FILE: &str = "2:i32";

/// The last line a core-only run printed.
fn last(source: &str) -> String {
    let ran = core_only(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    ran.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn errno_is_zero_before_any_c_call() {
    assert_eq!(last("(errno)"), "0:i32");
}

#[test]
fn errno_is_captured_from_a_c_call() {
    let dependency = c_fixture_dependency();
    let source = format!(
        r#"{dependency}
@[unsafe (extern "C" native "open_read_only")]
(contract c-open (c-function))
(unsafe (c-open "/no/such/file"))
(errno)"#
    );
    assert_eq!(last(&source), NO_SUCH_FILE);
}

#[test]
fn errno_takes_nothing() {
    assert_eq!(
        failure("(errno 1)").kind,
        Kind::Error(Code::WrongArgumentCount)
    );
}
