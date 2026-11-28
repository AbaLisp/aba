//! Programs the checkers accepted that Rust's rules refuse, from the
//! second November 16 audit: a value changed, moved or dropped while a
//! borrow of it is still used, or a borrow that outlives what it points
//! into. Each file in `fixtures/holes` is one, and each is refused before
//! it runs.

use aba_core::errors::diagnostic::Kind;
use aba_driver::session::{Event, Outcome};

use crate::support::{for_each_file, run};

#[test]
fn every_hole_of_the_second_audit_is_refused_before_it_runs() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/holes");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("the holes are kept with the tests")
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "aba"))
        .collect();
    files.sort();
    assert!(files.len() >= 50, "found {} of the holes", files.len());
    let verdicts = for_each_file(&files, |file| {
        let source = std::fs::read_to_string(file).expect("a readable hole");
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        // a checker that stops with a Rust panic is as much a hole as a
        // program that runs
        let refused = std::panic::catch_unwind(|| {
            let result = run(&source);
            // refused by rustc, in Aba's words
            let is_error = |event: &Event| matches!(event, Event::Failure(failure) if matches!(failure.kind, Kind::Error(_)) && failure.by_rustc);
            result.outcome == Outcome::Failed && result.events.iter().any(is_error)
        });
        match refused {
            Ok(true) => None,
            Ok(false) => Some(name),
            Err(_) => Some(format!("{name} (a Rust panic)")),
        }
    });
    let accepted: Vec<String> = verdicts.into_iter().flatten().collect();
    assert!(
        accepted.is_empty(),
        "{} still run:\n{}",
        accepted.len(),
        accepted.join("\n")
    );
}

#[test]
fn a_drop_changes_the_value_itself_and_its_parts_drop_as_it_left_them() {
    // as Rust's `Drop::drop(&mut self)`: a part the drop! takes out is
    // dropped once, there, and a part it adds is dropped with the rest
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/drops");
    let printed = |file: &str| {
        let source = std::fs::read_to_string(format!("{dir}/{file}")).expect("a readable file");
        let result = run(&source);
        assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
        crate::support::printed_lines(&result.events)
    };
    assert_eq!(
        printed("09a-drop-pops-a-part-that-is-then-dropped-twice.aba"),
        [
            "end",
            "dropping outer",
            "dropped inner second",
            "dropped inner first"
        ]
    );
    assert_eq!(
        printed("09b-drop-pushes-a-part-that-is-never-dropped.aba"),
        [
            "end",
            "dropping outer",
            "dropped inner first",
            "dropped inner extra"
        ]
    );
}

#[test]
fn a_type_written_with_a_source_name_of_a_contract_keeps_its_impls() {
    // `Watcher<^a>` in a contract is `Watcher`: its drop! runs, and its
    // show is the one written for it
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/drops");
    let printed = |file: &str| {
        let source = std::fs::read_to_string(format!("{dir}/{file}")).expect("a readable file");
        let result = run(&source);
        assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
        crate::support::printed_lines(&result.events)
    };
    assert_eq!(
        printed("02b-one-spelling-decides-the-drop-of-every-value-in-a-function.aba"),
        [
            "watcher sees n",
            "1",
            "watcher sees n",
            "2",
            "end",
            "watcher sees n",
            "dropped n"
        ]
    );
    assert_eq!(
        printed("02c-show-impl-not-used-for-a-type-written-with-another-source-name.aba"),
        ["TOK", "TOK"]
    );
}
