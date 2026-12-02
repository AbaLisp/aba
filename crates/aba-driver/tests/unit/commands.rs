//! Session commands: `doc` and `explain`. They act on a live
//! session, so they go at the top level of anything a session runs, and
//! nowhere else.

use std::path::PathBuf;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Kind};
use aba_driver::session::{Event, Outcome, with_big_stack};

use crate::support::{failure, run, run_steps};

const COMMANDS: [&str; 2] = ["doc", "explain"];

fn folder(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-commands-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (path, text) in files {
        std::fs::write(dir.join(path), text).unwrap();
    }
    dir
}

fn run_main(dir: PathBuf) -> (Outcome, Vec<Event>, String) {
    with_big_stack(move || {
        let mut session = crate::support::session();
        let mut events = Vec::new();
        let outcome = session.run_file(&dir.join("main.aba"), &mut |e| events.push(e));
        let text: Vec<String> = events
            .iter()
            .map(|e| session.render(e, Colour::Off))
            .collect();
        (outcome, events, text.join("\n"))
    })
}

#[test]
fn a_command_inside_another_form_is_refused() {
    let sources = ["(do (doc def))", "(def a (explain E0001))"];
    for source in sources {
        let error = failure(source);
        assert_eq!(error.kind, Kind::Error(Code::BadForm), "{source}");
        assert_eq!(
            error.headline, "this form goes only at the top level",
            "{source}"
        );
        assert_eq!(
            error.label.as_deref(),
            Some("inside another form"),
            "{source}"
        );
    }
}

#[test]
fn a_command_with_the_wrong_shape_says_how_to_write_it() {
    let cases = [
        ("(doc)", "`doc` takes one name", "(doc double)"),
        ("(doc a b)", "`doc` takes one name", "(doc double)"),
        (
            "(explain)",
            "`explain` takes one error code",
            "(explain E0001)",
        ),
        (
            "(explain 5)",
            "`explain` takes one error code",
            "(explain E0001)",
        ),
        (
            "(doc 5)",
            "expected a name here",
            "a name looks like `count`",
        ),
    ];
    for (source, headline, help) in cases {
        let error = failure(source);
        assert_eq!(error.kind, Kind::Error(Code::BadForm), "{source}");
        assert_eq!(error.headline, headline, "{source}");
        assert_eq!(error.help.as_deref(), Some(help), "{source}");
    }
}

#[test]
fn each_command_has_docs_and_its_name_cannot_be_defined() {
    for name in COMMANDS {
        let result = run(&format!("(doc {name})"));
        assert!(
            matches!(result.events.as_slice(), [Event::Text(text)] if !text.is_empty()),
            "(doc {name}): {:?}",
            result.events
        );
        let error = failure(&format!("(def {name} 1)"));
        assert_eq!(
            error.kind,
            Kind::Error(Code::AlreadyDefined),
            "(def {name} 1)"
        );
    }
}

#[test]
fn a_macro_can_expand_to_a_command() {
    let runs = run_steps(&[
        "(defmacro about \"Docs of a name.\" [name] `(doc ,name))",
        "(about def)",
        "(doc def)",
    ]);
    assert_eq!(runs[1].outcome, Outcome::Ran, "{}", runs[1].text);
    assert!(!runs[1].text.is_empty());
    assert_eq!(runs[1].events, runs[2].events);
}

#[test]
fn doc_of_a_name_with_no_contract_or_no_doc_says_so() {
    let runs = run_steps(&[
        "(def a 1)",
        "(doc a)",
        "(defmacro twice [x] `(do ,x ,x))",
        "(doc twice)",
    ]);
    assert_eq!(runs[1].text, "`a` has no contract.");
    assert_eq!(runs[3].text, "`twice` has no doc string.");
}

#[test]
fn a_file_can_use_every_command() {
    let main = "(def a 1)\n(doc def)\n(explain E0001)\n(println (show a))";
    let (outcome, events, text) = run_main(folder("file", &[("main.aba", main)]));
    assert_eq!(outcome, Outcome::Ran, "{text}");
    let doc_of_def = run("(doc def)").events.remove(0);
    assert!(events.contains(&doc_of_def), "{text}");
    assert!(
        events.contains(&Event::Text(
            Code::WrongArgumentType.explanation().to_string()
        )),
        "{text}"
    );
    assert_eq!(events.last(), Some(&Event::Printed("1\n".to_string())));
}

#[test]
fn clear_is_an_ordinary_name() {
    assert_eq!(failure("(clear a)").kind, Kind::Error(Code::UnknownName));
    let run = run("(def clear 7) clear");
    assert_eq!(run.outcome, Outcome::Ran, "{}", run.text);
    assert!(run.text.ends_with("7:i64"), "{}", run.text);
}

#[test]
fn a_contract_file_refuses_a_command() {
    for command in ["(doc def)", "(explain E0001)"] {
        let contracts = format!("(contract new [] Vector<i64> \"An empty queue.\")\n{command}");
        let dir = folder(
            "contract-file",
            &[
                ("queue.contracts.aba", contracts.as_str()),
                ("queue.aba", "(def new (fn [] []))"),
                ("main.aba", "(import queue)"),
            ],
        );
        let (outcome, events, text) = run_main(dir);
        assert_eq!(outcome, Outcome::Failed, "{command}: {text}");
        let failure = events.iter().find_map(|event| match event {
            Event::Failure(diagnostic) => Some(diagnostic),
            _ => None,
        });
        let failure = failure.unwrap_or_else(|| panic!("no failure for {command}"));
        assert_eq!(failure.kind, Kind::Error(Code::BadForm), "{command}");
        assert_eq!(
            failure.headline, "a contract file holds only contracts",
            "{command}"
        );
    }
}

#[test]
fn commands_are_the_sessions_not_forms_of_the_language() {
    for command in COMMANDS {
        assert!(
            !type_checker::FORMS.iter().any(|(name, _)| *name == command),
            "{command} is listed as a form"
        );
        assert!(
            type_checker::COMMANDS
                .iter()
                .any(|(name, _)| *name == command),
            "{command} is not listed as a command"
        );
    }
}
