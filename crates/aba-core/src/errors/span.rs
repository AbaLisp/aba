//! Where a piece of code came from: which source text, and which bytes.

/// The index of a source text in [`Sources`].
pub type SourceId = usize;

/// A range of bytes in one source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub source: SourceId,
    pub start: usize,
    pub end: usize,
    pub expansion: Option<std::num::NonZeroU32>,
}

impl Span {
    pub fn new(source: SourceId, start: usize, end: usize) -> Span {
        Span {
            source,
            start,
            end,
            expansion: None,
        }
    }

    /// Prefer the site that introduced a generated annotation. Directly
    /// written annotations keep the declaration's usual diagnostic site.
    pub fn with_annotation(self, annotation: Option<Span>) -> Span {
        annotation
            .filter(|span| span.expansion.is_some())
            .unwrap_or(self)
    }

    /// The span from the start of `self` to the end of `other`.
    pub fn to(self, other: Span) -> Span {
        Span {
            end: other.end,
            ..self
        }
    }
}

/// Every source text a session has read, so errors can show any of them,
/// with the name each is shown under: `input`, or a file's path.
#[derive(Debug, Default)]
pub struct Sources {
    texts: Vec<(String, String)>,
}

const TYPED: &str = "input";

/// A 1-based line and column, as shown in `--> input:LINE:COLUMN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Sources {
    pub fn new() -> Sources {
        Sources::default()
    }

    /// Stores typed source text and returns its id.
    pub fn add(&mut self, text: &str) -> SourceId {
        self.add_named(text, TYPED)
    }

    /// Stores source text read from `name`, such as a file's path.
    pub fn add_named(&mut self, text: &str, name: &str) -> SourceId {
        self.texts.push((text.to_string(), name.to_string()));
        self.texts.len() - 1
    }

    pub fn text(&self, id: SourceId) -> &str {
        self.texts.get(id).map_or("", |(text, _)| text.as_str())
    }

    pub fn name(&self, id: SourceId) -> &str {
        self.texts.get(id).map_or(TYPED, |(_, name)| name.as_str())
    }

    /// The line and column where `span` starts.
    pub fn position(&self, span: Span) -> Position {
        let text = self.text(span.source);
        let start = span.start.min(text.len());
        let before = &text[..start];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        Position {
            line: before.matches('\n').count() + 1,
            column: text[line_start..start].chars().count() + 1,
        }
    }
}
