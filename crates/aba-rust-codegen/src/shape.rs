//! The shape a value of an Aba type has in Rust: where it is a borrow and
//! where it is the value itself.

use aba_core::types::Type;

/// Whether a value of the type is copied where it is used, and is no
/// borrow: a number, a bool, a `Copy` struct.
pub fn is_plain_copy(value_type: &Type) -> bool {
    value_type.is_copy() && !matches!(value_type, Type::Ref { .. })
}

/// The type as Rust holds it: a read-only borrow of a read-only borrow is
/// the inner one, at every depth, as Aba reads through both.
pub fn normal(value_type: &Type) -> Type {
    let inside = |inner: &Type| Box::new(normal(inner));
    match value_type {
        Type::Ref {
            mutable: false,
            inner,
            ..
        } if matches!(inner.as_ref(), Type::Ref { mutable: false, .. }) => normal(inner),
        Type::Ref {
            mutable,
            source,
            inner,
        } => Type::Ref {
            mutable: *mutable,
            source: source.clone(),
            inner: inside(inner),
        },
        Type::Tuple(items) => Type::Tuple(items.iter().map(normal).collect()),
        Type::Option(item) => Type::Option(inside(item)),
        Type::Vector(item) => Type::Vector(inside(item)),
        Type::Dict(key, value) => Type::Dict(inside(key), inside(value)),
        Type::Array(item, length) => Type::Array(inside(item), *length),
        Type::Result(ok, err) => Type::Result(inside(ok), inside(err)),
        Type::Items(item) => Type::Items(inside(item)),
        other => other.clone(),
    }
}

/// Whether two types are one type to a value: the same but for the source
/// names of their borrows.
pub fn is_alike(left: &Type, right: &Type) -> bool {
    normal(left).same_but_sources(&normal(right))
}

/// A read-only borrow of `inner`, with no source name.
pub fn borrow_of(inner: Type) -> Type {
    Type::Ref {
        mutable: false,
        source: None,
        inner: Box::new(inner),
    }
}

/// A borrow to change of `inner`, with no source name.
pub fn borrow_mut_of(inner: Type) -> Type {
    Type::Ref {
        mutable: true,
        source: None,
        inner: Box::new(inner),
    }
}
