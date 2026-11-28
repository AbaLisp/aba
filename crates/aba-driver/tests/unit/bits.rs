//! The bit operations: `bit-and`, `bit-or`, `bit-xor`, `bit-not`,
//! `shift-left` and `shift-right`, on `i64` and `u64`, in the core beside
//! `+`. What can be built from them, such as a test for a flag, is the
//! library's.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{core_only, failure};

/// The value and type a source gives, in the core alone.
fn value(source: &str) -> String {
    let ran = core_only(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    ran.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn and_or_and_xor_combine_the_bits_of_two_or_more_numbers() {
    for (source, expected) in [
        ("(bit-and 12 10)", "8:i64"),
        ("(bit-or 12 10)", "14:i64"),
        ("(bit-xor 12 10)", "6:i64"),
        // more than two, as + takes
        ("(bit-or 1 2 4 8)", "15:i64"),
        ("(bit-and 15 14 12)", "12:i64"),
        ("(bit-xor 1 3 7)", "5:i64"),
        // a negative i64 is two's complement: -1 is every bit set
        ("(bit-and -1 255)", "255:i64"),
    ] {
        assert_eq!(value(source), expected, "{source}");
    }
}

#[test]
fn not_flips_every_bit_of_its_type() {
    for (source, expected) in [
        ("(bit-not 0)", "-1:i64"),
        ("(bit-not 5)", "-6:i64"),
        ("(def z:u64 0)\n(bit-not z)", "18446744073709551615:u64"),
    ] {
        assert_eq!(value(source), expected, "{source}");
    }
}

#[test]
fn a_u64_gives_a_u64_and_its_literals_follow_it() {
    for (source, expected) in [
        ("(def m:u64 12)\n(bit-and m 10)", "8:u64"),
        ("(def m:u64 12)\n(bit-or 1 m)", "13:u64"),
        (
            "(def m:u64 1)\n(shift-left m 63)",
            "9223372036854775808:u64",
        ),
    ] {
        assert_eq!(value(source), expected, "{source}");
    }
}

#[test]
fn shifts_move_bits_and_drop_those_that_fall_off() {
    for (source, expected) in [
        ("(shift-left 1 4)", "16:i64"),
        ("(shift-right 256 4)", "16:i64"),
        ("(shift-left 5 0)", "5:i64"),
        // the top bit of an i64 is its sign
        ("(shift-left 1 63)", "-9223372036854775808:i64"),
        // bits shifted past the top are gone, as in C and Rust
        ("(shift-left -1 60)", "-1152921504606846976:i64"),
        ("(shift-right 7 1)", "3:i64"),
    ] {
        assert_eq!(value(source), expected, "{source}");
    }
}

#[test]
fn shift_right_keeps_an_i64_sign_and_fills_a_u64_with_zeros() {
    for (source, expected) in [
        ("(shift-right -16 2)", "-4:i64"),
        ("(shift-right -1 63)", "-1:i64"),
        ("(def z:u64 0)\n(shift-right (bit-not z) 60)", "15:u64"),
    ] {
        assert_eq!(value(source), expected, "{source}");
    }
}

#[test]
fn a_shift_by_a_number_outside_the_type_panics() {
    for (source, count) in [
        ("(shift-left 1 64)", "64"),
        ("(shift-right 1 64)", "64"),
        ("(shift-left 1 -1)", "-1"),
        ("(def m:u64 1)\n(shift-left m 64)", "64"),
    ] {
        let panic = failure(source);
        assert_eq!(panic.kind, Kind::Panic, "{source}");
        assert_eq!(
            panic.headline,
            format!("cannot shift by {count} bits"),
            "{source}"
        );
    }
}

#[test]
fn only_whole_numbers_of_one_type_and_the_right_count_are_taken() {
    for (source, code) in [
        ("(bit-and 1.0 2.0)", Code::WrongArgumentType),
        ("(bit-or true false)", Code::WrongArgumentType),
        ("(bit-not 1.5)", Code::WrongArgumentType),
        ("(shift-left 1.0 2)", Code::WrongArgumentType),
        (
            "(def m:u64 1)\n(def n:i64 1)\n(bit-and m n)",
            Code::WrongArgumentType,
        ),
        ("(bit-and 1)", Code::WrongArgumentCount),
        ("(bit-not 1 2)", Code::WrongArgumentCount),
        ("(shift-left 1)", Code::WrongArgumentCount),
        ("(shift-right 1 2 3)", Code::WrongArgumentCount),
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
