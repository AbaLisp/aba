//! Abaisms: dreads woven into a scheduler, many to one thread, talking
//! over channels, as goroutines do.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run, run_steps};

fn text(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

#[test]
fn a_woven_abaism_runs_once_the_form_has_done_its_own_part() {
    let ran = text(r#"(do (weave (fn [] (println "second"))) (println "first"))"#);
    assert_eq!(ran.lines().collect::<Vec<_>>(), ["first", "second"]);
}

#[test]
fn abaisms_talk_over_channels() {
    let ping =
        "(def ch:Chan<i64> (chan))\n(def tx (clone ch))\n(weave (fn [] (send! tx 42)))\n(take! ch)";
    assert!(text(ping).ends_with("42:i64"));
    let buffered = r#"(def ch:Chan<i64> (chan 3))
(def tx (clone ch))
(weave (fn [] (for [i 1 6] (send! tx i))))
(var total 0)
(for [i 0 5] (set! total (+ total (take! ch))))
total"#;
    assert!(text(buffered).ends_with("15:i64"));
    let pipeline = r#"(def numbers:Chan<i64> (chan))
(def squares:Chan<i64> (chan))
(def numbers-in (clone numbers))
(def squares-in (clone squares))
(weave (fn [] (for [i 1 4] (send! numbers-in i))))
(weave (fn [] (for [i 1 4] (let [n (take! numbers)] (send! squares-in (* n n))))))
(var seen:Vector<i64> [])
(for [i 0 3] (push! seen (take! squares)))
seen"#;
    assert!(text(pipeline).ends_with("[1 4 9]:Vector<i64>"));
}

// A channel moves as Rust's `Arc` does: a fn given to weave takes it, as
// `thread::spawn(move || ..)` does, and `(clone ch)` gives a handle of its
// own. Going over one lends it, as `rx.iter()` does.
#[test]
fn a_channel_moves_and_clone_shares_it() {
    let moved = failure("(def ch:Chan<i64> (chan))\n(weave (fn [] (send! ch 1)))\n(take! ch)");
    assert_eq!(moved.kind, Kind::Error(Code::UseAfterMove), "{moved:?}");
    // a clone made inside the fn still names ch there, so ch is taken
    let cloned_inside =
        "(def ch:Chan<i64> (chan))\n(weave (fn [] (send! (clone ch) 1)))\n(take! ch)";
    assert_eq!(failure(cloned_inside).kind, Kind::Error(Code::UseAfterMove));
    let shared =
        "(def ch:Chan<i64> (chan))\n(def tx (clone ch))\n(weave (fn [] (send! tx 1)))\n(take! ch)";
    assert!(text(shared).ends_with("1:i64"));
    // the last use of a top-level channel may give it away
    let last = "(def ch:Chan<i64> (chan 1))\n(weave (fn [] (send! ch 1)))\n\"end\"";
    assert!(text(last).ends_with("\"end\":str"));
    let lent = "(def ch:Chan<i64> (chan 2))\n(send! ch 4)\n(close! ch)\n(each [x ch] (println (show x)))\n(close! ch)";
    assert_eq!(
        failure(lent).kind,
        Kind::Panic,
        "going over ch leaves it usable"
    );
}

#[test]
fn many_abaisms_share_one_thread() {
    let source = r#"(def ch:Chan<i64> (chan 10))
(for [i 0 1000] (let [n i tx (clone ch)] (weave (fn [] (send! tx n)))))
(var total 0)
(for [i 0 1000] (set! total (+ total (take! ch))))
total"#;
    assert!(text(source).ends_with("499500:i64"));
}

#[test]
fn abaisms_take_turns_at_yield() {
    let source = r#"(contract worker [own str] nil "Say its name twice, pausing between.")
(def worker (fn [name] (weave (fn [] (do (print (show name)) (print " ") (println (show 1))) (yield) (do (print (show name)) (print " ") (println (show 2)))))))
(do (worker "a") (worker "b"))"#;
    let printed: Vec<String> = text(source)
        .lines()
        .filter(|l| l.len() == 3)
        .map(str::to_string)
        .collect();
    assert_eq!(printed, ["a 1", "b 1", "a 2", "b 2"]);
}

#[test]
fn a_waiting_abaism_is_woken_by_a_later_form() {
    let runs = run_steps(&[
        "(def ch:Chan<i64> (chan))\n(def rx (clone ch))",
        "(weave (fn [] (println (show (take! rx)))))",
        "(send! ch 7)",
    ]);
    assert_eq!(runs[1].text, "");
    assert_eq!(runs[2].text, "7");
}

#[test]
fn waiting_with_nothing_to_wake_it_panics() {
    let deadlock = failure("(def ch:Chan<i64> (chan))\n(take! ch)");
    assert_eq!(deadlock.kind, Kind::Panic);
    assert!(
        deadlock.headline.contains("deadlock"),
        "{}",
        deadlock.headline
    );
    let errors = [
        // a size is a usize, so a negative one is refused before it runs
        ("(def ch:Chan<i64> (chan -1))", Code::LiteralOutOfRange),
        ("(def ch (chan))", Code::UnknownItemType),
        (
            "(def ch:Chan<i64> (chan))\n(send! ch \"x\")",
            Code::WrongArgumentType,
        ),
        ("(weave 1)", Code::WrongArgumentType),
        ("(take! 1)", Code::WrongArgumentType),
    ];
    for (source, code) in errors {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
}
