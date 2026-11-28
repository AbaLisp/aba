//! Printing is `aba/io`, not the core: `print`, `println`, `eprint` and
//! `eprintln` each take one `str`, and the host sees what they write as
//! events, in order with everything else a run produces.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Event;

use crate::support::{core_only, failure, run};

#[test]
fn print_adds_nothing_and_println_adds_a_newline_on_each_stream() {
    let source = r#"(print "a") (println "b") (eprint "c") (eprintln "d")"#;
    let written: Vec<Event> = run(source)
        .events
        .into_iter()
        .filter(|event| matches!(event, Event::Printed(_) | Event::PrintedError(_)))
        .collect();
    assert_eq!(
        written,
        [
            Event::Printed("a".into()),
            Event::Printed("b\n".into()),
            Event::PrintedError("c".into()),
            Event::PrintedError("d\n".into()),
        ]
    );
}

// What a native writes comes out where it was called, between the results
// of the forms around it, not after them.
#[test]
fn printed_text_comes_in_order_with_results() {
    let events = run(r#"(println "a") 1 (println "b")"#).events;
    assert_eq!(
        events,
        [
            Event::Printed("a\n".into()),
            Event::Value {
                value: "1".into(),
                ty: "i64".into()
            },
            Event::Printed("b\n".into()),
        ]
    );
}

// A value is made into text first, with show or format: print takes text.
#[test]
fn print_takes_text_only() {
    for source in ["(println 4)", "(print [1 2])", "(eprintln 'c')"] {
        assert_eq!(
            failure(source).kind,
            Kind::Error(Code::WrongArgumentType),
            "{source}"
        );
    }
    let shown = run("(println (show [1 2]))").events;
    assert_eq!(shown, [Event::Printed("[1 2]\n".into())]);
}

#[test]
fn the_core_alone_has_no_print() {
    for source in [r#"(print "x")"#, r#"(println "x")"#] {
        let ran = core_only(source);
        let failed = ran.events.iter().any(
            |event| matches!(event, Event::Failure(d) if d.kind == Kind::Error(Code::UnknownName)),
        );
        assert!(failed, "{source}: {}", ran.text);
    }
}
