//! Running rustc on the Rust a program means.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use crate::crates;
use crate::externs;
use crate::json::Json;
use crate::kept;
use crate::runtime;

/// A piece of the Rust source that a message of rustc's points at, by its
/// bytes, and what rustc says of it.
#[derive(Clone, Debug)]
pub struct Pointed {
    pub start: usize,
    pub end: usize,
    pub label: String,
}

/// One error rustc gave.
#[derive(Clone, Debug)]
pub struct Refusal {
    /// rustc's own code, as `E0502`. Some errors have none.
    pub code: Option<String>,
    pub message: String,
    /// Where the error is.
    pub primary: Option<Pointed>,
    /// The other places the error names.
    pub others: Vec<Pointed>,
    /// All rustc wrote of it, notes too, as it would show it.
    pub detail: String,
}

/// What rustc is asked to make.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Make {
    /// Nothing to run: the program is only checked.
    Check,
    Program,
    CLibrary,
}

#[derive(Clone, Copy, Default)]
pub struct BuildOptions<'a> {
    pub offline: bool,
    pub lock: Option<&'a Path>,
}

/// The rustc on this machine.
pub struct Rustc {
    path: PathBuf,
}

/// The environment variable that names the rustc to use.
const RUSTC_VARIABLE: &str = "ABA_RUSTC";

/// How many rustcs this process runs at once, and the most it may.
static RUNNING: (Mutex<usize>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());

/// A turn to run rustc, given back when dropped.
struct RustcTurn;

impl RustcTurn {
    fn take() -> RustcTurn {
        let most = std::thread::available_parallelism().map_or(2, |cores| cores.get().div_ceil(2));
        let mut running = RUNNING
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *running >= most {
            running = RUNNING
                .1
                .wait(running)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *running += 1;
        RustcTurn
    }
}

impl Drop for RustcTurn {
    fn drop(&mut self) {
        *RUNNING
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) -= 1;
        RUNNING.1.notify_one();
    }
}

const RUSTC_STACK_BYTES: usize = 1 << 30;

/// Where the runtime this process had built is.
static RUNTIME: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The rustc found for this process, looked for once.
static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();

/// The rustc a candidate path stands for. `~/.cargo/bin/rustc` is rustup's
/// proxy; many started at once wait on rustup's lock and some never come
/// back, so rustup is asked once for the rustc it would run.
fn behind_proxy(candidate: &Path) -> PathBuf {
    let rustup = candidate.with_file_name("rustup");
    if !rustup.is_file() {
        return candidate.to_path_buf();
    }
    let asked = Command::new(&rustup).args(["which", "rustc"]).output();
    let real = asked
        .ok()
        .filter(|output| output.status.success())
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
    match real {
        Some(real) if real.is_file() => real,
        _ => candidate.to_path_buf(),
    }
}

fn look_for_rustc() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(RUSTC_VARIABLE) {
        return Some(PathBuf::from(path));
    }
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|folder| folder.join("rustc"))
            .find(|candidate| candidate.is_file())
    });
    let from_rustup = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".cargo/bin/rustc"))
        .filter(|candidate| candidate.is_file());
    on_path
        .or(from_rustup)
        .map(|candidate| behind_proxy(&candidate))
}

/// What rustc made of a program.
pub enum Built {
    Refused(Vec<Refusal>),
    /// It took the program, and was asked for no more.
    Checked,
    /// It took the program, which is built here.
    Program(PathBuf),
}

impl Rustc {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The rustc to use: the one `ABA_RUSTC` names, the one on the path,
    /// or the one rustup installed. `None` when there is none.
    pub fn find() -> Option<Rustc> {
        let found = FOUND.get_or_init(look_for_rustc);
        found.clone().map(|path| Rustc { path })
    }

    /// Has rustc check or build the Rust source `rust`, in `work_folder`.
    /// A source it built before is not built again.
    pub fn build(&self, rust: &str, work_folder: &Path, make: Make) -> io::Result<Built> {
        self.build_program(rust, &[], false, work_folder, make, BuildOptions::default())
    }

    pub fn build_emitted(
        &self,
        emitted: &crate::Emitted,
        work_folder: &Path,
        make: Make,
        options: BuildOptions<'_>,
    ) -> io::Result<Built> {
        self.build_program(
            &emitted.rust,
            &emitted.dependencies,
            emitted.needs_lockfile,
            work_folder,
            make,
            options,
        )
    }

    fn cargo(
        &self,
        rust: &str,
        named: &[crates::Dependency],
        needs_lockfile: bool,
        work_folder: &Path,
        options: BuildOptions<'_>,
        update: bool,
    ) -> io::Result<Option<crates::Linked>> {
        let wanted = crates::wanted_in(rust);
        if wanted.is_empty() && named.is_empty() && options.lock.is_none() && !needs_lockfile {
            return Ok(None);
        }
        let folder = work_folder.join("dependencies");
        let key = format!("{wanted:?} {named:?}");
        let cache = std::path::absolute(
            kept::crates_folder(&key, &self.path).unwrap_or_else(|| folder.clone()),
        )?;
        std::fs::create_dir_all(&cache)?;
        crates::CargoBuild {
            folder: &folder,
            cache: &cache,
            rustc: &self.path,
            offline: options.offline,
            lock: options.lock,
            update,
        }
        .build(&wanted, named)
        .map(Some)
    }

    pub fn update_dependencies(
        &self,
        emitted: &crate::Emitted,
        work_folder: &Path,
        lock: &Path,
        offline: bool,
    ) -> io::Result<()> {
        let options = BuildOptions {
            offline,
            lock: Some(lock),
        };
        self.cargo(
            &emitted.rust,
            &emitted.dependencies,
            true,
            work_folder,
            options,
            true,
        )?;
        Ok(())
    }

    fn build_program(
        &self,
        rust: &str,
        named: &[crates::Dependency],
        needs_lockfile: bool,
        work_folder: &Path,
        make: Make,
        options: BuildOptions<'_>,
    ) -> io::Result<Built> {
        let linked = self.cargo(rust, named, needs_lockfile, work_folder, options, false)?;
        // Cargo checks local crate changes and the saved resolution on each build.
        let libraries: Vec<_> = rust
            .lines()
            .filter_map(|line| line.strip_prefix(externs::LINK_LIBRARY))
            .collect();
        let cache_program = linked.is_none() && libraries.is_empty() && make != Make::CLibrary;
        let keyed = format!("{rust}\n// runtime {}\n", runtime::version());
        match make {
            _ if !cache_program => {}
            Make::Check if kept::is_checked(&keyed, &self.path) => return Ok(Built::Checked),
            Make::Check => {}
            Make::Program => {
                if let Some(program) = kept::program(&keyed, &self.path) {
                    return Ok(Built::Program(program));
                }
            }
            Make::CLibrary => {}
        }
        let runtime = self.runtime(work_folder)?;
        let source = work_folder.join("program.rs");
        let output = work_folder.join("program");
        std::fs::write(&source, rust)?;
        let folders: Vec<&str> = rust
            .lines()
            .filter_map(|line| line.strip_prefix(externs::LINK_FOLDER))
            .collect();
        let refusals = self.run(
            &source,
            &output,
            make,
            &runtime,
            (&folders, &libraries),
            linked.as_ref(),
        )?;
        if !refusals.is_empty() {
            return Ok(Built::Refused(refusals));
        }
        Ok(match make {
            Make::Check => {
                if cache_program {
                    kept::keep(&keyed, &self.path, None);
                }
                Built::Checked
            }
            Make::Program => {
                let kept = cache_program
                    .then(|| kept::keep(&keyed, &self.path, Some(&output)))
                    .flatten();
                Built::Program(kept.unwrap_or(output))
            }
            Make::CLibrary => Built::Program(output),
        })
    }

    /// rustc's refusals about borrows in the program's generic functions, each
    /// written once as a Rust generic. Any other refusal there is this crate's
    /// gap, not the program's.
    pub fn generic_refusals(
        &self,
        emitted: &crate::Emitted,
        work_folder: &Path,
    ) -> io::Result<Vec<Refusal>> {
        self.generic_refusals_with_options(emitted, work_folder, BuildOptions::default())
    }

    pub fn generic_refusals_with_options(
        &self,
        emitted: &crate::Emitted,
        work_folder: &Path,
        options: BuildOptions<'_>,
    ) -> io::Result<Vec<Refusal>> {
        let Some(with_generics) = &emitted.with_generics else {
            return Ok(Vec::new());
        };
        let folder = work_folder.join("generic-check");
        std::fs::create_dir_all(&folder)?;
        Ok(
            match self.build_program(
                with_generics,
                &emitted.dependencies,
                emitted.needs_lockfile,
                &folder,
                Make::Check,
                options,
            )? {
                Built::Refused(refusals) => refusals
                    .into_iter()
                    .filter(crate::report::is_about_borrows)
                    .collect(),
                Built::Checked | Built::Program(_) => Vec::new(),
            },
        )
    }

    /// The runtime, built as a library each program is linked with: once by
    /// this process, and by any process when built programs are kept.
    fn runtime(&self, work_folder: &Path) -> io::Result<PathBuf> {
        let mut built = RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(library) = built.as_ref().filter(|library| library.is_file()) {
            return Ok(library.clone());
        }
        let rust = runtime::crate_source();
        if let Some(library) = kept::library(&rust, &self.path) {
            *built = Some(library.clone());
            return Ok(library);
        }
        let source = work_folder.join("rt.rs");
        let output = work_folder.join("librt.rlib");
        std::fs::write(&source, &rust)?;
        let ran = Command::new(&self.path)
            .args(["--edition", "2021", "--crate-type", "rlib"])
            .args(["--crate-name", "rt", "-C", "debuginfo=0", "--emit=link"])
            .arg("-o")
            .arg(&output)
            .arg(&source)
            .output()?;
        if !ran.status.success() {
            let said = String::from_utf8_lossy(&ran.stderr);
            return Err(io::Error::other(format!(
                "rustc could not build Aba's runtime: {}",
                said.trim()
            )));
        }
        let library = kept::keep_library(&rust, &self.path, &output).unwrap_or(output);
        *built = Some(library.clone());
        Ok(library)
    }

    /// Runs rustc on `source`, linked with `runtime`, writing to `output`, and
    /// gives the errors it found: none when it took the program.
    fn run(
        &self,
        source: &Path,
        output: &Path,
        make: Make,
        runtime: &Path,
        (folders, libraries): (&[&str], &[&str]),
        linked: Option<&crates::Linked>,
    ) -> io::Result<Vec<Refusal>> {
        let mut crate_args: Vec<std::ffi::OsString> = Vec::new();
        if let Some(linked) = linked {
            for path in &linked.dependencies {
                let mut dependency = std::ffi::OsString::from("dependency=");
                dependency.push(path);
                crate_args.push("-L".into());
                crate_args.push(dependency);
            }
            for built in &linked.crates {
                let mut named = std::ffi::OsString::from(format!("{}=", built.name));
                named.push(&built.library);
                crate_args.push("--extern".into());
                crate_args.push(named);
            }
        }
        let mut linked = std::ffi::OsString::from("rt=");
        linked.push(runtime);
        // Each rustc takes a core and much memory: a process that builds
        // many programs at once runs a few rustcs at a time.
        let _turn = RustcTurn::take();
        let emit = match make {
            Make::Check => "--emit=metadata",
            Make::Program | Make::CLibrary => "--emit=link",
        };
        let mut command = Command::new(&self.path);
        if make == Make::CLibrary {
            command.args(["--crate-type", "cdylib"]);
        }
        let ran = command
            .args([
                "--edition",
                "2021",
                "--error-format=json",
                "--crate-name",
                "aba_program",
            ])
            .args(["-C", "debuginfo=0"])
            .arg("--extern")
            .arg(&linked)
            .args(&crate_args)
            .args(folders.iter().flat_map(|folder| {
                [
                    "-L".to_string(),
                    folder.to_string(),
                    "-C".to_string(),
                    format!("link-arg=-Wl,-rpath,{folder}"),
                ]
            }))
            .args(
                libraries
                    .iter()
                    .flat_map(|path| ["-C".to_owned(), format!("link-arg={path}")]),
            )
            // rustc walks a form nested deep with a stack as deep.
            .env("RUST_MIN_STACK", RUSTC_STACK_BYTES.to_string())
            .arg(emit)
            .arg("-o")
            .arg(output)
            .arg(source)
            .output()?;
        let messages = String::from_utf8_lossy(&ran.stderr);
        let file = source.to_string_lossy();
        let refusals: Vec<Refusal> = messages
            .lines()
            .filter_map(|line| refusal_in(line, &file))
            .collect();
        if !ran.status.success() && refusals.is_empty() {
            // rustc failed and said nothing this crate could read. When it said
            // nothing at all, as when stopped from outside, how it ended is the message.
            let message = match messages.trim() {
                "" => format!("rustc stopped before it finished ({})", ran.status),
                said => said.to_string(),
            };
            return Ok(vec![Refusal {
                code: None,
                message: message.clone(),
                primary: None,
                others: Vec::new(),
                detail: message,
            }]);
        }
        Ok(refusals)
    }
}

/// The most macros a span is followed out of, back to the program.
const MOST_EXPANSIONS: usize = 16;

/// Where a span of rustc's is in the program at `file`: one inside a macro's
/// expansion is followed out to its call. `None` if it never reaches the program.
fn in_program<'a>(span: &'a Json, file: &str) -> Option<&'a Json> {
    let mut at = span;
    for _ in 0..MOST_EXPANSIONS {
        if at.member("file_name").and_then(Json::as_text) == Some(file) {
            return Some(at);
        }
        at = at.member("expansion")?.member("span")?;
    }
    None
}

/// The error in one line of rustc's messages, when the line is one.
fn refusal_in(line: &str, file: &str) -> Option<Refusal> {
    let message = Json::parse(line)?;
    if message.member("level")?.as_text()? != "error" {
        return None;
    }
    let text = message.member("message")?.as_text()?.to_string();
    let spans = message.member("spans")?.items();
    // The line that counts the errors points nowhere.
    if spans.is_empty() && text.starts_with("aborting due to") {
        return None;
    }
    let mut primary: Option<Pointed> = None;
    let mut others: Vec<Pointed> = Vec::new();
    for written in spans {
        let Some(span) = in_program(written, file) else {
            continue;
        };
        let pointed = Pointed {
            start: span.member("byte_start")?.as_index()?,
            end: span.member("byte_end")?.as_index()?,
            label: written
                .member("label")
                .and_then(Json::as_text)
                .unwrap_or_default()
                .to_string(),
        };
        let is_primary = written.member("is_primary").and_then(Json::as_bool) == Some(true);
        match is_primary && primary.is_none() {
            true => primary = Some(pointed),
            false => others.push(pointed),
        }
    }
    let code = message
        .member("code")
        .and_then(|code| code.member("code"))
        .and_then(Json::as_text)
        .map(str::to_string);
    let detail = message
        .member("rendered")
        .and_then(Json::as_text)
        .unwrap_or_default()
        .to_string();
    Some(Refusal {
        code,
        message: text,
        primary,
        others,
        detail,
    })
}
