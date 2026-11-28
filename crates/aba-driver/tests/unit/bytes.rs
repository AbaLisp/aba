//! Bytes: raw bytes that grow in place, and how they cross to C.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

/// What the last line of a run printed.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn bytes_are_made_empty_zeroed_or_from_text() {
    for (source, printed) in [
        ("(Bytes)", "(Bytes []):Bytes"),
        ("(Bytes 3)", "(Bytes [0 0 0]):Bytes"),
        ("(Bytes \"hi\")", "(Ok (Bytes [104 105])):Result<Bytes str>"),
        (
            "(var s \"\") (push! s 'é') (Bytes s)",
            "(Ok (Bytes [195 169])):Result<Bytes str>",
        ),
    ] {
        assert_eq!(last(source), printed, "{source}");
    }
}

// A str's bytes read in place, as Rust's s.as_bytes().get(i): no copy, and
// None past the end. 'é' is two bytes, so the offsets are bytes, not chars.
#[test]
fn a_str_gives_its_bytes_by_offset() {
    for (source, printed) in [
        ("(get \"hi\" 0)", "(Some 104):Option<u8>"),
        ("(get \"héllo\" 1)", "(Some 195):Option<u8>"),
        ("(get \"héllo\" 2)", "(Some 169):Option<u8>"),
        ("(get \"hi\" 2)", "None:Option<u8>"),
        (
            "(def s \"abc\") (get s (- (len s) 1))",
            "(Some 99):Option<u8>",
        ),
    ] {
        assert_eq!(last(source), printed, "{source}");
    }
    // an offset is a usize, so one before the start is never read: the
    // checker refuses it, as rustc refuses a negative usize
    let before = failure("(get \"hi\" -1)");
    assert_eq!(before.kind, Kind::Error(Code::LiteralOutOfRange));
    assert!(before.headline.contains("-1"), "{}", before.headline);
    // a str is read here, never changed: put! still refuses one
    assert!(
        failure("(var s \"hi\") (put! s 0 104)")
            .headline
            .contains("wrong")
    );
}

// a size is a usize, so a negative one is the checker's error
#[test]
fn a_negative_size_is_refused() {
    let found = failure("(Bytes -1)");
    assert_eq!(found.kind, Kind::Error(Code::LiteralOutOfRange));
    assert!(found.headline.contains("-1"), "{}", found.headline);
}

#[test]
fn bytes_are_read_and_changed_like_a_vector_of_u8() {
    let steps = "(var b (Bytes 2))
(put! b 0 255)
(push! b 7)
(do (print (show (len b))) (print \" \") (print (show (get b 0))) (print \" \") (print (show (get b 2))) (print \" \") (println (show (get b 3))))
(do (print (show (pop! b))) (print \" \") (println (show (len b))))";
    let ran = run(steps);
    assert_eq!(ran.outcome, Outcome::Ran, "{}", ran.text);
    let lines: Vec<&str> = ran.text.lines().filter(|l| !l.starts_with("b:")).collect();
    assert_eq!(lines, ["3 (Some 255) (Some 7) None", "(Some 7) 2"]);
}

// an item is a u8, so a number past a byte is the checker's error
#[test]
fn an_item_past_a_byte_is_refused() {
    for source in [
        "(var b (Bytes 1))\n(put! b 0 256)",
        "(var b (Bytes))\n(push! b 300)",
    ] {
        let found = failure(source);
        assert_eq!(
            found.kind,
            Kind::Error(Code::LiteralOutOfRange),
            "{source}: {}",
            found.headline
        );
        assert!(
            found.headline.contains("does not fit in u8"),
            "{source}: {}",
            found.headline
        );
    }
}

#[test]
fn bytes_turn_back_into_text_when_they_are_utf8() {
    assert_eq!(
        last("(str (unwrap (Bytes \"hi\")))"),
        "(Ok \"hi\"):Result<str str>"
    );
    let bad = last("(var b (Bytes 1))\n(put! b 0 255)\n(str b)");
    assert!(bad.starts_with("(Err "), "{bad}");
}

#[test]
fn bytes_compare_and_hash_by_their_contents() {
    assert_eq!(last("(== (Bytes \"ab\") (Bytes \"ab\"))"), "true:bool");
    assert_eq!(last("(== (Bytes \"ab\") (Bytes \"ba\"))"), "false:bool");
    assert_eq!(
        last("(== (hash (Bytes \"ab\")) (hash (Bytes \"ab\")))"),
        "true:bool"
    );
}

const MEMSET: &str = "@(extern \"C\" \"\" \"memset\")
(contract fill! [mut Bytes i32 usize] Ptr \"Set every byte.\")\n";

#[test]
fn a_mut_bytes_is_changed_in_place_by_c() {
    let source = format!("{MEMSET}(var b (Bytes 4))\n(fill! b 7 4)\nb");
    assert_eq!(last(&source), "(Bytes [7 7 7 7]):Bytes");
}

#[test]
fn c_reads_a_copy_of_bytes_passed_to_read() {
    // memset through a read parameter changes only the copy C was given
    let source = "@(extern \"C\" \"\" \"memset\")
(contract peek [Bytes i32 usize] Ptr \"Writes, though it should not.\")
(var b (unwrap (Bytes \"ab\")))
(peek b 0 2)
b";
    assert_eq!(last(source), "(Bytes [97 98]):Bytes");
}

#[test]
fn bytes_cannot_come_back_from_c() {
    let found = failure("@(extern \"C\")\n(contract give [] Bytes \"F.\")");
    assert!(found.headline.contains("Bytes"), "{}", found.headline);
}

#[test]
fn an_empty_bytes_reaches_c_as_null() {
    // memset gives back the pointer it was given
    let source = format!("{MEMSET}(var b (Bytes 0))\n(null? (fill! b 0 0))");
    let result = run(&source);
    assert!(result.text.ends_with("true:bool"), "{}", result.text);
}
