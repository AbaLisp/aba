//! Moves across branches: only one branch of an if or a match runs, so
//! each may move the same name, and the name has moved after either.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

#[test]
fn each_branch_may_move_the_same_name() {
    let cases = [
        r#"(contract pick [bool own str] Vector<str> "One way or the other.")
(def pick (fn [b s] (if b [s] ["y" s])))
(pick false "x")"#,
        r#"(contract each-arm [Option<i64> own str] Vector<str> "Each arm moves s.")
(def each-arm (fn [o s] (match o (Some _) [s] None ["n" s])))
(each-arm None "x")"#,
    ];
    for source in cases {
        let result = run(source);
        assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    }
}

#[test]
fn a_name_moved_in_any_branch_has_moved_after() {
    let cases = [
        r#"(contract after [bool str] nil "Uses s after an if moved it.")
(def after (fn [b s] (def kept (if b [s] ["z"])) (println (show s))))"#,
        r#"(contract after [Option<i64> str] nil "Uses s after an arm moved it.")
(def after (fn [o s] (def kept (match o (Some _) ["z"] None [s])) (println (show s))))"#,
    ];
    for source in cases {
        assert_eq!(
            failure(source).kind,
            Kind::Error(Code::UseAfterMove),
            "{source}"
        );
    }
}

#[test]
fn a_module_cannot_take_a_built_in_name() {
    let dir = std::env::temp_dir().join(format!("aba-builtin-name-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("q.aba"), "(contract push! [i64] i64 \"Clash.\")").unwrap();
    std::fs::write(dir.join("main.aba"), "(import q)").unwrap();
    let main = dir.join("main.aba");
    let failed = aba_driver::session::with_big_stack(move || {
        let mut session = crate::support::session();
        let mut kinds = Vec::new();
        session.run_file(&main, &mut |event| {
            if let aba_driver::session::Event::Failure(d) = event {
                kinds.push(d.kind);
            }
        });
        kinds
    });
    assert_eq!(failed, [Kind::Error(Code::AlreadyDefined)]);
}

const WITH: &str = r#"(contract with [own Vector<i64> i64] Vector<i64> "v with x on the end.")
(def with (fn [v x] (var w v) (push! w x) w))"#;

#[test]
fn a_set_may_move_its_own_name_inside_a_loop() {
    // as rustc takes `v = with(v, i)` in a loop: v has a value again
    // before the next round can read it
    let cases = [
        // a local
        "(contract build [i64] usize \"Length after n withs.\")
(def build (fn [n] (var v [0]) (for [i 0 n] (set! v (with v i))) (len v)))
(println (show (build 5)))",
        // a top-level name
        "(var v [0])\n(for [i 0 5] (set! v (with v i)))\n(println (show (len v)))",
    ];
    for case in cases {
        let source = format!("{WITH}\n{case}");
        let result = run(&source);
        assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
        assert!(result.text.ends_with('6'), "{}", result.text);
    }
}

#[test]
fn a_set_that_may_leave_before_it_puts_its_name_back_cannot_move_it() {
    // the round ends with v moved, and the next one reads it
    let cases = [
        "(do (eat-all v) (break))",
        "(do (eat-all v) (continue))",
        "(if (== i 2) (do (eat-all v) (break)) (with v i))",
        // a loop inside the value moves v on each of its own rounds
        "(do (loop (eat-all v)) [])",
    ];
    for value in cases {
        let source = format!(
            r#"{WITH}
(contract eat-all [own Vector<i64>] Vector<i64> "Takes v for good.")
(def eat-all (fn [v] []))
(contract f [] usize "A set! that may leave the loop.")
(def f (fn [] (var v [0]) (for [i 0 5] (set! v {value})) (len v)))"#
        );
        assert_eq!(
            failure(&source).kind,
            Kind::Error(Code::UseAfterMove),
            "{value}"
        );
    }
}
