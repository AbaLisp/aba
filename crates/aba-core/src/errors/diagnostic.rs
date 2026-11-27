//! Errors and panics, rendered in Rust's layout: a headline, `-->` and the
//! position, the source line with `^` under the problem, then `note` and
//! `help` lines.

use nu_ansi_term::{Color, Style};

use crate::errors::codes::Code;
use crate::errors::span::{Sources, Span};
use crate::macros::as_written;

/// Whether rendered text may contain colour codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    On,
    Off,
}

/// An error found before a form runs, or a panic while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Error(Code),
    Panic,
}

/// One call on the way to a panic: the function that made it, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub function: String,
    pub span: Span,
}

/// Panics list at most this many calls, newest first.
pub const MAX_CALLS_SHOWN: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub kind: Kind,
    pub headline: String,
    pub span: Option<Span>,
    /// Beside the `^`: what was expected and what was found.
    pub label: Option<String>,
    pub note: Option<String>,
    pub help: Option<String>,
    /// For a panic: the calls that led to it, newest first.
    pub calls: Vec<Call>,
    /// Set on an error rustc found in the Rust a program means, told in
    /// Aba's words.
    pub by_rustc: bool,
}

impl Diagnostic {
    pub fn error(code: Code, headline: impl Into<String>) -> Diagnostic {
        Diagnostic::new(Kind::Error(code), headline.into())
    }

    pub fn panic(headline: impl Into<String>) -> Diagnostic {
        Diagnostic::new(Kind::Panic, headline.into())
    }

    fn new(kind: Kind, headline: String) -> Diagnostic {
        Diagnostic {
            kind,
            headline: as_written(&headline).into_owned(),
            span: None,
            label: None,
            note: None,
            help: None,
            calls: Vec::new(),
            by_rustc: false,
        }
    }

    pub fn at(mut self, span: Span) -> Diagnostic {
        self.span = Some(span);
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Diagnostic {
        self.label = Some(as_written(&label.into()).into_owned());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Diagnostic {
        self.note = Some(as_written(&note.into()).into_owned());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Diagnostic {
        self.help = Some(as_written(&help.into()).into_owned());
        self
    }

    pub fn calls(mut self, calls: Vec<Call>) -> Diagnostic {
        self.calls = calls
            .into_iter()
            .map(|call| Call {
                function: as_written(&call.function).into_owned(),
                ..call
            })
            .collect();
        self
    }

    /// The error as the user sees it, ending in a newline.
    pub fn render(&self, sources: &Sources, colour: Colour) -> String {
        let paint = Paint { colour };
        let mut out = match self.kind {
            Kind::Error(code) => format!(
                "{}: {}\n",
                paint.error(&format!("error[{}]", code.id())),
                paint.bold(&self.headline)
            ),
            Kind::Panic => format!("{}: {}\n", paint.error("panic"), paint.bold(&self.headline)),
        };
        let pad = match self.span {
            Some(span) => {
                let pad = self.render_snippet(&mut out, sources, span, paint);
                if self.note.is_some() || self.help.is_some() || !self.calls.is_empty() {
                    out.push_str(&format!("{pad} {}\n", paint.frame("|")));
                }
                pad
            }
            None => String::new(),
        };
        let line = |out: &mut String, word: &str, text: &str| {
            out.push_str(&format!(
                "{pad} {} {}: {text}\n",
                paint.frame("="),
                paint.bold(word)
            ));
        };
        if let Some(note) = &self.note {
            line(&mut out, "note", note);
        }
        for call in self.calls.iter().take(MAX_CALLS_SHOWN) {
            let at = sources.position(call.span);
            let text = format!(
                "called from {} ({}:{}:{})",
                call.function,
                sources.name(call.span.source),
                at.line,
                at.column
            );
            line(&mut out, "note", &text);
        }
        if let Some(help) = &self.help {
            line(&mut out, "help", help);
        }
        out
    }

    fn render_snippet(
        &self,
        out: &mut String,
        sources: &Sources,
        span: Span,
        paint: Paint,
    ) -> String {
        let text = sources.text(span.source);
        let start = span.start.min(text.len());
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let at = sources.position(span);
        let number = at.line.to_string();
        let pad = " ".repeat(number.len());
        let end = span.end.clamp(start, line_end);
        let shown = window(
            &text[line_start..start],
            &text[start..end],
            &text[end..line_end],
        );
        let carets = paint.carets(&self.kind, &"^".repeat(shown.width));

        out.push_str(&format!(
            "{pad}{} {}:{}:{}\n",
            paint.frame("-->"),
            sources.name(span.source),
            at.line,
            at.column
        ));
        out.push_str(&format!("{pad} {}\n", paint.frame("|")));
        out.push_str(&format!(
            "{} {} {}\n",
            paint.frame(&number),
            paint.frame("|"),
            shown.line
        ));
        let mut marker = format!("{}{carets}", " ".repeat(shown.column));
        if let Some(label) = &self.label {
            marker.push(' ');
            marker.push_str(&paint.carets(&self.kind, label));
        }
        out.push_str(&format!("{pad} {} {marker}\n", paint.frame("|")));
        pad
    }
}

const CONTEXT_CHARS: usize = 60;

const CUT: &str = "...";

/// The part of a source line a snippet shows; `column` and `width` count
/// characters.
struct Window {
    line: String,
    column: usize,
    width: usize,
}

fn char_start(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

fn last_chars_start(text: &str, n: usize) -> usize {
    if n == 0 {
        return text.len();
    }
    text.char_indices().rev().nth(n - 1).map_or(0, |(i, _)| i)
}

fn window(before: &str, spanned: &str, after: &str) -> Window {
    let (lead, before) = match before.chars().count() > CONTEXT_CHARS {
        true => (CUT, &before[last_chars_start(before, CONTEXT_CHARS)..]),
        false => ("", before),
    };
    let (after, trail) = match after.chars().count() > CONTEXT_CHARS {
        true => (&after[..char_start(after, CONTEXT_CHARS)], CUT),
        false => (after, ""),
    };
    let spanned_chars = spanned.chars().count();
    let (spanned, width) = if spanned_chars > 2 * CONTEXT_CHARS {
        let head = &spanned[..char_start(spanned, CONTEXT_CHARS)];
        let tail = &spanned[last_chars_start(spanned, CONTEXT_CHARS)..];
        (format!("{head}{CUT}{tail}"), 2 * CONTEXT_CHARS + CUT.len())
    } else {
        (spanned.to_string(), spanned_chars.max(1))
    };
    Window {
        column: lead.len() + before.chars().count(),
        line: format!("{lead}{before}{spanned}{after}{trail}"),
        width,
    }
}

#[derive(Clone, Copy)]
struct Paint {
    colour: Colour,
}

impl Paint {
    fn style(self, style: Style, text: &str) -> String {
        match self.colour {
            Colour::On => style.paint(text).to_string(),
            Colour::Off => text.to_string(),
        }
    }

    fn error(self, text: &str) -> String {
        self.style(Color::Red.bold(), text)
    }

    fn bold(self, text: &str) -> String {
        self.style(Style::new().bold(), text)
    }

    fn frame(self, text: &str) -> String {
        self.style(Color::Blue.bold(), text)
    }

    fn carets(self, kind: &Kind, text: &str) -> String {
        match kind {
            Kind::Error(_) => self.style(Color::Red.bold(), text),
            Kind::Panic => self.style(Color::Yellow.bold(), text),
        }
    }
}
