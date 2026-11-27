use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use lanta::session::{Event, Outcome, with_big_stack};

use crate::support::{failure, run, run_steps};

const DOUBLE: &str = r#"(contract double [i64] i64 "Double a number.")
(defn double [n] (* n 2))"#;

const QUAD: &str = r#"(contract quad [i64] i64 "Four times a number.")
(defn quad [n] (double (double n)))"#;

const ADD: &str = r#"(contract add! [mut Vector<i64> i64] nil "Add an item.")
(defn add! [items item] (push! items item))"#;

const DOWN: &str = r#"(contract down [i64] i64 "Count down to zero.")
(defn down [n] (if (== n 0) 0 (down (- n 1))))"#;

#[test]
fn an_expression_prints_its_value_and_type() {
    let cases = [
        ("(+ 1 2)", "3:i64"),
        ("(- 10 3)", "7:i64"),
        ("(/ 7 2)", "3:i64"),
        ("(+ 1 2 3)", "6:i64"),
        ("1.5", "1.5:f64"),
        ("(* 2.0 3.0)", "6.0:f64"),
        ("true", "true:bool"),
        ("(< 1 2)", "true:bool"),
        ("(> 1 2)", "false:bool"),
        ("(== 1 1)", "true:bool"),
        (r#""hi""#, r#""hi":str"#),
        ("[1 2]", "[1 2]:Vector<i64>"),
        ("[[1] [2]]", "[[1] [2]]:Vector<Vector<i64>>"),
        ("(len [1 2 3])", "3:usize"),
        (r#"(len "abc")"#, "3:usize"),
        ("(get [7 8] 1)", "(Some 8):Option<i64>"),
        ("(get [1] 5)", "None:Option<i64>"),
        ("(if (< 1 2) 10 20)", "10:i64"),
        ("(let [n 2] (* n n))", "4:i64"),
        ("(let [n:i64 2 m (+ n 1)] (* n m))", "6:i64"),
        ("(let [sq (fn [x:i64] (* x x))] (sq 3))", "9:i64"),
        ("(+ 1 2) # a comment", "3:i64"),
    ];
    for (source, expected) in cases {
        let result = run(source);
        assert_eq!(result.text, expected, "source: {source}");
        assert_eq!(result.outcome, Outcome::Ran, "source: {source}");
    }
}

#[test]
fn nil_inside_a_value_shows_as_nil() {
    for (source, expected) in [
        ("(Some nil)", "(Some nil):Option<nil>"),
        ("[nil nil]", "[nil nil]:Vector<nil>"),
    ] {
        assert_eq!(run(source).text, expected, "source: {source}");
    }
    // a form that gives nothing still prints nothing
    assert_eq!(run("nil").text, "");
}

#[test]
fn a_definition_prints_its_contract_or_its_name_and_type() {
    let cases = [
        (
            DOUBLE,
            "(contract double [i64] i64)\n(contract double [i64] i64)",
        ),
        (
            "(contract double [i64] i64 \"D.\")\n(def double (fn [n] (* n 2)))\n(double 2)",
            "(contract double [i64] i64)\n(contract double [i64] i64)\n4:i64",
        ),
        (
            "(contract max-users i64 \"Most users.\")\n(def max-users 100)",
            "(contract max-users i64)\nmax-users:i64",
        ),
        ("(def a 1) (+ a 1)", "a:i64\n2:i64"),
        ("(var total:f64 0.0)", "total:f64"),
        ("(var c 0) (set! c 5) c", "c:i64\n5:i64"),
        (
            "(var v:Vector<i64> []) (push! v 3) v",
            "v:Vector<i64>\n[3]:Vector<i64>",
        ),
    ];
    for (source, expected) in cases {
        let result = run(source);
        assert_eq!(result.text, expected, "source: {source}");
        assert_eq!(result.outcome, Outcome::Ran, "source: {source}");
    }
}

#[test]
fn functions_run_against_their_contracts() {
    let cases = [
        (format!("{DOUBLE}\n(double 2)"), "4:i64"),
        (format!("{DOUBLE}\n{QUAD}\n(quad 3)"), "12:i64"),
        (
            format!("{ADD}\n(var v [1])\n(add! v 2)\nv"),
            "[1 2]:Vector<i64>",
        ),
        (
            r#"(contract fact [i64] i64 "Factorial.")
(defn fact [n] (if (< n 2) 1 (* n (fact (- n 1)))))
(fact 5)"#
                .to_string(),
            "120:i64",
        ),
        (
            r#"(contract score [str usize] usize "Score a visitor.")
(defn score [name visits]
  (def doubled (* visits 2))
  (+ doubled (len name)))
(score "Ada" 2)"#
                .to_string(),
            "7:usize",
        ),
    ];
    for (source, expected) in cases {
        let result = run(&source);
        assert_eq!(
            result.text.lines().last(),
            Some(expected),
            "source: {source}"
        );
        assert_eq!(result.outcome, Outcome::Ran, "source: {source}");
    }
}

#[test]
fn doc_and_explain_print_text() {
    let result = run(&format!("{DOUBLE}\n(doc double)"));
    assert_eq!(result.text.lines().last(), Some("Double a number."));
    let result = run("(explain E0001)");
    assert_eq!(
        result.events,
        [Event::Text(
            Code::WrongArgumentType.explanation().to_string()
        )]
    );
}

/// Sources that must fail before running, with the code each must give.
fn failing_sources() -> Vec<(String, Code)> {
    let with = |prefix: &str, source: &str| format!("{prefix}\n{source}");
    vec![
        (with(DOUBLE, r#"(double "a")"#), Code::WrongArgumentType),
        (r#"(+ 1 "a")"#.to_string(), Code::WrongArgumentType),
        ("(+ 1 2.0)".to_string(), Code::WrongArgumentType),
        ("(map 1)".to_string(), Code::UnknownName),
        ("nope".to_string(), Code::UnknownName),
        (
            "(let [f (fn [x:i64] (* x nope))] (f 1))".to_string(),
            Code::UnknownName,
        ),
        (with(DOUBLE, "(double 1 2)"), Code::WrongArgumentCount),
        ("(def x:int 1)".to_string(), Code::UnknownType),
        ("(enum E [A B])".to_string(), Code::BadForm),
        ("(quote x)".to_string(), Code::NotInV0),
        ("(defn f [n] n)".to_string(), Code::MissingContract),
        ("(def f (fn [n:i64] n))".to_string(), Code::MissingContract),
        (
            "(contract d [i64] i64 \"D.\")\n(defn d [a b] a)".to_string(),
            Code::ContractMismatch,
        ),
        (
            "(contract empty? [i64] i64 \"E.\")".to_string(),
            Code::PredicateNotBool,
        ),
        (
            "(contract grow [mut Vector<i64>] nil \"G.\")".to_string(),
            Code::MutWithoutBang,
        ),
        (
            with(ADD, "(def v [1])\n(add! v 2)"),
            Code::MutArgumentNotVar,
        ),
        (
            "(def v [1]) (push! v 2)".to_string(),
            Code::MutArgumentNotVar,
        ),
        ("(def a 1) (set! a 2)".to_string(), Code::SetNotVar),
        ("(def a 1) (def a 2)".to_string(), Code::AlreadyDefined),
        (with(DOUBLE, DOUBLE), Code::AlreadyDefined),
        ("(if 1 2 3)".to_string(), Code::TypeMismatch),
        (r#"(if true 1 "a")"#.to_string(), Code::TypeMismatch),
        ("(var c 0) (set! c \"a\")".to_string(), Code::TypeMismatch),
        (
            "(contract d [i64] i64 \"D.\")\n(defn d [n] \"x\")".to_string(),
            Code::TypeMismatch,
        ),
        (
            "(let [sq (fn [x] (* x x))] (sq 3))".to_string(),
            Code::UntypedParameter,
        ),
        ("(var v [])".to_string(), Code::UnknownItemType),
        ("(+ 1 2))".to_string(), Code::UnexpectedClose),
        ("(+ 1".to_string(), Code::Unclosed),
        ("(def)".to_string(), Code::BadForm),
        (
            "340282366920938463463374607431768211456".to_string(),
            Code::BadLiteral,
        ),
        ("(explain E9999)".to_string(), Code::UnknownCode),
    ]
}

#[test]
fn a_form_that_fails_its_check_is_an_error_with_its_code() {
    for (source, code) in failing_sources() {
        let error = failure(&source);
        assert_eq!(error.kind, Kind::Error(code), "source: {source}\n{error:?}");
    }
}

#[test]
fn a_form_that_fails_its_check_never_runs() {
    let result = run(r#"(+ 1 (println "ran"))"#);
    assert!(
        !result.events.iter().any(|e| matches!(e, Event::Printed(_))),
        "{:?}",
        result.events
    );
}

#[test]
fn every_error_message_stays_short_and_says_how_to_fix_it() {
    const HEADLINE_MAX: usize = 60;
    const LINE_MAX: usize = 80;
    for (source, _) in failing_sources() {
        let text = run(&source).text;
        let headline = text.lines().find(|l| l.starts_with("error[")).unwrap();
        let what = headline.split_once("]: ").unwrap().1;
        assert!(what.chars().count() <= HEADLINE_MAX, "{source}: {headline}");
        let notes: Vec<&str> = text.lines().filter(|l| l.contains("= note: ")).collect();
        let helps: Vec<&str> = text.lines().filter(|l| l.contains("= help: ")).collect();
        assert!(notes.len() <= 1, "{source}:\n{text}");
        assert_eq!(helps.len(), 1, "{source}:\n{text}");
        for line in notes.iter().chain(&helps) {
            let said = line.split_once(": ").unwrap().1;
            assert!(said.chars().count() < LINE_MAX, "{source}: {line}");
        }
    }
}

#[test]
fn a_failure_while_running_panics() {
    let cases = [
        ("(/ 1 0)", "division by zero"),
        ("(* 9223372036854775807 2)", "i64 overflow"),
        ("(+ 9223372036854775807 1)", "i64 overflow"),
        ("(- -9223372036854775807 2)", "i64 overflow"),
        (r#"(panic "stop")"#, "stop"),
    ];
    for (source, headline) in cases {
        let panic = failure(source);
        assert_eq!(panic.kind, Kind::Panic, "source: {source}");
        assert_eq!(panic.headline, headline, "source: {source}");
    }
}

#[test]
fn calls_more_than_ten_thousand_deep_panic() {
    let fine = run(&format!("{DOWN}\n(down 9999)"));
    assert_eq!(fine.text.lines().last(), Some("0:i64"));
    let panic = failure(&format!("{DOWN}\n(down 10000)"));
    assert_eq!(panic.kind, Kind::Panic);
    assert_eq!(panic.headline, "recursion deeper than 10,000 calls");
}

#[test]
fn a_panic_names_the_calls_that_led_to_it() {
    let mut source = String::from("(contract boom [] i64 \"B.\")\n(defn boom [] (/ 1 0))\n");
    let mut previous = "boom".to_string();
    for n in 1..=7 {
        source.push_str(&format!(
            "(contract f{n} [] i64 \"F.\")\n(defn f{n} [] ({previous}))\n"
        ));
        previous = format!("f{n}");
    }
    source.push_str("(f7)");
    let panic = failure(&source);
    let names: Vec<&str> = panic.calls.iter().map(|c| c.function.as_str()).collect();
    assert_eq!(names[..5], ["f1", "f2", "f3", "f4", "f5"]);
}

#[test]
fn a_run_stops_at_the_first_failure_and_keeps_what_came_before() {
    let runs = run_steps(&["(def a 1) (/ 1 0) (def b 2)", "a", "b"]);
    assert_eq!(runs[0].outcome, Outcome::Failed);
    assert_eq!(runs[1].text, "1:i64");
    assert_eq!(runs[2].outcome, Outcome::Failed);
    assert!(runs[2].text.contains("error[E0002]"), "{}", runs[2].text);
}

#[test]
fn clear_frees_a_name_and_what_uses_it_keeps_it() {
    let runs = run_steps(&["(def a 1)", "(clear a)", "(def a 2)"]);
    assert_eq!(runs[0].text, "a:i64");
    assert_eq!(runs[1].text, "");
    assert_eq!(runs[2].text, "a:i64");

    // a function another calls is kept for it, as Rust keeps the item
    let runs = run_steps(&[DOUBLE, QUAD, "(clear double)", "(quad 1)", "(double 1)"]);
    assert_eq!(runs[2].outcome, Outcome::Ran, "{}", runs[2].text);
    assert_eq!(runs[3].text, "4:i64");
    assert!(runs[4].text.contains("error[E0002]"), "{}", runs[4].text);

    let runs = run_steps(&["(clear nope)"]);
    assert!(runs[0].text.contains("error[E0002]"), "{}", runs[0].text);
}

#[test]
fn completions_and_hints_come_from_the_session() {
    let (names, head, missing) = with_big_stack(|| {
        let mut session = crate::support::session();
        session.run(DOUBLE, &mut |_| {});
        (
            session.completions(),
            session.contract_head("double"),
            session.contract_head("nope"),
        )
    });
    for name in ["double", "doc", "def", "+", "push!"] {
        assert!(names.contains(&name.to_string()), "{name} in {names:?}");
    }
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(head, Some("(contract double [i64] i64)".to_string()));
    assert_eq!(missing, None);
}

#[test]
fn doc_explains_forms_built_ins_and_types() {
    let names = [
        "def",
        "defn",
        "contract",
        "len",
        "str",
        "i64",
        "bool",
        "Vector<i64>",
        "Option",
    ];
    for name in names {
        let result = run(&format!("(doc {name})"));
        assert_eq!(
            result.outcome,
            Outcome::Ran,
            "(doc {name}):\n{}",
            result.text
        );
        assert!(
            matches!(result.events.as_slice(), [Event::Text(text)] if !text.is_empty()),
            "(doc {name}): {:?}",
            result.events
        );
    }
}

#[test]
fn an_unknown_name_gets_help_that_fits_it() {
    let cases = [
        ("(dec def)", "a similar name exists: `def`"),
        ("(doc int64)", "a similar name exists: `i64`"),
        ("(lenn [1])", "a similar name exists: `len`"),
        ("(help i64)", "(doc NAME)"),
        ("def", "`def` is a form"),
        ("i64", "`i64` is a type"),
    ];
    for (source, help) in cases {
        let text = run(source).text;
        let line = text.lines().find(|l| l.contains("= help: ")).unwrap();
        assert!(line.contains(help), "{source}: {line}");
    }
}

#[test]
fn an_unknown_name_is_told_of_a_close_name_an_import_brings() {
    // the session has run (use aba/io) and (use aba/flow)
    let cases = [
        ("(prinln \"x\")", "a similar name exists: `println`"),
        ("(whn true 1)", "a similar name exists: `when`"),
        (
            "(import aba/io)\n(io/prinln \"x\")",
            "a similar name exists: `io/println`",
        ),
        (
            "(import aba/io :as out)\n(out/prinln \"x\")",
            "a similar name exists: `out/println`",
        ),
    ];
    for (source, help) in cases {
        let text = run(source).text;
        let line = text.lines().find(|l| l.contains("= help: ")).unwrap();
        assert!(line.contains(help), "{source}: {line}");
    }
}

#[test]
fn a_generic_copy_made_by_a_form_that_fails_its_borrow_check_is_made_again() {
    let steps = crate::support::run_steps(&[
        r#"(contract at! [mut Vector<i64> usize] Ref<mut i64> "Item i, to change.")
(defn at! [v i] (get v i))
(contract first-of<T> [Vector<T>] Option<Ref<T>> "The first item.")
(defn first-of [v] (get v 0))"#,
        // first-of<i64> is made here, and the form then fails
        r#"(contract bad [] nil "Fails the borrow check.")
(defn bad [] (def k (first-of [1 2])) (var v [1]) (def r (at! v 0)) (pop! v) (set! r 1) nil)"#,
        "(first-of [3 4])",
    ]);
    assert_eq!(steps[1].outcome, Outcome::Failed, "{}", steps[1].text);
    assert_eq!(steps[2].outcome, Outcome::Ran, "{}", steps[2].text);
    assert!(steps[2].text.contains("(Some 3)"), "{}", steps[2].text);
}

#[test]
fn clear_leaves_a_waiting_abaism_what_it_uses() {
    let steps = run_steps(&[
        "(def ch:Chan<i64> (chan))\n(def rx (clone ch))\n(contract f [i64] i64 \"Adds one.\")\n(defn f [n] (+ n 1))\n(def g 41)",
        "(weave (fn [] (def n (take! rx)) (println (show (+ (f n) g)))))",
        "(clear f)",
        "(clear g)",
        "(send! ch 5)",
        // the abaism has ended, so nothing uses f now
        "(clear f)",
    ]);
    for (step, expected) in [
        // the abaism keeps what it uses: clear takes only the names
        (2, Outcome::Ran),
        (3, Outcome::Ran),
        (4, Outcome::Ran),
        // f was cleared at step 2
        (5, Outcome::Failed),
    ] {
        assert_eq!(
            steps[step].outcome, expected,
            "step {step}: {}",
            steps[step].text
        );
    }
    assert!(steps[4].text.contains("47"), "{}", steps[4].text);
}

// A tool that checks a file, as alsp does, gets rustc's errors and the
// file each is in
#[test]
fn check_file_tells_each_error_rustc_finds_and_where_it_is() {
    let dir = std::env::temp_dir().join(format!("aba-check-file-{}", std::process::id()));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let file = dir.join("moved.aba");
    let text = "(use aba/def) (use aba/io)\n(def v ![1 2])\n(def w v)\n(println (show v))\n";
    std::fs::write(&file, text).unwrap();
    let shown = file.display().to_string();
    let (outcome, found) = with_big_stack(move || {
        // a fresh session, as `aba check` has: one that ran forms before
        // holds modules the file's program would not have
        let mut session = lanta::session::Session::new();
        let mut failures = Vec::new();
        let outcome = session.check_file(&file, &work, &mut |event| {
            if let Event::Failure(failure) = event {
                failures.push(failure);
            }
        });
        let found: Vec<(String, String)> = failures
            .iter()
            .filter_map(|failure| failure.span)
            .map(|span| {
                let (name, text) = session.source(span.source);
                (name.to_string(), text[span.start..span.end].to_string())
            })
            .collect();
        (outcome, found)
    });
    assert_eq!(outcome, Outcome::Failed);
    // rustc's error is in the file, at the read of what was given away
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, shown);
    assert!(found[0].1.contains("(show v)"), "{found:?}");
}

#[test]
fn compiler_emits_a_script_from_memory_with_host_supplied_imports() {
    use std::io;
    use std::path::{Path, PathBuf};

    struct MemorySources;

    impl lanta::source::SourceLoader for MemorySources {
        fn read(&self, path: &Path) -> io::Result<String> {
            match path.to_str() {
                Some("/virtual/settings.aba") => {
                    Ok("@export (contract port i32) (def port 7)".to_string())
                }
                _ => Err(io::ErrorKind::NotFound.into()),
            }
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            self.read(path).map(|_| path.to_path_buf())
        }
    }

    let mut session = lanta::session::Session::for_sources(Vec::new(), MemorySources);
    let mut events = Vec::new();
    let emitted = session.emit_source(
        "(import settings) (+ settings/port 1)",
        Path::new("/virtual/main.aba"),
        &mut |event| events.push(event),
    );
    assert!(emitted.is_some(), "{events:?}");
    assert!(emitted.unwrap().unbuilt.is_empty());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Printed(_)))
    );
}
