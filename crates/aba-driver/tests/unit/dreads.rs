//! Dreads: a function that can pause, with its own call stack, and be
//! resumed where it left off.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

fn text(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

const STEPS: &str = r#"(def f (dread (fn [] (println "a") (yield) (println "b") 42)))"#;

#[test]
fn a_dread_pauses_at_yield_and_resumes_where_it_left_off() {
    let ran = text(&format!(
        "{STEPS}\n(resume f)\n(done? f)\n(resume f)\n(done? f)"
    ));
    let lines: Vec<&str> = ran.lines().collect();
    assert_eq!(
        lines,
        [
            "f:Dread<i64>",
            "a",
            "None:Option<i64>",
            "false:bool",
            "b",
            "(Some 42):Option<i64>",
            "true:bool",
        ]
    );
}

#[test]
fn yield_pauses_the_whole_call_stack_from_any_depth() {
    let walk = r#"(contract walk [i64] nil "Pause n times, deep in calls.")
(def walk (fn [n] (when (> n 0) (println (show n)) (yield) (walk (- n 1)))))
(def f (dread (fn [] (walk 3) "done")))
(resume f) (resume f) (resume f) (resume f)"#;
    let ran = text(walk);
    let expected = "3\nNone:Option<str>\n2\nNone:Option<str>\n1\nNone:Option<str>\n(Some \"done\"):Option<str>";
    assert!(ran.ends_with(expected), "{ran}");
}

#[test]
fn dreads_take_turns() {
    let source = r#"(contract worker [own str] Dread<nil> "Say its name three times, pausing between.")
(def worker (fn [name]
  (dread (fn [] (for [i 1 4] (do (print (show name)) (print " ") (println (show i))) (yield))))))
(def a (worker "a"))
(def b (worker "b"))
(while (not (and (done? a) (done? b)))
  (unless (done? a) (resume a))
  (unless (done? b) (resume b)))"#;
    let ran = text(source);
    let printed: Vec<&str> = ran.lines().filter(|l| l.len() == 3).collect();
    assert_eq!(printed, ["a 1", "b 1", "a 2", "b 2", "a 3", "b 3"]);
}

#[test]
fn a_dread_cannot_change_a_top_level_var() {
    let source = r#"(var count 0)
(def f (dread (fn [] (while true (set! count (+ count 1)) (yield)))))
(resume f) (resume f) (resume f)
count"#;
    assert_eq!(
        failure(source).kind,
        // rustc's verdict: the dread's fn borrows count, and may outlive it
        Kind::Error(Code::BorrowConflict),
        "{source}"
    );
}

#[test]
fn dread_mistakes_panic_or_fail_their_check() {
    let panics = [
        format!("{STEPS}\n(resume f)\n(resume f)\n(resume f)"),
        "(yield)".to_string(),
        "(def f (dread (fn [] (/ 1 0))))\n(resume f)".to_string(),
    ];
    for source in panics {
        assert_eq!(failure(&source).kind, Kind::Panic, "{source}");
    }
    // a show that yields, called in a dread, pauses the dread
    let paused = crate::support::run(
        r#"(contract Point (struct [x:i64]) "A point.")
(impl Show Point (def show (fn [p] (yield) "p")))
(resume (dread (fn [] (println (show (Point :x 1))))))"#,
    );
    assert_eq!(
        paused.outcome,
        aba_driver::session::Outcome::Ran,
        "{}",
        paused.text
    );
    let errors = [
        ("(dread 1)", Code::WrongArgumentType),
        ("(resume 1)", Code::WrongArgumentType),
        ("(dread (fn [x:i64] x))", Code::WrongArgumentType),
        // a dread that would resume itself
        (
            r#"(contract selfish [] nil "Resume itself.")
(var me (dread (fn [] nil)))
(def selfish (fn [] (resume me) nil))
(set! me (dread (fn [] (selfish))))
(resume me)"#,
            Code::VarInFunction,
        ),
    ];
    for (source, code) in errors {
        assert_eq!(failure(source).kind, Kind::Error(code), "{source}");
    }
}

#[test]
fn calls_through_dreads_resumed_inside_one_another_count_toward_the_limit() {
    let source = r#"(contract deep [i64] i64 "Go one deeper through a new dread, up to 20,000.")
(def deep (fn [n]
  (if (>= n 20000)
    n
    (match (resume (dread (fn [] (deep (+ n 1)))))
      (Some v) v
      None 0))))
(deep 0)"#;
    let failed = failure(source);
    assert_eq!(failed.kind, Kind::Panic, "{failed:?}");
    // each dread is a thread with calls of its own: the dreads run out
    // before any one thread's calls do
    assert_eq!(
        failed.headline,
        "more than 4,096 dreads are part way through"
    );
}
