//! A piece of Rust code being written: its text, and what it is.

use aba_core::trees::resolved::Slot;
use aba_core::types::{Mode, Param, Type};

use crate::shape;

/// What a piece of Rust code is, beside its text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A value of its own, as a call gives. It may be moved.
    Value,
    /// A place a value lives at, as a local or a field is. It is read
    /// where it is, and moved only by code that says so.
    Place,
    Borrow,
    /// A name that holds a `&mut T`. It is borrowed again where it is used.
    BorrowMut,
    /// A `&mut T` of its own, as a call gives. It is moved where it is used.
    BorrowMutGiven,
}

/// Rust code for a node.
#[derive(Clone, Debug)]
pub struct Code {
    pub text: String,
    pub kind: Kind,
    /// The type of the value the code is, or points at.
    pub value_type: Type,
    /// Whether the code is a Rust closure itself, not a boxed fn. A closure's
    /// borrows end at its last use, a box's only when it is dropped.
    pub is_closure: bool,
}

impl Code {
    /// Code that gives a value of its own.
    pub fn value(text: String, value_type: &Type) -> Code {
        Code {
            text,
            kind: Kind::Value,
            value_type: shape::normal(value_type),
            is_closure: false,
        }
    }

    /// Code of the declared type `declared`, which gives a value of its
    /// own: a call's result, or what a block gives.
    pub fn given(text: String, declared: &Type) -> Code {
        match shape::normal(declared) {
            Type::Ref {
                mutable: false,
                inner,
                ..
            } => Code {
                text,
                kind: Kind::Borrow,
                value_type: *inner,
                is_closure: false,
            },
            Type::Ref {
                mutable: true,
                inner,
                ..
            } => Code {
                text,
                kind: Kind::BorrowMutGiven,
                value_type: *inner,
                is_closure: false,
            },
            other => Code {
                text,
                kind: Kind::Value,
                value_type: other,
                is_closure: false,
            },
        }
    }

    /// The code as a place: what a borrow points at, or the value itself.
    pub fn to_place(&self) -> String {
        match self.kind {
            Kind::Value | Kind::Place => self.text.clone(),
            Kind::Borrow | Kind::BorrowMut | Kind::BorrowMutGiven => format!("(*{})", self.text),
        }
    }

    /// The code as a `&T`.
    pub fn to_borrow(&self) -> String {
        match self.kind {
            Kind::Borrow => self.text.clone(),
            Kind::BorrowMut | Kind::BorrowMutGiven => format!("&*{}", self.text),
            Kind::Value | Kind::Place => format!("&{}", self.text),
        }
    }

    /// The code as a Rust text slice, borrowing an owned string if needed.
    pub fn to_text_view(&self) -> String {
        format!("({} as &str)", self.to_borrow())
    }

    /// The code as a `&mut T`. A `&T` is written as if it could be borrowed to
    /// change, which rustc refuses: the checker asked for that change.
    pub fn to_changing_borrow(&self) -> String {
        match self.kind {
            Kind::BorrowMutGiven => self.text.clone(),
            Kind::BorrowMut | Kind::Borrow => format!("&mut *{}", self.text),
            Kind::Value | Kind::Place => format!("&mut {}", self.text),
        }
    }
}

/// The form a piece of code is asked for in.
#[derive(Clone, Debug)]
pub enum Want {
    /// For what it does. Its value is thrown away.
    Statement,
    Value(Type),
    Borrow,
    /// A `&T`, where the `T` is known: what does not have that shape is
    /// made into it first.
    BorrowOf(Type),
    BorrowMut,
    /// A value to be read through, in the runtime's `Lent`: each end of a form
    /// that chooses lends a name or gives a value made there.
    Lent {
        /// The names the form makes itself that hold their value, as an
        /// arm's pattern does. Each ends with its end, so it is given.
        given: Vec<Slot>,
        text: bool,
    },
}

impl Want {
    /// The form a value of the declared type `declared` is kept in.
    pub fn of_declared(declared: &Type) -> Want {
        match shape::normal(declared) {
            Type::Ref {
                mutable: false,
                inner,
                ..
            } if *inner == Type::Str => Want::BorrowOf(Type::Str),
            Type::Ref { mutable: false, .. } => Want::Borrow,
            Type::Ref { mutable: true, .. } => Want::BorrowMut,
            other => Want::Value(other),
        }
    }

    /// The form an argument is passed in.
    pub fn of_parameter(parameter: &Param) -> Want {
        let value_type = shape::normal(&parameter.ty);
        let is_borrow = matches!(value_type, Type::Ref { .. });
        // A fn called at most once is given, not lent: a call takes it.
        if matches!(&value_type, Type::Function(function) if function.once) {
            return Want::Value(value_type);
        }
        match parameter.mode {
            Mode::Mut => Want::BorrowMut,
            Mode::Read if !shape::is_plain_copy(&value_type) && !is_borrow => {
                Want::BorrowOf(value_type)
            }
            _ => Want::of_declared(&value_type),
        }
    }
}

/// How a local is held in Rust.
#[derive(Clone, Debug)]
pub struct Var {
    pub text: String,
    pub kind: Kind,
    /// The type of the value it is, or points at.
    pub value_type: Type,
    /// Whether it holds a Rust closure itself, and not a boxed fn.
    pub is_closure: bool,
}

impl Var {
    /// A local declared with the Aba type `declared`.
    pub fn declared(text: String, declared: &Type) -> Var {
        match shape::normal(declared) {
            Type::Ref {
                mutable: false,
                inner,
                ..
            } => Var {
                text,
                kind: Kind::Borrow,
                value_type: *inner,
                is_closure: false,
            },
            Type::Ref {
                mutable: true,
                inner,
                ..
            } => Var {
                text,
                kind: Kind::BorrowMut,
                value_type: *inner,
                is_closure: false,
            },
            other => Var {
                text,
                kind: Kind::Place,
                value_type: other,
                is_closure: false,
            },
        }
    }

    /// The form a value put in the local is asked for in.
    pub fn want(&self) -> Want {
        match self.kind {
            Kind::Borrow if self.value_type == Type::Str => Want::BorrowOf(Type::Str),
            Kind::Borrow => Want::Borrow,
            Kind::BorrowMut | Kind::BorrowMutGiven => Want::BorrowMut,
            Kind::Value | Kind::Place => Want::Value(self.value_type.clone()),
        }
    }

    /// The local where it is, as code.
    pub fn to_code(&self) -> Code {
        Code {
            text: self.text.clone(),
            kind: self.kind,
            value_type: self.value_type.clone(),
            is_closure: self.is_closure,
        }
    }
}
