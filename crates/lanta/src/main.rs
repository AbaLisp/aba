//! `aba` starts the REPL; `aba --eval "FORMS"` runs forms and exits;
//! `aba FILE` runs a file.

use std::ffi::OsString;
use std::process::ExitCode;

use lanta::output;
use lanta::repl;
use lanta::session::{Outcome, Session, with_big_stack};

const USAGE: &str = "usage: aba [--eval FORMS]\n       aba FILE [ARGS...]\n       \
                     aba check [--offline] FILE\n       aba run [--offline] FILE [ARGS...]\n       \
                     aba build [--offline] [--lib] FILE\n       aba deps update [--offline] FILE\n       aba test FILE\n       \
                     aba emit [--lib] FILE";

const FAILED: u8 = 1;
const BAD_USAGE: u8 = 2;

fn main() -> ExitCode {
    // output kept for a file or a pipe is written however the program ends
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        output::flush();
        report(panic);
    }));
    let code = run();
    output::flush();
    code
}

fn run() -> ExitCode {
    // args_os, as std::env::args panics on an argument that is not UTF-8
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some((first, rest)) = raw.split_first() else {
        return with_big_stack(|| match repl::run(Session::new()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: the terminal failed: {error}");
                ExitCode::from(FAILED)
            }
        });
    };
    // a file may have any name; what Aba reads as text must be UTF-8
    let rest: Vec<String> = match rest.iter().cloned().map(OsString::into_string).collect() {
        Ok(rest) => rest,
        Err(bad) => {
            eprintln!(
                "error: an argument is not UTF-8: {}\n{USAGE}",
                bad.to_string_lossy()
            );
            return ExitCode::from(BAD_USAGE);
        }
    };
    let offline = matches!(first.to_str(), Some("check" | "build" | "run"))
        && rest.first().is_some_and(|arg| arg == "--offline");
    let command_arguments = if offline { &rest[1..] } else { &rest };
    match (first.to_str(), command_arguments) {
        (Some("emit"), [file]) => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || emit(&file, false))
        }
        (Some("emit"), [library, file]) if library == "--lib" => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || emit(&file, true))
        }
        (Some("check"), [file]) => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || compile(&file, aba2rs::Make::Check, Vec::new(), offline))
        }
        (Some("build"), [library, file]) if library == "--lib" => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || build_c_library(&file, offline))
        }
        (Some("build"), [library, option, file]) if library == "--lib" && option == "--offline" => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || build_c_library(&file, true))
        }
        (Some("build"), [file]) => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || build(&file, offline))
        }
        (Some("test"), [file]) => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || test(&file))
        }
        (Some("run"), [file, arguments @ ..]) => {
            let file = std::path::PathBuf::from(file);
            let arguments = arguments.to_vec();
            with_big_stack(move || compile(&file, aba2rs::Make::Program, arguments, offline))
        }
        (Some("--eval"), [source]) => {
            let source = source.clone();
            with_big_stack(move || {
                let mut session = Session::new();
                session.next_entry_is_last();
                match repl::run_and_print(&mut session, &source, repl::output_colour()) {
                    Outcome::Ran => {
                        match repl::finish_and_print(&mut session, repl::output_colour()) {
                            Outcome::Ran => ExitCode::SUCCESS,
                            Outcome::Failed => ExitCode::from(FAILED),
                        }
                    }
                    Outcome::Failed => ExitCode::from(FAILED),
                }
            })
        }
        (Some("deps"), [update, file]) if update == "update" => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || update_dependencies(&file, false))
        }
        (Some("deps"), [update, option, file]) if update == "update" && option == "--offline" => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || update_dependencies(&file, true))
        }
        (Some("check" | "build" | "run" | "emit" | "test" | "deps"), _) => {
            eprintln!("{USAGE}");
            ExitCode::from(BAD_USAGE)
        }
        // `aba FILE` is `aba run FILE`.
        _ if !first.as_encoded_bytes().starts_with(b"-") => {
            let file = std::path::PathBuf::from(first);
            with_big_stack(move || compile(&file, aba2rs::Make::Program, rest, false))
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(BAD_USAGE)
        }
    }
}

fn emit(file: &std::path::Path, library: bool) -> ExitCode {
    let mut session = Session::new();
    let mut failures: Vec<lanta::session::Event> = Vec::new();
    let emitted = session.emit_file(file, &mut |event| {
        if matches!(event, lanta::session::Event::Failure(_)) {
            failures.push(event);
        }
    });
    for failure in &failures {
        eprintln!("{}", session.render(failure, repl::output_colour()));
    }
    let Some(emitted) = emitted else {
        return ExitCode::from(FAILED);
    };
    for what in &emitted.unbuilt {
        eprintln!("error: aba cannot write {what} as Rust yet");
    }
    match library {
        true => println!("{}", emitted.library()),
        false => println!("{}", emitted.standalone()),
    }
    match emitted.unbuilt.is_empty() {
        true => ExitCode::SUCCESS,
        false => ExitCode::from(FAILED),
    }
}

struct WorkFolder {
    path: std::path::PathBuf,
}

impl WorkFolder {
    fn new() -> std::io::Result<WorkFolder> {
        Self::in_directory(&std::env::temp_dir())
    }

    fn in_directory(directory: &std::path::Path) -> std::io::Result<WorkFolder> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = format!("aba-{}-{now}", std::process::id());
        let path = directory.join(name);
        std::fs::create_dir(&path)?;
        Ok(WorkFolder { path })
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn compile(
    file: &std::path::Path,
    make: aba2rs::Make,
    arguments: Vec<String>,
    offline: bool,
) -> ExitCode {
    let folder = match WorkFolder::new() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("error: cannot make a folder to build in: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let mut session = Session::new();
    let mut failures: Vec<lanta::session::Event> = Vec::new();
    session.set_offline(offline);
    let mut record_failure = |event| {
        if matches!(event, lanta::session::Event::Failure(_)) {
            failures.push(event);
        }
    };
    let (outcome, program, places) = match make {
        aba2rs::Make::Check => session.compile_file(file, &folder.path, make, &mut record_failure),
        aba2rs::Make::Program => {
            session.compile_source_run(file, &folder.path, &mut record_failure)
        }
        aba2rs::Make::CLibrary => unreachable!("the library has its own build command"),
    };
    for failure in &failures {
        eprintln!("{}", session.render(failure, repl::output_colour()));
    }
    if matches!(outcome, Outcome::Failed) {
        return ExitCode::from(FAILED);
    }
    let Some(program) = program else {
        return ExitCode::SUCCESS;
    };
    run_program(&session, file, &program, &arguments, &places, &folder.path)
}

fn build(file: &std::path::Path, offline: bool) -> ExitCode {
    let folder = match WorkFolder::new() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("error: cannot make a folder to build in: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let mut session = Session::new();
    session.set_offline(offline);
    let mut failures: Vec<lanta::session::Event> = Vec::new();
    let (outcome, program, _) =
        session.compile_file(file, &folder.path, aba2rs::Make::Program, &mut |event| {
            if matches!(event, lanta::session::Event::Failure(_)) {
                failures.push(event);
            }
        });
    for failure in &failures {
        eprintln!("{}", session.render(failure, repl::output_colour()));
    }
    let (Outcome::Ran, Some(program)) = (outcome, program) else {
        return ExitCode::from(FAILED);
    };
    let built = file.with_extension(std::env::consts::EXE_EXTENSION);
    if built == file {
        eprintln!("error: the executable would overwrite `{}`", file.display());
        return ExitCode::from(FAILED);
    }
    match std::fs::copy(&program, &built) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: cannot write `{}`: {error}", built.display());
            ExitCode::from(FAILED)
        }
    }
}

fn build_c_library(file: &std::path::Path, offline: bool) -> ExitCode {
    let folder = match WorkFolder::new() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("error: cannot make a folder to build in: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let Some(stem) = file.file_stem() else {
        eprintln!("error: the source file needs a name");
        return ExitCode::from(FAILED);
    };
    let mut name = OsString::from(std::env::consts::DLL_PREFIX);
    name.push(stem);
    name.push(std::env::consts::DLL_SUFFIX);
    let library = file.with_file_name(name);
    let header = file.with_extension("h");
    if file == library || file == header {
        eprintln!(
            "error: a library output would overwrite `{}`",
            file.display()
        );
        return ExitCode::from(FAILED);
    }

    let mut session = Session::new();
    session.set_offline(offline);
    let mut failures = Vec::new();
    let built = session.compile_c_library(file, &folder.path, &mut |event| {
        if matches!(event, lanta::session::Event::Failure(_)) {
            failures.push(event);
        }
    });
    for failure in &failures {
        eprintln!("{}", session.render(failure, repl::output_colour()));
    }
    let Some((built, declarations)) = built else {
        return ExitCode::from(FAILED);
    };
    if let Err(error) = install_c_outputs(&built, &library, &header, &declarations) {
        eprintln!(
            "error: cannot install `{}` and `{}`: {error}",
            library.display(),
            header.display()
        );
        return ExitCode::from(FAILED);
    }
    ExitCode::SUCCESS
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

fn update_dependencies(file: &std::path::Path, offline: bool) -> ExitCode {
    let result = (|| {
        let folder = WorkFolder::new()?;
        let saved = lanta::dependencies::saved_lock(file);
        if !saved.try_exists()? {
            return Err(std::io::Error::other(format!(
                "no saved lockfile at `{}`",
                saved.display()
            )));
        }
        let mut session = Session::new();
        let mut failures = Vec::new();
        let emitted = session.emit_file(file, &mut |event| {
            if matches!(event, lanta::session::Event::Failure(_)) {
                failures.push(event);
            }
        });
        for failure in &failures {
            eprintln!("{}", session.render(failure, repl::output_colour()));
        }
        let Some(emitted) = emitted else {
            return Ok(ExitCode::from(FAILED));
        };
        let rustc =
            aba2rs::Rustc::find().ok_or_else(|| std::io::Error::other("rustc was not found"))?;
        rustc.update_dependencies(&emitted, &folder.path, &saved, offline)?;
        Ok(ExitCode::SUCCESS)
    })();
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: cannot update dependencies: {error}");
            ExitCode::from(FAILED)
        }
    }
}

/// Each test runs as a program of its own, so one that fails ends only itself.
fn test(file: &std::path::Path) -> ExitCode {
    let folder = match WorkFolder::new() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("error: cannot make a folder to build in: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let mut session = Session::new();
    let mut failures: Vec<lanta::session::Event> = Vec::new();
    let (outcome, program, places) = session.compile_tests(file, &folder.path, &mut |event| {
        if matches!(event, lanta::session::Event::Failure(_)) {
            failures.push(event);
        }
    });
    for failure in &failures {
        eprintln!("{}", session.render(failure, repl::output_colour()));
    }
    let (Outcome::Ran, Some(program)) = (outcome, program) else {
        return ExitCode::from(FAILED);
    };
    // the program says its tests' names when it is given none
    let names = match std::process::Command::new(&program).output() {
        Ok(listed) => String::from_utf8_lossy(&listed.stdout)
            .lines()
            .map(str::to_string)
            .collect::<Vec<String>>(),
        Err(error) => {
            eprintln!("error: the tests could not be started: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let plural = if names.len() == 1 { "" } else { "s" };
    println!("running {} test{plural}", names.len());
    let mut failed: Vec<(String, String)> = Vec::new();
    for name in &names {
        let ran = std::process::Command::new(&program)
            .arg(name)
            .env("ABA_RECORDS", "panic")
            .stdin(std::process::Stdio::null())
            .output();
        let ran = match ran {
            Ok(ran) => ran,
            Err(error) => {
                println!("test {name} ... FAILED");
                failed.push((name.clone(), format!("it could not be started: {error}\n")));
                continue;
            }
        };
        let mut reader = lanta::session::ErrorReader::default();
        let (errors, panics) = reader.feed(&ran.stderr, &places.numbered, &places.frames);
        let passed = ran.status.success() && panics.is_empty();
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
        if passed {
            continue;
        }
        let mut told = String::from_utf8_lossy(&ran.stdout).to_string();
        told.push_str(&String::from_utf8_lossy(&errors));
        for panic in panics {
            let failure = lanta::session::Event::Failure(panic);
            told.push_str(&session.render(&failure, repl::output_colour()));
            told.push('\n');
        }
        failed.push((name.clone(), told));
    }
    if !failed.is_empty() {
        println!("\nfailures:\n");
        for (name, told) in &failed {
            println!("---- {name} ----\n{told}");
        }
    }
    let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {verdict}. {} passed; {} failed",
        names.len() - failed.len(),
        failed.len()
    );
    match failed.is_empty() {
        true => ExitCode::SUCCESS,
        false => ExitCode::from(FAILED),
    }
}

/// Makes the program's first argument its Aba file, not the built binary.
#[cfg(unix)]
fn name_program(command: &mut std::process::Command, file: &std::path::Path) {
    use std::os::unix::process::CommandExt;
    command.arg0(file);
}

/// Only Unix can set a program's first argument, so the runtime reads this.
#[cfg(not(unix))]
fn name_program(command: &mut std::process::Command, file: &std::path::Path) {
    command.env("ABA_PROGRAM", file);
}

fn run_program(
    session: &Session,
    file: &std::path::Path,
    program: &std::path::Path,
    arguments: &[String],
    places: &lanta::session::Places,
    work_folder: &std::path::Path,
) -> ExitCode {
    use std::io::{Read, Write};
    let mut command = std::process::Command::new(program);
    name_program(&mut command, file);
    command
        .env(
            "ABA_RESOLVED_LOCK",
            lanta::dependencies::resolved_lock(work_folder),
        )
        .env("ABA_SOURCE_LOCK", lanta::dependencies::saved_lock(file));
    let started = command
        .args(arguments)
        .env("ABA_RECORDS", "panic")
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            eprintln!("error: the program could not be started: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let mut panicked = false;
    if let Some(mut errors) = child.stderr.take() {
        let mut reader = lanta::session::ErrorReader::with_stack_overflow();
        let mut chunk = [0u8; 4096];
        while let Ok(read) = errors.read(&mut chunk) {
            if read == 0 {
                break;
            }
            let (text, panics) = reader.feed(&chunk[..read], &places.numbered, &places.frames);
            let mut stderr = std::io::stderr().lock();
            let _ = stderr.write_all(&text);
            for panic in panics {
                panicked = true;
                let failure = lanta::session::Event::Failure(panic);
                let shown = session.render(&failure, repl::output_colour());
                let _ = writeln!(stderr, "{shown}");
            }
        }
        let _ = std::io::stderr().write_all(&reader.finish());
    }
    match child.wait() {
        Ok(_) if panicked => ExitCode::from(FAILED),
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(FAILED)),
            // Stopped by a signal.
            None => ExitCode::from(FAILED),
        },
        Err(error) => {
            eprintln!("error: the program could not be waited for: {error}");
            ExitCode::from(FAILED)
        }
    }
}
