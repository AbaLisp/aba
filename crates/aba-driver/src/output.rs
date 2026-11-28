//! Standard output and standard error as `aba` writes them. To a terminal each
//! piece is written at once; to a file or a pipe pieces are kept and written
//! together.

use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use aba_core::errors::diagnostic::Colour;

const OUTPUT_FAILED: i32 = 1;

const MOST_KEPT_BYTES: usize = 64 * 1024;

static KEPT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// One load, so `flush` costs a C call nothing when nothing is kept.
static HAS_KEPT: AtomicBool = AtomicBool::new(false);

fn to_terminal() -> bool {
    static TO_TERMINAL: OnceLock<bool> = OnceLock::new();
    *TO_TERMINAL.get_or_init(|| std::io::stdout().is_terminal())
}

/// Colour output only when stdout is a terminal.
pub fn colour() -> Colour {
    if to_terminal() {
        Colour::On
    } else {
        Colour::Off
    }
}

/// Writes `text` to standard output: at once to a terminal, kept for a
/// file or a pipe.
pub fn write_out(text: &str) {
    if to_terminal() {
        let mut out = std::io::stdout().lock();
        let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
        return check(written);
    }
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    kept.extend_from_slice(text.as_bytes());
    HAS_KEPT.store(true, Ordering::Relaxed);
    if kept.len() >= MOST_KEPT_BYTES {
        write_kept(&mut kept);
    }
}

pub fn write_line(text: &str) {
    write_out(text);
    write_out("\n");
}

/// Writes `text` to standard error at once, after what standard output
/// has kept, so the two come out in the order they were written.
pub fn write_err(text: &str) {
    flush();
    let mut err = std::io::stderr().lock();
    check(err.write_all(text.as_bytes()).and_then(|()| err.flush()));
}

/// Writes what standard output has kept.
pub fn flush() {
    if !HAS_KEPT.load(Ordering::Relaxed) {
        return;
    }
    // a panic's hook may run this while a write holds the lock
    if let Ok(mut kept) = KEPT.try_lock() {
        write_kept(&mut kept);
    }
}

fn write_kept(kept: &mut Vec<u8>) {
    let mut out = std::io::stdout().lock();
    let written = out.write_all(kept).and_then(|()| out.flush());
    kept.clear();
    HAS_KEPT.store(false, Ordering::Relaxed);
    check(written);
}

/// A reader that closed the pipe, as `aba ... | head` does, ends the program quietly.
fn check(written: std::io::Result<()>) {
    let Err(error) = written else {
        return;
    };
    if error.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    eprintln!("error: cannot write the program's output: {error}");
    std::process::exit(OUTPUT_FAILED);
}
