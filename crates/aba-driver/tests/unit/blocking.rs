//! Blocking C calls: a C function marked `:blocking` runs on a thread of
//! its own, and only the abaism that called it waits.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;
use serial_test::serial;

use crate::support::{c_fixture_dependency, failure, run};

fn sleep_binding(option: &str) -> String {
    let dependency = c_fixture_dependency();
    format!(
        r#"{dependency}
@[unsafe (extern "C" native "pause_us"{option})]
(contract usleep (c-function))
"#
    )
}

fn text(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

#[test]
#[serial]
fn a_blocking_call_gives_its_result() {
    let dependency = c_fixture_dependency();
    let source = format!(
        r#"{dependency}
@[unsafe (extern "C" native "text_length" :blocking)]
(contract strlen (c-function))
(unsafe (strlen "abcd"))"#
    );
    assert!(text(&source).ends_with("4:u64"));
}

#[test]
// a blocking call makes a promise, which the pending count sees
#[serial]
fn other_abaisms_run_while_one_waits_on_a_blocking_call() {
    let binding = sleep_binding(" :blocking");
    let source = format!(
        "{binding}(def done:Chan<i64> (chan))
(def first-done (clone done))
(def second-done (clone done))
(weave (fn [] (unsafe (usleep 200000)) (println \"slept\") (send! first-done 1)))
(weave (fn [] (println \"ran meanwhile\") (send! second-done 2)))
(take! done)
(take! done)"
    );
    let printed = text(&source);
    let ran = printed
        .find("ran meanwhile")
        .expect("the second abaism ran");
    let slept = printed.find("slept").expect("the first abaism woke");
    assert!(ran < slept, "{printed}");
}

#[test]
// a blocking call makes a promise, which the pending count sees
#[serial]
fn blocking_calls_wait_side_by_side() {
    let dependency = c_fixture_dependency();
    let source = format!(
        r#"{dependency}
@[unsafe (extern "C" native "meet_workers" :blocking)]
(contract meet-workers? (c-function))
(def done:Chan<bool> (chan))
(for [i 0 3] (let [tx (clone done)]
  (weave (fn [] (send! tx (unsafe (meet-workers?)))))))
(def first (take! done))
(def second (take! done))
(def third (take! done))
(and first (and second third))"#
    );
    assert!(text(&source).ends_with("true:bool"));
}

#[test]
fn an_unmarked_c_call_still_runs_on_abas_thread() {
    let binding = sleep_binding("");
    let source = format!(
        "{binding}(def done:Chan<i64> (chan))
(def first-done (clone done))
(def second-done (clone done))
(weave (fn [] (unsafe (usleep 100000)) (println \"slept\") (send! first-done 1)))
(weave (fn [] (println \"ran after\") (send! second-done 2)))
(take! done)
(take! done)"
    );
    let printed = text(&source);
    let slept = printed.find("slept").expect("the first abaism woke");
    let ran = printed.find("ran after").expect("the second abaism ran");
    assert!(slept < ran, "{printed}");
}

#[test]
fn blocking_mistakes_are_errors() {
    let cases = [
        // a native already gives a channel for work it finishes later
        (
            "@(extern \"Rust\" :blocking)\n(contract f [] i64 \"F.\")",
            "only a C function can be :blocking",
        ),
        (
            "@(extern \"C\" :fast)\n(contract strlen [str] u64 \"F.\")",
            "unknown extern option `:fast`",
        ),
    ];
    for (source, headline) in cases {
        let found = failure(source);
        assert_eq!(
            found.kind,
            Kind::Error(Code::BadForm),
            "{source}: {found:?}"
        );
        assert_eq!(found.headline, headline, "{source}");
    }
}

/// A dread driven by hand gets its blocking call's result on a later
/// resume, within the same form, instead of never.
#[test]
// a blocking call makes a promise, which the pending count sees
#[serial]
fn a_dread_resumed_by_hand_gets_its_blocking_result() {
    let binding = sleep_binding(" :blocking");
    let source = format!(
        "{binding}(def d (dread (fn [] (unsafe (usleep 1000)) 7)))
(var polls 0)
(while (and (not (done? d)) (< polls 200000)) (resume d) (set! polls (+ polls 1)))
(done? d)"
    );
    assert!(text(&source).ends_with("true:bool"), "{source}");
}
