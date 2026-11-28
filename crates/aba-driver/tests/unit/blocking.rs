//! Blocking C calls: a C function marked `:blocking` runs on a thread of
//! its own, and only the abaism that called it waits.

use std::time::{Duration, Instant};

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;
use serial_test::serial;

use crate::support::{failure, run};

const USLEEP: &str =
    "@(extern \"C\" :blocking)\n(contract usleep [u32] i32 \"Sleep, in microseconds.\")\n";

fn text(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

#[test]
// a blocking call makes a promise, which the pending count sees
#[serial]
fn a_blocking_call_gives_its_result() {
    let source =
        "@(extern \"C\" :blocking)\n(contract strlen [str] u64 \"Its length.\")\n(strlen \"abcd\")";
    assert!(text(source).ends_with("4:u64"));
}

#[test]
// a blocking call makes a promise, which the pending count sees
#[serial]
fn a_library_may_come_before_or_after_the_mark() {
    for mark in ["\"C\" :blocking \"libc\"", "\"C\" \"libc\" :blocking"] {
        let source = format!(
            "@(extern {mark})\n(contract strlen [str] u64 \"Its length.\")\n(strlen \"ab\")"
        );
        assert!(text(&source).ends_with("2:u64"), "{mark}");
    }
}

#[test]
// a blocking call makes a promise, which the pending count sees
#[serial]
fn other_abaisms_run_while_one_waits_on_a_blocking_call() {
    let source = format!(
        "{USLEEP}(def done:Chan<i64> (chan))
(def first-done (clone done))
(def second-done (clone done))
(weave (fn [] (usleep 200000) (println \"slept\") (send! first-done 1)))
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
    let source = format!(
        "{USLEEP}(def done:Chan<i64> (chan))
(for [i 0 3] (let [tx (clone done)] (weave (fn [] (usleep 300000) (send! tx i)))))
(for [i 0 3] (take! done))"
    );
    // built once first, so only the program is timed, not rustc
    text(&source);
    let started = Instant::now();
    text(&source);
    // one after another would take 900ms
    assert!(
        started.elapsed() < Duration::from_millis(750),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn an_unmarked_c_call_still_runs_on_abas_thread() {
    let source = "@(extern \"C\")
(contract usleep [u32] i32 \"Sleep, in microseconds.\")
(def done:Chan<i64> (chan))
(def first-done (clone done))
(def second-done (clone done))
(weave (fn [] (usleep 100000) (println \"slept\") (send! first-done 1)))
(weave (fn [] (println \"ran after\") (send! second-done 2)))
(take! done)
(take! done)";
    let printed = text(source);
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
    let source = format!(
        "{USLEEP}(def d (dread (fn [] (usleep 1000) 7)))
(var polls 0)
(while (and (not (done? d)) (< polls 200000)) (resume d) (set! polls (+ polls 1)))
(done? d)"
    );
    assert!(text(&source).ends_with("true:bool"), "{source}");
}

/// A `mut` argument stays lent while the call runs on its thread, and is
/// written back when it returns.
#[test]
#[serial]
fn a_blocking_call_writes_back_its_mut_arguments() {
    let out_pointer = "@(extern \"C\" \"libm\" \"frexp\" :blocking)
(contract split-float! [f64 mut i32] f64 \"A fraction and its power of two.\")
(var power:i32 0)
(do (print (show (split-float! 8.0 power))) (print \" \") (println (show power)))";
    assert!(text(out_pointer).ends_with("0.5 4"), "{out_pointer}");
    let buffer = "@(extern \"C\" \"\" \"memset\" :blocking)
(contract fill! [mut Bytes i32 usize] Ptr \"Set every byte.\")
(var b (Bytes 3))
(fill! b 9 3)
(println (show b))";
    assert!(text(buffer).ends_with("(Bytes [9 9 9])"), "{buffer}");
}

/// While an abaism waits on a blocking call, what it lent stays lent.
#[test]
#[serial]
fn a_value_lent_to_a_waiting_blocking_call_cannot_be_touched() {
    // poll with no descriptors just waits out its timeout
    let source = "@(extern \"C\" \"\" \"poll\" :blocking)
(contract wait! [mut Bytes u64 i32] i32 \"Wait, in milliseconds.\")
(var b (Bytes 8))
(def done:Chan<i64> (chan))
(weave (fn [] (wait! b 0 300) (send! done 1)))
(weave (fn [] (println (show (len b))) (send! done 2)))
(take! done)
(take! done)";
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Failed, "{}", ran.text);
    // rustc's verdict: each woven fn borrows b, and may outlive it, so
    // none can touch it while it is lent
    assert!(ran.text.contains("`b`"), "{}", ran.text);
}
