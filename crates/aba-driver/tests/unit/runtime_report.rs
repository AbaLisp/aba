use aba_core::errors::span::Span;
use aba_driver::execution::ErrorReader;

#[test]
fn a_stack_overflow_is_reported_across_every_split_in_its_message() {
    let message = b"has overflowed its stack";
    for split in 1..message.len() {
        let mut reader = ErrorReader::with_stack_overflow();
        let (text, panics) = reader.feed(&message[..split], &[], &[]);
        assert!(text.is_empty(), "the possible message prefix is held");
        assert!(panics.is_empty(), "the message is not complete");
        let (text, panics) = reader.feed(&message[split..], &[], &[]);
        assert!(text.is_empty(), "the overflow message is translated");
        assert_eq!(panics.len(), 1, "one panic for split {split}");
        assert_eq!(panics[0].headline, "the stack ran out");
        assert!(reader.finish().is_empty(), "the message has been consumed");
    }
}

#[test]
fn ordinary_stderr_is_preserved_when_it_resembles_a_stack_overflow() {
    let mut reader = ErrorReader::with_stack_overflow();
    let (before, panics) = reader.feed(b"ordinary stderr has over", &[], &[]);
    assert!(panics.is_empty(), "a partial match is not a panic");
    let (after, panics) = reader.feed(b"gone away; has", &[], &[]);
    assert!(panics.is_empty(), "a failed match is not a panic");
    let end = reader.finish();
    assert_eq!(
        [before, after, end].concat(),
        b"ordinary stderr has overgone away; has"
    );
}

#[test]
fn a_panic_record_crossing_reads_keeps_its_aba_locations() {
    let mut reader = ErrorReader::with_stack_overflow();
    let span = Span::new(0, 1, 2);
    let call = Span::new(0, 4, 5);
    let places = [span, call];
    let frames = [String::from("caller")];
    let payload = "0\x1fhas overflowed its stack\x1flabel\x1fhelp\x1f0:1";
    let record = format!("\x1eX{}:{payload}", payload.len());
    let mut panics = Vec::new();
    for byte in record.as_bytes().chunks(1) {
        let (text, found) = reader.feed(byte, &places, &frames);
        assert!(text.is_empty(), "record bytes are not ordinary stderr");
        panics.extend(found);
    }
    assert_eq!(panics.len(), 1);
    assert_eq!(panics[0].headline, "has overflowed its stack");
    assert_eq!(panics[0].span, Some(span));
    assert_eq!(panics[0].calls[0].function, "caller");
    assert_eq!(panics[0].calls[0].span, call);
}

#[test]
fn the_test_runner_still_reads_only_aba_panics() {
    let mut reader = ErrorReader::default();
    let message = b"has overflowed its stack";
    let (text, panics) = reader.feed(message, &[], &[]);
    assert_eq!(text, message);
    assert!(
        panics.is_empty(),
        "the test runner leaves Rust stderr alone"
    );
}
