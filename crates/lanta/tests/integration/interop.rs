//! Aba and Rust call each other with no glue written by hand: an Aba
//! program calls a function of a crate from crates.io, and a Rust program
//! calls the functions of an Aba file.

use std::path::{Path, PathBuf};
use std::process::Command;

use aba_core::errors::codes::Code;

/// A folder of this test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-interop-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

fn aba(args: &[&str], dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("aba runs")
}

#[test]
fn an_aba_program_calls_a_function_of_a_crate_from_crates_io() {
    let dir = folder("crate");
    let file = dir.join("distance.aba");
    std::fs::write(
        &file,
        r#"(use aba/def) (use aba/io)
@(extern "Rust" "strsim 0.11" "strsim::levenshtein")
(contract edits [str str] usize "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" "sitting")))
"#,
    )
    .expect("the program");
    let ran = aba(&[file.to_str().expect("a UTF-8 path")], &dir);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "3\n", "{errors}");
    assert_eq!(ran.status.code(), Some(0), "{errors}");
}

/// What `aba` says of the program `source`, saved as `distance.aba` in a
/// folder of its own, which it refuses.
fn refusal_of(name: &str, source: &str) -> String {
    let dir = folder(name);
    let file = dir.join("distance.aba");
    std::fs::write(&file, source).expect("the program");
    let ran = aba(&[file.to_str().expect("a UTF-8 path")], &dir);
    let errors = String::from_utf8_lossy(&ran.stderr).to_string();
    assert_eq!(ran.status.code(), Some(1), "{errors}");
    errors
}

// rustc finds that a contract does not say what the crate's function
// takes or gives. That is the program's error, at its contract, and not
// at whatever was written before it, as a function of a library.
#[test]
fn a_crate_function_contract_with_another_number_type_is_refused_at_the_contract() {
    let errors = refusal_of(
        "crate-gives",
        r#"(use aba/def) (use aba/io) (use aba/compare)
@(extern "Rust" "strsim 0.11" "strsim::levenshtein")
(contract edits [str str] u64 "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" "sitting")))
"#,
    );
    let mismatch = format!("error[{}]", Code::ContractMismatch.id());
    assert!(errors.contains(&mismatch), "{errors}");
    assert!(errors.contains("distance.aba:3:1"), "{errors}");
    assert!(errors.contains("`u64`"), "{errors}");
    assert!(
        errors.contains("`strsim::levenshtein` gives `usize`"),
        "{errors}"
    );
    assert!(errors.contains("help: write `usize`"), "{errors}");
    assert!(!errors.contains("compare.aba"), "{errors}");
    assert!(!errors.contains("fault in Aba"), "{errors}");
}

#[test]
fn a_crate_function_contract_with_another_parameter_type_is_refused_at_the_contract() {
    let errors = refusal_of(
        "crate-takes",
        r#"(use aba/def) (use aba/io) (use aba/compare)
@(extern "Rust" "strsim 0.11" "strsim::levenshtein")
(contract edits [str i64] usize "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" 7)))
"#,
    );
    let mismatch = format!("error[{}]", Code::ContractMismatch.id());
    assert!(errors.contains(&mismatch), "{errors}");
    assert!(errors.contains("distance.aba:3:1"), "{errors}");
    assert!(errors.contains("`i64`"), "{errors}");
    assert!(
        errors.contains("`strsim::levenshtein` takes `&str`"),
        "{errors}"
    );
    assert!(!errors.contains("fault in Aba"), "{errors}");
}

#[test]
fn a_rust_program_calls_the_functions_of_an_aba_file() {
    let dir = folder("library");
    std::fs::write(
        dir.join("greet.aba"),
        r#"(use aba/def) (use aba/io) (use aba/compare)
(contract Point (struct [x:i64 y:i64]) "A point.")
(contract shout [str] str "The text, louder.")
(defn shout [s] (do (var out (clone s)) (push! out "!") out))
(contract far? [Point] bool "Whether a point is far from the start.")
(defn far? [p] (> (+ (get p :x) (get p :y)) 10))
"#,
    )
    .expect("the Aba file");
    // the Aba file as a Rust module, which the Rust program takes in
    let emitted = aba(&["emit", "--lib", "greet.aba"], &dir);
    assert_eq!(
        emitted.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    std::fs::write(dir.join("greet.rs"), &emitted.stdout).expect("the module");
    std::fs::write(
        dir.join("main.rs"),
        r#"#[path = "greet.rs"]
mod greet;

fn main() {
    println!("{}", greet::shout(&String::from("hi")));
    println!("{}", greet::far_q(&greet::Point { x: 7, y: 9 }));
}
"#,
    )
    .expect("the Rust program");
    let rustc = aba2rs::Rustc::find().expect("rustc is installed: Aba needs it");
    let built = Command::new(rustc.path())
        .args(["--edition", "2021", "-o", "main", "main.rs"])
        .current_dir(&dir)
        .output()
        .expect("rustc runs");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(dir.join("main"))
        .output()
        .expect("the program runs");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "hi!\ntrue\n");
}
