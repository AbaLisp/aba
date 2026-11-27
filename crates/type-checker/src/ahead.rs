//! A name made with nothing saying what it holds, `(var out [])`, is typed
//! by a later use in its block, as Rust types `let mut out = Vec::new();`.
//! The rest of the block is read ahead once, and only the type is kept.

use std::rc::Rc;

use aba_core::trees::ast::{Expr, ExprKind, Storage};
use aba_core::types::{Bound, Type, TypeParam};

use crate::checker::Checker;
use crate::generics::Bindings;
use crate::scope::{Scope, Use};

/// What an open part of a type is named. No written type has a space in
/// it, and a type a generic call is still working out starts with `?`.
const OPEN: &str = " later";

/// What the name of an open part a whole number stands for ends with: it
/// can only be an integer type, as Rust's `{integer}`.
const INTEGER: &str = " integer";

/// What the name of an open part a number with a point stands for ends
/// with: it can only be `f32` or `f64`, as Rust's `{float}`.
const FLOAT: &str = " float";

fn number_written(value: &Expr, default_integer: &Type) -> Option<Type> {
    match value.kind {
        ExprKind::Int(_) => Some(default_integer.clone()),
        ExprKind::Float(_) => Some(Type::F64),
        _ => None,
    }
}

/// The number type of a value written with numbers alone, `0` or `[1 2 3]`,
/// and whether it is a vector of them.
fn numbers_written(value: &Expr, default_integer: &Type) -> Option<(Type, bool)> {
    if let Some(number) = number_written(value, default_integer) {
        return Some((number, false));
    }
    let (ExprKind::Vector(items) | ExprKind::GrowableVector(items)) = &value.kind else {
        return None;
    };
    let first = number_written(items.first()?, default_integer)?;
    let same = items
        .iter()
        .all(|item| number_written(item, default_integer) == Some(first.clone()));
    same.then_some((first, true))
}

/// Whether an unfinished `def` or `var` holds numbers written with no type,
/// whose type a later use says.
pub(super) fn holds_number_written(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Def { binder, value, storage, .. }
        if binder.ty.is_none()
            && *storage == Storage::default()
            && numbers_written(value, &Type::I32).is_some())
}

/// How many times an open part may stand for a type that holds another
/// open part, before filling them in stops.
const DEEPEST_FILL: usize = 8;

fn open_in(ty: &Type) -> bool {
    ty.any_param(&|param| param.name.starts_with(OPEN))
}

impl Checker {
    pub(super) fn reading_ahead(&self) -> bool {
        self.ahead.borrow().is_some()
    }

    pub(super) fn open_type(&self) -> Option<Type> {
        if !self.reading_ahead() {
            return None;
        }
        let number = self.next_open.get();
        self.next_open.set(number + 1);
        let param = TypeParam {
            name: format!("{OPEN}{number}"),
            bounds: Vec::new(),
        };
        Some(Type::Param(Rc::new(param)))
    }

    fn open_number(&self, fallback: &Type) -> Option<Type> {
        if !self.reading_ahead() {
            return None;
        }
        let number = self.next_open.get();
        self.next_open.set(number + 1);
        let kind = match fallback.is_float() {
            true => FLOAT,
            false => INTEGER,
        };
        let bounds = ["Copy", "Equal", "Comp", "Show"]
            .into_iter()
            .map(Bound::plain)
            .collect();
        let param = TypeParam {
            name: format!("{OPEN}{number}{kind}"),
            bounds,
        };
        let open = Type::Param(Rc::new(param));
        self.unless_said(&open, fallback);
        Some(open)
    }

    pub(super) fn open_number_for(&self, value: &Expr) -> Option<Type> {
        let (fallback, in_vector) = numbers_written(value, &self.default_integer)?;
        let open = self.open_number(&fallback)?;
        Some(match &value.kind {
            ExprKind::Vector(items) if self.v1_at(value.span) => {
                Type::Array(Box::new(open), items.len())
            }
            _ if in_vector => Type::Vector(Box::new(open)),
            _ => open,
        })
    }

    /// Whether `ty` is itself an open part, with nothing around it.
    pub(super) fn is_open(&self, ty: &Type) -> bool {
        matches!(ty, Type::Param(param) if param.name.starts_with(OPEN))
    }

    /// `ty` with each open part that a use has settled filled in.
    pub(super) fn filled(&self, ty: &Type) -> Type {
        let ahead = self.ahead.borrow();
        let Some(bound) = ahead.as_ref() else {
            return ty.clone();
        };
        let mut ty = ty.clone();
        for _ in 0..DEEPEST_FILL {
            if !open_in(&ty) {
                break;
            }
            let next = self.subst(&ty, bound);
            if next == ty {
                break;
            }
            ty = next;
        }
        ty
    }

    /// While reading ahead: each name's type says all that the uses so
    /// far have settled, so the next form reads it so.
    pub(super) fn settle_names(&self, scope: &mut Scope) {
        if !self.reading_ahead() {
            return;
        }
        for local in &mut scope.locals {
            if open_in(&local.ty) {
                local.ty = self.filled(&local.ty);
            }
        }
    }

    /// Notes that the open part `open` is `ty` unless a use says more.
    pub(super) fn unless_said(&self, open: &Type, ty: &Type) {
        let Type::Param(param) = open else {
            return;
        };
        let mut noted = self.unless_said.borrow_mut();
        if !noted.iter().any(|(name, _)| *name == param.name) {
            noted.push((param.name.clone(), ty.clone()));
        }
    }

    /// Whether a `found` type goes where `wanted` is asked for. While
    /// reading ahead, an open part of either is settled by the other.
    pub(super) fn settles(&self, found: &Type, wanted: &Type) -> bool {
        found.fits(wanted) || self.learns(found, wanted)
    }

    /// While reading ahead: settles the open parts of one type by the
    /// other. False when they cannot be the same type.
    pub(super) fn learns(&self, found: &Type, wanted: &Type) -> bool {
        if !self.reading_ahead() {
            return false;
        }
        let (found, wanted) = (self.filled(found), self.filled(wanted));
        if !open_in(&found) && !open_in(&wanted) {
            return found.fits(&wanted);
        }
        // an open part standing alone is the other type
        for (open, other) in [(&wanted, &found), (&found, &wanted)] {
            let Type::Param(param) = open else {
                continue;
            };
            if !self.is_open(open) {
                continue;
            }
            // a form that never finishes says nothing of the type, and
            // a part cannot be a type that holds it
            if open == other || *other == Type::Never {
                return true;
            }
            // a number written with no type is only ever a number of its
            // kind: an integer, or a float
            let is_number_part = |name: &str| name.ends_with(INTEGER) || name.ends_with(FLOAT);
            let fits_kind = match other {
                Type::Param(theirs) if self.is_open(other) => {
                    match (is_number_part(&param.name), is_number_part(&theirs.name)) {
                        (true, true) => {
                            param.name.ends_with(INTEGER) == theirs.name.ends_with(INTEGER)
                        }
                        // the part that says nothing is the number part,
                        // which the next turn of the loop settles
                        (true, false) => continue,
                        _ => true,
                    }
                }
                _ if param.name.ends_with(INTEGER) => other.is_integer(),
                _ if param.name.ends_with(FLOAT) => other.is_float(),
                _ => true,
            };
            if !fits_kind {
                return false;
            }
            if crate::generics::mentions(other, &param.name) {
                return false;
            }
            if let Some(bound) = self.ahead.borrow_mut().as_mut() {
                bound.push((param.name.clone(), other.clone()));
            }
            return true;
        }
        // one inside a type is reached part by part. Each pair of parts
        // comes back here, and a pair that cannot be one type ends it
        if self.matching.replace(true) {
            return false;
        }
        let mut unused: Bindings = Vec::new();
        let same = self.unify(&wanted, &found, &mut unused);
        self.matching.set(false);
        same
    }

    /// The type of the name an unfinished `def` or `var` makes, worked out from
    /// `rest`, the forms after it in its block. `None` when nothing after it says.
    pub(super) fn typed_later(
        &self,
        expr: &Expr,
        rest: &[Expr],
        scope: &Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Option<Type> {
        let ExprKind::Def {
            binder,
            value,
            mutable,
            ..
        } = &expr.kind
        else {
            return None;
        };
        if binder.ty.is_some() || self.reading_ahead() {
            return None;
        }
        // what the reading ahead makes or notes is not kept
        let copies = self.pending.borrow().len();
        let late = self.late_text.borrow().len();
        let failed = self.failed_impl.take();
        let wanted = self.wanted_capture.take();
        let unknown = self.unknown.take();
        *self.ahead.borrow_mut() = Some(Vec::new());
        self.unless_said.borrow_mut().clear();
        let found = self.read_ahead(&binder.name, value, *mutable, rest, scope, expected, use_);
        *self.ahead.borrow_mut() = None;
        self.unless_said.borrow_mut().clear();
        *self.failed_impl.borrow_mut() = failed;
        *self.wanted_capture.borrow_mut() = wanted;
        *self.unknown.borrow_mut() = unknown;
        self.late_text.borrow_mut().truncate(late);
        let made = self.pending.borrow_mut().split_off(copies);
        let mut instances = self.fn_instances.borrow_mut();
        let mut made_from = self.copies.borrow_mut();
        for (id, _, _) in made {
            instances.remove(&id);
            made_from.remove(&id);
        }
        found
    }

    #[allow(clippy::too_many_arguments)]
    fn read_ahead(
        &self,
        name: &str,
        value: &Expr,
        mutable: bool,
        rest: &[Expr],
        scope: &Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Option<Type> {
        let mut probe = scope.clone();
        let ty = match self.open_number_for(value) {
            Some(open) => open,
            None => {
                let (ty, _) = self.check(value, &mut probe, None, Use::Move).ok()?;
                if !open_in(&ty) {
                    return None;
                }
                ty
            }
        };
        probe.bind(name, ty.clone(), mutable);
        // the name is what the block gives, and the block is asked for a
        // type: that says it before any use does, as a function's result
        // type says what Rust's `let mut out = Vec::new(); .. out` is
        if let (Some(last), Some(wanted)) = (rest.last(), expected)
            && matches!(&last.kind, ExprKind::Name(given) if given == name)
            && self.learns(&ty, wanted)
        {
            let now = self.filled(&ty);
            if !open_in(&now) {
                return Some(now);
            }
        }
        for (index, form) in rest.iter().enumerate() {
            // a form that cannot be checked yet says nothing: the next may
            let _ = match index + 1 == rest.len() {
                true => self.check(form, &mut probe, expected, use_),
                false => self.infer(form, &mut probe, None, Use::Read),
            };
            self.settle_names(&mut probe);
            let now = self.filled(&ty);
            if !open_in(&now) {
                return Some(now);
            }
        }
        // what only a number written with no type said is what that
        // number is by itself
        let noted = self.unless_said.take();
        if let Some(bound) = self.ahead.borrow_mut().as_mut() {
            for (name, said) in noted {
                if !bound.iter().any(|(known, _)| *known == name) {
                    bound.push((name, said));
                }
            }
        }
        let now = self.filled(&ty);
        (!open_in(&now)).then_some(now)
    }
}
