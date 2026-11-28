//! Aba runs on its core alone: no module loads by itself, and a module's
//! macros are reached as its functions are, through `use` or `import`.

use std::path::{Path, PathBuf};

use aba_driver::session::{Outcome, Session, with_big_stack};
use aba_driver::stdlib;

/// Runs each source in turn in one session on `roots`, and gives back
/// what the last one did.
fn run_with(roots: Vec<PathBuf>, steps: &[&str]) -> (Outcome, String) {
    let steps: Vec<String> = steps.iter().map(|s| s.to_string()).collect();
    with_big_stack(move || {
        let mut session = Session::with_library(roots);
        let mut last = (Outcome::Ran, String::new());
        for source in &steps {
            let mut events = Vec::new();
            let outcome = session.run(source, &mut |e| events.push(e));
            last = (outcome, crate::support::shown_text(&session, &events));
        }
        last
    })
}

/// `run_with` on the library the tests run with.
fn run(steps: &[&str]) -> (Outcome, String) {
    run_with(stdlib::roots(), steps)
}

fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-core-alone-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

fn write(root: &Path, module: &str, text: &str) {
    let file = root.join(format!("{module}.aba"));
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("the folder");
    std::fs::write(file, text).expect("the file");
}

#[test]
fn a_session_runs_on_the_core_with_no_library() {
    let (outcome, text) = run_with(Vec::new(), &["(def a 1) (if true a 0)"]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "a:i64\n1:i64");
}

#[test]
fn no_macro_is_there_without_an_import() {
    for source in [
        "(defn f [] 1)",
        "(when true 1)",
        "(let [a 1] a)",
        "(and true)",
    ] {
        let (outcome, text) = run(&[source]);
        assert_eq!(outcome, Outcome::Failed, "{source}: {text}");
    }
}

#[test]
fn an_unknown_prelude_macro_says_which_module_has_it() {
    let (_, text) = run(&["(defn f [] 1)"]);
    assert!(text.contains("(use aba/stdlib)"), "{text}");
    let (_, text) = run(&["(when true 1)"]);
    assert!(text.contains("(use aba/stdlib)"), "{text}");
}

#[test]
fn use_gives_a_modules_macros_by_their_own_names() {
    let (outcome, text) = run(&[
        "(use aba/def)",
        "(contract f [] i64 \"F.\")",
        "(defn f [] (let [a 2] a))",
        "(f)",
    ]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "2:i64");
}

#[test]
fn import_gives_them_under_the_prefix_and_not_bare() {
    let (outcome, text) = run(&[
        "(import aba/flow) (use aba/io)",
        "(flow/when true (println \"yes\"))",
    ]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.contains("yes"), "{text}");
    let (outcome, text) = run(&["(import aba/flow)", "(when true 1)"]);
    assert_eq!(outcome, Outcome::Failed, "{text}");
}

#[test]
fn import_as_gives_them_under_its_name() {
    let (outcome, text) = run(&["(import aba/flow :as f)", "(f/and true true false)"]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "false:bool");
}

#[test]
fn a_macro_that_calls_itself_works_under_a_prefix() {
    // `or` expands to an `or` of the rest: that one must be found too
    let (outcome, text) = run(&["(import aba/flow)", "(flow/or false false true)"]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "true:bool");
}

#[test]
fn a_module_sees_only_the_macros_it_imports() {
    let root = scratch("unseen");
    write(&root, "aba/needs", "(when true (println \"hi\"))");
    let mut roots = vec![root];
    roots.extend(stdlib::roots());
    let (outcome, text) = run_with(roots, &["(use aba/flow)", "(import aba/needs)"]);
    assert_eq!(outcome, Outcome::Failed, "{text}");
    assert!(text.contains("when"), "{text}");
}

#[test]
fn a_module_that_uses_a_macro_gets_it() {
    let root = scratch("seen");
    write(
        &root,
        "aba/needs",
        "(use aba/def) @export (contract two [] i64 \"Two.\") (defn two [] (let [a 2] a))",
    );
    let mut roots = vec![root];
    roots.extend(stdlib::roots());
    let (outcome, text) = run_with(roots, &["(import aba/needs)", "(needs/two)"]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "2:i64");
}

#[test]
fn anyone_may_define_the_prelude_names() {
    let (outcome, text) = run(&["(defmacro when [c x] `(if ,c ,x 0))", "(when true 5)"]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "5:i64");
    let (outcome, text) = run(&[
        "(defmacro defn [name params body] `(def ,name (fn ,params ,body)))",
        "(contract three [] i64 \"Three.\")",
        "(defn three [] 3)",
        "(three)",
    ]);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "3:i64");
}

#[test]
fn a_missing_library_module_says_where_it_looked() {
    let empty = scratch("empty");
    let (outcome, text) = run_with(vec![empty], &["(use aba/def)"]);
    assert_eq!(outcome, Outcome::Failed, "{text}");
    assert!(text.contains("no module `aba/def`"), "{text}");
    assert!(text.contains("aba-core-alone-empty"), "{text}");
    assert!(text.contains("ABA_PATH"), "{text}");
}
