//! The library path: `aba/` imports are found in library roots, tried in
//! order, and not in the importing file's folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use aba_core::errors::diagnostic::Colour;
use aba_driver::session::{Outcome, Session, with_big_stack};
use aba_driver::stdlib;

const BINARY: &str = "/opt/aba/bin/aba";
const INSTALLED: &str = "/opt/aba/lib/aba";

fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-library-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

/// Writes the module at `module`, such as `aba/greet`, under `root`.
fn write(root: &Path, module: &str, text: &str) {
    let file = root.join(format!("{module}.aba"));
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("the folder");
    std::fs::write(file, text).expect("the file");
}

fn joined(entries: &[&str]) -> OsString {
    std::env::join_paths(entries).expect("entries with no separator")
}

/// Runs `main.aba` in `dir`, or `source` when there is no such file, in a
/// session on `roots` and then the library the tests run with.
fn run_on(roots: Vec<PathBuf>, dir: Option<PathBuf>, source: &str) -> (Outcome, String) {
    let source = source.to_string();
    with_big_stack(move || {
        let mut all = roots;
        all.extend(stdlib::roots());
        let mut session = Session::with_library(all);
        let mut events = Vec::new();
        let outcome = match dir {
            Some(dir) => session.run_file(&dir.join("main.aba"), &mut |e| events.push(e)),
            None => session.run(&source, &mut |e| events.push(e)),
        };
        let text: Vec<String> = events
            .iter()
            .map(|e| session.render(e, Colour::Off))
            .collect();
        (outcome, text.join("\n"))
    })
}

fn greet(says: &str) -> String {
    format!("(use aba/def) @public (contract hi [] str \"Say hi.\") (def hi (fn [] \"{says}\"))")
}

#[test]
fn roots_are_aba_path_then_lib_beside_the_binary() {
    let aba_path = joined(&["/one", "/two"]);
    let roots = stdlib::roots_from(Some(&aba_path), Some(Path::new(BINARY)));
    let expected: Vec<PathBuf> = ["/one", "/two", INSTALLED].map(PathBuf::from).into();
    assert_eq!(roots, expected);
}

#[test]
fn empty_entries_in_aba_path_are_skipped() {
    let aba_path = joined(&["", "/one", ""]);
    let roots = stdlib::roots_from(Some(&aba_path), Some(Path::new(BINARY)));
    let expected: Vec<PathBuf> = ["/one", INSTALLED].map(PathBuf::from).into();
    assert_eq!(roots, expected);
}

#[test]
fn with_no_aba_path_only_the_installed_library_is_tried() {
    let roots = stdlib::roots_from(None, Some(Path::new(BINARY)));
    assert_eq!(roots, [PathBuf::from(INSTALLED)]);
}

#[test]
fn with_no_binary_only_aba_path_is_tried() {
    let aba_path = joined(&["/one"]);
    let roots = stdlib::roots_from(Some(&aba_path), None);
    assert_eq!(roots, [PathBuf::from("/one")]);
}

#[test]
fn find_takes_the_first_root_that_has_the_file() {
    let first = scratch("find-first");
    let second = scratch("find-second");
    let roots = [first.clone(), second.clone()];
    write(&second, "aba/pick", "");
    assert_eq!(
        stdlib::find(&roots, "aba/pick"),
        Some(second.join("aba/pick.aba"))
    );
    write(&first, "aba/pick", "");
    assert_eq!(
        stdlib::find(&roots, "aba/pick"),
        Some(first.join("aba/pick.aba"))
    );
    assert_eq!(stdlib::find(&roots, "aba/nope"), None);
}

#[test]
fn a_module_on_the_path_is_imported() {
    let root = scratch("imported");
    write(&root, "aba/greet", &greet("from the path"));
    let (outcome, text) = run_on(vec![root], None, "(import aba/greet) (greet/hi)");
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.contains("from the path"), "{text}");
}

#[test]
fn the_first_root_wins() {
    let first = scratch("wins-first");
    let second = scratch("wins-second");
    write(&first, "aba/greet", &greet("first"));
    write(&second, "aba/greet", &greet("second"));
    let (outcome, text) = run_on(vec![first, second], None, "(import aba/greet) (greet/hi)");
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.contains("first"), "{text}");
    assert!(!text.contains("second"), "{text}");
}

#[test]
fn a_contract_file_on_the_path_is_held_to() {
    let root = scratch("contracts");
    write(
        &root,
        "aba/promise.contracts",
        "(contract kept [] i64 \"Kept.\")",
    );
    write(&root, "aba/promise", "");
    let (outcome, text) = run_on(vec![root], None, "(import aba/promise)");
    assert_eq!(outcome, Outcome::Failed, "{text}");
    assert!(text.contains("does not define all its contracts"), "{text}");
}

#[test]
fn a_module_on_no_root_is_not_found() {
    let (outcome, text) = run_on(Vec::new(), None, "(import aba/nope)");
    assert_eq!(outcome, Outcome::Failed, "{text}");
    assert!(text.contains("no module `aba/nope`"), "{text}");
    assert!(text.contains("not on the library path"), "{text}");
}

#[test]
fn a_local_aba_folder_does_not_shadow_the_library() {
    let root = scratch("shadow-root");
    let dir = scratch("shadow-program");
    write(&root, "aba/greet", &greet("library"));
    write(&dir, "aba/greet", &greet("local"));
    write(
        &dir,
        "main",
        "(use aba/io) (import aba/greet) (println (show (greet/hi)))",
    );
    let (outcome, text) = run_on(vec![root], Some(dir), "");
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.contains("library"), "{text}");
    assert!(!text.contains("local"), "{text}");
}

#[test]
fn a_contract_file_in_a_later_root_is_not_read() {
    let first = scratch("contracts-first");
    let second = scratch("contracts-second");
    write(&first, "aba/greet", &greet("first"));
    // were it read, aba/greet would not define all its contracts
    write(
        &second,
        "aba/greet.contracts",
        "(contract extra [] i64 \"Extra.\")",
    );
    let (outcome, text) = run_on(vec![first, second], None, "(import aba/greet) (greet/hi)");
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.contains("first"), "{text}");
}

#[test]
fn a_contract_file_holds_only_contracts_after_a_nested_import() {
    let root = scratch("nested-contracts");
    write(
        &root,
        "aba/outer.contracts",
        "(import aba/inner)\n(def planted 1)",
    );
    write(&root, "aba/outer", "");
    write(&root, "aba/inner.contracts", "# nothing promised");
    write(&root, "aba/inner", "");
    let (outcome, text) = run_on(vec![root], None, "(import aba/outer)");
    assert_eq!(outcome, Outcome::Failed, "{text}");
    assert!(
        text.contains("a contract file holds only contracts"),
        "{text}"
    );
}
