//! Helpers every session test uses: run sources in one session and read
//! back what happened.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Diagnostic, Kind};
use aba_driver::session::{Event, Outcome, Session, with_big_stack};

/// What every test session runs first: the macros the tests' sources
/// use, which a program imports the same way. The core has none.
pub const PRELUDE: &str = "(use aba/def) (use aba/flow) (use aba/compare) (use aba/io)";

/// A session with `PRELUDE` run.
pub fn session() -> Session {
    let mut session = Session::new();
    let outcome = session.run(PRELUDE, &mut |_| {});
    assert_eq!(outcome, Outcome::Ran, "the prelude runs");
    session
}

/// The text a run shows: what `aba/io` printed, as
/// it was written, and each other event on its own line. No final newline.
pub fn shown_text(session: &Session, events: &[Event]) -> String {
    let mut text = String::new();
    for event in events {
        match event {
            Event::Printed(written) | Event::PrintedError(written) => text.push_str(written),
            other => {
                text.push_str(&session.render(other, Colour::Off));
                text.push('\n');
            }
        }
    }
    text.strip_suffix('\n').unwrap_or(&text).to_string()
}

/// The lines a run printed to standard output, without their newlines.
pub fn printed_lines<'a>(events: impl IntoIterator<Item = &'a Event>) -> Vec<String> {
    let written: String = events
        .into_iter()
        .filter_map(|event| match event {
            Event::Printed(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    written.lines().map(str::to_string).collect()
}

/// What one run in a session produced.
pub struct Run {
    pub text: String,
    pub events: Vec<Event>,
    pub outcome: Outcome,
}

/// Runs each source in turn in one session, on a deep stack.
pub fn run_steps(steps: &[&str]) -> Vec<Run> {
    let steps: Vec<String> = steps.iter().map(|s| s.to_string()).collect();
    with_big_stack(move || {
        let mut session = session();
        steps
            .iter()
            .map(|source| {
                let mut events = Vec::new();
                let outcome = session.run(source, &mut |event| events.push(event));
                let text = shown_text(&session, &events);
                Run {
                    text,
                    events,
                    outcome,
                }
            })
            .collect()
    })
}

/// Runs `source` in a session with no library loaded: the core alone.
pub fn core_only(source: &str) -> Run {
    let source = source.to_string();
    with_big_stack(move || {
        let mut session = Session::new();
        let mut events = Vec::new();
        let outcome = session.run(&source, &mut |event| events.push(event));
        let text = shown_text(&session, &events);
        Run {
            text,
            events,
            outcome,
        }
    })
}

pub fn run(source: &str) -> Run {
    run_steps(&[source]).remove(0)
}

/// The errors of ownership and borrows: rustc's to find, never the
/// checker's, as Aba has no borrow checker of its own.
const OWNERSHIP: [aba_core::errors::codes::Code; 6] = [
    aba_core::errors::codes::Code::UseAfterMove,
    aba_core::errors::codes::Code::BorrowConflict,
    aba_core::errors::codes::Code::BadBorrow,
    aba_core::errors::codes::Code::MutArgumentNotVar,
    aba_core::errors::codes::Code::SetNotVar,
    aba_core::errors::codes::Code::VarInFunction,
];

/// The first error `source` fails with. One of ownership or borrows must
/// be rustc's: every test that asks for one checks so.
pub fn failure(source: &str) -> Diagnostic {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Failed, "source: {source}");
    let diagnostic = result
        .events
        .into_iter()
        .find_map(|event| match event {
            Event::Failure(diagnostic) => Some(diagnostic),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no failure for {source}"));
    if let aba_core::errors::diagnostic::Kind::Error(code) = diagnostic.kind {
        assert!(
            !OWNERSHIP.contains(&code) || diagnostic.by_rustc,
            "the checker refused this for ownership, which is rustc's to judge: {}\n{source}",
            diagnostic.headline
        );
    }
    diagnostic
}

/// Does `job` for each file, several at a time, and gives what each gave
/// in the order of the files. A file takes a compile to run, and there
/// are hundreds of them.
pub fn for_each_file<T: Send>(
    files: &[std::path::PathBuf],
    job: impl Fn(&std::path::Path) -> T + Sync,
) -> Vec<T> {
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<(usize, T)>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(file) = files.get(index) else {
                        break;
                    };
                    let result = job(file);
                    results
                        .lock()
                        .expect("no worker panics while it holds the results")
                        .push((index, result));
                }
            });
        }
    });
    let mut results = results.into_inner().expect("every worker has finished");
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// The kind of a failure, with rustc's borrow errors as one: which of
/// them rustc finds first, and so which Aba words it gets, is rustc's to
/// say. A test of a refused borrow checks that a borrow refused it.
pub fn borrow_class(kind: Kind) -> Kind {
    match kind {
        Kind::Error(Code::BadBorrow | Code::BorrowConflict | Code::UseAfterMove) => {
            Kind::Error(Code::BorrowConflict)
        }
        other => other,
    }
}

/// An installation containing a header and the library compiled from it.
pub fn c_fixture_dependency() -> String {
    let folder = crate::native_fixture::fixture();
    format!(
        r#"(depends-on native {{:c-library "libcfix.so" :header "native.h" :path {:?}}})"#,
        folder.to_str().expect("the fixture path is UTF-8")
    )
}
