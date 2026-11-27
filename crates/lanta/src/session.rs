//! A session: every binding and contract defined so far, and the one call
//! that reads, checks and runs code against them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use nu_ansi_term::Style;

use crate::c_bindings::CBinding;
use crate::c_headers::{Header, RecordId};
use crate::dependencies::{self, Declared};
use crate::runtime_report::{self, Record};
use crate::source::{FileSources, SourceLoader};
use crate::stdlib;
use aba_core::errors::ambiguous::Ambiguous;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Diagnostic};
use aba_core::errors::span::{Sources, Span};
use aba_core::lower::{Command, command, lower};
use aba_core::macros::{self, Macros};
use aba_core::trees::ast::{ContractKind, Expr, ExprKind, ImportExpr};
use aba_core::trees::form::Form;
use aba_core::types::Type;
use type_checker::{BUILTINS, COMMANDS, Checked, Checker, FORMS, Plan};

pub use crate::runtime_report::{ErrorReader, Places};

pub(crate) static INTERRUPTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The diagnostic is boxed so a result stays small.
pub(crate) enum Stop {
    Panic(Box<Diagnostic>),
}

impl Stop {
    pub fn panic(diagnostic: Diagnostic) -> Stop {
        Stop::Panic(Box::new(diagnostic))
    }
}

fn only_contracts(span: Span) -> Stop {
    Stop::panic(
        Diagnostic::error(Code::BadForm, "a contract file holds only contracts")
            .at(span)
            .label("not a contract, trait or import")
            .help("put definitions in the module itself, beside this file"),
    )
}

/// Something a run produces, in the order it happens.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Standard output text, exactly as written: `println`'s ends in its newline.
    Printed(String),
    PrintedError(String),
    Value {
        value: String,
        ty: String,
    },
    /// A contract head, printed for `contract` and for a function's `defn`.
    Contract(String),
    /// A `def` or `var` whose value is not a function, e.g. `a` and `i64`.
    Binding {
        name: String,
        ty: String,
    },
    /// Text from `doc` or `explain`.
    Text(String),
    Failure(Diagnostic),
    Interrupted,
}

impl Event {
    /// The event as the user sees it, or `None` for a failure, which needs
    /// the session's sources: see [`Session::render`].
    pub fn render(&self, colour: Colour) -> Option<String> {
        let typed = |left: &str, ty: &str| match colour {
            Colour::On => format!("{left}{}", Style::new().dimmed().paint(format!(":{ty}"))),
            Colour::Off => format!("{left}:{ty}"),
        };
        Some(match self {
            // shown without the newline println ended it with
            Event::Printed(text) | Event::PrintedError(text) => {
                text.strip_suffix('\n').unwrap_or(text).to_string()
            }
            Event::Text(text) | Event::Contract(text) => text.clone(),
            Event::Value { value, ty } => typed(value, ty),
            Event::Binding { name, ty } => typed(name, ty),
            Event::Interrupted => "interrupted".to_string(),
            Event::Failure(_) => return None,
        })
    }
}

/// Whether every form in a run went through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ran,
    Failed,
}

pub struct Session {
    sources: Sources,
    checker: Checker,
    /// The folder imports are read from, for each file running; innermost last.
    dirs: Vec<PathBuf>,
    loaded: HashSet<String>,
    /// A path means one file wherever it is imported from.
    module_files: HashMap<String, PathBuf>,
    file_modules: HashMap<PathBuf, String>,
    /// The modules running now, to catch an import in a circle.
    loading: Vec<(String, String)>,
    macros: Macros,
    in_contract_file: bool,
    module_has_contract_file: bool,
    gathering_file: bool,
    expansions: Vec<macros::Expansion>,
    rust_dependencies: HashMap<(usize, String), String>,
    c_dependencies: HashMap<(usize, String), CBinding>,
    c_types: HashMap<(Header, RecordId), Type>,
    offline: bool,
    /// Whether the type checker refused the last form, before it did anything.
    check_failed: bool,
    /// Type contracts that ran with the last form, ahead of their place in the file.
    early_run: Vec<String>,
    roots: Vec<PathBuf>,
    loader: Box<dyn SourceLoader>,
    /// Set while a program is gathered to be written as Rust: each form
    /// the checker accepts is added to it, and nothing runs.
    program: Option<aba2rs::Program>,
    /// Whether rustc builds what the session is given: the program so far and the new entry.
    compiled: bool,
    /// Every entry the session has taken, so the session can be made
    /// again from them when a later entry is refused or stops.
    history: Vec<Taken>,
    /// Where each form of the entry being taken ends in the program.
    entered: Vec<usize>,
    /// What the forms of the entry being taken say without running: a
    /// contract's head, a name bound. Each is shown once its form has run.
    said: Vec<Said>,
    work_folder: Option<PathBuf>,
    /// Whether the entry being taken is the session's last, as a file or `--eval`
    /// is: it reads standard input itself, and drops what it holds as it ends.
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

/// Something a form says without running, and where the form ends in the
/// program: it is shown once everything before that has run.
struct Said {
    ends_at: usize,
    event: Event,
}

/// How a program a session built left off.
enum Left {
    Done,
    /// rustc refused it, or it could not be built. Nothing ran.
    Refused,
    /// It panicked while the thing at this place in the program ran.
    Stopped(usize),
}

/// Names a file to write each entry's Rust to, as it is given to rustc.
const SHOW_RUST_VARIABLE: &str = "ABA_SHOW_RUST";

const BUSY_TRIES: usize = 200;
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_millis(5);

/// The system will not start a file that anything still has open to write, and a thread
/// starting another program just then holds it open, so a busy file is tried again.
fn run_built(program: &Path, reads_input: bool) -> std::io::Result<std::process::Output> {
    let mut tries = 0;
    loop {
        // Only a last entry reads standard input: an entry before it runs
        // again with each entry after it.
        let input = match reads_input {
            true => std::process::Stdio::inherit(),
            false => std::process::Stdio::null(),
        };
        let started = std::process::Command::new(program)
            .stdin(input)
            .env("ABA_RECORDS", "all")
            .stderr(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn();
        let ran = started.and_then(wait_or_interrupt);
        match ran {
            Err(error)
                if error.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < BUSY_TRIES =>
            {
                tries += 1;
                std::thread::sleep(BUSY_WAIT);
            }
            other => return other,
        }
    }
}

const WATCH_EVERY: std::time::Duration = std::time::Duration::from_millis(5);

fn wait_or_interrupt(mut child: std::process::Child) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    let read_all = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = read_all(
        child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let stderr = read_all(
        child
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if INTERRUPTED.load(Ordering::Relaxed) {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(WATCH_EVERY);
    };
    Ok(std::process::Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// How many sessions this process has made a work folder for.
static WORK_FOLDERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(folder) = &self.work_folder {
            // A folder left behind is in the system's temporary folder,
            // which the system clears.
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

const EXTENSION: &str = "aba";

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

fn is_constant(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::UInt(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::Str(_)
        | ExprKind::Nil => true,
        ExprKind::Vector(items) | ExprKind::GrowableVector(items) | ExprKind::Tuple(items) => {
            items.iter().all(is_constant)
        }
        _ => false,
    }
}

fn contract_name(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Contract(contract) => contract.name.clone(),
        _ => String::new(),
    }
}

impl Session {
    /// A session on the library roots `stdlib::roots` gives.
    pub fn new() -> Session {
        Session::with_library(stdlib::roots())
    }

    /// A session whose `aba/` imports are found in `roots`, tried in
    /// order. Nothing is loaded until something is imported.
    pub fn with_library(roots: Vec<PathBuf>) -> Session {
        Session::compiled_with_library(roots)
    }

    /// Creates a compiler session whose source files come from the caller.
    pub fn for_sources(roots: Vec<PathBuf>, loader: impl SourceLoader + 'static) -> Session {
        let mut session = Self::made_with_library(roots);
        session.loader = Box::new(loader);
        session
    }

    fn made_with_library(roots: Vec<PathBuf>) -> Session {
        Session {
            sources: Sources::new(),
            checker: Checker::default(),
            dirs: vec![PathBuf::from(".")],
            loaded: HashSet::new(),
            module_files: HashMap::new(),
            file_modules: HashMap::new(),
            loading: Vec::new(),
            macros: Macros::default(),
            in_contract_file: false,
            module_has_contract_file: false,
            gathering_file: false,
            expansions: Vec::new(),
            rust_dependencies: HashMap::new(),
            c_dependencies: HashMap::new(),
            c_types: HashMap::new(),
            offline: false,
            check_failed: false,
            early_run: Vec::new(),
            roots,
            loader: Box::new(FileSources),
            program: None,
            compiled: false,
            history: Vec::new(),
            entered: Vec::new(),
            said: Vec::new(),
            work_folder: None,
            last_entry: false,
        }
    }

    /// Says the next entry is the session's last, as `--eval` and `aba FILE` are: it
    /// reads standard input, and drops what it holds as it ends.
    pub fn next_entry_is_last(&mut self) {
        self.last_entry = true;
    }

    /// A session that runs what it is given by having rustc build it.
    pub fn compiled() -> Session {
        Session::compiled_with_library(stdlib::roots())
    }

    /// `compiled`, with `aba/` imports found in `roots`.
    pub fn compiled_with_library(roots: Vec<PathBuf>) -> Session {
        let mut session = Session::made_with_library(roots);
        session.compiled = true;
        session.program = Some(aba2rs::Program::new());
        session.checker.slot_width = None;
        session
    }

    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    fn collect_dependencies(&mut self, source: &str, id: usize) -> Result<(), Stop> {
        for form in aba_core::reader::forms(source, id) {
            let form = form.map_err(Stop::panic)?;
            let Some(form) = aba_core::cfg::configured(&form).map_err(Stop::panic)? else {
                continue;
            };
            let Some(declaration) = dependencies::declaration(&form) else {
                continue;
            };
            let (alias, declared) = declaration.map_err(Stop::panic)?;
            let key = (id, alias.to_string());
            if self.rust_dependencies.contains_key(&key) || self.c_dependencies.contains_key(&key) {
                return Err(Stop::panic(
                    Diagnostic::error(
                        Code::AlreadyDefined,
                        format!("dependency `{alias}` is declared twice"),
                    )
                    .at(form.span),
                ));
            }
            let mut dependency = match declared {
                Declared::Rust(dependency) => dependency,
                Declared::C(dependency) => {
                    let directory = self
                        .dirs
                        .last()
                        .map(PathBuf::as_path)
                        .unwrap_or(Path::new("."));
                    let header = dependency.resolve(directory).map_err(|why| {
                        Stop::panic(Diagnostic::error(Code::BadForm, why).at(form.span))
                    })?;
                    let same_header =
                        self.c_dependencies
                            .iter()
                            .find_map(|((source, _), binding)| {
                                (*source == id && binding.header == header).then_some(binding)
                            });
                    let binding = CBinding::new(header, form.span, same_header);
                    self.c_dependencies.insert(key, binding);
                    continue;
                }
            };
            if let Some(path) = dependency.path.as_mut() {
                let directory = self
                    .dirs
                    .last()
                    .map(PathBuf::as_path)
                    .unwrap_or(Path::new("."));
                let joined = directory.join(&*path);
                *path = self.loader.canonicalize(&joined).map_err(|error| {
                    Stop::panic(
                        Diagnostic::error(
                            Code::BadForm,
                            format!("cannot locate Rust crate at `{}`", joined.display()),
                        )
                        .at(form.span)
                        .help(error.to_string()),
                    )
                })?;
            }
            if let Some(program) = &mut self.program {
                self.rust_dependencies
                    .insert(key, program.add_dependency(dependency));
            }
        }
        Ok(())
    }

    fn resolve_extern_dependency(
        &self,
        expr: &mut Expr,
    ) -> Result<Option<(Header, RecordId)>, Diagnostic> {
        let ExprKind::Contract(contract) = &mut expr.kind else {
            return Ok(None);
        };
        let Some(link) = contract.link.as_mut().filter(|link| link.named_dependency) else {
            return Ok(None);
        };
        if link.abi == "C" {
            let Some(alias) = link.args.first() else {
                return Err(
                    Diagnostic::error(Code::BadForm, "a C extern needs a dependency name")
                        .at(link.span),
                );
            };
            let binding = self
                .c_dependencies
                .get(&(link.span.source, alias.clone()))
                .ok_or_else(|| {
                    Diagnostic::error(
                        Code::UnknownName,
                        format!("no C dependency named `{alias}` in this file"),
                    )
                    .at(link.span)
                })?;
            let Some(record) = binding.resolve(contract)? else {
                return Ok(None);
            };
            let key = (binding.header.clone(), record);
            if let Some(existing) = self.c_types.get(&key).filter(|ty| self.has_c_type(ty)) {
                contract.kind = ContractKind::CHeaderAlias(existing.clone());
                contract.link = None;
                return Ok(None);
            }
            return Ok(Some(key));
        }
        let [alias, path] = link.args.as_mut_slice() else {
            return Err(Diagnostic::error(
                Code::BadForm,
                "a Rust extern needs a dependency name and a path",
            )
            .at(link.span));
        };
        let root = self
            .rust_dependencies
            .get(&(link.span.source, alias.clone()))
            .map(String::as_str)
            .or_else(|| (alias == "std").then_some("std"))
            .ok_or_else(|| {
                Diagnostic::error(
                    Code::UnknownName,
                    format!("no Rust dependency named `{alias}` in this file"),
                )
                .at(link.span)
            })?;
        if !dependencies::is_rust_path(path) {
            return Err(
                Diagnostic::error(Code::BadForm, "a Rust extern needs a Rust item path")
                    .at(link.span),
            );
        }
        *path = format!("{root}::{path}");
        Ok(None)
    }

    fn has_c_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Struct(def) => self
                .checker
                .structs
                .get(&def.name)
                .is_some_and(|current| std::rc::Rc::ptr_eq(def, current)),
            Type::Handle(def) => self
                .checker
                .handles
                .get(&def.name)
                .is_some_and(|current| std::rc::Rc::ptr_eq(def, current)),
            _ => false,
        }
    }

    fn program_len(&self) -> usize {
        self.program.as_ref().map_or(0, aba2rs::Program::len)
    }

    /// Forgets everything checked and takes each history entry again, so an entry that
    /// was refused, or stopped part way, leaves nothing behind.
    fn rebuild(&mut self) {
        let history = std::mem::take(&mut self.history);
        self.checker = Checker::default();
        self.macros = Macros::default();
        self.loaded.clear();
        self.module_files.clear();
        self.file_modules.clear();
        self.loading.clear();
        self.in_contract_file = false;
        self.rust_dependencies.clear();
        self.c_dependencies.clear();
        self.c_types.clear();
        self.expansions.clear();
        self.early_run.clear();
        self.program = Some(aba2rs::Program::new());
        for taken in &history {
            let id = match &taken.name {
                Some(name) => self.sources.add_named(&taken.text, name),
                None => self.sources.add(&taken.text),
            };
            self.dirs.push(taken.folder.clone());
            // It was taken before, so it is taken again.
            let _ = self.run_forms(&taken.text, id, Some(taken.forms), &mut |_| {});
            self.dirs.pop();
        }
        self.entered.clear();
        self.said.clear();
        self.history = history;
    }

    fn work_folder(&mut self) -> std::io::Result<PathBuf> {
        if let Some(folder) = &self.work_folder {
            return Ok(folder.clone());
        }
        let number = WORK_FOLDERS.fetch_add(1, Ordering::Relaxed);
        let name = format!("aba-session-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder)?;
        self.work_folder = Some(folder.clone());
        Ok(folder)
    }

    fn show_said(&mut self, reached: usize, events: &mut dyn FnMut(Event)) {
        let said = std::mem::take(&mut self.said);
        for one in said {
            match one.ends_at <= reached {
                true => events(one.event),
                false => self.said.push(one),
            }
        }
    }

    /// An entry with nothing to run is only checked.
    fn build_and_run(&mut self, run: &aba2rs::Run, events: &mut dyn FnMut(Event)) -> Left {
        let Some(program) = &self.program else {
            return Left::Refused;
        };
        let make = match run {
            aba2rs::Run::Entry { starts_at } | aba2rs::Run::Last { starts_at }
                if !program.runs_code_from(*starts_at) =>
            {
                aba2rs::Make::Check
            }
            _ => aba2rs::Make::Program,
        };
        let emitted = program.emit_for(&self.checker.types.borrow(), run);
        if !emitted.c_export_errors.is_empty() {
            for error in emitted.c_export_errors {
                events(Event::Failure(error));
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
        let Some(rustc) = aba2rs::Rustc::find() else {
            return refuse(
                "rustc was not found".to_string(),
                "install Rust from https://rustup.rs, or name a rustc with ABA_RUSTC",
            );
        };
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
        if let Some(shown) = std::env::var_os(SHOW_RUST_VARIABLE) {
            let _ = std::fs::write(shown, &emitted.rust);
        }
        let options = aba2rs::BuildOptions {
            offline: self.offline,
            lock: None,
        };
        let built = match rustc.build_emitted(&emitted, &folder, make, options) {
            // The generic functions' bodies are checked too.
            Ok(aba2rs::Built::Refused(refusals)) => aba2rs::Built::Refused(refusals),
            Ok(built) => match rustc.generic_refusals_with_options(&emitted, &folder, options) {
                Ok(refusals) if !refusals.is_empty() => aba2rs::Built::Refused(refusals),
                Ok(_) => built,
                Err(error) => {
                    return refuse("rustc could not be run".to_string(), &error.to_string());
                }
            },
            Err(error) => return refuse("rustc could not be run".to_string(), &error.to_string()),
        };
        let program_file = match built {
            aba2rs::Built::Refused(refusals) => {
                let sources = &self.sources;
                let snippet = |span: Span| -> Option<String> {
                    let text = sources.text(span.source).get(span.start..span.end)?;
                    Some(text.lines().next()?.trim().to_string())
                };
                for refusal in &refusals {
                    events(Event::Failure(aba2rs::diagnostic(
                        refusal, &emitted, &snippet,
                    )));
                }
                return Left::Refused;
            }
            aba2rs::Built::Checked => {
                self.show_said(usize::MAX, events);
                return Left::Done;
            }
            aba2rs::Built::Program(program_file) => program_file,
        };
        let ran = run_built(&program_file, self.last_entry);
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
        for record in runtime_report::records_in(&output.stdout, &emitted.numbered, &emitted.frames)
        {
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
        if INTERRUPTED.swap(false, Ordering::Relaxed) {
            events(Event::Interrupted);
            return Left::Stopped(reached);
        }
        if !output.status.success() {
            let panic = match runtime_report::stack_overflow(&output.stderr) {
                Some(panic) => panic,
                // It stopped with no panic of Aba's: a fault in what Aba
                // wrote, whose own words are shown only on asking.
                None => {
                    let panic = Diagnostic::panic("the program stopped with no panic of its own")
                        .help("this is a fault in Aba, not in the program: please report it");
                    match std::env::var_os(SHOW_RUST_VARIABLE) {
                        Some(_) => panic.note(String::from_utf8_lossy(&output.stderr).trim()),
                        None => panic,
                    }
                }
            };
            events(Event::Failure(panic));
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
        let starts_at = self.program_len();
        self.entered.clear();
        self.said.clear();
        let gathered = self.run_forms(source, id, None, &mut |_| {});
        let run = match self.last_entry {
            true => aba2rs::Run::Last { starts_at },
            false => aba2rs::Run::Entry { starts_at },
        };
        let left = match self.entered.is_empty() && self.said.is_empty() {
            true => Left::Done,
            false => self.build_and_run(&run, events),
        };
        let folder = self.dirs.last().cloned().unwrap_or_default();
        let taken = |forms: usize| Taken {
            text: source.to_string(),
            name: name.map(str::to_string),
            folder: folder.clone(),
            forms,
        };
        let outcome = match left {
            Left::Done => {
                if !self.entered.is_empty() {
                    self.history.push(taken(self.entered.len()));
                }
                Outcome::Ran
            }
            Left::Refused => {
                self.rebuild();
                Outcome::Failed
            }
            Left::Stopped(reached) => {
                // The forms that ended before the one that stopped stay.
                let ran = self.entered.iter().filter(|end| **end <= reached).count();
                if ran > 0 {
                    self.history.push(taken(ran));
                }
                self.rebuild();
                Outcome::Failed
            }
        };
        self.entered.clear();
        self.said.clear();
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

    /// The text and file of `name`, the library module `module` or its contract file:
    /// read only from the root that serves `module`.
    fn library_source(&self, module: &str, name: &str) -> Option<(String, PathBuf)> {
        let Some(root) =
            stdlib::root_of_with(&self.roots, module, &|path| self.loader.is_file(path))
        else {
            return stdlib::bundled_source(name);
        };
        let file = root.join(format!("{name}.{EXTENSION}"));
        let text = self.loader.read(&file).ok()?;
        Some((text, file))
    }

    /// Ends the program: drops the top-level values that need dropping, in the reverse of
    /// the order they were made.
    pub fn finish(&mut self, events: &mut dyn FnMut(Event)) {
        // A last entry dropped what it held as it ended.
        if !self.history.is_empty() && !self.last_entry {
            self.build_and_run(&aba2rs::Run::End, events);
        }
    }

    pub fn run(&mut self, source: &str, events: &mut dyn FnMut(Event)) -> Outcome {
        let id = self.sources.add(source);
        self.run_source(source, id, None, events)
    }

    /// Runs the file at `path` as `run` runs typed code; its imports are
    /// read from the file's folder.
    pub fn run_file(&mut self, path: &Path, events: &mut dyn FnMut(Event)) -> Outcome {
        let Some(text) = self.read_script(path, events) else {
            return Outcome::Failed;
        };
        self.take_file_source(path, &text, events)
    }

    fn read_script(&self, path: &Path, events: &mut dyn FnMut(Event)) -> Option<String> {
        match self.loader.read(path) {
            Ok(text) => Some(text),
            Err(error) => {
                let failure = Diagnostic::error(
                    Code::UnknownName,
                    format!("cannot read `{}`", path.display()),
                )
                .help(error.to_string());
                events(Event::Failure(failure));
                None
            }
        }
    }

    fn take_file_source(
        &mut self,
        path: &Path,
        text: &str,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        let id = self.sources.add_named(text, &path.display().to_string());
        // `aba main.aba` has an empty parent. A native module's file must
        // not be a bare name, which the system would look for in its own
        // library folders before this one.
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
            _ => PathBuf::from("."),
        };
        self.dirs.push(dir);
        let name = path.display().to_string();
        let outcome = match self.gathering_file {
            true => self.run_script_with_contracts(path, text, &name, id, events),
            false => self.run_source(text, id, Some(&name), events),
        };
        self.dirs.pop();
        outcome
    }

    fn run_script_with_contracts(
        &mut self,
        path: &Path,
        text: &str,
        name: &str,
        id: usize,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        let file = path.with_extension("contracts.aba");
        let contracts = match self.loader.read(&file) {
            Ok(contracts) => contracts,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return self.run_source(text, id, Some(name), events);
            }
            Err(error) => {
                events(Event::Failure(
                    Diagnostic::error(Code::BadForm, format!("cannot read `{}`", file.display()))
                        .help(error.to_string()),
                ));
                return Outcome::Failed;
            }
        };
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let contracts = Some((contracts, file.display().to_string(), folder));
        let span = Span::new(id, 0, 0);
        let old = std::mem::replace(&mut self.module_has_contract_file, true);
        let result = self.run_contracted(name, contracts, text, name, span, events);
        self.module_has_contract_file = old;
        match result {
            Ok(()) => Outcome::Ran,
            Err(Stop::Panic(diagnostic)) => {
                events(Event::Failure(*diagnostic));
                Outcome::Failed
            }
        }
    }

    fn run_source(
        &mut self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        name: Option<&str>,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        INTERRUPTED.store(false, Ordering::Relaxed);
        // a file that does not read runs none of its forms; each form is read again when
        // it runs, so a file's forms are never all held together
        if let Some(Err(error)) = aba_core::reader::forms(source, id).find(Result::is_err) {
            events(Event::Failure(error));
            return Outcome::Failed;
        }
        // An entry of a compiled session is taken whole. A program
        // gathered only to be written as Rust is not run at all.
        if self.compiled {
            return self.run_entry(source, id, name, events);
        }
        if let Err(stop) = self.run_forms(source, id, None, events) {
            events(match stop {
                Stop::Panic(diagnostic) => Event::Failure(*diagnostic),
            });
            return Outcome::Failed;
        }
        Outcome::Ran
    }

    /// A form that names a type whose contract comes later is checked with that contract,
    /// which then runs ahead of its place: two types may hold each other.
    fn run_forms(
        &mut self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        limit: Option<usize>,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        self.collect_dependencies(source, id)?;
        // the forms that ran ahead of their place
        let mut early: Vec<usize> = Vec::new();
        // a form of the entry itself, not of a module it imports
        let entry = self.compiled && self.loading.is_empty();
        for (index, form) in aba_core::reader::forms(source, id).enumerate() {
            let form = form.expect("the same text read the same way a moment ago");
            if limit.is_some_and(|limit| index >= limit) {
                break;
            }
            if early.contains(&index) {
                if entry {
                    self.entered.push(self.program_len());
                }
                continue;
            }
            let mut made: Vec<Event> = Vec::new();
            let ran = match entry {
                true => self.run_form(&form, &mut |event| made.push(event)),
                false => self.run_form(&form, events),
            };
            let Err(stop) = ran else {
                if entry {
                    self.note_entered(made);
                }
                continue;
            };
            // only a form the checker refused has done nothing yet
            let unknown = self.checker.take_unknown_type();
            let later = match unknown.filter(|_| self.check_failed) {
                Some(name) => self.later_types(source, id, index, &name, &early),
                None => Vec::new(),
            };
            if later.is_empty() {
                return Err(stop);
            }
            let (places, contracts): (Vec<usize>, Vec<Expr>) = later.into_iter().unzip();
            let names: Vec<String> = contracts.iter().map(contract_name).collect();
            self.checker.expect_later(contracts);
            let mut made: Vec<Event> = Vec::new();
            match entry {
                true => {
                    self.run_form(&form, &mut |event| made.push(event))?;
                    self.note_entered(made);
                }
                false => self.run_form(&form, events)?,
            }
            for name in std::mem::take(&mut self.early_run) {
                if let Some(at) = names.iter().position(|other| *other == name) {
                    early.push(places[at]);
                }
            }
        }
        Ok(())
    }

    fn note_entered(&mut self, made: Vec<Event>) {
        let ends_at = self.program_len();
        self.entered.push(ends_at);
        for event in made {
            self.said.push(Said { ends_at, event });
        }
    }

    fn later_types(
        &self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        index: usize,
        name: &str,
        early: &[usize],
    ) -> Vec<(usize, Expr)> {
        let forms = aba_core::reader::forms(source, id).enumerate();
        let found: Vec<(usize, Expr)> = forms
            .skip(index + 1)
            .filter(|(at, _)| !early.contains(at))
            .filter_map(|(at, form)| Some((at, self.type_contract(&form.ok()?)?)))
            .collect();
        match found.iter().any(|(_, expr)| contract_name(expr) == name) {
            true => found,
            false => Vec::new(),
        }
    }

    fn type_contract(&self, form: &Form) -> Option<Expr> {
        let form = aba_core::cfg::configured(form).ok()??;
        let form = form.as_ref();
        if macros::is_definition(form) && !self.in_contract_file {
            return None;
        }
        let expand = self.macros.expand(form, &|name| self.macro_key(name));
        let form = expand.ok()?;
        if command(&form).ok()?.is_some() {
            return None;
        }
        let mut expr = lower(&form).ok()?;
        if matches!(&expr.kind, ExprKind::Contract(contract) if matches!(contract.kind, ContractKind::CHeaderType | ContractKind::CHeaderFunction))
        {
            return None;
        }
        self.resolve_extern_dependency(&mut expr).ok()?;
        let ExprKind::Contract(contract) = &mut expr.kind else {
            return None;
        };
        let defines = matches!(
            contract.kind,
            ContractKind::Struct(_)
                | ContractKind::Variant(_)
                | ContractKind::Enum(_)
                | ContractKind::Alias(_)
                | ContractKind::Handle
                | ContractKind::RustType
        );
        if !defines {
            return None;
        }
        if self.in_contract_file {
            contract.export = true;
        }
        Some(expr)
    }

    fn with_macro_template(&self, diagnostic: Diagnostic) -> Diagnostic {
        let Some(expansion) = self
            .expansions
            .iter()
            .rev()
            .find(|site| Some(site.expanded) == diagnostic.span)
        else {
            return diagnostic;
        };
        let template = self.sources.position(expansion.template);
        let path = self.sources.name(expansion.template.source);
        let context = format!(
            "macro template at {path}:{}:{}",
            template.line, template.column
        );
        let note = match &diagnostic.note {
            Some(note) => format!("{note}\n{context}"),
            None => context,
        };
        diagnostic.note(note)
    }

    fn run_form(&mut self, form: &Form, events: &mut dyn FnMut(Event)) -> Result<(), Stop> {
        self.check_failed = false;
        // a form for another system is skipped before anything reads it
        let Some(form) = aba_core::cfg::configured(form).map_err(Stop::panic)? else {
            return Ok(());
        };
        let form = form.as_ref();
        if dependencies::declaration(form).is_some() {
            return Ok(());
        }
        if macros::is_definition(form) && !self.in_contract_file {
            return self.define_macro(form, events);
        }
        let resolve = &|name: &str| self.macro_key(name);
        let result = if self.gathering_file {
            let mut expansions = Vec::new();
            let result = self
                .macros
                .expand_with_sites(form, resolve, &mut expansions);
            self.expansions.extend(expansions);
            result
        } else {
            self.macros.expand(form, resolve)
        };
        let form = result.map_err(|error| Stop::panic(self.with_macro_template(error)))?;
        if let Some(command) = command(&form).map_err(Stop::panic)? {
            return self.run_command(command, form.span, events);
        }
        let mut expr =
            lower(&form).map_err(|error| Stop::panic(self.with_macro_template(error)))?;
        let c_type = self
            .resolve_extern_dependency(&mut expr)
            .map_err(Stop::panic)?;
        if self.in_contract_file {
            match &mut expr.kind {
                ExprKind::Contract(contract) => contract.export = true,
                ExprKind::Trait(trait_expr) => trait_expr.export = true,
                ExprKind::Import(_) => {}
                _ => return Err(only_contracts(expr.span)),
            }
        }
        if !self.in_contract_file && self.module_has_contract_file {
            let exports = match &expr.kind {
                ExprKind::Contract(contract) => contract.export,
                ExprKind::Trait(trait_expr) => trait_expr.export,
                _ => false,
            };
            if exports {
                return Err(Stop::panic(
                    Diagnostic::error(
                        Code::BadForm,
                        "public declarations belong in the module's contract file",
                    )
                    .at(expr.span),
                ));
            }
        }
        if self.gathering_file
            && self
                .loading
                .last()
                .is_some_and(|(_, name)| !name.starts_with("aba/"))
            && let ExprKind::Def {
                value,
                mutable,
                storage,
                ..
            } = &mut expr.kind
            && !matches!(value.kind, ExprKind::Fn(_))
        {
            if *mutable || !is_constant(value) {
                return Err(Stop::panic(
                    Diagnostic::error(
                        Code::BadForm,
                        "imported module values must be compile-time constants",
                    )
                    .at(expr.span)
                    .help("put runtime initialization inside a function and call it explicitly"),
                ));
            }
            storage.is_static = true;
            storage.is_lazy = true;
        }
        match &expr.kind {
            ExprKind::Import(import) => return self.import(import, expr.span, events),
            ExprKind::Def { binder, .. } => self.not_a_macro(&binder.name, binder.span)?,
            ExprKind::Contract(contract) => self.not_a_macro(&contract.name, expr.span)?,
            _ => {}
        }
        let mut checked = match self.checker.check_top(&expr) {
            Ok(checked) => checked,
            Err(error) => {
                self.check_failed = true;
                return Err(Stop::panic(self.with_macro_template(error)));
            }
        };
        // a type contract from later in the file that this form named runs
        // here, ahead of its place
        self.early_run.clear();
        for (name, plan) in std::mem::take(&mut checked.early) {
            self.not_a_macro(&name, expr.span)?;
            let early = Checked {
                plan,
                instances: Vec::new(),
                early: Vec::new(),
            };
            self.finish_form(expr.span, early, events)?;
            self.early_run.push(name);
        }
        let imported = match (c_type, &checked.plan) {
            (Some(key), Plan::Contract(_, info, _)) => Some((key, info.ty.clone())),
            _ => None,
        };
        self.finish_form(expr.span, checked, events)?;
        if let Some((key, ty)) = imported {
            self.c_types.insert(key, ty);
        }
        Ok(())
    }

    fn gather_form(
        &mut self,
        span: Span,
        checked: &Checked,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let imported_action = self.gathering_file
            && !self.loading.is_empty()
            && matches!(checked.plan, Plan::Value { .. });
        if imported_action {
            // Checking the action may have instantiated a shared generic that a
            // caller also uses. Keep those definitions without emitting the action.
            if let Some(program) = &mut self.program {
                program.add_copies(&checked.instances);
            }
            return Ok(());
        }
        if let Some(program) = &mut self.program {
            program.add(checked, span);
        }
        match &checked.plan {
            Plan::Contract(_, info, _) => events(Event::Contract(info.head.clone())),
            Plan::GenericImpl(generic) => events(Event::Contract(generic.head.clone())),
            Plan::Impl(plan) => events(Event::Contract(plan.head.clone())),
            Plan::Define { name, info, .. } => {
                events(match (&info.ty, self.checker.contracts.get(name)) {
                    (Type::Function(_), Some(contract)) => Event::Contract(contract.head.clone()),
                    (ty, _) => Event::Binding {
                        name: name.clone(),
                        ty: ty.to_string(),
                    },
                });
            }
            Plan::Generic { name, .. } => {
                if let Some(head) = self.contract_head(name) {
                    events(Event::Contract(head));
                }
            }
            // A trait's head is said once its defaults pass, below, and
            // a value is shown by the program as it runs.
            Plan::Trait(..) | Plan::Value { .. } => {}
        }
        self.checker.apply(checked);
        let Plan::Trait(definition, head, _) = &checked.plan else {
            return Ok(());
        };
        match self.checker.check_defaults(&definition.name) {
            Ok(copies) => {
                if let Some(program) = &mut self.program {
                    program.add_copies(&copies);
                }
                events(Event::Contract(head.clone()));
                Ok(())
            }
            Err(error) => {
                self.checker.drop_trait(&definition.name);
                Err(Stop::panic(error))
            }
        }
    }

    /// Gathers the file at `path`, and every module it imports, as one program, and gives
    /// the Rust it means. Nothing runs.
    pub fn emit_file(
        &mut self,
        path: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Option<aba2rs::Emitted> {
        self.emit_file_as(path, &aba2rs::Run::Whole, events)
    }

    /// Checks a source and returns its generated Rust. The path identifies its
    /// diagnostic location and the directory for relative imports.
    pub fn emit_source(
        &mut self,
        source: &str,
        path: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Option<aba2rs::Emitted> {
        self.emit_source_as(source, path, &aba2rs::Run::Whole, events)
    }

    fn emit_file_as(
        &mut self,
        path: &Path,
        run: &aba2rs::Run,
        events: &mut dyn FnMut(Event),
    ) -> Option<aba2rs::Emitted> {
        let source = self.read_script(path, events)?;
        self.emit_source_as(&source, path, run, events)
    }

    fn emit_source_as(
        &mut self,
        source: &str,
        path: &Path,
        run: &aba2rs::Run,
        events: &mut dyn FnMut(Event),
    ) -> Option<aba2rs::Emitted> {
        self.program = Some(aba2rs::Program::new());
        // The program is gathered here, not run.
        let compiled = std::mem::replace(&mut self.compiled, false);
        let gathering_file = std::mem::replace(&mut self.gathering_file, true);
        let default_integer = std::mem::replace(&mut self.checker.default_integer, Type::I32);
        let v1_scripts = std::mem::replace(&mut self.checker.v1_scripts, true);
        let outcome = self.take_file_source(path, source, events);
        self.checker.default_integer = default_integer;
        self.checker.v1_scripts = v1_scripts;
        self.gathering_file = gathering_file;
        self.compiled = compiled;
        let program = self.program.take()?;
        if outcome == Outcome::Failed {
            return None;
        }
        let emitted = program.emit_for(&self.checker.types.borrow(), run);
        if !emitted.c_export_errors.is_empty() {
            for error in emitted.c_export_errors {
                events(Event::Failure(error));
            }
            return None;
        }
        Some(emitted)
    }

    /// Has rustc check the program in the file at `path`, and build it when `make` asks.
    /// Gives the program built, when one was. Nothing of the program runs here.
    pub fn compile_file(
        &mut self,
        path: &Path,
        work_folder: &Path,
        make: aba2rs::Make,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        self.compile_file_as(path, work_folder, make, &aba2rs::Run::Whole, events)
    }

    pub fn compile_source_run(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        self.compile_file_as(
            path,
            work_folder,
            aba2rs::Make::Program,
            &aba2rs::Run::Source,
            events,
        )
    }

    /// Has rustc check the program in the file at `path`, as `aba check` does; builds nothing.
    pub fn check_file(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        self.compile_file(path, work_folder, aba2rs::Make::Check, events)
            .0
    }

    /// The name a source was read under, a file's path, and its text.
    pub fn source(&self, id: aba_core::errors::span::SourceId) -> (&str, &str) {
        (self.sources.name(id), self.sources.text(id))
    }

    /// Has rustc build the file at `path` as a test program: its top-level values are made,
    /// its forms are not run, and the test it is started with runs.
    pub fn compile_tests(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        let make = aba2rs::Make::Program;
        self.compile_file_as(path, work_folder, make, &aba2rs::Run::Tests, events)
    }

    fn compile_file_as(
        &mut self,
        path: &Path,
        work_folder: &Path,
        make: aba2rs::Make,
        run: &aba2rs::Run,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        let Some(emitted) = self.emit_file_as(path, run, events) else {
            return (Outcome::Failed, None, Places::default());
        };
        self.compile_emitted(path, work_folder, make, &emitted, events)
    }

    /// Builds the native C library and returns its header on success.
    pub fn compile_c_library(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Option<(PathBuf, String)> {
        let mut emitted = self.emit_file_as(path, &aba2rs::Run::CLibrary, events)?;
        let Some(header) = emitted.c_header.take() else {
            events(Event::Failure(
                Diagnostic::error(Code::BadForm, "the file has no C exports")
                    .help("mark an Aba function contract @(export \"C\")"),
            ));
            return None;
        };
        let (_, library, _) =
            self.compile_emitted(path, work_folder, aba2rs::Make::CLibrary, &emitted, events);
        library.map(|library| (library, header))
    }

    fn compile_emitted(
        &mut self,
        path: &Path,
        work_folder: &Path,
        make: aba2rs::Make,
        emitted: &aba2rs::Emitted,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        let mut fail = |headline: String, help: &str| {
            let failure = Diagnostic::error(Code::BadForm, headline).help(help);
            events(Event::Failure(failure));
            (Outcome::Failed, None, Places::default())
        };
        if let Some(what) = emitted.unbuilt.first() {
            return fail(
                format!("aba cannot write {what} as Rust yet"),
                "this part of the language is not built for rustc yet",
            );
        }
        let Some(rustc) = aba2rs::Rustc::find() else {
            return fail(
                "rustc was not found".to_string(),
                "install Rust from https://rustup.rs, or name a rustc with ABA_RUSTC",
            );
        };
        let saved_lock = dependencies::saved_lock(path);
        let lock = match saved_lock.try_exists() {
            Ok(true) => Some(saved_lock.as_path()),
            Ok(false) => None,
            Err(error) => {
                return fail(
                    format!("cannot inspect `{}`", saved_lock.display()),
                    &error.to_string(),
                );
            }
        };
        let options = aba2rs::BuildOptions {
            offline: self.offline,
            lock,
        };
        let built = match rustc.build_emitted(emitted, work_folder, make, options) {
            // The generic functions' bodies are checked too.
            Ok(aba2rs::Built::Refused(refusals)) => aba2rs::Built::Refused(refusals),
            Ok(built) => match rustc.generic_refusals_with_options(emitted, work_folder, options) {
                Ok(refusals) if !refusals.is_empty() => aba2rs::Built::Refused(refusals),
                Ok(_) => built,
                Err(error) => {
                    return fail("rustc could not be run".to_string(), &error.to_string());
                }
            },
            Err(error) => return fail("rustc could not be run".to_string(), &error.to_string()),
        };
        let refusals = match built {
            aba2rs::Built::Checked => return (Outcome::Ran, None, Places::default()),
            aba2rs::Built::Program(program) => {
                let places = Places {
                    numbered: emitted.numbered.clone(),
                    frames: emitted.frames.clone(),
                };
                return (Outcome::Ran, Some(program), places);
            }
            aba2rs::Built::Refused(refusals) => refusals,
        };
        let sources = &self.sources;
        let snippet = |span: Span| -> Option<String> {
            let text = sources.text(span.source).get(span.start..span.end)?;
            // One line of it is enough to say where.
            let line = text.lines().next()?.trim();
            Some(line.to_string())
        };
        for refusal in &refusals {
            let failure = aba2rs::diagnostic(refusal, emitted, &snippet);
            events(Event::Failure(self.with_macro_template(failure)));
        }
        (Outcome::Failed, None, Places::default())
    }

    fn finish_form(
        &mut self,
        span: Span,
        checked: Checked,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        self.gather_form(span, &checked, events)
    }

    fn run_command(
        &mut self,
        command: Command,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        if self.in_contract_file {
            return Err(only_contracts(span));
        }
        match command {
            Command::Doc(name, at) => {
                let key = self.macro_key(&name).map_err(|a| Stop::panic(a.at(at)))?;
                let text = match key.and_then(|key| self.macros.get(&key)) {
                    Some(found) if !self.is_form(&name) => found
                        .doc
                        .clone()
                        .unwrap_or(format!("`{name}` has no doc string.")),
                    _ => self.checker.doc(&name, at).map_err(Stop::panic)?,
                };
                events(Event::Text(text));
            }
            Command::Explain(code, at) => match Code::parse(&code) {
                Some(found) => events(Event::Text(found.explanation().to_string())),
                None => {
                    return Err(Stop::panic(
                        Diagnostic::error(
                            Code::UnknownCode,
                            format!("unknown error code `{code}`"),
                        )
                        .at(at)
                        .label("no error has this code")
                        .help("codes look like E0001"),
                    ));
                }
            },
            // The program drops the value where the clear is, and rustc says whether it may.
            Command::Clear(name, at) => {
                let stored = self.checker.stored_name(&name);
                let slots = self.checker.clear(&name, at).map_err(Stop::panic)?;
                if let Some(program) = &mut self.program {
                    program.clear(&stored, &slots, at);
                }
            }
        }
        Ok(())
    }

    /// `(defmacro ...)`: the macro is used from the next form on.
    fn define_macro(&mut self, form: &Form, events: &mut dyn FnMut(Event)) -> Result<(), Stop> {
        let (name, mut found) = Macros::read(form).map_err(Stop::panic)?;
        // stored as the module's names are, so only an import reaches it
        let key = match self.checker.module() {
            Some(module) => format!("{module}/{name}"),
            None => name.clone(),
        };
        let built_in = self.is_form(&name) || BUILTINS.iter().any(|(b, _)| *b == name);
        let defined =
            self.checker.contracts.contains_key(&key) || self.checker.globals.contains_key(&key);
        if built_in || defined {
            let what = if defined { "defined" } else { "built in" };
            return Err(Stop::panic(
                Diagnostic::error(Code::AlreadyDefined, format!("`{name}` is already {what}"))
                    .at(form.span)
                    .label("a macro would hide it")
                    .help("pick another name"),
            ));
        }
        // a call to itself is to this macro, which is not stored yet
        found.pin(&|written| match written == name {
            true => Ok(Some(key.clone())),
            false => self.macro_key(written),
        });
        events(Event::Contract(format!("(defmacro {name})")));
        self.checker.add_macro(&key);
        self.macros.define(key, found);
        Ok(())
    }

    /// `Ambiguous` when two `use`d modules each have a macro by that name.
    fn macro_key(&self, name: &str) -> Result<Option<String>, Ambiguous> {
        self.checker
            .resolve_name(name, &|key| self.macros.contains(key))
    }

    fn is_form(&self, name: &str) -> bool {
        FORMS.iter().chain(&COMMANDS).any(|(form, _)| *form == name)
    }

    /// A name a macro has cannot also be defined: calls to it would expand.
    fn not_a_macro(&self, name: &str, span: Span) -> Result<(), Stop> {
        // two used modules' macros by this name still make it a macro
        if matches!(self.macro_key(name), Ok(None)) {
            return Ok(());
        }
        Err(Stop::panic(
            Diagnostic::error(Code::AlreadyDefined, format!("`{name}` is already a macro"))
                .at(span)
                .label("calls to it would expand the macro")
                .help("pick another name"),
        ))
    }

    fn import(
        &mut self,
        import: &ImportExpr,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let path = &import.path;
        let key = if self.gathering_file {
            self.module_file(path)
                .map_or_else(|| path.clone(), |file| file.to_string_lossy().into_owned())
        } else {
            self.one_file_one_module(path, span)?;
            path.clone()
        };
        if !self.loaded.contains(&key) {
            if let Some(start) = self.loading.iter().position(|(loading, _)| loading == &key) {
                let chain: Vec<&str> = self.loading[start..]
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .chain(std::iter::once(path.as_str()))
                    .collect();
                return Err(Stop::panic(
                    Diagnostic::error(Code::BadForm, format!("`{path}` imports itself"))
                        .at(span)
                        .label("an import in a circle")
                        .note(chain.join(" imports "))
                        .help("move what both need into a third module"),
                ));
            }
            let contracts = self.contracts_source(path);
            let body = match (self.module_source(path, span), &contracts) {
                // a contract file may come before its module is written
                (Err(_), Some((_, _, dir))) => {
                    (String::new(), format!("{path}.{EXTENSION}"), dir.clone())
                }
                (body, _) => body?,
            };
            let (text, name, dir) = body;
            self.loading.push((key.clone(), path.clone()));
            self.dirs.push(dir);
            let outer = self.checker.enter_module(Some(key.clone()));
            // a module imported from a contract file is ordinary code
            let in_contract_file = std::mem::replace(&mut self.in_contract_file, false);
            let had_contract_file =
                std::mem::replace(&mut self.module_has_contract_file, contracts.is_some());
            let result = self.run_contracted(path, contracts, &text, &name, span, events);
            self.module_has_contract_file = had_contract_file;
            self.in_contract_file = in_contract_file;
            self.checker.enter_module(outer);
            self.dirs.pop();
            self.loading.pop();
            if let Err(stop) = result {
                self.checker.forget_module(&key);
                if let Some(file) = self.module_files.remove(path) {
                    self.file_modules.remove(&file);
                }
                return Err(stop);
            }
            self.loaded.insert(key.clone());
        }
        self.checker.add_import(&key, import.prefix.as_deref());
        Ok(())
    }

    /// The file a module path names, when it is a file of the program's own.
    fn module_file(&self, path: &str) -> Option<PathBuf> {
        if path.starts_with("aba/") {
            return None;
        }
        let dir = self.dirs.last().cloned().unwrap_or_default();
        self.loader
            .canonicalize(&dir.join(format!("{path}.{EXTENSION}")))
            .ok()
    }

    /// A path is read from the importing file's folder, so one path can name two files, and
    /// two paths one file. The first import of a path says which file it is.
    fn one_file_one_module(&mut self, path: &str, span: Span) -> Result<(), Stop> {
        let Some(file) = self.module_file(path) else {
            return Ok(());
        };
        if let Some(first) = self.module_files.get(path)
            && *first != file
        {
            return Err(Stop::panic(
                Diagnostic::error(
                    Code::AlreadyDefined,
                    format!("two files are the module `{path}`"),
                )
                .at(span)
                .label(format!("here it is {}", file.display()))
                .note(format!("it was first {}", first.display()))
                .help("give one of them another name, or import both from one folder"),
            ));
        }
        if let Some(module) = self.file_modules.get(&file)
            && module != path
        {
            return Err(Stop::panic(
                Diagnostic::error(
                    Code::AlreadyDefined,
                    format!("{} is already the module `{module}`", file.display()),
                )
                .at(span)
                .label(format!("here it would be `{path}` too"))
                .help(format!(
                    "import it by one path everywhere: (import {module})"
                )),
            ));
        }
        self.module_files.insert(path.to_string(), file.clone());
        self.file_modules.insert(file, path.to_string());
        Ok(())
    }

    /// A module's contract file, then its forms, then the check that it
    /// defines every function its contract file promised.
    fn run_contracted(
        &mut self,
        path: &str,
        contracts: Option<(String, String, PathBuf)>,
        text: &str,
        name: &str,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let mut promised = Vec::new();
        if let Some((contracts, shown, _)) = contracts {
            let before: HashSet<String> = self.checker.contracts.keys().cloned().collect();
            let id = self.sources.add_named(&contracts, &shown);
            if path.starts_with("aba/") {
                self.checker.legacy_library_sources.insert(id);
            }
            // restored, not cleared: a contract file may import a module
            // whose own contract file runs inside it
            let outer = std::mem::replace(&mut self.in_contract_file, true);
            let ran = self.run_module(&contracts, id, events);
            self.in_contract_file = outer;
            ran?;
            promised = self
                .checker
                .contracts
                .iter()
                .filter(|(key, info)| {
                    !before.contains(*key)
                        && info.link.is_none()
                        && matches!(info.ty, Type::Function(_))
                })
                .map(|(key, _)| key.clone())
                .collect();
            promised.sort();
        }
        let id = self.sources.add_named(text, name);
        if path.starts_with("aba/") {
            self.checker.legacy_library_sources.insert(id);
        }
        self.run_module(text, id, events)?;
        let missing: Vec<String> = promised
            .iter()
            .filter(|key| {
                !self.checker.globals.contains_key(*key)
                    && !self.checker.generics.contains_key(*key)
            })
            .map(|key| format!("`{}`", key.rsplit('/').next().unwrap_or(key)))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Stop::panic(
            Diagnostic::error(
                Code::BadForm,
                format!("`{path}` does not define all its contracts"),
            )
            .at(span)
            .label("imported here")
            .note(format!("missing: {}", missing.join(", ")))
            .help(format!("write each with defn in {name}")),
        ))
    }

    /// `queue.contracts.aba` beside `queue.aba`: its text, the name errors show, and its folder.
    fn contracts_source(&self, path: &str) -> Option<(String, String, PathBuf)> {
        let dir = self.dirs.last().cloned().unwrap_or_default();
        let key = format!("{path}.contracts");
        let (text, file) = if path.starts_with("aba/") {
            self.library_source(path, &key)?
        } else {
            let file = dir.join(format!("{key}.{EXTENSION}"));
            (self.loader.read(&file).ok()?, file)
        };
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        Some((text, file.display().to_string(), folder))
    }

    fn run_module(
        &mut self,
        text: &str,
        id: aba_core::errors::span::SourceId,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        // as a file: one that does not read runs nothing, and its forms are
        // read again one at a time as they run
        if let Some(Err(error)) = aba_core::reader::forms(text, id).find(Result::is_err) {
            return Err(Stop::panic(error));
        }
        let mut printed = |event: Event| {
            if matches!(event, Event::Printed(_)) {
                events(event);
            }
        };
        self.run_forms(text, id, None, &mut printed)
    }

    /// A module's text, the name errors show it under, and the folder its imports are read from.
    fn module_source(&mut self, path: &str, span: Span) -> Result<(String, String, PathBuf), Stop> {
        let dir = self.dirs.last().cloned().unwrap_or_default();
        let missing = |label: String| {
            Stop::panic(
                Diagnostic::error(Code::UnknownName, format!("no module `{path}`"))
                    .at(span)
                    .label(label)
                    .help("check the path: / goes between folders, and .aba is left off"),
            )
        };
        if path.starts_with("aba/") {
            let (text, file) = self.library_source(path, path).ok_or_else(|| {
                let tried: Vec<String> =
                    self.roots.iter().map(|r| r.display().to_string()).collect();
                let tried = match tried.is_empty() {
                    true => "no library folders".to_string(),
                    false => format!("looked in: {}", tried.join(", ")),
                };
                Stop::panic(
                    Diagnostic::error(Code::UnknownName, format!("no module `{path}`"))
                        .at(span)
                        .label("not on the library path")
                        .note(tried)
                        .help(format!(
                            "check the name, or set {} to the folder that holds aba/",
                            stdlib::PATH_VAR
                        )),
                )
            })?;
            let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
            return Ok((text, file.display().to_string(), folder));
        }
        let file = dir.join(format!("{path}.{EXTENSION}"));
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        match self.loader.read(&file) {
            Ok(text) => Ok((text, file.display().to_string(), folder)),
            Err(_) => Err(missing(format!("nothing at {}", file.display()))),
        }
    }

    /// The event as the user sees it, without a final newline.
    pub fn render(&self, event: &Event, colour: Colour) -> String {
        match event {
            Event::Failure(diagnostic) => diagnostic
                .render(&self.sources, colour)
                .trim_end()
                .to_string(),
            other => other.render(colour).unwrap_or_default(),
        }
    }

    /// Every name Tab can complete: the session's bindings, the built-ins
    /// and the forms, sorted.
    pub fn completions(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .checker
            .globals
            .keys()
            .chain(self.checker.contracts.keys())
            .chain(self.checker.methods.keys())
            .chain(self.checker.traits.keys())
            .cloned()
            .chain(BUILTINS.iter().map(|(name, _)| name.to_string()))
            .chain(
                FORMS
                    .iter()
                    .chain(&COMMANDS)
                    .map(|(name, _)| name.to_string()),
            )
            .chain(self.macros.keys().flat_map(|key| {
                self.checker
                    .written_names(key, &|k| self.macros.contains(k))
            }))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The contract head of `name`, e.g. `(contract double [i64] i64)`.
    pub fn contract_head(&self, name: &str) -> Option<String> {
        self.checker
            .contracts
            .get(name)
            .map(|c| c.head.clone())
            .or_else(|| self.checker.method_head(name))
    }
}

/// Stops the running form, as Ctrl-C does.
pub fn interrupt() {
    INTERRUPTED.store(true, Ordering::Relaxed);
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
