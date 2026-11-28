//! Functions of crates from crates.io, as Rust: wrappers Aba calls with its
//! own values.

use std::path::PathBuf;

use aba_core::types::{FnType, Mode, Type};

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

/// A Rust dependency declared in Aba source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub package: String,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
}

pub fn alias(index: usize) -> String {
    format!("aba_dep_{index}")
}
