//! `aba` starts the REPL; `aba --eval "FORMS"` runs forms and exits;
//! `aba FILE` runs a file.

use std::ffi::OsString;
use std::process::ExitCode;

use lanta::output;
use lanta::repl;
use lanta::session::{Outcome, Session, with_big_stack};

const USAGE: &str = "usage: aba [--eval FORMS]\n       aba FILE [ARGS...]\n       \
                     aba check FILE\n       aba run FILE [ARGS...]\n       \
                     aba build FILE\n       aba test FILE\n       \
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
    match (first.to_str(), rest.as_slice()) {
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
            with_big_stack(move || compile(&file, aba2rs::Make::Check, Vec::new()))
        }
        (Some("build"), [file]) => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || build(&file))
        }
        (Some("test"), [file]) => {
            let file = std::path::PathBuf::from(file);
            with_big_stack(move || test(&file))
        }
        (Some("run"), [file, arguments @ ..]) => {
            let file = std::path::PathBuf::from(file);
            let arguments = arguments.to_vec();
            with_big_stack(move || compile(&file, aba2rs::Make::Program, arguments))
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
        // `aba FILE` is `aba run FILE`.
        _ if !first.as_encoded_bytes().starts_with(b"-") => {
            let file = std::path::PathBuf::from(first);
            with_big_stack(move || compile(&file, aba2rs::Make::Program, rest))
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
        let name = format!("aba-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path)?;
        Ok(WorkFolder { path })
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        // A folder left behind is in the system's temporary folder,
        // which the system clears.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn compile(file: &std::path::Path, make: aba2rs::Make, arguments: Vec<String>) -> ExitCode {
    let folder = match WorkFolder::new() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("error: cannot make a folder to build in: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let mut session = Session::new();
    let mut failures: Vec<lanta::session::Event> = Vec::new();
    let (outcome, program, places) = session.compile_file(file, &folder.path, make, &mut |event| {
        if matches!(event, lanta::session::Event::Failure(_)) {
            failures.push(event);
        }
    });
    for failure in &failures {
        eprintln!("{}", session.render(failure, repl::output_colour()));
    }
    if matches!(outcome, Outcome::Failed) {
        return ExitCode::from(FAILED);
    }
    let Some(program) = program else {
        return ExitCode::SUCCESS;
    };
    run_program(&session, file, &program, &arguments, &places)
}

fn build(file: &std::path::Path) -> ExitCode {
    let folder = match WorkFolder::new() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("error: cannot make a folder to build in: {error}");
            return ExitCode::from(FAILED);
        }
    };
    let mut session = Session::new();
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
    let built = file.with_extension("");
    match std::fs::copy(&program, &built) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: cannot write `{}`: {error}", built.display());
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
) -> ExitCode {
    use std::io::{Read, Write};
    let mut command = std::process::Command::new(program);
    name_program(&mut command, file);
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
