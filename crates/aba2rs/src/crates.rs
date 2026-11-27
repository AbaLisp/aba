//! Functions of crates from crates.io, as Rust: wrappers Aba calls with its
//! own values. cargo fetches and builds each crate once; rustc links it.

use std::path::{Path, PathBuf};
use std::process::Command;

use aba_core::types::{FnType, Mode, Type};

#[path = "../runtime/lock.rs"]
mod lock;

use crate::printer;
use crate::shape;

/// What starts a line of the Rust that names a crate the program uses,
/// with the version asked for: `strsim 0.11`.
pub const CRATE_LINE: &str = "// aba uses crate: ";

/// The Rust function `rust_name` that calls the crate's function at
/// `path`, as the contract says.
pub fn crate_function_text(rust_name: &str, path: &str, function: &FnType, exact: bool) -> String {
    let mut function = function.clone();
    if exact && !function.ret.has_unnamed_borrow() {
        for (index, parameter) in function.params.iter_mut().enumerate() {
            let lends = parameter.mode == Mode::Mut
                || (parameter.mode == Mode::Read && !parameter.ty.is_copy());
            if lends && parameter.source.is_none() && !matches!(parameter.ty, Type::Ref { .. }) {
                parameter.source = Some(format!("aba_extern_input_{index}"));
            }
        }
    }
    let (lifetimes, unnamed, return_lifetime) = printer::signature_lifetimes(&function);
    let mut parameters = Vec::with_capacity(function.params.len());
    let mut rust_parameters = Vec::with_capacity(function.params.len());
    let mut given = Vec::with_capacity(function.params.len());
    for (index, parameter) in function.params.iter().enumerate() {
        let name = parameter_name(index);
        let ty = printer::parameter_text(parameter, unnamed);
        parameters.push(format!("{name}: {ty}"));
        rust_parameters.push(ty);
        given.push(name);
    }
    let returns = shape::normal(&function.ret);
    let rust_result = printer::type_text(&returns, return_lifetime);
    let result = if returns == Type::Nil {
        String::new()
    } else {
        format!(" -> {rust_result}")
    };
    let args = given.join(", ");
    let body = match (exact, returns) {
        (true, _) => format!(
            "let imported: fn({}) -> {rust_result} = {path};\n    imported({args})",
            rust_parameters.join(", ")
        ),
        (false, Type::Nil) => format!("{path}({args})"),
        (false, _) => format!("rt::IntoAba::into_aba({path}({args}))"),
    };
    format!(
        "pub fn {rust_name}{lifetimes}({}){result} {{\n    {body}\n}}\n",
        parameters.join(", ")
    )
}

/// The name of the parameter at `index`, counted from 0, in the Rust
/// function that calls a crate's function: `a0`.
pub fn parameter_name(index: usize) -> String {
    format!("a{index}")
}

/// The index of the parameter `name` is, when it is a name
/// [`parameter_name`] gives.
pub fn parameter_index(name: &str) -> Option<usize> {
    let digits = name.strip_prefix('a')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// A crate a program uses: its name as Rust writes it, and the version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub version: String,
}

/// The crates the Rust of a program says it uses.
pub fn wanted_in(rust: &str) -> Vec<Wanted> {
    let mut wanted: Vec<Wanted> = Vec::new();
    for line in rust.lines() {
        let Some(spec) = line.strip_prefix(CRATE_LINE) else {
            continue;
        };
        let mut parts = spec.split_whitespace();
        let (Some(name), version) = (parts.next(), parts.next()) else {
            continue;
        };
        let one = Wanted {
            name: name.to_string(),
            version: version.unwrap_or("*").to_string(),
        };
        if !wanted.contains(&one) {
            wanted.push(one);
        }
    }
    wanted
}

/// A crate built, ready for rustc: the name a program writes it by, and
/// its library.
pub struct Built {
    pub name: String,
    pub library: PathBuf,
}

/// What rustc is told for crates cargo built: where their own crates are,
/// and each one the program names.
pub struct Linked {
    pub dependencies: Vec<PathBuf>,
    pub crates: Vec<Built>,
}

/// A Rust dependency declared in Aba source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub package: String,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
}

fn toml_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            character if character.is_control() => {
                use std::fmt::Write;
                write!(quoted, "\\u{:04x}", u32::from(character)).unwrap();
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

pub(crate) fn alias(index: usize) -> String {
    format!("aba_dep_{index}")
}

pub(crate) const RESOLVED_LOCK: &str = "Cargo.lock";

pub(crate) struct CargoBuild<'a> {
    pub folder: &'a Path,
    pub cache: &'a Path,
    pub rustc: &'a Path,
    pub offline: bool,
    pub lock: Option<&'a Path>,
    pub update: bool,
}

impl CargoBuild<'_> {
    fn project(&self, wanted: &[Wanted], named: &[Dependency]) -> std::io::Result<()> {
        use std::fmt::Write;
        std::fs::create_dir_all(self.folder)?;
        let mut manifest = String::from(
            "[package]\nname = \"aba-script-deps\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[lib]\npath = \"lib.rs\"\n\n[dependencies]\n",
        );
        for entry in wanted {
            writeln!(
                manifest,
                "{} = {}",
                toml_string(&entry.name),
                toml_string(&entry.version)
            )
            .unwrap();
        }
        let mut exports = String::new();
        for (index, dependency) in named.iter().enumerate() {
            let alias = alias(index);
            let mut settings = vec![format!("package = {}", toml_string(&dependency.package))];
            if let Some(version) = &dependency.version {
                settings.push(format!("version = {}", toml_string(version)));
            }
            if let Some(path) = &dependency.path {
                let path = path
                    .to_str()
                    .ok_or_else(|| std::io::Error::other("a Rust dependency path must be UTF-8"))?;
                settings.push(format!("path = {}", toml_string(path)));
            }
            let settings = settings.join(", ");
            let duplicates = named
                .iter()
                .any(|other| other.package == dependency.package && other != dependency)
                || wanted.iter().any(|other| other.name == dependency.package);
            if duplicates {
                // Cargo may resolve two aliases to the same package ID. It allows
                // that across different manifest edges, but not within one manifest.
                let provider = format!("aba-dependency-provider-{index}");
                let directory = self.folder.join(&alias);
                std::fs::create_dir_all(&directory)?;
                std::fs::write(
                    directory.join("Cargo.toml"),
                    format!(
                        "[package]\nname = \"{provider}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\npath = \"lib.rs\"\n\n[dependencies]\nactual = {{ {settings} }}\n"
                    ),
                )?;
                std::fs::write(directory.join("lib.rs"), "pub use actual;\n")?;
                writeln!(
                    manifest,
                    "{alias} = {{ package = \"{provider}\", path = \"{alias}\" }}"
                )
                .unwrap();
                writeln!(exports, "pub use {alias}::actual as {alias};").unwrap();
            } else {
                writeln!(manifest, "{alias} = {{ {settings} }}").unwrap();
                writeln!(exports, "pub use {alias};").unwrap();
            }
        }
        std::fs::write(self.folder.join("Cargo.toml"), manifest)?;
        std::fs::write(self.folder.join("lib.rs"), exports)
    }

    fn run(&self, offline: bool, locked: bool) -> std::io::Result<std::process::Output> {
        let sibling = self.rustc.with_file_name("cargo");
        let cargo = if sibling.is_file() {
            sibling
        } else {
            PathBuf::from("cargo")
        };
        let mut command = Command::new(cargo);
        command.current_dir(self.folder).env("RUSTC", self.rustc);
        if self.update {
            command.arg("update");
        } else {
            command
                .args([
                    "build",
                    "--release",
                    "--message-format=json",
                    "--quiet",
                    "--target-dir",
                ])
                .arg(self.cache.join("target"));
        }
        if offline {
            command.arg("--offline");
        }
        if locked {
            command.arg("--locked");
        }
        command.output()
    }

    pub fn build(&self, wanted: &[Wanted], named: &[Dependency]) -> std::io::Result<Linked> {
        self.project(wanted, named)?;
        let resolved = self.folder.join(RESOLVED_LOCK);
        let cached_lock = self.cache.join(RESOLVED_LOCK);
        if let Some(saved) = self.lock {
            std::fs::copy(saved, &resolved)?;
        } else if cached_lock != resolved && cached_lock.is_file() {
            std::fs::copy(&cached_lock, &resolved)?;
        }
        let locked = self.lock.is_some() && !self.update;
        let mut output = self.run(self.offline || !self.update, locked)?;
        if !output.status.success() && !self.offline && !self.update {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.contains("cannot update the lock file") {
                output = self.run(false, locked)?;
            }
        }
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let hint = if locked
                && (stderr.contains("--locked") || stderr.contains("cannot update the lock file"))
            {
                "saved lockfile is stale; run aba deps update: "
            } else {
                ""
            };
            return Err(std::io::Error::other(format!("{hint}{}", stderr.trim())));
        }
        if self.update {
            let saved = self.lock.expect("an update requires a saved lockfile");
            lock::copy_lock(&resolved, saved)?;
        } else if self.lock.is_none() && cached_lock != resolved {
            let _ = lock::copy_lock(&resolved, &cached_lock);
        }

        let mut crates = Vec::new();
        let mut dependencies = Vec::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Some(message) = crate::json::Json::parse(line) else {
                continue;
            };
            if message
                .member("reason")
                .and_then(crate::json::Json::as_text)
                != Some("compiler-artifact")
            {
                continue;
            }
            let Some(name) = message
                .member("target")
                .and_then(|target| target.member("name"))
                .and_then(crate::json::Json::as_text)
            else {
                continue;
            };
            let rust_name = name.replace('-', "_");
            let is_root = rust_name == "aba_script_deps"
                && message
                    .member("manifest_path")
                    .and_then(crate::json::Json::as_text)
                    .is_some_and(|path| Path::new(path) == self.folder.join("Cargo.toml"));
            let is_legacy = wanted
                .iter()
                .any(|entry| entry.name.replace('-', "_") == rust_name);
            let library = message
                .member("filenames")
                .map(crate::json::Json::items)
                .unwrap_or_default()
                .iter()
                .filter_map(crate::json::Json::as_text)
                .find(|file| file.ends_with(".rlib"))
                .map(PathBuf::from);
            if let Some(library) = library {
                if let Some(parent) = library.parent()
                    && !dependencies.iter().any(|known| known == parent)
                {
                    dependencies.push(parent.to_path_buf());
                }
                if (is_root && !named.is_empty()) || is_legacy {
                    crates.push(Built {
                        name: rust_name,
                        library,
                    });
                }
            }
        }
        Ok(Linked {
            dependencies,
            crates,
        })
    }
}
