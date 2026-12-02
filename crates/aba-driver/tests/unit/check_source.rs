//! `Compiler::check_source`: every problem of a source, not only the first.

use std::io;
use std::path::{Path, PathBuf};

use aba_driver::compiler::Compiler;
use aba_driver::source::SourceLoader;

/// One module, `/virtual/broken.aba`, whose only form is refused.
struct Memory;

impl SourceLoader for Memory {
    fn read(&self, path: &Path) -> io::Result<String> {
        match path.to_str() {
            Some("/virtual/broken.aba") => Ok("(+ 1 \"a\")\n(+ 2 true)\n".to_string()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.read(path).map(|_| path.to_path_buf())
    }
}

/// The headline of each problem of `source`, and the line it is on.
fn problems(source: &str) -> Vec<(usize, String)> {
    let mut compiler = Compiler::for_sources(Vec::new(), Memory);
    let found = compiler.check_source(source, Path::new("/virtual/main.aba"));
    found
        .into_iter()
        .map(|problem| {
            let line = problem
                .span
                .filter(|span| span.source == 0)
                .map_or(0, |span| source[..span.start].matches('\n').count() + 1);
            (line, problem.headline)
        })
        .collect()
}

#[test]
fn a_source_with_nothing_wrong_has_no_problems() {
    let source = "(contract double [i32] i32)\n(def double (fn [n] (* n 2)))\n(double 2)\n";
    assert_eq!(problems(source), []);
}

#[test]
fn each_form_that_is_refused_gives_its_first_problem() {
    let source = "(+ 1 \"a\")\n(def fine 1)\n(+ 2 true)\n(nothing-like-it)\n(+ fine 1)\n";
    let found = problems(source);
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [1, 3, 4], "{found:?}");
    assert_eq!(found[2].1, "unknown name `nothing-like-it`");
}

// a name a refused form would have defined is not reported again where
// it is used
#[test]
fn a_problem_that_repeats_a_refused_definition_is_left_out() {
    let source = "(def total (+ 1 \"a\"))\n(+ total 1)\n(+ 2 true)\n";
    let found = problems(source);
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [1, 3], "{found:?}");
}

// a module that does not check is one problem, and the last: every use
// of it afterwards would be refused for that one reason
#[test]
fn a_refused_import_ends_the_check() {
    let found = problems("(+ 3 true)\n(import broken)\n(broken/anything 1)\n(+ 4 true)\n");
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0].0, 1);
    // the problem is in the module, not on a line of this source
    assert_eq!(found[1].0, 0);
}

#[test]
fn a_source_that_does_not_read_gives_the_readers_problem() {
    let found = problems("(def a 1)\n(def b");
    assert_eq!(found, [(2, "unclosed `(`".to_string())]);
}

// keeping going is for `check_source` alone: `emit_source` still stops
#[test]
fn emitting_still_stops_at_the_first_problem() {
    let mut compiler = Compiler::for_sources(Vec::new(), Memory);
    let mut failures = 0;
    let emitted = compiler.emit_source(
        "(+ 1 \"a\")\n(+ 2 true)\n",
        Path::new("/virtual/main.aba"),
        &mut |event| {
            if matches!(event, aba_driver::session::Event::Failure(_)) {
                failures += 1;
            }
        },
    );
    assert!(emitted.is_none());
    assert_eq!(failures, 1);
}
