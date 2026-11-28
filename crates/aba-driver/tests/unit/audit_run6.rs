//! Correct programs the checkers refused, or that crashed as they ran,
//! from the third November 16 audit (the `g` files) and the November 17
//! one (the `r` files). Each file in `fixtures/accepted` is one Rust
//! takes, with the Rust at its top, and each runs.

use aba_driver::session::Outcome;

use crate::support::{for_each_file, run};

#[test]
fn every_correct_program_of_the_third_audit_runs() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/accepted");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("the programs are kept with the tests")
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "aba"))
        .collect();
    files.sort();
    assert!(files.len() >= 36, "found {} of the programs", files.len());
    let verdicts = for_each_file(&files, |file| {
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let source = std::fs::read_to_string(file).expect("a readable program");
        // a crash counts as much as a refusal
        let outcome = std::panic::catch_unwind(|| run(&source).outcome);
        match outcome {
            Ok(Outcome::Ran) => None,
            _ => Some(name),
        }
    });
    let refused: Vec<String> = verdicts.into_iter().flatten().collect();
    assert!(
        refused.is_empty(),
        "{} do not run:\n{}",
        refused.len(),
        refused.join("\n")
    );
}
