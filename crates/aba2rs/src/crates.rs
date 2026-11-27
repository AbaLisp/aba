//! Functions of crates from crates.io, as Rust: wrappers Aba calls with its
//! own values. cargo fetches and builds each crate once; rustc links it.

use std::path::{Path, PathBuf};
use std::process::Command;

use aba_core::types::{FnType, Type};

use crate::printer::{self, Unnamed};
use crate::shape;

/// What starts a line of the Rust that names a crate the program uses,
/// with the version asked for: `strsim 0.11`.
pub const CRATE_LINE: &str = "// aba uses crate: ";

/// The Rust function `rust_name` that calls the crate's function at
/// `path`, as the contract says.
pub fn crate_function_text(rust_name: &str, path: &str, function: &FnType) -> String {
    let mut parameters: Vec<String> = Vec::with_capacity(function.params.len());
    let mut given: Vec<String> = Vec::with_capacity(function.params.len());
    for (index, parameter) in function.params.iter().enumerate() {
        let name = parameter_name(index);
        parameters.push(format!(
            "{name}: {}",
            printer::parameter_text(parameter, Unnamed::Elided)
        ));
        // a number goes in as the type the contract says, as it is
        given.push(name);
    }
    let result = match shape::normal(&function.ret) {
        Type::Nil => String::new(),
        other => format!(" -> {}", printer::type_text(&other, Unnamed::Result)),
    };
    let call = format!("{path}({})", given.join(", "));
    let body = match shape::normal(&function.ret) {
        Type::Nil => format!("{call};"),
        _ => format!("rt::IntoAba::into_aba({call})"),
    };
    format!(
        "pub fn {rust_name}({}){result} {{\n    {body}\n}}\n",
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
    pub dependencies: PathBuf,
    pub crates: Vec<Built>,
}

/// Has cargo fetch and build the crates, in `folder`, with the rustc at
/// `rustc`. It works offline when the crates were fetched before.
pub fn build(wanted: &[Wanted], folder: &Path, rustc: &Path) -> Result<Linked, String> {
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let dependencies: Vec<String> = wanted
        .iter()
        .map(|crate_wanted| format!("{} = \"{}\"", crate_wanted.name, crate_wanted.version))
        .collect();
    let manifest = format!(
        "[package]\nname = \"aba-crates\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\npath = \"lib.rs\"\n\n[dependencies]\n{}\n",
        dependencies.join("\n")
    );
    let write = |name: &str, text: &str| {
        std::fs::write(folder.join(name), text).map_err(|error| error.to_string())
    };
    write("Cargo.toml", &manifest)?;
    write("lib.rs", "")?;
    let cargo = rustc.with_file_name("cargo");
    let cargo = match cargo.is_file() {
        true => cargo,
        false => PathBuf::from("cargo"),
    };
    let run = |offline: bool| {
        let mut command = Command::new(&cargo);
        command
            .args(["build", "--release", "--message-format=json", "--quiet"])
            .current_dir(folder)
            .env("RUSTC", rustc);
        if offline {
            command.arg("--offline");
        }
        command.output()
    };
    let ran = match run(true) {
        Ok(output) if output.status.success() => output,
        _ => run(false).map_err(|error| format!("cargo could not be run: {error}"))?,
    };
    if !ran.status.success() {
        let said = String::from_utf8_lossy(&ran.stderr);
        return Err(said.trim().to_string());
    }
    let mut crates: Vec<Built> = Vec::new();
    for line in String::from_utf8_lossy(&ran.stdout).lines() {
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
        let named = wanted
            .iter()
            .any(|crate_wanted| crate_wanted.name.replace('-', "_") == rust_name);
        if !named {
            continue;
        }
        let library = message
            .member("filenames")
            .map(crate::json::Json::items)
            .unwrap_or_default()
            .iter()
            .filter_map(crate::json::Json::as_text)
            .find(|file| file.ends_with(".rlib"))
            .map(PathBuf::from);
        if let Some(library) = library {
            crates.push(Built {
                name: rust_name,
                library,
            });
        }
    }
    Ok(Linked {
        dependencies: folder.join("target").join("release").join("deps"),
        crates,
    })
}
