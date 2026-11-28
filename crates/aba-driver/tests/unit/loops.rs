//! `loop` is the core's one loop: it repeats its body until `break`.
//! `while` and `for` are macros over it, from a library or your own.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Kind};
use aba_driver::session::{Event, Outcome, Session, with_big_stack};

use crate::support::run;

/// Runs `source` in a session with no library loaded: the core alone.
fn core_only(source: &str) -> (Outcome, String, Vec<Event>) {
    let source = source.to_string();
    with_big_stack(move || {
        let mut session = Session::new();
        let mut events = Vec::new();
        let outcome = session.run(&source, &mut |e| events.push(e));
        let text: Vec<String> = events
            .iter()
            .map(|e| session.render(e, Colour::Off))
            .collect();
        (outcome, text.join("\n"), events)
    })
}

/// The value and type of a run's last form.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn loop_repeats_until_break_and_continue_starts_the_next_round() {
    let counted = "(var n 0)
(loop (set! n (+ n 1)) (if (< n 3) nil (break)))
n";
    let (outcome, text, _) = core_only(counted);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.ends_with("3:i64"), "{text}");
    let skipped = "(var n 0)
(var odd 0)
(loop
  (set! n (+ n 1))
  (if (< 5 n) (break) nil)
  (if (== (% n 2) 0) (continue) nil)
  (set! odd (+ odd 1)))
odd";
    let (outcome, text, _) = core_only(skipped);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.ends_with("3:i64"), "{text}");
}

#[test]
fn while_and_for_are_not_in_the_core() {
    for source in ["(while false nil)", "(for [i 0 3] nil)"] {
        let (outcome, text, events) = core_only(source);
        assert_eq!(outcome, Outcome::Failed, "{source}\n{text}");
        let code = events.iter().find_map(|e| match e {
            Event::Failure(d) => Some(d.kind),
            _ => None,
        });
        assert_eq!(
            code,
            Some(Kind::Error(Code::UnknownName)),
            "{source}\n{text}"
        );
    }
}

#[test]
fn library_for_and_while_count_and_skip_as_before() {
    assert_eq!(
        last("(var s 0)\n(for [i 0 5] (if (== i 2) (continue) nil) (set! s (+ s i)))\ns"),
        "8:i64"
    );
    assert_eq!(
        last(
            "(var i 0)\n(var s 0)\n(while (< i 5) (set! i (+ i 1)) (if (== i 2) (continue) nil) (set! s (+ s i)))\ns"
        ),
        "13:i64"
    );
    // the end is worked out once, before the first round
    assert_eq!(
        last(
            "(var end 3)\n(var rounds 0)\n(for [i 0 end] (set! end 10) (set! rounds (+ rounds 1)))\nrounds"
        ),
        "3:i64"
    );
}
