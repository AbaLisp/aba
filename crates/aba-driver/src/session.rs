//! A session: every binding and contract defined so far, and the one call
//! that reads, checks and runs code against them.

use std::path::{Path, PathBuf};

use crate::compiler::{Compiler, Stop};
use crate::execution::{self, Record};
use crate::stdlib;
use crate::work_folder::WorkFolder;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Diagnostic};
use aba_core::errors::span::Span;

pub use crate::events::{Event, Outcome};

pub struct Session {
    compiler: Compiler,
    offline: bool,
    /// Entries replayed when a later entry fails.
    history: Vec<Taken>,
    work_folder: Option<WorkFolder>,
    last_entry: bool,
}

/// An entry a session has taken. `name` is its file, when it is from one; `forms` is
/// how many of its forms ran.
#[derive(Clone)]
struct Taken {
    text: String,
    name: Option<String>,
    folder: PathBuf,
    forms: usize,
}

/// How a program a session built left off.
enum Left {
    Done,
    /// rustc refused it, or it could not be built. Nothing ran.
    Refused,
    /// It panicked while the thing at this place in the program ran.
    Stopped(usize),
}

impl Default for Session {
    fn default() -> Session {
        Session::new()
    }
}

/// Deep enough for 10,000 nested calls, with room to spare. Only the pages used are touched.
const STACK_BYTES: usize = 1 << 30;

/// The fallback when the system refuses `STACK_BYTES`, as it does under a memory limit.
const SMALLER_STACK_BYTES: usize = 256 << 20;

/// How deep forms may nest when neither deep stack starts and Aba runs on
/// the caller's thread, whose stack may be 8 MiB.
const CALLER_NESTING: usize = 256;

impl Session {
    /// A session on the library roots `stdlib::roots` gives.
    pub fn new() -> Session {
        Session::with_library(stdlib::roots())
    }

    /// A session whose `aba/` imports are found in `roots`, tried in
    /// order. Nothing is loaded until something is imported.
    pub fn with_library(roots: Vec<PathBuf>) -> Session {
        Self {
            compiler: Compiler::for_evaluation(roots),
            offline: false,
            history: Vec::new(),
            work_folder: None,
            last_entry: false,
        }
    }

    /// Says the next entry is the session's last, as `--eval` and `aba FILE` are: it
    /// reads standard input, and drops what it holds as it ends.
    pub fn next_entry_is_last(&mut self) {
        self.last_entry = true;
    }

    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    /// Forgets everything checked and takes each history entry again, so an entry that
    /// was refused, or stopped part way, leaves nothing behind.
    fn rebuild(&mut self) {
        let history = std::mem::take(&mut self.history);
        self.compiler.reset_evaluation();
        for taken in &history {
            let id = match &taken.name {
                Some(name) => self.compiler.sources.add_named(&taken.text, name),
                None => self.compiler.sources.add(&taken.text),
            };
            self.compiler.dirs.push(taken.folder.clone());
            // It was taken before, so it is taken again.
            let _ = self
                .compiler
                .run_forms(&taken.text, id, Some(taken.forms), &mut |_| {});
            self.compiler.dirs.pop();
        }
        self.compiler.entered.clear();
        self.compiler.said.clear();
        self.history = history;
    }

    fn work_folder(&mut self) -> std::io::Result<&Path> {
        if self.work_folder.is_none() {
            self.work_folder = Some(WorkFolder::new()?);
        }
        Ok(&self
            .work_folder
            .as_ref()
            .expect("work folder was created")
            .path)
    }

    fn show_said(&mut self, reached: usize, events: &mut dyn FnMut(Event)) {
        let said = std::mem::take(&mut self.compiler.said);
        for one in said {
            match one.ends_at <= reached {
                true => events(one.event),
                false => self.compiler.said.push(one),
            }
        }
    }

    /// An entry with nothing to run is only checked.
    fn build_and_run(
        &mut self,
        run: &aba_rust_codegen::Run,
        events: &mut dyn FnMut(Event),
    ) -> Left {
        let Some(program) = &self.compiler.program else {
            return Left::Refused;
        };
        let make = match run {
            aba_rust_codegen::Run::Entry { starts_at }
            | aba_rust_codegen::Run::Last { starts_at }
                if !program.runs_code_from(*starts_at) =>
            {
                crate::toolchain::Make::Check
            }
            _ => crate::toolchain::Make::Program,
        };
        let emitted = program.emit_for(&self.compiler.checker.types.borrow(), run);
        if !emitted.c_export_errors.is_empty() {
            for error in emitted.c_export_errors {
                events(Event::Failure(self.compiler.with_macro_template(error)));
            }
            return Left::Refused;
        }
        let mut refuse = |headline: String, help: &str| {
            let failure = Diagnostic::error(Code::BadForm, headline).help(help);
            events(Event::Failure(failure));
            Left::Refused
        };
        if let Some(what) = emitted.unbuilt.first() {
            return refuse(
                format!("aba cannot write {what} as Rust yet"),
                "this part of the language is not built for rustc yet",
            );
        }
        let Some(rustc) = crate::toolchain::Rustc::find() else {
            return refuse(
                "rustc was not found".to_string(),
                "install Rust from https://rustup.rs, or name a rustc with ABA_RUSTC",
            );
        };
        let offline = self.offline;
        let folder = match self.work_folder() {
            Ok(folder) => folder,
            Err(error) => {
                return refuse(
                    "cannot make a folder to build in".to_string(),
                    &error.to_string(),
                );
            }
        };
        // For whoever works on Aba itself: the Rust of each entry.
        if let Some(shown) = std::env::var_os(crate::toolchain::SHOW_RUST_VARIABLE) {
            let _ = std::fs::write(shown, &emitted.rust);
        }
        let options = crate::toolchain::BuildOptions {
            offline,
            lock: None,
        };
        let built = match rustc.build_emitted(&emitted, folder, make, options) {
            Ok(built) => built,
            Err(error) => return refuse("rustc could not be run".to_string(), &error.to_string()),
        };
        let program_file = match built {
            crate::toolchain::Built::Refused(refusals) => {
                let sources = &self.compiler.sources;
                let snippet = |span: Span| -> Option<String> {
                    let text = sources.text(span.source).get(span.start..span.end)?;
                    Some(text.lines().next()?.trim().to_string())
                };
                for refusal in &refusals {
                    events(Event::Failure(aba_rust_codegen::diagnostic(
                        refusal, &emitted, &snippet,
                    )));
                }
                return Left::Refused;
            }
            crate::toolchain::Built::Checked => {
                self.show_said(usize::MAX, events);
                return Left::Done;
            }
            crate::toolchain::Built::Program(program_file) => program_file,
        };
        let ran = execution::eval(&program_file, self.last_entry, &emitted);
        let output = match ran {
            Ok(output) => output,
            Err(error) => {
                return refuse(
                    "the program could not be started".to_string(),
                    &error.to_string(),
                );
            }
        };
        let mut reached = 0usize;
        let mut stopped = false;
        for record in output.records {
            match record {
                Record::Printed(text) => events(Event::Printed(text)),
                Record::PrintedError(text) => events(Event::PrintedError(text)),
                Record::Value { value, ty } => events(Event::Value { value, ty }),
                Record::Form(number) => {
                    reached = number;
                    self.show_said(number, events);
                }
                Record::Panic(panic) => {
                    stopped = true;
                    events(Event::Failure(panic));
                }
            }
        }
        if stopped {
            return Left::Stopped(reached);
        }
        if let Some(failure) = output.failure {
            events(Event::Failure(failure));
            return Left::Stopped(reached);
        }
        self.show_said(usize::MAX, events);
        Left::Done
    }

    /// Nothing of the entry runs when rustc refuses any of it.
    fn run_entry(
        &mut self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        name: Option<&str>,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        let starts_at = self.compiler.program_len();
        self.compiler.entered.clear();
        self.compiler.said.clear();
        let gathered = self.compiler.run_forms(source, id, None, &mut |_| {});
        let run = match self.last_entry {
            true => aba_rust_codegen::Run::Last { starts_at },
            false => aba_rust_codegen::Run::Entry { starts_at },
        };
        let left = match self.compiler.entered.is_empty() && self.compiler.said.is_empty() {
            true => Left::Done,
            false => self.build_and_run(&run, events),
        };
        let folder = self.compiler.dirs.last().cloned().unwrap_or_default();
        let taken = |forms: usize| Taken {
            text: source.to_string(),
            name: name.map(str::to_string),
            folder: folder.clone(),
            forms,
        };
        let outcome = match left {
            Left::Done => {
                if !self.compiler.entered.is_empty() {
                    self.history.push(taken(self.compiler.entered.len()));
                }
                Outcome::Ran
            }
            Left::Refused => {
                self.rebuild();
                Outcome::Failed
            }
            Left::Stopped(reached) => {
                // The forms that ended before the one that stopped stay.
                let ran = self
                    .compiler
                    .entered
                    .iter()
                    .filter(|end| **end <= reached)
                    .count();
                if ran > 0 {
                    self.history.push(taken(ran));
                }
                self.rebuild();
                Outcome::Failed
            }
        };
        self.compiler.entered.clear();
        self.compiler.said.clear();
        match gathered {
            Ok(()) => outcome,
            // A form the type checker refused: what came before it ran.
            Err(stop) => {
                events(match stop {
                    Stop::Panic(diagnostic) => Event::Failure(*diagnostic),
                });
                Outcome::Failed
            }
        }
    }

    /// Ends the program: drops the top-level values that need dropping, in the reverse of
    /// the order they were made.
    pub fn finish(&mut self, events: &mut dyn FnMut(Event)) {
        // A last entry dropped what it held as it ended.
        if !self.history.is_empty() && !self.last_entry {
            self.build_and_run(&aba_rust_codegen::Run::End, events);
        }
    }

    pub fn run(&mut self, source: &str, events: &mut dyn FnMut(Event)) -> Outcome {
        let id = self.compiler.sources.add(source);
        self.run_source(source, id, None, events)
    }

    /// Runs the file at `path` as `run` runs typed code; its imports are
    /// read from the file's folder.
    pub fn run_file(&mut self, path: &Path, events: &mut dyn FnMut(Event)) -> Outcome {
        let Some(text) = self.compiler.read_script(path, events) else {
            return Outcome::Failed;
        };
        let id = self.compiler.enter_file(path, &text);
        let outcome = self.run_source(&text, id, Some(&path.display().to_string()), events);
        self.compiler.leave_file();
        outcome
    }

    fn run_source(
        &mut self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        name: Option<&str>,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        // a file that does not read runs none of its forms; each form is read again when
        // it runs, so a file's forms are never all held together
        if let Some(Err(error)) = aba_core::reader::forms(source, id).find(Result::is_err) {
            events(Event::Failure(error));
            return Outcome::Failed;
        }
        self.run_entry(source, id, name, events)
    }

    pub fn render(&self, event: &Event, colour: Colour) -> String {
        self.compiler.render(event, colour)
    }
}

/// Runs `job` on a thread with a stack deep enough for 10,000 nested calls. If the system
/// refuses, a smaller one is tried, then this thread with nesting capped at `CALLER_NESTING`.
pub fn with_big_stack<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
    // a thread that fails to start drops its closure, so the job waits in
    // a slot that whichever thread starts takes it from
    let slot = std::sync::Mutex::new(Some(job));
    let run_once = || {
        let job = slot
            .lock()
            .expect("never poisoned")
            .take()
            .expect("the job runs once");
        job()
    };
    std::thread::scope(|scope| {
        for stack_bytes in [STACK_BYTES, SMALLER_STACK_BYTES] {
            let started = std::thread::Builder::new()
                .stack_size(stack_bytes)
                .spawn_scoped(scope, run_once);
            if let Ok(thread) = started {
                return match thread.join() {
                    Ok(value) => value,
                    Err(cause) => std::panic::resume_unwind(cause),
                };
            }
        }
        let before = aba_core::reader::limit_nesting(CALLER_NESTING);
        let value = run_once();
        aba_core::reader::limit_nesting(before);
        value
    })
}
