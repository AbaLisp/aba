//! Forms: what the reader makes from source text, and what macros take
//! and give back.

use crate::errors::span::Span;

#[derive(Debug, Clone, PartialEq)]
pub enum FormKind {
    List(Vec<Form>),
    Vector(Vec<Form>),
    GrowableVector(Vec<Form>),
    Table(Vec<Form>),
    Dictionary(Vec<Form>),
    /// A name, including one with a type, such as `n:i64`.
    Symbol(String),
    /// `:name`, stored without the colon.
    Keyword(String),
    Int(i128),
    /// A whole number above i128::MAX.
    UInt(u128),
    Float(f64),
    Str(String),
    Bool(bool),
    Char(char),
    /// `` `form ``: the backquote is the only quote.
    Quote(Box<Form>),
    Unquote(Box<Form>),
    Splice(Box<Form>),
    /// `@name form` or `@[name1 (name2 arg)] form`.
    Annotated(Vec<Form>, Box<Form>),
}

/// One complete piece of code, and where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub kind: FormKind,
    pub span: Span,
}

impl Form {
    /// The forms inside this one, one level down, made without allocating:
    /// a walk over every form of a large expansion calls this per form.
    fn inner(&self) -> impl Iterator<Item = &Form> {
        let (items, last): (&[Form], Option<&Form>) = match &self.kind {
            FormKind::List(items)
            | FormKind::Vector(items)
            | FormKind::GrowableVector(items)
            | FormKind::Table(items)
            | FormKind::Dictionary(items) => (items, None),
            FormKind::Quote(inner) | FormKind::Unquote(inner) | FormKind::Splice(inner) => {
                (&[], Some(inner))
            }
            FormKind::Annotated(names, inner) => (names, Some(inner)),
            _ => (&[], None),
        };
        items.iter().chain(last)
    }

    /// How many forms this holds, itself included.
    pub fn size(&self) -> usize {
        1 + self.inner().map(Form::size).sum::<usize>()
    }

    /// How deep the nesting goes: an atom is 1.
    pub fn depth(&self) -> usize {
        1 + self.inner().map(Form::depth).max().unwrap_or(0)
    }
}
