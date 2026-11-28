//! Closing channels, taking until one closes, and select: waiting on
//! whichever of several channels is ready first.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

fn text(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

const PRODUCER: &str = r#"(def ch:Chan<i64> (chan))
(def tx (clone ch))
(weave (fn [] (for [i 1 4] (send! tx i)) (close! tx)))"#;

#[test]
fn each_takes_until_the_channel_is_closed_and_empty() {
    let ran = text(&format!(
        "{PRODUCER}\n(each [x ch] (println (show x)))\n(println \"done\")"
    ));
    let printed: Vec<&str> = ran.lines().filter(|l| !l.contains(':')).collect();
    assert_eq!(printed, ["1", "2", "3", "done"]);
}

#[test]
fn a_closed_channel_takes_no_more_sends() {
    let panics = [
        format!("{PRODUCER}\n(each [x ch] nil)\n(take! ch)"),
        "(def ch:Chan<i64> (chan 1))\n(close! ch)\n(send! ch 1)".to_string(),
        "(def ch:Chan<i64> (chan))\n(close! ch)\n(close! ch)".to_string(),
    ];
    for source in &panics {
        assert_eq!(failure(source).kind, Kind::Panic, "{source}");
    }
    // the take says the channel is done, not that the program is stuck
    assert_eq!(
        failure(&panics[0]).headline,
        "this channel is closed, and has nothing left"
    );
    let buffered = "(def ch:Chan<i64> (chan 2))\n(send! ch 5)\n(close! ch)\n(take! ch)";
    assert!(
        text(buffered).ends_with("5:i64"),
        "a closed channel still gives what it holds"
    );
}

#[test]
fn select_runs_the_first_case_that_is_ready() {
    let pick = r#"(def a:Chan<i64> (chan))
(def b:Chan<str> (chan))
(def b-in (clone b))
(weave (fn [] (send! b-in "hi")))
(select
  [n (take! a)] (unwrap (str n))
  [s (take! b)] s)"#;
    assert!(text(pick).ends_with(r#""hi":str"#));
    let nothing = "(def a:Chan<i64> (chan))\n(select [n (take! a)] n _ 0)";
    assert!(text(nothing).ends_with("0:i64"));
    let send = r#"(def out:Chan<i64> (chan 1))
(def a:Chan<i64> (chan))
(select [n (take! a)] "took" (send! out 9) "sent")"#;
    assert!(text(send).ends_with(r#""sent":str"#));
    let both = r#"(def a:Chan<i64> (chan))
(def b:Chan<i64> (chan))
(def a-in (clone a))
(def b-in (clone b))
(weave (fn [] (send! a-in 1) (send! b-in 2)))
(var total 0)
(for [i 0 2] (set! total (+ total (select [x (take! a)] x [y (take! b)] (* y 10)))))
total"#;
    assert!(text(both).ends_with("21:i64"));
}

#[test]
fn select_mistakes_are_errors_or_panics() {
    let closed = "(def a:Chan<i64> (chan))\n(close! a)\n(select [n (take! a)] n)";
    let closed = failure(closed);
    assert_eq!(closed.kind, Kind::Panic);
    // a select with nothing left says so, where one that waits is stuck
    assert_eq!(closed.headline, "every channel in this select is closed");
    let waits = "(def a:Chan<i64> (chan))\n(select [n (take! a)] n)";
    assert_eq!(failure(waits).kind, Kind::Panic);
    let errors = [
        (
            "(def a:Chan<i64> (chan))\n(select [n (take! a)] n _ \"no\")",
            Code::TypeMismatch,
        ),
        ("(select (println (show 1)) 1)", Code::BadForm),
        (
            "(def a:Chan<i64> (chan))\n(select (send! a \"x\") 1)",
            Code::WrongArgumentType,
        ),
        ("(close! 1)", Code::WrongArgumentType),
    ];
    for (source, code) in errors {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
}

#[test]
fn a_select_that_panics_points_at_the_select() {
    let panics = [
        // every channel closed, after a form that noted a place of its own
        "(def a:Chan<i64> (chan 1))\n(close! a)\n(select [x (take! a)] x)",
        // the same inside one form, where the close! came just before
        "(def a:Chan<i64> (chan 1))\n(do\n  (close! a)\n  (select [x (take! a)] x))",
        // nothing can ever send, so the select waits for good
        "(def a:Chan<i64> (chan 1))\n(do\n  (send! a 1)\n  (take! a)\n  (select [x (take! a)] x))",
        // a send case on a closed channel
        "(def a:Chan<i64> (chan 1))\n(do\n  (close! a)\n  (select (send! a 1) 1))",
    ];
    for source in panics {
        let ran = run(source);
        assert_eq!(ran.outcome, Outcome::Failed, "{source}\n{}", ran.text);
        let at = source.find("(select").expect("each source has a select");
        let line = source[..at].matches('\n').count() + 1;
        let column = at - source[..at].rfind('\n').map_or(0, |gap| gap + 1) + 1;
        let place = format!("--> input:{line}:{column}");
        assert!(ran.text.contains(&place), "wanted {place}:\n{}", ran.text);
    }
}

#[test]
fn a_select_that_took_from_one_channel_no_longer_takes_from_the_others() {
    const SENT: &str = "sent with nobody taking";
    let source = format!(
        r#"(def a:Chan<i64> (chan))
(def b:Chan<i64> (chan))
(do
  (def a-in (clone a))
  (weave (fn [] (send! a-in 1)))
  (println (show (select [x (take! a)] x [y (take! b)] y))))
(weave (fn [] (send! b 2) (println "{SENT}")))
(println "end")"#
    );
    let ran = text(&source);
    assert!(ran.contains("end"), "{ran}");
    // `b` has no room: its send waits for a taker, and the select is done
    assert!(!ran.contains(SENT), "{ran}");
}
