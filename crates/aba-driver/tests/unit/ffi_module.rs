//! aba/ffi: memory from C, copied to and from `Bytes`, and C numbers read
//! and written at an offset in `Bytes`, as Janet's ffi module does.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

/// What the program printed, without the lines its definitions print.
fn printed(source: &str) -> Vec<String> {
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    ran.text
        .lines()
        .filter(|line| !line.contains(':') || line.starts_with('('))
        .filter(|line| !line.starts_with("(contract"))
        .map(str::to_string)
        .collect()
}

#[test]
fn numbers_are_written_and_read_at_an_offset() {
    let source = "(import aba/ffi)
(var b (Bytes 16))
(def w1 (ffi/write-i32! b 4 -5))
(def w2 (ffi/write-f64! b 8 2.5))
(do (print (show (ffi/read-i32 b 4))) (print \" \") (print (show (ffi/read-u8 b 4))) (print \" \") (println (show (ffi/read-f64 b 8))))";
    assert_eq!(printed(source), ["(Ok -5) (Ok 251) (Ok 2.5)"]);
}

#[test]
fn every_width_reads_back_what_was_written() {
    let source = "(import aba/ffi)
(var b (Bytes 8))
(def a (ffi/write-i8! b 0 -2))
(def c (ffi/write-u16! b 1 65535))
(def d (ffi/write-i16! b 3 -300))
(do (print (show (ffi/read-i8 b 0))) (print \" \") (print (show (ffi/read-u16 b 1))) (print \" \") (println (show (ffi/read-i16 b 3))))
(def e (ffi/write-u32! b 0 4000000000))
(def f (ffi/write-f32! b 4 0.5))
(do (print (show (ffi/read-u32 b 0))) (print \" \") (println (show (ffi/read-f32 b 4))))
(def g (ffi/write-i64! b 0 -9000000000))
(println (show (ffi/read-i64 b 0)))
(def h (ffi/write-u64! b 0 18000000000000000000))
(println (show (ffi/read-u64 b 0)))";
    assert_eq!(
        printed(source),
        [
            "(Ok -2) (Ok 65535) (Ok -300)",
            "(Ok 4000000000) (Ok 0.5)",
            "(Ok -9000000000)",
            "(Ok 18000000000000000000)",
        ]
    );
}

#[test]
fn reading_or_writing_past_the_end_is_an_err() {
    let source = "(import aba/ffi)
(var b (Bytes 16))
(do (print (show (ffi/read-i64 b 12))) (print \" \") (println (show (ffi/read-u8 b 16))))
(println (show (match (ffi/write-i32! b 14 1) (Ok _) \"wrote\" (Err e) e)))";
    let lines = printed(source);
    assert!(
        lines[0].starts_with("(Err ") && lines[0].contains(") (Err "),
        "{lines:?}"
    );
    assert_ne!(lines[1], "wrote", "{lines:?}");
    // an offset is a usize, so one before the start never reaches C: the
    // checker refuses it
    let before = failure("(import aba/ffi)\n(var b (Bytes 16))\n(ffi/read-u8 b -1)");
    assert_eq!(before.kind, Kind::Error(Code::LiteralOutOfRange));
}

#[test]
fn bytes_go_to_and_from_memory_c_gave() {
    let source = "(import aba/ffi)
(def p (ffi/malloc 8))
(ffi/write-ptr! p (unwrap (Bytes \"abcdefgh\")))
(println (show (== (ffi/read-ptr p 8) (unwrap (Bytes \"abcdefgh\")))))
(ffi/free p)";
    assert_eq!(printed(source), ["true"]);
}
