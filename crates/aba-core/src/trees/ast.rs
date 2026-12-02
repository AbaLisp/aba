//! The AST, short for abstract syntax tree: what lowering makes from a
//! form. Each part of it is an `Expr`, and its `ExprKind` says what the
//! code is: a call, an `if`, a `fn`.

use std::rc::Rc;

use crate::errors::span::Span;
use crate::types::{CBitField, CCallbackContext, Mode, Type, TypeText};

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

/// A name being bound, with its type when the source gives one.
#[derive(Debug, Clone)]
pub struct Binder {
    pub name: String,
    pub ty: Option<TypeText>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FnExpr {
    pub params: Vec<Binder>,
    pub body: Vec<Expr>,
    /// Written `(fn own [..] ..)`: takes every name it uses, as Rust's `move`.
    pub owns: bool,
    /// Written `(fn once [..] ..)`: called at most once, as Rust's `FnOnce`.
    pub once: bool,
}

#[derive(Debug, Clone)]
pub struct ParamText {
    pub mode: Mode,
    pub ty: TypeText,
    pub source: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ContractKind {
    Function(Vec<ParamText>, TypeText),
    Value(TypeText),
    Alias(TypeText),
    Struct(Vec<Binder>),
    Enum(Vec<EnumCase>),
    Variant(Vec<VariantCase>),
    /// `(handle)`: an opaque type whose values native code makes.
    Handle,
    RustType,
    CHeaderType,
    CHeaderFunction,
    CHeaderHandle,
    /// An explicit import of a C type that this session has already resolved.
    CHeaderAlias(Type),
}

#[derive(Debug, Clone)]
pub struct EnumCase {
    pub name: String,
    pub number: Option<i64>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct VariantCase {
    pub name: String,
    pub types: Vec<TypeText>,
    pub span: Span,
}

/// `(trait NAME "doc" (contract ...) ...)`.
#[derive(Debug, Clone)]
pub struct TraitExpr {
    pub name: String,
    /// For a generic trait: `T` in `(trait Iter<T> ...)`.
    pub params: Vec<ParamDecl>,
    pub doc: Option<String>,
    pub public: Option<Span>,
    pub contracts: Vec<(ContractExpr, Span)>,
    /// A `def` of a `fn` after a contract: what an impl that leaves it out uses.
    pub defaults: Vec<ImplFn>,
}

/// `(import PATH)`, `(import PATH :as SHORT)` or `(use PATH)`.
#[derive(Debug, Clone)]
pub struct ImportExpr {
    pub path: String,
    /// The prefix its names are used under; `None` for `use`.
    pub prefix: Option<String>,
}

/// One `(def NAME (fn ...))` inside an `impl`.
#[derive(Debug, Clone)]
pub struct ImplFn {
    pub binder: Binder,
    pub function: Rc<FnExpr>,
    pub span: Span,
}

/// `(impl TRAIT TYPE (def NAME (fn ...)) ...)`.
#[derive(Debug, Clone)]
pub struct ImplExpr {
    pub trait_name: Binder,
    pub ty: TypeText,
    pub ty_span: Span,
    /// For a generic type: `[T:Show]` after it.
    pub params: Vec<ParamDecl>,
    pub functions: Vec<ImplFn>,
}

#[derive(Debug, Clone)]
pub struct ContractExpr {
    pub name: String,
    pub kind: ContractKind,
    pub doc: Option<String>,
    pub copy: bool,
    pub equal: bool,
    pub hash: bool,
    /// Derives Comp, field by field as Rust's derived `PartialOrd` does.
    pub comp: bool,
    pub derive_at: Option<Span>,
    pub public: Option<Span>,
    /// Marked `@(export [c])`: a function callable from a C library.
    pub c_export: Option<Span>,
    pub unsafe_call: bool,
    /// Marked `@test`: a function `aba test` runs, as Rust's `#[test]`.
    pub test: Option<Span>,
    /// The source names a struct holding borrows declares: `src` in
    /// `Token<^src>`.
    pub sources: Vec<String>,
    /// The type parameters: `T` in `first<T>`, with their bounds.
    pub params: Vec<ParamDecl>,
    /// The foreign declaration this contract binds to.
    pub link: Option<Box<ExternExpr>>,
}

/// An extern annotation and the metadata resolved from its dependency.
#[derive(Debug, Clone)]
pub struct ExternExpr {
    pub abi: String,
    pub args: Vec<String>,
    pub named_dependency: bool,
    /// `:size 16`, on a C struct: the bytes its layout must come to.
    pub size: Option<(u64, Span)>,
    /// Alignment and field offsets from the C header, in bytes.
    pub c_layout: Option<(usize, Vec<usize>)>,
    pub callback_context: Option<CCallbackContext>,
    pub c_bit_fields: Vec<Option<CBitField>>,
    pub native_shim: Option<String>,
    pub span: Span,
}

/// A type parameter as written: `T:Equal+Show` is `T` with two bounds.
#[derive(Debug, Clone)]
pub struct ParamDecl {
    pub name: String,
    pub bounds: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Wild,
    Tuple(Vec<Option<Binder>>),
    Literal(Expr),
    None,
    Some(Option<Binder>),
    Ok(Option<Binder>),
    Err(Option<Binder>),
    /// `Direction/North`, or with values, `(Shape/Rect w h)`; `None` is `_`.
    Case(String, Vec<Option<Binder>>),
    /// `(Entry :key k :value v)`: a struct, and the name each field it
    /// names goes to; `None` is `_`. A field left out is passed over.
    Struct(String, Vec<(String, Option<Binder>)>),
}

/// What a `select` case waits for.
#[derive(Debug, Clone)]
pub enum SelectOp {
    /// `[name (take! ch)]`; `_` names nothing.
    Take(Option<Binder>, Expr),
    Send(Expr, Expr),
}

#[derive(Debug, Clone)]
pub struct SelectCase {
    pub op: SelectOp,
    pub result: Expr,
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pattern: Pattern,
    pub span: Span,
    pub result: Expr,
}

/// How a top-level `def` is kept, as its annotations say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Storage {
    /// `@static`: it lasts as long as the program, as a Rust `static`
    /// does, and a function may read it. Nothing drops it.
    pub static_at: Option<Span>,
    /// `@lazy`, on a `@static`: it is made the first time it is read, as
    /// Rust's `LazyLock` is.
    pub lazy_at: Option<Span>,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i128),
    UInt(u128),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(String),
    Nil,
    Vector(Vec<Expr>),
    GrowableVector(Vec<Expr>),
    StructLiteral(Vec<Expr>),
    Dictionary(Vec<Expr>),
    Tuple(Vec<Expr>),
    Name(String),
    Keyword(String),
    Call(Box<Expr>, Vec<Expr>),
    UnsafeCall(Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Do(Vec<Expr>),
    Fn(Rc<FnExpr>),
    /// `def` (`mutable: false`) or `var` (`mutable: true`).
    Def {
        binder: Binder,
        value: Box<Expr>,
        mutable: bool,
        storage: Storage,
    },
    Set(Binder, Box<Expr>),
    /// `(replace! place value)`: puts `value` in and gives the old value.
    Replace(Binder, Box<Expr>),
    /// `(replace! place key value)`: the same for the part of the value at
    /// `place` that `key` names, a field or an index.
    ReplacePart(Box<Expr>, Box<Expr>, Box<Expr>),
    Loop(Vec<Expr>),
    Break,
    Continue,
    Return(Box<Expr>),
    /// `(try x)`: what an `Ok` or `Some` holds, or return the rest.
    Try(Box<Expr>),
    /// `(yield)`: pause the dread running this.
    Yield,
    Match(Box<Expr>, Vec<Arm>),
    /// `select`: the cases, and the result when none is ready, `_`.
    Select(Vec<SelectCase>, Option<Box<Expr>>),
    Contract(Box<ContractExpr>),
    Trait(TraitExpr),
    Impl(ImplExpr),
    Import(ImportExpr),
}

impl Expr {
    /// Whether a `break` in this expression leaves the loop around it: one
    /// that is not inside a loop of its own. A loop with none never ends
    pub fn breaks_out(&self) -> bool {
        let any = |exprs: &[Expr]| exprs.iter().any(Expr::breaks_out);
        match &self.kind {
            ExprKind::Break => true,
            ExprKind::Loop(_) => false,
            ExprKind::Vector(items)
            | ExprKind::GrowableVector(items)
            | ExprKind::StructLiteral(items)
            | ExprKind::Dictionary(items)
            | ExprKind::Tuple(items)
            | ExprKind::Do(items) => any(items),
            ExprKind::Call(head, args) => head.breaks_out() || any(args),
            ExprKind::UnsafeCall(call) => call.breaks_out(),
            ExprKind::If(cond, then, other) => {
                cond.breaks_out() || then.breaks_out() || other.breaks_out()
            }
            ExprKind::Def { value, .. } | ExprKind::Set(_, value) | ExprKind::Replace(_, value) => {
                value.breaks_out()
            }
            ExprKind::ReplacePart(_, key, value) => key.breaks_out() || value.breaks_out(),
            ExprKind::Match(value, arms) => {
                value.breaks_out() || arms.iter().any(|arm| arm.result.breaks_out())
            }
            ExprKind::Select(cases, default) => {
                cases.iter().any(|case| case.result.breaks_out())
                    || default.as_deref().is_some_and(Expr::breaks_out)
            }
            _ => false,
        }
    }

    /// Whether running it may leave the code around it before it ends, by
    /// `break`, `continue`, `return` or `try`. Errs on the side of yes.
    pub fn may_leave(&self) -> bool {
        let any = |exprs: &[Expr]| exprs.iter().any(Expr::may_leave);
        match &self.kind {
            ExprKind::Break | ExprKind::Continue | ExprKind::Return(_) | ExprKind::Try(_) => true,
            ExprKind::Vector(items)
            | ExprKind::GrowableVector(items)
            | ExprKind::StructLiteral(items)
            | ExprKind::Dictionary(items)
            | ExprKind::Tuple(items)
            | ExprKind::Do(items)
            | ExprKind::Loop(items) => any(items),
            ExprKind::Call(head, args) => head.may_leave() || any(args),
            ExprKind::UnsafeCall(call) => call.may_leave(),
            ExprKind::If(cond, then, other) => {
                cond.may_leave() || then.may_leave() || other.may_leave()
            }
            ExprKind::Def { value, .. } | ExprKind::Set(_, value) | ExprKind::Replace(_, value) => {
                value.may_leave()
            }
            ExprKind::ReplacePart(_, key, value) => key.may_leave() || value.may_leave(),
            ExprKind::Match(value, arms) => {
                value.may_leave() || arms.iter().any(|arm| arm.result.may_leave())
            }
            ExprKind::Select(cases, default) => {
                cases.iter().any(|case| case.result.may_leave())
                    || default.as_deref().is_some_and(Expr::may_leave)
            }
            _ => false,
        }
    }
}
