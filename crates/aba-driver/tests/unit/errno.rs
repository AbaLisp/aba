//! `(errno)`: the error number the last C call left, as C's `errno`. It is
//! read on the thread that made the call, so a `:blocking` call, which runs
//! on another thread, brings its own back.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{core_only, failure};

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
fn errno_is_what_a_failing_c_call_left() {
    let source = "@(extern \"C\" \"\" \"open\")
(contract c-open [str i32] i32 \"Open a file.\")
(c-open \"/no/such/file\" 0)
(errno)";
    assert_eq!(last(source), NO_SUCH_FILE);
}

#[test]
fn a_blocking_call_brings_its_errno_back_from_its_thread() {
    let source = "@(extern \"C\" \"\" \"open\" :blocking)
(contract c-open [str i32] i32 \"Open a file.\")
(c-open \"/no/such/file\" 0)
(errno)";
    assert_eq!(last(source), NO_SUCH_FILE);
}

#[test]
fn errno_takes_nothing() {
    assert_eq!(
        failure("(errno 1)").kind,
        Kind::Error(Code::WrongArgumentCount)
    );
}
