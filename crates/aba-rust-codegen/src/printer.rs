//! Aba's types written as Rust types.

use aba_core::types::{FnType, Generic, Mode, Param, ParamUse, STATIC, Type};

use crate::names;
use crate::shape;

/// How a borrow with no source name is written where the type is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unnamed {
    /// Left out: Rust's rules for a signature fill it in.
    Elided,
    /// Written as the one lifetime every unnamed borrow of a signature
    /// shares, [`SHARED`].
    Shared,
    /// Every lifetime is left for rustc, a named one too: the type is inside a
    /// function's body, where a contract's source names mean nothing.
    Erased,
    /// A function's result: a borrow is left for Rust's rule, and a fn
    /// borrows nothing, as Rust reads a `Box<dyn Fn()>` given back.
    Result,
    /// A field of a struct or a case of a variant, which lives as long as
    /// the program may: `'static`.
    Static,
    /// Inside the type of a closure's parameter: a type that holds a borrow is
    /// left for rustc, as `_`. A borrow written there would be new for each
    /// call, and the closure could put nothing it captured into what it is lent.
    Hole,
}

/// The lifetime every unnamed borrow of a signature has, when its result
/// holds one: the result may then borrow from any of the parameters.
pub const SHARED: &str = "'elided";

/// Whether a value of the type holds a borrow with no source name.
pub fn has_unnamed_borrow(value_type: &Type) -> bool {
    match value_type {
        Type::Ref { source: None, .. } => true,
        Type::Ref { inner, .. } => has_unnamed_borrow(inner),
        Type::Array(item, _) | Type::Vector(item) | Type::Option(item) | Type::Items(item) => {
            has_unnamed_borrow(item)
        }
        Type::Dict(ok, err) | Type::Result(ok, err) => {
            has_unnamed_borrow(ok) || has_unnamed_borrow(err)
        }
        _ => false,
    }
}

fn lifetime_text(source: Option<&String>, unnamed: Unnamed) -> String {
    match (source, unnamed) {
        (_, Unnamed::Erased) => String::new(),
        (Some(source), _) => format!("{} ", names::lifetime(source)),
        (None, Unnamed::Shared) => format!("{SHARED} "),
        (None, Unnamed::Static) => "'static ".to_string(),
        (None, Unnamed::Elided | Unnamed::Result | Unnamed::Hole) => String::new(),
    }
}

fn arguments_text(
    sources: &[String],
    generic: &Generic,
    unnamed: Unnamed,
    shared_params: &[&str],
) -> String {
    let mut parts: Vec<String> = sources
        .iter()
        .map(|source| match unnamed {
            Unnamed::Erased => "'_".to_string(),
            _ => names::lifetime(source),
        })
        .collect();
    match &generic.of {
        Some((_, given)) => {
            for (index, argument) in given.iter().enumerate() {
                let usage = generic.param_use(index);
                if usage != ParamUse::Shared {
                    parts.push(type_text_in(argument, unnamed, shared_params));
                }
                if usage != ParamUse::Value {
                    parts.push(shared_pointee(argument, unnamed, shared_params));
                }
            }
        }
        None => parts.extend(generic.params.iter().map(|param| names::ident(&param.name))),
    }
    match parts.is_empty() {
        true => String::new(),
        false => format!("<{}>", parts.join(", ")),
    }
}

/// The Rust type a value of `value_type` has.
pub fn type_text(value_type: &Type, unnamed: Unnamed) -> String {
    type_text_in(value_type, unnamed, &[])
}

pub(crate) fn view_parameter(name: &str) -> String {
    // Aba's type parameter names start with a capital letter.
    format!("aba_view_{}", names::ident(name))
}

fn shared_pointee(value_type: &Type, unnamed: Unnamed, shared_params: &[&str]) -> String {
    match value_type {
        Type::Str => "str".to_string(),
        Type::Param(param) if shared_params.contains(&param.name.as_str()) => {
            view_parameter(&param.name)
        }
        _ => type_text_in(value_type, unnamed, shared_params),
    }
}

pub(crate) fn type_text_in(value_type: &Type, unnamed: Unnamed, shared_params: &[&str]) -> String {
    let value_type = shape::normal(value_type);
    // What holds a borrow is left for rustc, and what holds that, as a
    // vector does, is still written: `Vec<_>`.
    let is_holder = matches!(
        value_type,
        Type::Array(..) | Type::Vector(_) | Type::Option(_) | Type::Result(..) | Type::Dict(..)
    );
    if unnamed == Unnamed::Hole && has_borrow(&value_type) && !is_holder {
        return "_".to_string();
    }
    let inside = |inner: &Type| type_text_in(inner, unnamed, shared_params);
    match &value_type {
        Type::I8
        | Type::I16
        | Type::I32
        | Type::I64
        | Type::I128
        | Type::Isize
        | Type::U8
        | Type::U16
        | Type::U32
        | Type::U64
        | Type::U128
        | Type::Usize
        | Type::F32
        | Type::F64 => value_type.to_string(),
        Type::Char => "char".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Nil => "()".to_string(),
        Type::Str | Type::String => "String".to_string(),
        Type::Bytes => "rt::Bytes".to_string(),
        Type::Ptr => "rt::Ptr".to_string(),
        Type::Never => "!".to_string(),
        Type::Tuple(items) => tuple_text(items.iter().map(inside)),
        Type::Array(item, length) => format!("[{}; {length}]", inside(item)),
        Type::Vector(item) => format!("Vec<{}>", inside(item)),
        Type::Option(item) => format!("Option<{}>", inside(item)),
        Type::Dict(key, value) => format!("rt::Dict<{}, {}>", inside(key), inside(value)),
        Type::Result(ok, err) => format!("Result<{}, {}>", inside(ok), inside(err)),
        Type::Dread(item) => format!("rt::Dread<{}>", inside(item)),
        Type::Chan(item) => format!("rt::Chan<{}>", inside(item)),
        // An iterator a struct or a case holds is boxed, as a field's type
        // must be named. Anywhere else it is the iterator itself.
        Type::Items(item) if unnamed == Unnamed::Static => {
            format!("rt::Items<'static, {}>", inside(item))
        }
        Type::Items(item) => format!("impl Iterator<Item = {}>", inside(item)),
        Type::Struct(definition) => {
            let arguments = arguments_text(
                &definition.sources,
                &definition.generic,
                unnamed,
                shared_params,
            );
            format!("{}{arguments}", names::struct_path(definition))
        }
        Type::Variant(definition) => {
            let arguments = arguments_text(
                &definition.sources,
                &definition.generic,
                unnamed,
                shared_params,
            );
            format!("{}{arguments}", names::ident(definition.family()))
        }
        Type::Enum(definition) => names::ident(&definition.name),
        Type::Handle(definition) => names::ident(&definition.name),
        Type::Function(function) => function_text(function, unnamed),
        Type::Param(param) => names::ident(&param.name),
        Type::Ref {
            mutable,
            source,
            inner,
        } => {
            let lifetime = lifetime_text(source.as_ref(), unnamed);
            let word = if *mutable { "mut " } else { "" };
            let pointee = if *mutable {
                inside(inner)
            } else {
                shared_pointee(inner, unnamed, shared_params)
            };
            format!("&{lifetime}{word}{pointee}")
        }
    }
}

pub(crate) fn tuple_text(items: impl Iterator<Item = String>) -> String {
    let parts: Vec<String> = items.collect();
    let comma = if parts.len() == 1 { "," } else { "" };
    format!("({}{comma})", parts.join(", "))
}

fn has_borrow(value_type: &Type) -> bool {
    match value_type {
        Type::Ref { .. } => true,
        Type::Tuple(items) => items.iter().any(has_borrow),
        Type::Struct(definition) => !definition.sources.is_empty(),
        Type::Variant(definition) => !definition.sources.is_empty(),
        Type::Array(item, _) | Type::Vector(item) | Type::Option(item) | Type::Items(item) => {
            has_borrow(item)
        }
        Type::Dict(ok, err) | Type::Result(ok, err) => has_borrow(ok) || has_borrow(err),
        _ => false,
    }
}

/// Whether a parameter is passed as a borrow, or holds one: a lifetime
/// Rust's own rule could give an unnamed borrow in the result.
fn takes_borrow(parameter: &Param) -> bool {
    let value_type = shape::normal(&parameter.ty);
    let by_borrow = match parameter.mode {
        Mode::Mut => true,
        Mode::Read => !shape::is_plain_copy(&value_type),
        Mode::Own => false,
    };
    by_borrow || has_borrow(&value_type)
}

/// A fn type as a `dyn` trait: `dyn Fn(i64) -> bool`, or `dyn FnMut` when a
/// call changes what the fn owns. A result that borrows what the fn captured
/// is `_` inside a body, and the shared lifetime in a signature.
pub fn dyn_text(function: &FnType, unnamed: Unnamed) -> String {
    let inner = match unnamed {
        Unnamed::Erased | Unnamed::Hole => Unnamed::Erased,
        Unnamed::Static => Unnamed::Static,
        _ => Unnamed::Elided,
    };
    let parameters: Vec<String> = function
        .params
        .iter()
        .map(|parameter| parameter_text(parameter, inner))
        .collect();
    let from_captured = !function.params.iter().any(takes_borrow);
    let result = match (&function.ret, unnamed) {
        (Type::Nil, _) => String::new(),
        (result, Unnamed::Erased | Unnamed::Hole) if has_borrow(&shape::normal(result)) => {
            " -> _".to_string()
        }
        (result, Unnamed::Erased | Unnamed::Hole) => {
            format!(" -> {}", type_text(result, Unnamed::Erased))
        }
        (result, Unnamed::Static) => format!(" -> {}", type_text(result, Unnamed::Static)),
        (result, _) if from_captured && has_unnamed_borrow(&shape::normal(result)) => {
            format!(" -> {}", type_text(result, Unnamed::Shared))
        }
        (result, _) => format!(" -> {}", type_text(result, Unnamed::Elided)),
    };
    // Every value Aba has can go to another thread, and a fn is one: a
    // woven fn runs on a thread of its own, one at a time.
    let kind = match (function.once, function.changes) {
        (true, _) => "FnOnce",
        (false, true) => "FnMut",
        (false, false) => "Fn",
    };
    format!(
        "dyn {kind}({}){result} + Send + Sync",
        parameters.join(", ")
    )
}

/// A fn type as a value of its own: a boxed `dyn Fn`, bound by what the
/// fn borrows.
pub fn function_text(function: &FnType, unnamed: Unnamed) -> String {
    let dyn_fn = dyn_text(function, unnamed);
    match (&function.source, unnamed) {
        (_, Unnamed::Erased) | (None, Unnamed::Elided) => {
            format!("Box<{dyn_fn} + '_>")
        }
        (Some(source), _) => format!("Box<{dyn_fn} + {}>", names::lifetime(source)),
        (_, Unnamed::Hole) => format!("Box<{dyn_fn} + '_>"),
        (None, Unnamed::Shared) => format!("Box<{dyn_fn} + {SHARED}>"),
        (None, Unnamed::Result | Unnamed::Static) => format!("Box<{dyn_fn}>"),
    }
}

/// Whether a signature with this parameter or result type must declare the
/// shared lifetime: it holds an unnamed borrow Rust's own rule gives none.
pub fn needs_shared(value_type: &Type) -> bool {
    match shape::normal(value_type) {
        Type::Function(function) => {
            let from_captured = !function.params.iter().any(takes_borrow);
            from_captured && has_unnamed_borrow(&shape::normal(&function.ret))
        }
        Type::Ref { inner, .. } => needs_shared(&inner),
        Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => needs_shared(&item),
        Type::Dict(ok, err) | Type::Result(ok, err) => needs_shared(&ok) || needs_shared(&err),
        _ => false,
    }
}

/// Binds the lifetimes named by a function's parameters and result.
pub(crate) fn signature_lifetimes(function: &FnType) -> (String, Unnamed, Unnamed) {
    let mut sources: Vec<String> = Vec::new();
    for parameter in &function.params {
        if let Some(source) = &parameter.source
            && !sources.contains(source)
        {
            sources.push(source.clone());
        }
        sources_in(&parameter.ty, &mut sources);
    }
    sources_in(&function.ret, &mut sources);
    let mut lifetimes: Vec<String> = sources
        .iter()
        .map(|source| names::lifetime(source))
        .collect();
    // A result that holds a borrow with no source name may borrow from
    // any parameter: every unnamed borrow of the signature is one
    // lifetime. With one parameter that is what Rust's own rule says.
    let shares = has_unnamed_borrow(&shape::normal(&function.ret))
        || needs_shared(&function.ret)
        || function
            .params
            .iter()
            .any(|parameter| needs_shared(&parameter.ty));
    let unnamed = match shares {
        true => {
            lifetimes.push(SHARED.to_string());
            Unnamed::Shared
        }
        false => Unnamed::Elided,
    };
    let unnamed_result = match shares {
        true => Unnamed::Shared,
        false => Unnamed::Result,
    };
    let generics = match lifetimes.is_empty() {
        true => String::new(),
        false => format!("<{}>", lifetimes.join(", ")),
    };
    (generics, unnamed, unnamed_result)
}

/// The Rust type a parameter has: a borrow when only read, `&mut` when lent
/// to change, the value when taken with `own` or `Copy`. A fn that is read or
/// lent is a `&dyn Fn`, which a closure and a boxed fn both go where.
pub fn parameter_text(parameter: &Param, unnamed: Unnamed) -> String {
    let value_type = shape::normal(&parameter.ty);
    let lifetime = lifetime_text(parameter.source.as_ref(), unnamed);
    if let Type::Struct(definition) = &value_type
        && definition.is_field_requirement()
    {
        let name = names::struct_path(definition);
        let word = if parameter.mode == Mode::Mut {
            "mut "
        } else {
            ""
        };
        let parts = definition
            .generic
            .given()
            .map(|field| format!("&{lifetime}{word}{}", type_text(field, unnamed)))
            .collect::<Vec<_>>();
        return if parts.is_empty() {
            name
        } else {
            format!("{name}<{}>", parts.join(", "))
        };
    }
    let is_borrow = matches!(value_type, Type::Ref { .. });
    // A closure's parameter that is a borrow: the borrow is written, and
    // what it points at is left for rustc when that holds a borrow too.
    if let (Unnamed::Hole, Type::Ref { mutable, inner, .. }) = (unnamed, &value_type) {
        let word = if *mutable { "mut " } else { "" };
        if !mutable && **inner == Type::Str {
            return "&str".to_string();
        }
        return format!("&{word}{}", type_text(inner, Unnamed::Hole));
    }
    // A fn called at most once is given, not lent: a call takes it.
    if matches!(&value_type, Type::Function(function) if function.once) {
        return type_text(&value_type, unnamed);
    }
    if let (Type::Function(function), Mode::Read | Mode::Mut) = (&value_type, parameter.mode) {
        let word = if parameter.mode == Mode::Mut {
            "mut "
        } else {
            ""
        };
        return format!("&{lifetime}{word}({})", dyn_text(function, unnamed));
    }
    match parameter.mode {
        Mode::Read if value_type == Type::Str => format!("&{lifetime}str"),
        Mode::Mut if !matches!(value_type, Type::Ref { mutable: true, .. }) => {
            format!("&{lifetime}mut {}", type_text(&value_type, unnamed))
        }
        Mode::Read if !shape::is_plain_copy(&value_type) && !is_borrow => {
            format!("&{lifetime}{}", type_text(&value_type, unnamed))
        }
        _ => type_text(&value_type, unnamed),
    }
}

/// Adds to `found` each source name `value_type` is written with, once, in
/// the order met: the lifetimes a signature that names the type must declare.
pub fn sources_in(value_type: &Type, found: &mut Vec<String>) {
    match value_type {
        Type::Ref { source, inner, .. } => {
            if let Some(source) = source {
                add_source(source, found);
            }
            sources_in(inner, found);
        }
        Type::Struct(definition) => {
            for source in &definition.sources {
                add_source(source, found);
            }
            sources_in_given(&definition.generic, found);
        }
        Type::Variant(definition) => {
            for source in &definition.sources {
                add_source(source, found);
            }
            sources_in_given(&definition.generic, found);
        }
        Type::Function(function) => {
            if let Some(source) = &function.source {
                add_source(source, found);
            }
            for parameter in &function.params {
                if let Some(source) = &parameter.source {
                    add_source(source, found);
                }
                sources_in(&parameter.ty, found);
            }
            sources_in(&function.ret, found);
        }
        Type::Tuple(items) => {
            for item in items {
                sources_in(item, found);
            }
        }
        Type::Array(item, _)
        | Type::Vector(item)
        | Type::Option(item)
        | Type::Items(item)
        | Type::Dread(item)
        | Type::Chan(item) => sources_in(item, found),
        Type::Dict(ok, err) | Type::Result(ok, err) => {
            sources_in(ok, found);
            sources_in(err, found);
        }
        _ => {}
    }
}

/// `static` is Rust's own lifetime, which no signature declares.
fn add_source(name: &str, found: &mut Vec<String>) {
    if name != STATIC && !found.iter().any(|known| known == name) {
        found.push(name.to_string());
    }
}

fn sources_in_given(generic: &Generic, found: &mut Vec<String>) {
    if let Some((_, given)) = &generic.of {
        for argument in given {
            sources_in(argument, found);
        }
    }
}
