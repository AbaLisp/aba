//! Build and execution operations used by the command-line adapter.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use aba_core::errors::diagnostic::Colour;

use crate::compiler::Compiler;
use crate::dependencies;
use crate::events::{Event, Outcome};
use crate::execution::{self, Places, ProcessOutput};
use crate::file_build::FileBuild;
use crate::session::Session;
use crate::toolchain::Make;
use crate::work_folder::WorkFolder;

const FAILED: u8 = 1;

pub enum Operation {
    Evaluate(String),
    Check {
        file: PathBuf,
        offline: bool,
    },
    Run {
        file: PathBuf,
        arguments: Vec<String>,
        offline: bool,
    },
    Build {
        file: PathBuf,
        library: bool,
        offline: bool,
    },
    Emit {
        file: PathBuf,
        library: bool,
    },
    UpdateDependencies {
        file: PathBuf,
        offline: bool,
    },
    Test {
        file: PathBuf,
    },
}

/// The output mode is part of the adapter's contract. Batch evaluation
/// buffers stdout even when delivering an error on that same stream.
pub enum Output<'a> {
    Line(&'a str),
    ErrorLine(&'a str),
    Buffered(&'a str),
    BufferedError(&'a str),
    ErrorBytes(&'a [u8]),
}

struct Report<'a> {
    colour: Colour,
    output: &'a mut dyn FnMut(Output<'_>),
}

impl Report<'_> {
    fn line(&mut self, text: String) {
        (self.output)(Output::Line(&text));
    }

    fn error(&mut self, text: String) {
        (self.output)(Output::ErrorLine(&text));
    }

    fn buffered_line(&mut self, text: &str) {
        (self.output)(Output::Buffered(text));
        (self.output)(Output::Buffered("\n"));
    }

    fn build_file<T>(
        &mut self,
        offline: bool,
        build: impl FnOnce(&mut FileBuild, &Path, &mut dyn FnMut(Event)) -> T,
    ) -> Option<(T, FileBuild, WorkFolder)> {
        let folder = match WorkFolder::new() {
            Ok(folder) => folder,
            Err(error) => {
                self.error(format!("error: cannot make a folder to build in: {error}"));
                return None;
            }
        };
        let mut compiler = FileBuild::new(offline);
        let mut failures = Vec::new();
        let built = build(&mut compiler, &folder.path, &mut |event| {
            if matches!(event, Event::Failure(_)) {
                failures.push(event);
            }
        });
        for failure in &failures {
            self.error(compiler.render(failure, self.colour));
        }
        Some((built, compiler, folder))
    }
}

impl Operation {
    /// Execute this operation and report its output as it becomes available.
    pub fn run(self, colour: Colour, output: &mut dyn FnMut(Output<'_>)) -> u8 {
        let report = &mut Report { colour, output };
        match self {
            Self::Evaluate(source) => {
                let mut session = Session::for_evaluation();
                session.next_entry_is_last();
                if run_and_print(&mut session, &source, report) == Outcome::Ran
                    && finish_and_print(&mut session, report) == Outcome::Ran
                {
                    0
                } else {
                    FAILED
                }
            }
            Self::Check { file, offline } => {
                compile(report, &file, Make::Check, Vec::new(), offline)
            }
            Self::Run {
                file,
                arguments,
                offline,
            } => compile(report, &file, Make::Program, arguments, offline),
            Self::Build {
                file,
                library: true,
                offline,
            } => build_c_library(report, &file, offline),
            Self::Build {
                file,
                library: false,
                offline,
            } => build(report, &file, offline),
            Self::Emit { file, library } => emit(report, &file, library),
            Self::UpdateDependencies { file, offline } => {
                update_dependencies(report, &file, offline)
            }
            Self::Test { file } => test(report, &file),
        }
    }
}

fn write_printed(report: &mut Report<'_>, event: &Event) {
    match event {
        Event::Printed(text) => (report.output)(Output::Buffered(text)),
        Event::PrintedError(text) => (report.output)(Output::BufferedError(text)),
        _ => {}
    }
}

/// Ends the program in `session`, printing what dropping its top-level
/// values prints, and a failure. `Outcome::Failed` when a drop failed.
fn finish_and_print(session: &mut Session, report: &mut Report<'_>) -> Outcome {
    let mut failures = Vec::new();
    session.finish(&mut |event| match event {
        Event::Printed(_) | Event::PrintedError(_) => write_printed(report, &event),
        Event::Failure(_) => failures.push(event),
        _ => {}
    });
    for failure in &failures {
        report.buffered_line(&session.render(failure, report.colour));
    }
    match failures.is_empty() {
        true => Outcome::Ran,
        false => Outcome::Failed,
    }
}

/// Runs `source` in `session`, printing each event as it happens.
fn run_and_print(session: &mut Session, source: &str, report: &mut Report<'_>) -> Outcome {
    let mut failures = Vec::new();
    let outcome = session.run(source, &mut |event| match event {
        Event::Printed(_) | Event::PrintedError(_) => write_printed(report, &event),
        _ => match event.render(report.colour) {
            Some(text) => report.buffered_line(&text),
            None => failures.push(event),
        },
    });
    for failure in &failures {
        report.buffered_line(&session.render(failure, report.colour));
    }
    outcome
}

fn emit(report: &mut Report<'_>, file: &Path, library: bool) -> u8 {
    let mut session = Compiler::for_files();
    let mut failures: Vec<Event> = Vec::new();
    let emitted = session.emit_file(file, &mut |event| {
        if matches!(event, Event::Failure(_)) {
            failures.push(event);
        }
    });
    for failure in &failures {
        report.error(session.render(failure, report.colour));
    }
    let Some(emitted) = emitted else {
        return FAILED;
    };
    let emitted = emitted.generated();
    for what in &emitted.unbuilt {
        report.error(format!("error: aba cannot write {what} as Rust yet"));
    }
    match library {
        true => report.line(emitted.library()),
        false => report.line(emitted.standalone()),
    }
    match emitted.unbuilt.is_empty() {
        true => 0,
        false => FAILED,
    }
}

fn compile(
    report: &mut Report<'_>,
    file: &std::path::Path,
    make: Make,
    arguments: Vec<String>,
    offline: bool,
) -> u8 {
    let Some(((outcome, program, places), compiler, folder)) =
        report.build_file(offline, |compiler, folder, events| match make {
            Make::Check => compiler.compile_file(file, folder, make, events),
            Make::Program => compiler.compile_source_run(file, folder, events),
            Make::CLibrary => unreachable!("the library has its own build command"),
        })
    else {
        return FAILED;
    };
    if matches!(outcome, Outcome::Failed) {
        return FAILED;
    }
    let Some(program) = program else {
        return 0;
    };
    run_program(
        report,
        &compiler,
        file,
        &program,
        &arguments,
        &places,
        &folder.path,
    )
}

fn build(report: &mut Report<'_>, file: &Path, offline: bool) -> u8 {
    let Some(((Outcome::Ran, Some(program), _), _, _folder)) = report
        .build_file(offline, |compiler, folder, events| {
            compiler.compile_file(file, folder, Make::Program, events)
        })
    else {
        return FAILED;
    };
    let built = file.with_extension(std::env::consts::EXE_EXTENSION);
    if built == file {
        report.error(format!(
            "error: the executable would overwrite `{}`",
            file.display()
        ));
        return FAILED;
    }
    match std::fs::copy(&program, &built) {
        Ok(_) => 0,
        Err(error) => {
            report.error(format!(
                "error: cannot write `{}`: {error}",
                built.display()
            ));
            FAILED
        }
    }
}

fn build_c_library(report: &mut Report<'_>, file: &Path, offline: bool) -> u8 {
    let Some(stem) = file.file_stem() else {
        report.error("error: the source file needs a name".to_owned());
        return FAILED;
    };
    let mut name = OsString::from(std::env::consts::DLL_PREFIX);
    name.push(stem);
    name.push(std::env::consts::DLL_SUFFIX);
    let library = file.with_file_name(name);
    let header = file.with_extension("h");
    if file == library || file == header {
        report.error(format!(
            "error: a library output would overwrite `{}`",
            file.display()
        ));
        return FAILED;
    }

    let Some((Some((built, declarations)), _, _folder)) = report
        .build_file(offline, |compiler, folder, events| {
            compiler.compile_c_library(file, folder, events)
        })
    else {
        return FAILED;
    };
    if let Err(error) = install_c_outputs(&built, &library, &header, &declarations) {
        report.error(format!(
            "error: cannot install `{}` and `{}`: {error}",
            library.display(),
            header.display()
        ));
        return FAILED;
    }
    0
}

fn install_c_outputs(
    built: &std::path::Path,
    library: &std::path::Path,
    header: &std::path::Path,
    declarations: &str,
) -> std::io::Result<()> {
    use std::{fs, io, path::Path};

    let directory = library.parent().unwrap_or_else(|| Path::new("."));
    let staging = WorkFolder::in_directory(directory)?;
    let new_library = staging.path.join("library");
    let new_header = staging.path.join("header");
    let old_header = staging.path.join("previous-header");
    fs::copy(built, &new_library)?;
    fs::write(&new_header, declarations)?;
    let had_header = match fs::symlink_metadata(header) {
        Ok(metadata) if metadata.is_file() => {
            fs::copy(header, &old_header)?;
            true
        }
        Ok(_) => {
            return Err(io::Error::other("the header output is not a regular file"));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    fs::rename(new_header, header)?;
    if let Err(install_error) = fs::rename(new_library, library) {
        let restore = if had_header {
            fs::rename(old_header, header)
        } else {
            fs::remove_file(header)
        };
        restore.map_err(|error| {
            io::Error::other(format!(
                "{install_error}; cannot restore the C header: {error}"
            ))
        })?;
        return Err(install_error);
    }
    Ok(())
}

fn update_dependencies(report: &mut Report<'_>, file: &Path, offline: bool) -> u8 {
    let result = (|| {
        let folder = WorkFolder::new()?;
        let saved = dependencies::saved_lock(file);
        if !saved.try_exists()? {
            return Err(std::io::Error::other(format!(
                "no saved lockfile at `{}`",
                saved.display()
            )));
        }
        let mut session = Compiler::for_files();
        let mut failures = Vec::new();
        let emitted = session.emit_file(file, &mut |event| {
            if matches!(event, Event::Failure(_)) {
                failures.push(event);
            }
        });
        for failure in &failures {
            report.error(session.render(failure, report.colour));
        }
        let Some(emitted) = emitted else {
            return Ok(FAILED);
        };
        let rustc = crate::toolchain::Rustc::find()
            .ok_or_else(|| std::io::Error::other("rustc was not found"))?;
        rustc.update_dependencies(emitted.generated(), &folder.path, &saved, offline)?;
        Ok(0)
    })();
    match result {
        Ok(code) => code,
        Err(error) => {
            report.error(format!("error: cannot update dependencies: {error}"));
            FAILED
        }
    }
}

/// Each test runs as a program of its own, so one that fails ends only itself.
fn test(report: &mut Report<'_>, file: &Path) -> u8 {
    let Some(((Outcome::Ran, Some(program), places), compiler, _folder)) = report
        .build_file(false, |compiler, folder, events| {
            compiler.compile_tests(file, folder, events)
        })
    else {
        return FAILED;
    };
    // the program says its tests' names when it is given none
    let names = match execution::test_names(&program) {
        Ok(names) => names,
        Err(error) => {
            report.error(format!("error: the tests could not be started: {error}"));
            return FAILED;
        }
    };
    let plural = if names.len() == 1 { "" } else { "s" };
    report.line(format!("running {} test{plural}", names.len()));
    let mut failed: Vec<(String, String)> = Vec::new();
    for name in &names {
        let ran = match execution::test(&program, name, &places) {
            Ok(ran) => ran,
            Err(error) => {
                report.line(format!("test {name} ... FAILED"));
                failed.push((name.clone(), format!("it could not be started: {error}\n")));
                continue;
            }
        };
        let passed = ran.passed;
        report.line(format!(
            "test {name} ... {}",
            if passed { "ok" } else { "FAILED" }
        ));
        if passed {
            continue;
        }
        let mut told = String::from_utf8_lossy(&ran.stdout).to_string();
        told.push_str(&String::from_utf8_lossy(&ran.stderr));
        for panic in ran.panics {
            let failure = Event::Failure(panic);
            told.push_str(&compiler.render(&failure, report.colour));
            told.push('\n');
        }
        failed.push((name.clone(), told));
    }
    if !failed.is_empty() {
        report.line("\nfailures:\n".to_owned());
        for (name, told) in &failed {
            report.line(format!("---- {name} ----\n{told}"));
        }
    }
    let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
    report.line(format!(
        "\ntest result: {verdict}. {} passed; {} failed",
        names.len() - failed.len(),
        failed.len()
    ));
    match failed.is_empty() {
        true => 0,
        false => FAILED,
    }
}

fn run_program(
    report: &mut Report<'_>,
    session: &FileBuild,
    file: &Path,
    program: &Path,
    arguments: &[String],
    places: &Places,
    work_folder: &Path,
) -> u8 {
    let result = execution::run(
        file,
        program,
        arguments,
        places,
        work_folder,
        |event| match event {
            ProcessOutput::Stderr(bytes) => (report.output)(Output::ErrorBytes(bytes)),
            ProcessOutput::Panic(panic) => {
                report.error(session.render(&Event::Failure(panic), report.colour))
            }
        },
    );
    match result {
        Ok(status) => status,
        Err(error) => {
            report.error(format!("error: {error}"));
            FAILED
        }
    }
}
