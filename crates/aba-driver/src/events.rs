//! Output and diagnostics reported by the compiler and evaluator.

use aba_core::errors::diagnostic::{Colour, Diagnostic};
use nu_ansi_term::Style;

/// Something a run produces, in the order it happens.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Standard output text, exactly as written: `println`'s ends in its newline.
    Printed(String),
    PrintedError(String),
    Value {
        value: String,
        ty: String,
    },
    /// A contract head, printed for `contract` and for a function's `defn`.
    Contract(String),
    /// A `def` or `var` whose value is not a function, e.g. `a` and `i64`.
    Binding {
        name: String,
        ty: String,
    },
    /// Text from `doc` or `explain`.
    Text(String),
    Failure(Diagnostic),
}

impl Event {
    /// The event as the user sees it, or `None` for a failure, which needs
    /// the Aba sources.
    pub fn render(&self, colour: Colour) -> Option<String> {
        let typed = |left: &str, ty: &str| match colour {
            Colour::On => format!("{left}{}", Style::new().dimmed().paint(format!(":{ty}"))),
            Colour::Off => format!("{left}:{ty}"),
        };
        Some(match self {
            // shown without the newline println ended it with
            Event::Printed(text) | Event::PrintedError(text) => {
                text.strip_suffix('\n').unwrap_or(text).to_string()
            }
            Event::Text(text) | Event::Contract(text) => text.clone(),
            Event::Value { value, ty } => typed(value, ty),
            Event::Binding { name, ty } => typed(name, ty),
            Event::Failure(_) => return None,
        })
    }
}

/// Whether every form in a run went through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ran,
    Failed,
}
