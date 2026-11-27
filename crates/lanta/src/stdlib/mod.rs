//! The library path: where `aba` finds the modules a program uses. No
//! library is built in; every module is an Aba file on the path.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const EXTENSION: &str = "aba";

/// The environment variable that lists library roots, tried first.
pub const PATH_VAR: &str = "ABA_PATH";

/// `lib/aba` beside the binary's folder: `bin/aba` and `lib/aba` share a prefix.
const INSTALLED: [&str; 2] = ["lib", "aba"];

/// The library roots, in the order they are tried: each folder in
/// `ABA_PATH`, then `lib/aba` beside the binary's folder.
pub fn roots() -> Vec<PathBuf> {
    let aba_path = std::env::var_os(PATH_VAR);
    let exe = std::env::current_exe().ok();
    roots_from(aba_path.as_deref(), exe.as_deref())
}

/// The library roots for an `ABA_PATH` value and the binary at `exe`.
/// Empty entries in `aba_path` are skipped.
pub fn roots_from(aba_path: Option<&OsStr>, exe: Option<&Path>) -> Vec<PathBuf> {
    let listed = aba_path
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|root| !root.as_os_str().is_empty());
    let installed = exe
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|prefix| {
            INSTALLED
                .iter()
                .fold(prefix.to_path_buf(), |path, part| path.join(part))
        });
    listed.chain(installed).collect()
}

/// The text of the library module at `path`, such as `aba/text`.
pub fn source(path: &str) -> Option<String> {
    let file = find(&roots(), path)?;
    std::fs::read_to_string(file).ok()
}

pub(crate) fn bundled_source(name: &str) -> Option<(String, PathBuf)> {
    let source = match name {
        "aba/fs.contracts" => include_str!("fs.contracts.aba"),
        "aba/io.contracts" => include_str!("io.contracts.aba"),
        "aba/utf8.contracts" => include_str!("utf8.contracts.aba"),
        _ => return None,
    };
    Some((source.to_string(), PathBuf::from(format!("{name}.aba"))))
}

/// The first root holding `module`'s file or its contract file. Both are read
/// from that root alone, so a later root cannot add a contract file.
pub fn root_of<'a>(roots: &'a [PathBuf], module: &str) -> Option<&'a PathBuf> {
    root_of_with(roots, module, &Path::is_file)
}

pub(crate) fn root_of_with<'a>(
    roots: &'a [PathBuf],
    module: &str,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<&'a PathBuf> {
    let body = format!("{module}.{EXTENSION}");
    let contracts = format!("{module}.contracts.{EXTENSION}");
    roots
        .iter()
        .find(|root| is_file(&root.join(&body)) || is_file(&root.join(&contracts)))
}

/// The file of `module`, such as `aba/text`, in the first root that has
/// it: `<root>/aba/text.aba`.
pub fn find(roots: &[PathBuf], module: &str) -> Option<PathBuf> {
    let relative = format!("{module}.{EXTENSION}");
    roots
        .iter()
        .map(|root| root.join(&relative))
        .find(|file| file.is_file())
}
