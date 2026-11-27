//! A name more than one `use`d module exports. It stands for neither, as
//! a name two of Rust's glob imports share does: using it is an error that
//! says to import the modules with a prefix instead.

use super::codes::Code;
use super::diagnostic::Diagnostic;
use super::span::Span;

/// A written name, and the paths of the `use`d modules that each export it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ambiguous {
    pub name: String,
    pub modules: Vec<String>,
}

impl Ambiguous {
    /// The error for the name used at `span`.
    pub fn at(&self, span: Span) -> Diagnostic {
        let name = &self.name;
        let listed = |items: Vec<String>, last_word: &str| match items.as_slice() {
            [rest @ .., last] if !rest.is_empty() => {
                format!("{} {last_word} {last}", rest.join(", "))
            }
            _ => items.join(""),
        };
        let quoted = self.modules.iter().map(|m| format!("`{m}`")).collect();
        let imports: Vec<String> = self
            .modules
            .iter()
            .map(|m| format!("(import {m})"))
            .collect();
        let written = self
            .modules
            .iter()
            .map(|m| format!("{}/{name}", m.rsplit('/').next().unwrap_or(m)))
            .collect();
        Diagnostic::error(
            Code::AmbiguousName,
            format!("`{name}` could be from more than one module"),
        )
        .at(span)
        .label(format!(
            "{} each export it, through use",
            listed(quoted, "and")
        ))
        .help(format!(
            "import them instead of using them: {}, then write {}",
            imports.join(" "),
            listed(written, "or")
        ))
    }
}
