//! Programs rustc has built before, kept in the user's cache folder so the
//! same Rust is not built twice. The source is kept beside each and compared,
//! so two sources that share a name by chance are never mixed up.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

/// The variable that names the folder to keep built programs in. Empty
/// keeps none.
const FOLDER_VARIABLE: &str = "ABA_BUILT";

/// How many programs are kept before the oldest are let go.
const MOST_KEPT: usize = 512;

/// How long a program is kept at least, so one that is about to run is
/// not let go under it.
const KEPT_AT_LEAST: Duration = Duration::from_secs(600);

const SOURCE_FILE: &str = "program.rs";
const PROGRAM_FILE: &str = "program";
const CHECKED_FILE: &str = "checked";
const LIBRARY_FILE: &str = "librt.rlib";

/// Numbers the folders this process is still filling.
static FILLING: AtomicUsize = AtomicUsize::new(0);

fn folder() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(FOLDER_VARIABLE) {
        return match named.is_empty() {
            true => None,
            false => Some(PathBuf::from(named)),
        };
    }
    let cache = match std::env::var_os("XDG_CACHE_HOME") {
        Some(cache) if !cache.is_empty() => PathBuf::from(cache),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".cache"),
    };
    Some(cache.join("aba").join("built"))
}

/// Makes a folder only its owner can read: what is kept in it is run.
fn make_private(folder: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

fn name_of(rust: &str, rustc: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    rust.hash(&mut hasher);
    rustc.hash(&mut hasher);
    // Another rustc at the same path is another file.
    if let Ok(found) = fs::metadata(rustc) {
        found.len().hash(&mut hasher);
        found.modified().ok().hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

fn kept_folder(rust: &str, rustc: &Path) -> Option<PathBuf> {
    let kept = folder()?.join(name_of(rust, rustc));
    let source = fs::read_to_string(kept.join(SOURCE_FILE)).ok()?;
    if source != rust {
        return None;
    }
    used_now(&kept);
    Some(kept)
}

/// Marks a kept folder as used now, so the oldest are those used least
/// lately: one in use is never let go under the process that uses it.
fn used_now(kept: &Path) {
    if let Ok(opened) = fs::File::open(kept) {
        let _ = opened.set_modified(SystemTime::now());
    }
}

/// The program built from `rust` before, when it is kept.
pub fn program(rust: &str, rustc: &Path) -> Option<PathBuf> {
    let program = kept_folder(rust, rustc)?.join(PROGRAM_FILE);
    program.is_file().then_some(program)
}

/// The folder cargo builds a set of crates in, named after the set and
/// the rustc: the same set is built once.
pub fn crates_folder(key: &str, rustc: &Path) -> Option<PathBuf> {
    let all = folder()?;
    make_private(&all).ok()?;
    let folder = all.join(format!("crates-{}", name_of(key, rustc)));
    used_now(&folder);
    Some(folder)
}

/// The library built from `rust` before, when it is kept.
pub fn library(rust: &str, rustc: &Path) -> Option<PathBuf> {
    let library = kept_folder(rust, rustc)?.join(LIBRARY_FILE);
    library.is_file().then_some(library)
}

/// Keeps the library at `built`, which rustc made of `rust`, and gives
/// where it is kept.
pub fn keep_library(rust: &str, rustc: &Path, built: &Path) -> Option<PathBuf> {
    let kept = keep_as(rust, rustc, Some((built, LIBRARY_FILE)))?;
    let library = kept.join(LIBRARY_FILE);
    library.is_file().then_some(library)
}

/// Whether rustc took `rust` before.
pub fn is_checked(rust: &str, rustc: &Path) -> bool {
    kept_folder(rust, rustc).is_some()
}

/// Keeps what rustc made of `rust`: the program at `built`, or only that
/// rustc took it. Gives where the program is kept. Nothing is kept when the
/// folder cannot be written: the program is then run from where it was built.
pub fn keep(rust: &str, rustc: &Path, built: Option<&Path>) -> Option<PathBuf> {
    let kept = keep_as(rust, rustc, built.map(|built| (built, PROGRAM_FILE)))?;
    let program = kept.join(PROGRAM_FILE);
    program.is_file().then_some(program)
}

/// Keeps `rust` with the file rustc made of it, under the name given, or
/// with a note that rustc took it. Gives the folder it is kept in.
fn keep_as(rust: &str, rustc: &Path, built: Option<(&Path, &str)>) -> Option<PathBuf> {
    let all = folder()?;
    make_private(&all).ok()?;
    let kept = all.join(name_of(rust, rustc));
    let number = FILLING.fetch_add(1, Ordering::Relaxed);
    let filling = all.join(format!("filling-{}-{number}", std::process::id()));
    make_private(&filling).ok()?;
    let filled = fill(&filling, rust, built).and_then(|()| fs::rename(&filling, &kept));
    if filled.is_err() {
        // Another process kept the same program first, or the folder
        // cannot be written.
        let _ = fs::remove_dir_all(&filling);
    }
    let_old_ones_go(&all);
    Some(kept)
}

fn fill(filling: &Path, rust: &str, built: Option<(&Path, &str)>) -> std::io::Result<()> {
    fs::write(filling.join(SOURCE_FILE), rust)?;
    match built {
        Some((built, name)) => fs::copy(built, filling.join(name)).map(|_| ()),
        None => fs::write(filling.join(CHECKED_FILE), ""),
    }
}

fn let_old_ones_go(all: &Path) {
    let Ok(entries) = fs::read_dir(all) else {
        return;
    };
    let mut kept: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    if kept.len() <= MOST_KEPT {
        return;
    }
    kept.sort();
    let now = SystemTime::now();
    let extra = kept.len() - MOST_KEPT / 2;
    for (made, path) in kept.into_iter().take(extra) {
        let age = now.duration_since(made).unwrap_or(Duration::ZERO);
        if age >= KEPT_AT_LEAST {
            let _ = fs::remove_dir_all(path);
        }
    }
}
