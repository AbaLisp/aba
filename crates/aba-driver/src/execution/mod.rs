//! Runs compiled Aba programs and translates runtime records.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

use aba_core::errors::diagnostic::Diagnostic;

use crate::dependencies;

mod records;
pub(crate) use records::Record;
pub use records::{ErrorReader, Places};

const FAILED: u8 = 1;

pub(crate) enum ProcessOutput<'a> {
    Stderr(&'a [u8]),
    Panic(Diagnostic),
}

const BUSY_TRIES: usize = 200;
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_millis(5);

/// The system will not start a file that anything still has open to write, and a thread
/// starting another program just then holds it open, so a busy file is tried again.
fn run_buffered(program: &Path, reads_input: bool) -> io::Result<std::process::Output> {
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
        let ran = started.and_then(std::process::Child::wait_with_output);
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

pub(crate) struct EntryOutput {
    pub(crate) records: Vec<Record>,
    pub(crate) failure: Option<Diagnostic>,
}

/// Evaluation records also tell the evaluator which forms reached execution.
pub(crate) fn eval(
    program: &Path,
    reads_input: bool,
    emitted: &aba_rust_codegen::Emitted,
) -> io::Result<EntryOutput> {
    let output = run_buffered(program, reads_input)?;
    let records = records::records_in(&output.stdout, &emitted.numbered, &emitted.frames);
    let failure = if output.status.success()
        || records
            .iter()
            .any(|record| matches!(record, Record::Panic(_)))
    {
        None
    } else {
        Some(records::stack_overflow(&output.stderr).unwrap_or_else(|| {
            let fault = Diagnostic::panic("the program stopped with no panic of its own")
                .help("this is a fault in Aba, not in the program: please report it");
            if std::env::var_os(super::toolchain::SHOW_RUST_VARIABLE).is_some() {
                fault.note(String::from_utf8_lossy(&output.stderr).trim())
            } else {
                fault
            }
        }))
    };
    Ok(EntryOutput { records, failure })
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

/// Run a source file with normal terminal I/O and decode its panic records.
pub(crate) fn run(
    file: &Path,
    program: &Path,
    arguments: &[String],
    places: &Places,
    work_folder: &Path,
    mut report: impl FnMut(ProcessOutput<'_>),
) -> Result<u8, String> {
    let mut command = Command::new(program);
    name_program(&mut command, file);
    let mut child = command
        .env(
            "ABA_RESOLVED_LOCK",
            dependencies::resolved_lock(work_folder),
        )
        .env("ABA_SOURCE_LOCK", dependencies::saved_lock(file))
        .args(arguments)
        .env("ABA_RECORDS", "panic")
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("the program could not be started: {error}"))?;
    let mut panicked = false;
    if let Some(mut errors) = child.stderr.take() {
        let mut reader = ErrorReader::with_stack_overflow();
        let mut chunk = [0u8; 4096];
        while let Ok(read) = errors.read(&mut chunk) {
            if read == 0 {
                break;
            }
            let (text, panics) = reader.feed(&chunk[..read], &places.numbered, &places.frames);
            report(ProcessOutput::Stderr(&text));
            for panic in panics {
                panicked = true;
                report(ProcessOutput::Panic(panic));
            }
        }
        report(ProcessOutput::Stderr(&reader.finish()));
    }
    let status = child
        .wait()
        .map_err(|error| format!("the program could not be waited for: {error}"))?;
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(if panicked {
        FAILED
    } else {
        code.unwrap_or(FAILED)
    })
}

pub(crate) fn test_names(program: &Path) -> io::Result<Vec<String>> {
    let listed = Command::new(program).output()?;
    Ok(String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

pub(crate) struct TestOutput {
    pub(crate) passed: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) panics: Vec<Diagnostic>,
}

/// Each test runs in its own process so a failure ends only that test.
pub(crate) fn test(program: &Path, name: &str, places: &Places) -> io::Result<TestOutput> {
    let ran = Command::new(program)
        .arg(name)
        .env("ABA_RECORDS", "panic")
        .stdin(Stdio::null())
        .output()?;
    let (stderr, panics) =
        ErrorReader::default().feed(&ran.stderr, &places.numbered, &places.frames);
    Ok(TestOutput {
        passed: ran.status.success() && panics.is_empty(),
        stdout: ran.stdout,
        stderr,
        panics,
    })
}
