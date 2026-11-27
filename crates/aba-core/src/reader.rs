//! The reader: source text to forms.

use crate::errors::codes::Code;
use crate::errors::diagnostic::Diagnostic;
use crate::errors::span::{SourceId, Span};
use crate::trees::form::{Form, FormKind};

/// How deep forms may nest: the reader stops here so the checker and the
/// flattener, which walk the tree, never run out of stack.
pub const MAX_NESTING: usize = 10_000;

std::thread_local! {
    /// How deep forms and shown values may nest on this thread: `MAX_NESTING`
    /// on the deep stack Aba runs on, less on a thread with a smaller one.
    static NESTING: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_NESTING) };
}

/// How deep forms and shown values may nest on this thread.
pub fn max_nesting() -> usize {
    NESTING.with(std::cell::Cell::get)
}

/// Sets how deep forms and shown values may nest on this thread, for a
/// stack too small for `MAX_NESTING`; gives back what it was.
pub fn limit_nesting(depth: usize) -> usize {
    NESTING.with(|nesting| nesting.replace(depth))
}

/// The diagnostic for forms nested past [`max_nesting`].
pub fn too_deep(span: Span) -> Diagnostic {
    Diagnostic::error(Code::TooDeep, "forms nested too deep")
        .at(span)
        .label(format!(
            "more than {} forms inside one another",
            max_nesting()
        ))
        .help("split the code into smaller forms")
}

/// Reads every form in `source`, or the first problem.
pub fn read(source: &str, id: SourceId) -> Result<Vec<Form>, Diagnostic> {
    forms(source, id).collect()
}

/// The forms of `source` one at a time, each read only when asked for, so
/// a file's forms need not all be held at once. After an error, nothing.
pub fn forms(source: &str, id: SourceId) -> impl Iterator<Item = Result<Form, Diagnostic>> + '_ {
    let mut reader = Reader {
        source,
        id,
        pos: 0,
        depth: 0,
    };
    let mut failed = false;
    std::iter::from_fn(move || {
        if failed {
            return None;
        }
        match reader.next_form() {
            Ok(form) => form.map(Ok),
            Err(error) => {
                failed = true;
                Some(Err(error))
            }
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    List,
    Vector,
    Table,
}

impl Shape {
    fn open(c: char) -> Option<Shape> {
        match c {
            '(' => Some(Shape::List),
            '[' => Some(Shape::Vector),
            '{' => Some(Shape::Table),
            _ => None,
        }
    }

    fn close(c: char) -> Option<Shape> {
        match c {
            ')' => Some(Shape::List),
            ']' => Some(Shape::Vector),
            '}' => Some(Shape::Table),
            _ => None,
        }
    }

    fn opening(self) -> char {
        match self {
            Shape::List => '(',
            Shape::Vector => '[',
            Shape::Table => '{',
        }
    }

    fn closing(self) -> char {
        match self {
            Shape::List => ')',
            Shape::Vector => ']',
            Shape::Table => '}',
        }
    }
}

fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || "()[]{}\"#'`,".contains(c)
}

/// Where a name or number starting at `rest` ends. Spaces inside `< >`
/// after a name stay in the token, so `Result<i64 str>` is one token.
pub fn token_length(rest: &str) -> usize {
    let mut depth = 0usize;
    let mut previous: Option<char> = None;
    for (index, c) in rest.char_indices() {
        match c {
            // after a name, `<` opens type parameters; a name may end in ! or ?
            '<' if previous.is_some_and(|p| p.is_alphanumeric() || p == '!' || p == '?')
                || depth > 0 =>
            {
                depth += 1
            }
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 && is_delimiter(c) => return index,
            _ if depth > 0 && "()[]{}\"".contains(c) => return index,
            _ => {}
        }
        previous = Some(c);
    }
    rest.len()
}

struct Reader<'a> {
    source: &'a str,
    id: SourceId,
    pos: usize,
    depth: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span::new(self.id, start, end)
    }

    fn skip_blank(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() {
                self.pos += c.len_utf8();
            } else if c == '#' {
                let rest = &self.source[self.pos..];
                self.pos += rest.find('\n').unwrap_or(rest.len());
            } else {
                break;
            }
        }
    }

    fn next_form(&mut self) -> Result<Option<Form>, Diagnostic> {
        self.skip_blank();
        let Some(c) = self.peek() else {
            return Ok(None);
        };
        if let Some(shape) = Shape::close(c) {
            return Err(self.stray_close(shape, None));
        }
        self.form().map(Some)
    }

    fn form(&mut self) -> Result<Form, Diagnostic> {
        if self.depth >= max_nesting() {
            return Err(too_deep(self.span(self.pos, self.pos + 1)));
        }
        self.depth += 1;
        let form = self.form_inside();
        self.depth -= 1;
        form
    }

    fn form_inside(&mut self) -> Result<Form, Diagnostic> {
        let start = self.pos;
        let c = self.peek().expect("form called before the end");
        if self.source[start..].starts_with("![") {
            self.pos += 1;
            let form = self.bracketed(Shape::Vector)?;
            let FormKind::Vector(items) = form.kind else {
                unreachable!()
            };
            return Ok(Form {
                kind: FormKind::GrowableVector(items),
                span: self.span(start, self.pos),
            });
        }
        if let Some(shape) = Shape::open(c) {
            return self.bracketed(shape);
        }
        if c == '"' {
            return self.string();
        }
        if c == '\'' {
            return self.char_literal();
        }
        if c == '`' || c == ',' {
            self.pos += 1;
            let splice = c == ',' && self.peek() == Some('@');
            if splice {
                self.pos += 1;
            }
            let inner = self.prefixed_form(start, c)?;
            let span = self.span(start, inner.span.end);
            let inner = Box::new(inner);
            let kind = match (c, splice) {
                ('`', _) => FormKind::Quote(inner),
                (_, true) => FormKind::Splice(inner),
                _ => FormKind::Unquote(inner),
            };
            return Ok(Form { kind, span });
        }
        if c == '@' {
            return self.annotated();
        }
        let rest = &self.source[start..];
        let end = start + token_length(rest);
        self.pos = end;
        let token = &self.source[start..end];
        let kind = self.atom(token, start)?;
        Ok(Form {
            kind,
            span: self.span(start, end),
        })
    }

    fn atom(&self, token: &str, start: usize) -> Result<FormKind, Diagnostic> {
        let digits = token.strip_prefix('-').unwrap_or(token);
        // digits, with `_` between them as Rust allows: a leading `_` is a name
        let all_digits = |s: &str| {
            s.starts_with(|c: char| c.is_ascii_digit())
                && s.chars().all(|c| c.is_ascii_digit() || c == '_')
        };
        if let Some(number) = self.radix_number(token, start) {
            return number;
        }
        let number: String = token.chars().filter(|&c| c != '_').collect();
        if all_digits(digits) {
            if let Ok(n) = number.parse() {
                return Ok(FormKind::Int(n));
            }
            if let Ok(n) = number.parse() {
                return Ok(FormKind::UInt(n));
            }
            return Err(self.out_of_range(token, start));
        }
        if let Some((whole, fraction)) = digits.split_once('.')
            && all_digits(whole)
            && all_digits(fraction)
            && let Ok(x) = number.parse()
        {
            return Ok(FormKind::Float(x));
        }
        Ok(match token {
            "true" => FormKind::Bool(true),
            "false" => FormKind::Bool(false),
            _ => match token.strip_prefix(':') {
                Some(name) => FormKind::Keyword(name.to_string()),
                None => FormKind::Symbol(token.to_string()),
            },
        })
    }

    fn out_of_range(&self, token: &str, start: usize) -> Diagnostic {
        let (headline, label, help) = match token.starts_with('-') {
            true => (
                "number too small for i128",
                format!("the smallest i128 is {}", i128::MIN),
                "use a number closer to zero",
            ),
            false => (
                "number too big for u128",
                format!("the largest u128 is {}", u128::MAX),
                "use a smaller number",
            ),
        };
        Diagnostic::error(Code::BadLiteral, headline)
            .at(self.span(start, start + token.len()))
            .label(label)
            .help(help)
    }

    /// A number in hex, octal or binary, as Rust writes them: `0xff`, `0o644`,
    /// `0b1010`. `None` when the token is not one.
    fn radix_number(&self, token: &str, start: usize) -> Option<Result<FormKind, Diagnostic>> {
        let negative = token.starts_with('-');
        let body = token.strip_prefix('-').unwrap_or(token);
        let mut chars = body.chars();
        let (Some('0'), Some(mark)) = (chars.next(), chars.next()) else {
            return None;
        };
        let bad = |headline: String, help: &str| {
            Diagnostic::error(Code::BadLiteral, headline)
                .at(self.span(start, start + token.len()))
                .help(help.to_string())
        };
        let (base, name) = match mark {
            'x' => (16, "a hex"),
            'o' => (8, "an octal"),
            'b' => (2, "a binary"),
            'X' | 'O' | 'B' => {
                return Some(Err(bad(
                    format!("`{mark}` is not a decimal digit"),
                    "write the prefix in lower case, as Rust does: 0x, 0o or 0b",
                )));
            }
            _ => return None,
        };
        let rest = &body[2..];
        if let Some(wrong) = rest.chars().find(|&c| c != '_' && !c.is_digit(base)) {
            return Some(Err(bad(
                format!("`{wrong}` is not {name} digit"),
                "a hex digit is 0-9 or a-f, octal 0-7, and binary 0 or 1",
            )));
        }
        let kept: String = rest.chars().filter(|&c| c != '_').collect();
        if kept.is_empty() {
            return Some(Err(bad(
                format!("no digits after `0{mark}`"),
                "write the number after it, as 0xff",
            )));
        }
        let number = u128::from_str_radix(&kept, base).ok();
        let kind = match (negative, number) {
            (true, Some(n)) if n <= i128::MIN.unsigned_abs() => {
                Some(FormKind::Int(0i128.wrapping_sub_unsigned(n)))
            }
            (false, Some(n)) => Some(match i128::try_from(n) {
                Ok(n) => FormKind::Int(n),
                Err(_) => FormKind::UInt(n),
            }),
            _ => None,
        };
        Some(kind.ok_or_else(|| self.out_of_range(token, start)))
    }

    fn prefixed_form(&mut self, start: usize, mark: char) -> Result<Form, Diagnostic> {
        self.skip_blank();
        match self.peek() {
            Some(c) if Shape::close(c).is_none() => self.form(),
            _ => Err(
                Diagnostic::error(Code::BadForm, format!("nothing after `{mark}`"))
                    .at(self.span(start, start + 1))
                    .label("a form goes here")
                    .help(format!("put a form right after `{mark}`")),
            ),
        }
    }

    fn char_literal(&mut self) -> Result<Form, Diagnostic> {
        let start = self.pos;
        let rest = &self.source[start + 1..];
        let bad = |end: usize| {
            Diagnostic::error(Code::BadLiteral, "a char is one character in quotes")
                .at(Span::new(self.id, start, end))
                .help("write it as 'a', or '\\n' for a new line")
        };
        let mut chars = rest.chars();
        let (value, used) = match chars.next() {
            Some('\\') => {
                let escaped = match chars.next() {
                    Some('n') => '\n',
                    Some('t') => '\t',
                    Some('r') => '\r',
                    Some('\\') => '\\',
                    Some('\'') => '\'',
                    Some('0') => '\0',
                    _ => return Err(bad(start + 2)),
                };
                (escaped, 2)
            }
            Some('\'') | None => return Err(bad(start + 1)),
            Some(c) => (c, c.len_utf8()),
        };
        let close = start + 1 + used;
        if !self.source[close..].starts_with('\'') {
            return Err(bad(close));
        }
        self.pos = close + 1;
        Ok(Form {
            kind: FormKind::Char(value),
            span: self.span(start, self.pos),
        })
    }

    fn annotated(&mut self) -> Result<Form, Diagnostic> {
        let start = self.pos;
        self.pos += 1;
        let names = match self.peek() {
            Some('[') => match self.bracketed(Shape::Vector)?.kind {
                FormKind::Vector(names) => names,
                _ => unreachable!("a [ ] reads as a vector"),
            },
            _ => vec![self.prefixed_form(start, '@')?],
        };
        let inner = self.prefixed_form(start, '@')?;
        let span = self.span(start, inner.span.end);
        Ok(Form {
            kind: FormKind::Annotated(names, Box::new(inner)),
            span,
        })
    }

    fn bracketed(&mut self, shape: Shape) -> Result<Form, Diagnostic> {
        let start = self.pos;
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_blank();
            let Some(c) = self.peek() else {
                let open = shape.opening();
                return Err(
                    Diagnostic::error(Code::Unclosed, format!("unclosed `{open}`"))
                        .at(self.span(start, start + 1))
                        .label("this is never closed")
                        .help(format!("add `{}` where the form ends", shape.closing())),
                );
            };
            if let Some(closing) = Shape::close(c) {
                if closing != shape {
                    return Err(self.stray_close(closing, Some(shape)));
                }
                self.pos += 1;
                break;
            }
            items.push(self.form()?);
        }
        let kind = match shape {
            Shape::List => FormKind::List(items),
            Shape::Vector => FormKind::Vector(items),
            Shape::Table => FormKind::Table(items),
        };
        Ok(Form {
            kind,
            span: self.span(start, self.pos),
        })
    }

    fn stray_close(&self, closing: Shape, open: Option<Shape>) -> Diagnostic {
        let c = closing.closing();
        let error = Diagnostic::error(Code::UnexpectedClose, format!("unexpected `{c}`"))
            .at(self.span(self.pos, self.pos + 1));
        match open {
            None => error
                .label("nothing is open here")
                .help(format!("remove this `{c}`")),
            Some(open) => error
                .label(format!("the open bracket is `{}`", open.opening()))
                .help(format!("close it with `{}`", open.closing())),
        }
    }

    fn string(&mut self) -> Result<Form, Diagnostic> {
        let start = self.pos;
        self.pos += 1;
        let mut text = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(Diagnostic::error(Code::Unclosed, "unclosed string")
                    .at(self.span(start, start + 1))
                    .label("this string is never closed")
                    .help("add `\"` where the string ends"));
            };
            self.pos += c.len_utf8();
            match c {
                '"' => break,
                '\\' => {
                    let escape_start = self.pos - 1;
                    let next = self.peek();
                    let unescaped = match next {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        Some('"') => '"',
                        Some('\\') => '\\',
                        _ => {
                            let end = self.pos + next.map_or(0, char::len_utf8);
                            let escape = &self.source[escape_start..end];
                            return Err(Diagnostic::error(
                                Code::BadLiteral,
                                format!("unknown escape `{escape}`"),
                            )
                            .at(self.span(escape_start, end))
                            .help("use \\n, \\t, \\r, \\\" or \\\\"));
                        }
                    };
                    self.pos += 1;
                    text.push(unescaped);
                }
                _ => text.push(c),
            }
        }
        Ok(Form {
            kind: FormKind::Str(text),
            span: self.span(start, self.pos),
        })
    }
}

/// Whether `source` has no open bracket and no open string, so the REPL
/// can stop reading lines.
pub fn is_complete(source: &str) -> bool {
    let mut depth: i64 = 0;
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        match c {
            '#' => {
                if !chars.by_ref().any(|c| c == '\n') {
                    break;
                }
            }
            '"' => loop {
                match chars.next() {
                    None => return false,
                    Some('"') => break,
                    Some('\\') => {
                        chars.next();
                    }
                    Some(_) => {}
                }
            },
            // a char such as '(' must not count as a bracket
            '\'' => {
                if chars.next() == Some('\\') {
                    chars.next();
                }
                chars.next();
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    depth <= 0
}
