//! Checking expressions: values, calls, `if`, `do`, loops, `match`, `fn`,
//! structs and local bindings. Each check gives the type and the resolved
//! node together.

use std::rc::Rc;

use std::collections::HashSet;

use aba_core::types::{EnumDef, VariantDef};

use crate::checker::{Checker, count_error, mismatch, plural, typed, written};
use crate::names::Found;
use crate::refs::bad_borrow;
use crate::scope::{Returns, Scope, Use};
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::lower::top_level_only;
use aba_core::trees::ast::{
    Arm, Binder, Expr, ExprKind, FnExpr, Pattern, SelectCase, SelectOp, Storage,
};
use aba_core::trees::resolved::{
    Arg, Const, FnNode, Hook, Named, Node, NodeKind, Op, Pat, Place, SelectNode, Wrap,
};
use aba_core::trees::resolved::{RefStep, Slot};
use aba_core::types::{CType, FnType, Link, Mode, Param, StructDef, StructKind, Type};

type Checked = Result<(Type, Node), Diagnostic>;

#[derive(PartialEq)]
enum LiteralKey {
    Atom(Const),
    Sequence(Vec<LiteralKey>),
    Case(u32, Vec<LiteralKey>),
    Wrapped(std::mem::Discriminant<Wrap>, Box<LiteralKey>),
}

impl LiteralKey {
    // Only called when the key uses built-in equality. Expressions such as
    // calls and reads still have to be compared at run time.
    fn of(node: &Node) -> Option<Self> {
        let parts = |nodes: &[Node]| nodes.iter().map(Self::of).collect::<Option<Vec<_>>>();
        Some(match &node.kind {
            NodeKind::Const(Const::Variant(_, case)) => Self::Case(*case, Vec::new()),
            NodeKind::Const(value) => Self::Atom(value.clone()),
            NodeKind::MakeVector(nodes) => Self::Sequence(parts(nodes)?),
            NodeKind::MakeVariant(_, case, nodes) => Self::Case(*case, parts(nodes)?),
            NodeKind::MakeStruct(_, fields) => {
                let mut fields = fields.iter().collect::<Vec<_>>();
                fields.sort_unstable_by_key(|(index, _)| *index);
                Self::Sequence(
                    fields
                        .into_iter()
                        .map(|(_, node)| Self::of(node))
                        .collect::<Option<_>>()?,
                )
            }
            NodeKind::Wrap(wrap, inner) => {
                Self::Wrapped(std::mem::discriminant(wrap), Box::new(Self::of(inner)?))
            }
            NodeKind::Scoped { body, .. } => return Self::of(body),
            _ => return None,
        })
    }
}

fn unknown_item(span: Span, what: &str, help: &str) -> Diagnostic {
    Diagnostic::error(
        Code::UnknownItemType,
        format!("the type of {what} is unknown"),
    )
    .at(span)
    .label("nothing here says what it holds")
    .help(help.to_string())
}

fn nothing_says(error: &Diagnostic) -> bool {
    error.kind == aba_core::errors::diagnostic::Kind::Error(Code::UnknownItemType)
}

/// The error a fn or a `match` arm checks again for, borrowing the name to change.
fn asks_to_change(error: &Diagnostic) -> bool {
    matches!(
        error.kind,
        aba_core::errors::diagnostic::Kind::Error(Code::MutArgumentNotVar | Code::SetNotVar)
    )
}

fn out_of_range(span: Span, headline: &str, help: &str) -> Diagnostic {
    Diagnostic::error(Code::LiteralOutOfRange, headline.to_string())
        .at(span)
        .label("this number does not fit")
        .help(help.to_string())
}

fn integer_literal(n: i128, ty: &Type, span: Span) -> Checked {
    let Some((least, most)) = ty.integer_range() else {
        unreachable!("an integer type has a range");
    };
    let fits = n >= least && u128::try_from(n).map_or(true, |n| n <= most);
    if !fits {
        // an i32, a u8: the article goes by how the name is said
        let article = match ty.to_string().starts_with(['i', 'f']) {
            true => "an",
            false => "a",
        };
        let help = match ty.is_unsigned() && n < 0 {
            true => format!("{article} {ty} is 0 or more: use a signed type such as i64"),
            false => format!("{article} {ty} holds {least} to {most}: use a wider type"),
        };
        return Err(out_of_range(
            span,
            &format!("{n} does not fit in {ty}"),
            &help,
        ));
    }
    let value = if ty.is_unsigned() {
        Const::UInt(n as u128)
    } else {
        Const::Int(n)
    };
    Ok(typed(ty.clone(), NodeKind::Const(value)))
}

fn unsigned_literal(n: u128, ty: &Type, span: Span) -> Checked {
    if *ty != Type::U128 {
        return Err(out_of_range(
            span,
            &format!("{n} does not fit in {ty}"),
            "use a u128 for an integer this large",
        ));
    }
    Ok(typed(Type::U128, NodeKind::Const(Const::UInt(n))))
}

impl Checker {
    pub(super) fn check(
        &self,
        expr: &Expr,
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        // while a block is read ahead for a name's type, what is asked
        // for may be the part nothing said yet: the value says it
        let settled;
        let expected = match expected {
            Some(wanted) if self.reading_ahead() => {
                settled = self.filled(wanted);
                if self.is_open(&settled) {
                    let (ty, node) = self.infer(expr, scope, None, use_)?;
                    // a number written with no type says the least: a
                    // later use may say it is a u64, as in Rust
                    match expr.kind {
                        ExprKind::Int(_) => self.unless_said(&settled, &ty),
                        _ => drop(self.learns(&ty, &settled)),
                    }
                    return Ok((ty, node));
                }
                Some(&settled)
            }
            other => other,
        };
        // where a borrow that may change is asked for, a place is lent
        // to change, as Rust's `&mut count` and `&mut all[i]` are
        if let Some(Type::Ref { mutable: true, .. }) = expected {
            // what the borrow needs worked out first runs just before it
            let mark = scope.prelude.len();
            if let Some((ty, node)) = self.lent_to_change(expr, scope, expected)? {
                return Ok(Self::after_prelude(scope, mark, ty, node));
            }
        }
        // where a read-only borrow is asked for, a value is read where it
        // is and lent, as Rust's `&code` is: it is not given away
        let asked = match expected {
            Some(Type::Ref {
                mutable: false,
                inner,
                ..
            }) => Some(inner.as_ref()),
            _ => None,
        };
        if let Some(inner) = asked
            && let Some(lent) = self.item_lent(expr, Some(inner), scope)?
        {
            return Ok(lent);
        }
        // where a value of the items' own type is asked for: the item itself when it
        // is Copy, as Rust's `let x: i64 = v[i]`, or read where it is
        if let Some(wanted) = expected
            && (wanted.is_copy() || use_ == Use::Read)
            && !matches!(wanted, Type::Ref { .. })
            && let Some((lent, node)) = self.item_lent(expr, Some(wanted), scope)?
        {
            return Ok(strip(lent, node, expr.span));
        }
        let read = match asked {
            Some(_) => Use::Read,
            None => use_,
        };
        let (ty, node) = self.infer(expr, scope, expected, read)?;
        let (ty, node) = match expected {
            Some(expected) => self.passed(expected, ty, node, expr.span, read)?,
            None => (ty, node),
        };
        let (ty, node) = match asked {
            // a form that leaves, as `panic` does, gives no value to lend
            Some(inner)
                if !matches!(ty, Type::Ref { .. }) && ty != Type::Never && ty.fits(inner) =>
            {
                self.lent_here(ty, node, expr.span)?
            }
            _ => (ty, node),
        };
        if use_ == Use::Move {
            self.not_copied(&ty, &node, expr.span, scope)?;
        }
        if let Some(expected) = expected
            && !self.settles(&ty, expected)
        {
            return Err(mismatch(
                expr.span,
                "this has the wrong type",
                expected,
                &ty,
            ));
        }
        debug_assert_eq!(
            node.ty, ty,
            "a node carries the type it is handed back with"
        );
        Ok((ty, node))
    }

    /// A value as it goes where `expected` is asked for: a borrow reads as its value,
    /// and a `Ref<mut>` as a read-only one, as Rust's `&mut T` does for a `&T`.
    pub(super) fn passed(
        &self,
        expected: &Type,
        ty: Type,
        node: Node,
        span: Span,
        use_: Use,
    ) -> Checked {
        match expected {
            Type::Ref { mutable: false, .. } => Ok(shared(ty, node, span)),
            Type::Ref { .. } => Ok((ty, node)),
            _ => self.as_value(ty, node, span, use_),
        }
    }

    /// A value sent on a channel that carries `item`s: the channel takes
    /// it, as an `own` parameter does, so it is moved and never copied.
    pub(super) fn given_to_channel(&self, value: &Expr, item: &Type, scope: &mut Scope) -> Checked {
        let (found, node) = self.infer(value, scope, Some(item), Use::Move)?;
        let (found, node) = self.passed(item, found, node, value.span, Use::Move)?;
        self.not_copied(&found, &node, value.span, scope)?;
        Ok((found, node))
    }

    /// The two branches of an `if`. With no type asked for, each takes from the
    /// other what it cannot say itself, as `None` and `[]` cannot.
    #[allow(clippy::type_complexity)]
    fn check_branches(
        &self,
        then: &Expr,
        other: &Expr,
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Result<((Type, Node), (Type, Node)), Diagnostic> {
        let said = |ty: &Type| match (expected, ty) {
            (None, Type::Never) => None,
            (None, ty) => Some(ty.clone()),
            (Some(expected), _) => Some(expected.clone()),
        };
        let unknown = |error: &Diagnostic| {
            error.kind == aba_core::errors::diagnostic::Kind::Error(Code::UnknownItemType)
        };
        // an item by its index in the first branch, as Rust's `if c { nums[0] } else { 7 }`:
        // the second says whether the item or the `Option` that `get` gives is meant
        if expected.is_none()
            && crate::builtins::by_index(then)
            && !crate::builtins::by_index(other)
        {
            let mut probe = scope.clone();
            let hint = match self.check_branch(other, &mut probe, None, use_) {
                Ok((ty, _)) if !matches!(ty, Type::Never | Type::Option(_)) => Some(ty),
                _ => None,
            };
            if let Some(hint) = hint {
                let done = self.check_branch(then, scope, Some(&hint), use_)?;
                let second = self.check_branch(other, scope, Some(&hint), use_)?;
                return Ok((done, second));
            }
        }
        let mut first = scope.clone();
        match self.check_branch(then, &mut first, expected, use_) {
            Ok(done) => {
                *scope = first;
                let hint = said(&done.0);
                let second = self.check_branch(other, scope, hint.as_ref(), use_)?;
                Ok((done, second))
            }
            // the second branch says what the first is
            Err(error) if expected.is_none() && unknown(&error) => {
                let mut probe = scope.clone();
                let from_other = match self.check_branch(other, &mut probe, None, use_) {
                    Ok((ty, _)) if ty != Type::Never => Some(ty),
                    _ => self.result_of_halves(then, other, scope),
                };
                let Some(hint) = from_other else {
                    return Err(error);
                };
                let done = self.check_branch(then, scope, Some(&hint), use_)?;
                let second = self.check_branch(other, scope, Some(&hint), use_)?;
                Ok((done, second))
            }
            Err(error) => Err(error),
        }
    }

    /// For an `(Ok a)` or an `(Err e)`: a `Result` with the half it says,
    /// and `Never` standing where the other half is not known.
    fn half_of(&self, expr: &Expr, scope: &Scope) -> Option<Type> {
        let ExprKind::Call(head, args) = &expr.kind else {
            return None;
        };
        let ([inside], ExprKind::Name(word)) = (args.as_slice(), &head.kind) else {
            return None;
        };
        let mut probe = scope.clone();
        let (ty, _) = self.infer(inside, &mut probe, None, Use::Read).ok()?;
        let (known, unknown) = (Box::new(ty.read().clone()), Box::new(Type::Never));
        match word.as_str() {
            "Ok" => Some(Type::Result(known, unknown)),
            "Err" => Some(Type::Result(unknown, known)),
            _ => None,
        }
    }

    fn result_of_halves(&self, one: &Expr, two: &Expr, scope: &Scope) -> Option<Type> {
        let half = |expr: &Expr, word: &str| -> Option<Type> {
            let ExprKind::Call(head, args) = &expr.kind else {
                return None;
            };
            let [inside] = args.as_slice() else {
                return None;
            };
            if !matches!(&head.kind, ExprKind::Name(name) if name == word) {
                return None;
            }
            let mut probe = scope.clone();
            let (ty, _) = self.infer(inside, &mut probe, None, Use::Read).ok()?;
            Some(ty.read().clone())
        };
        let ok = half(one, "Ok").or_else(|| half(two, "Ok"))?;
        let err = half(one, "Err").or_else(|| half(two, "Err"))?;
        Some(Type::Result(Box::new(ok), Box::new(err)))
    }

    /// One branch of an `if`, in a block of its own: only one branch runs, so a
    /// name made in one is gone after, and what it holds is dropped at its end.
    fn check_branch(
        &self,
        branch: &Expr,
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        let (depth, next) = (scope.locals.len(), scope.next_slot);
        let checked = self.check(branch, scope, expected, use_);
        let drops = self.drops_since(scope, depth);
        scope.close(depth, next);
        let (ty, node) = checked?;
        Ok((ty, Self::scoped(node, drops)))
    }

    /// An error when giving `node`'s value away would copy it: a part of a value
    /// read where it is, or what a fn captured. Only `clone` copies a non-`Copy`.
    pub(super) fn not_copied(
        &self,
        ty: &Type,
        node: &Node,
        span: Span,
        scope: &Scope,
    ) -> Result<(), Diagnostic> {
        if ty.is_copy() {
            return Ok(());
        }
        // A fn made with once may give away what it captured: a call
        // runs it at most once, as Rust's `FnOnce` does.
        if scope.once && matches!(node.kind, NodeKind::Captured(_)) {
            return Ok(());
        }
        if self.moves_out_of_a_local(node, scope) {
            return Ok(());
        }
        let (how, help) = match &node.kind {
            NodeKind::Field(..) => (
                "giving away this field",
                "borrow it with a name that says so, (def name:Ref<...> ...), give a copy with clone, or take it out with (replace! name :field new)",
            ),
            NodeKind::Captured(_) => (
                "giving away what a fn captured",
                "a fn can be called again, so it keeps what it captured: give a copy with clone",
            ),
            _ => return Ok(()),
        };
        self.refuse_copy(span, ty, how, help)
    }

    /// Whether `node` is a field moved out of a local that owns it, through no borrow
    /// or struct with a drop, as Rust's `let a = p.first;`. rustc checks later whole uses.
    fn moves_out_of_a_local(&self, node: &Node, scope: &Scope) -> bool {
        let NodeKind::Field(inner, _) = &node.kind else {
            return false;
        };
        if matches!(inner.ty, Type::Ref { .. })
            || self
                .impl_slot(crate::drops::DROP, &inner.ty, "drop!")
                .is_some()
        {
            return false;
        }
        match &inner.kind {
            NodeKind::Field(..) => self.moves_out_of_a_local(inner, scope),
            NodeKind::Use {
                place: Place::Local(slot),
                ..
            } => scope
                .locals
                .iter()
                .rev()
                .find(|local| local.slot == *slot)
                // a name that holds a borrow reads its field through it
                .is_some_and(|local| !local.lent && !matches!(local.ty, Type::Ref { .. })),
            _ => false,
        }
    }

    /// Whether `value` is a name, or fields of a name: a place that is found
    /// again with nothing worked out twice.
    fn named_place(&self, value: &Expr, scope: &Scope) -> bool {
        let (root, keys) = self.get_chain(value, scope);
        matches!(root.kind, ExprKind::Name(_))
            && keys
                .iter()
                .all(|key| matches!(key.kind, ExprKind::Keyword(_)))
    }

    /// A pattern's names as `Ref<mut>` borrows of the matched value's parts. Gives
    /// the pattern without names, and the `def`s that make the borrows, to run first.
    #[allow(clippy::type_complexity)]
    fn lend_parts(
        &self,
        value: &Expr,
        value_ty: &Type,
        pat: &Pat,
        parts: &[(String, Type, Slot)],
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Pat, Vec<Node>), Diagnostic> {
        let of = value_ty.read().clone();
        // which case, and which of its values, each name stands for
        let (bare, places): (Pat, Vec<(Slot, u32, u32)>) = match pat {
            Pat::Wrapped(wrap, Some(slot)) => {
                let case = u32::from(matches!(wrap, Wrap::Err));
                (Pat::Wrapped(*wrap, None), vec![(*slot, case, 0)])
            }
            Pat::Case(case, slots) => {
                let named = slots.iter().enumerate();
                let places = named
                    .filter_map(|(nth, slot)| slot.map(|slot| (slot, *case, nth as u32)))
                    .collect();
                (Pat::Case(*case, vec![None; slots.len()]), places)
            }
            other => (other.clone(), Vec::new()),
        };
        let mut defs = Vec::new();
        let (root, keys) = self.get_chain(value, scope);
        let (_, whole) = self.lend_to_change(root, keys, None, span, scope)?;
        // a name of the checker's own: no code can write one with a space
        let arm = format!(" arm{}", scope.next_slot);
        let slot = scope.bind(&arm, whole.ty.clone(), false);
        defs.push(NodeKind::Def(slot, Box::new(whole), span).of(Type::Nil));
        let through = Expr {
            kind: ExprKind::Name(arm),
            span,
        };
        for (slot, case, nth) in places {
            let Some((name, ty, _)) = parts.iter().find(|(_, _, part)| *part == slot) else {
                continue;
            };
            let step = RefStep::Payload {
                of: of.clone(),
                case,
                nth,
            };
            let then = Some((step, ty.clone()));
            let (_, part) = self.lend_to_change(&through, Vec::new(), then, span, scope)?;
            let slot = scope.bind(name, part.ty.clone(), false);
            defs.push(NodeKind::Def(slot, Box::new(part), span).of(Type::Nil));
        }
        Ok((bare, defs))
    }

    /// `(get v i)` where a borrow of an item is asked for: the item where it is, as
    /// Rust's `&v[i]`, which panics on none. `None` when `expr` or the item does not fit.
    pub(super) fn item_lent(
        &self,
        expr: &Expr,
        inner: Option<&Type>,
        scope: &mut Scope,
    ) -> Result<Option<(Type, Node)>, Diagnostic> {
        let ExprKind::Call(head, args) = &expr.kind else {
            return Ok(None);
        };
        let [target, key] = args.as_slice() else {
            return Ok(None);
        };
        let get = matches!(&head.kind, ExprKind::Name(name) if name == "get")
            && matches!(self.find("get", scope), Found::Builtin)
            && !matches!(key.kind, ExprKind::Keyword(_));
        if !get {
            return Ok(None);
        }
        // an item that is itself a borrow, as in a `Vector<Ref<^a str>>`,
        // is given as it is: a copy of the borrow held
        let held = |item: &Type| match item {
            Type::Ref {
                mutable: false,
                inner: pointed,
                ..
            } => inner.is_none_or(|inner| pointed.fits(inner) || item.fits(inner)),
            _ => false,
        };
        // worked out once, on a copy of the scope that is kept when it
        // fits: a chain of these must not be checked twice at each step
        let mut probe = scope.clone();
        let Ok((ty, from)) = self.check_read(target, &mut probe) else {
            return Ok(None);
        };
        let fits = ty
            .item()
            .is_some_and(|item| held(item) || inner.is_none_or(|inner| item.fits(inner)));
        if !fits {
            return Ok(None);
        }
        *scope = probe;
        let item = ty.item().cloned().expect("checked above");
        let (_, index) = self.check(key, scope, Some(&Type::Usize), Use::Read)?;
        let lent = match held(&item) {
            true => item,
            false => Type::Ref {
                mutable: false,
                source: None,
                inner: Box::new(item),
            },
        };
        let node = NodeKind::Item(Box::new(from), Box::new(index), expr.span);
        Ok(Some(typed(lent, node)))
    }

    /// A name or a chain of `get`s where a `Ref<mut>` is asked for: the borrow of
    /// that place. `None` when `expr` is neither, or gives a `Ref<mut>` as it is.
    fn lent_to_change(
        &self,
        expr: &Expr,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Result<Option<(Type, Node)>, Diagnostic> {
        let (whole, keys) = self.get_chain(expr, scope);
        if keys.is_empty() && !matches!(expr.kind, ExprKind::Name(_)) {
            return Ok(None);
        }
        let mut probe = scope.clone();
        let already = self.infer(expr, &mut probe, expected, Use::Read);
        if matches!(already, Ok((Type::Ref { mutable: true, .. }, _))) {
            return Ok(None);
        }
        let (inner, node) = self.lend_to_change(whole, keys, None, expr.span, scope)?;
        // a place that holds a borrow to change: the borrow kept there is lent on, as
        // Rust's `&mut *kept[0]`, and the place stays borrowed while that is used
        if let (Some(expected), Type::Ref { mutable: true, .. }) = (expected, &inner)
            && !node.ty.fits(expected)
            && inner.fits(expected)
        {
            let kept = NodeKind::Deref(Box::new(node), expr.span).of(inner.clone());
            return Ok(Some((inner, kept)));
        }
        if let Some(expected) = expected
            && !node.ty.fits(expected)
        {
            return Err(mismatch(
                expr.span,
                "this borrows the wrong type",
                expected.read(),
                &inner,
            ));
        }
        Ok(Some((node.ty.clone(), node)))
    }

    /// A value read where it is, given as a `Ref` of it. Only a value with a
    /// name, a part of one, or one written out lasts long enough to be borrowed.
    fn lent_here(&self, ty: Type, node: Node, span: Span) -> Checked {
        // A value made here lasts as Rust's temporary does: for the statement, or as
        // long as its `def`'s name. rustc judges a borrow that must last longer.
        if !lasts(&node) {
            self.leave_to_rustc(crate::refs::bad_borrow(
                span,
                "a borrow needs a value that lasts",
                "this value is made here, and nothing holds it",
                "give it a name first, (def name ...), then pass the name",
            ))?;
        }
        let lent = Type::Ref {
            mutable: false,
            source: None,
            inner: Box::new(ty),
        };
        match lasts(&node) {
            true => Ok(typed(lent, node.kind)),
            false => Ok(typed(lent, NodeKind::Borrow(Box::new(node), span))),
        }
    }

    /// A borrow read as the value it points at. A value that is dropped has one
    /// owner, so a borrow of one cannot give it away.
    pub(super) fn as_value(&self, ty: Type, node: Node, span: Span, use_: Use) -> Checked {
        if let (Use::Move, Type::Ref { inner, .. }) = (use_, &ty)
            && !inner.is_copy()
        {
            let help = match self.needs_drop(inner) {
                true => "give away the value it borrows, or pass the borrow on",
                false => "pass the borrow on, or give a copy of what it borrows with clone",
            };
            self.refuse_copy(span, inner, "giving away a borrow", help)?;
        }
        Ok(strip(ty, node, span))
    }

    /// Checks `expr` for its value alone: a borrow reads as what it points at.
    pub(super) fn check_read(&self, expr: &Expr, scope: &mut Scope) -> Checked {
        let (ty, node) = self.check(expr, scope, None, Use::Read)?;
        let node = self.kept_to_read(&ty, node, expr.span, scope)?;
        Ok(strip(ty, node, expr.span))
    }

    pub(super) fn infer(
        &self,
        expr: &Expr,
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        // what the form asked to have worked out first runs just before it
        let mark = scope.prelude.len();
        let (ty, mut node) = self.infer_form(expr, scope, expected, use_)?;
        // read ahead, a type says all that the uses so far have settled
        let ty = match self.reading_ahead() {
            true => {
                let ty = self.filled(&ty);
                node.ty = ty.clone();
                ty
            }
            false => ty,
        };
        Ok(Self::after_prelude(scope, mark, ty, node))
    }

    /// The values kept under names of the checker's own since `depth`, to
    /// drop now, last made first. The block no longer drops them.
    fn made_since(&self, scope: &mut Scope, depth: usize) -> aba_core::trees::resolved::Drops {
        let mut drops = Vec::new();
        for local in scope.locals.iter_mut().skip(depth).rev() {
            if local.lent || !local.name.starts_with(" made") {
                continue;
            }
            match self.drop_hook(&local.ty) {
                Hook::Plain => {}
                hook => {
                    drops.push((local.slot, Rc::new(hook)));
                    local.lent = true;
                }
            }
        }
        drops
    }

    fn after_prelude(scope: &mut Scope, mark: usize, ty: Type, node: Node) -> (Type, Node) {
        if scope.prelude.len() == mark {
            return (ty, node);
        }
        let mut steps = scope.prelude.split_off(mark);
        steps.push(node);
        typed(ty, NodeKind::Do(steps))
    }

    fn infer_form(
        &self,
        expr: &Expr,
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        let span = expr.span;
        let constant = |ty: Type, value: Const| Ok(typed(ty, NodeKind::Const(value)));
        match &expr.kind {
            ExprKind::Int(n) => match expected {
                Some(ty) if ty.is_integer() => integer_literal(*n, ty, span),
                _ => integer_literal(*n, &self.default_integer, span),
            },
            ExprKind::UInt(n) => match expected {
                Some(ty) if ty.is_integer() => unsigned_literal(*n, ty, span),
                _ => unsigned_literal(*n, &self.default_integer, span),
            },
            ExprKind::Float(x) => match expected {
                Some(Type::F32) if (*x as f32).is_infinite() => Err(out_of_range(
                    span,
                    "this number is too big for f32",
                    "use an f64",
                )),
                Some(Type::F32) => constant(Type::F32, Const::Float(*x)),
                _ => constant(Type::F64, Const::Float(*x)),
            },
            ExprKind::Bool(b) => constant(Type::Bool, Const::Bool(*b)),
            ExprKind::Char(c) => constant(Type::Char, Const::Char(*c)),
            ExprKind::Str(s) => constant(Type::Str, Const::Str(Rc::new(s.clone()))),
            ExprKind::Nil => constant(Type::Nil, Const::Nil),
            ExprKind::Vector(items) => self.check_vector(items, span, scope, expected, false),
            ExprKind::GrowableVector(items) => {
                self.check_vector(items, span, scope, expected, true)
            }
            ExprKind::Dictionary(entries) => self.check_dictionary(entries, span, scope, expected),
            ExprKind::StructLiteral(fields) => match expected {
                Some(Type::Struct(def)) if !def.is_anonymous() => {
                    self.check_struct_fields(def, fields, span, scope, expected, true)
                }
                _ => self.check_anonymous_struct(fields, span, scope),
            },
            ExprKind::Tuple(items) => self.check_tuple(items, scope, expected),
            ExprKind::Name(name) if name == "None" => match expected {
                Some(Type::Option(item)) => constant(Type::Option(item.clone()), Const::None),
                _ => match self.open_type() {
                    Some(item) => constant(Type::Option(Box::new(item)), Const::None),
                    None => Err(unknown_item(
                        span,
                        "None",
                        "give it a type: (def x:Option<i64> None)",
                    )),
                },
            },
            ExprKind::Name(name) if name.contains('/') && self.find_case(name, span).is_some() => {
                match self.find_case(name, span).expect("checked just above")? {
                    Case::Enum(def, index) => Ok(typed(
                        Type::Enum(def.clone()),
                        NodeKind::Const(Const::Enum(def, index as u32)),
                    )),
                    Case::Variant(def, index) => {
                        let takes = self.cases_of(&def)[index].len();
                        if takes != 0 {
                            return Err(count_error(span, name, &values(takes)));
                        }
                        let def = if def.generic.params.is_empty() {
                            def
                        } else {
                            self.check_generic_case(&def, index, &[], span, scope, expected)?
                                .0
                        };
                        let case = Const::Variant(def.clone(), index as u32);
                        Ok(typed(Type::Variant(def), NodeKind::Const(case)))
                    }
                }
            }
            ExprKind::Name(name) => self.name(name, span, scope, use_),
            ExprKind::Keyword(name) => Err(Diagnostic::error(
                Code::BadForm,
                format!("`:{name}` has nowhere to go"),
            )
            .at(span)
            .label("a keyword names a struct field")
            .help("use it in (Point :x 1.0), (get p :x) or (put! p :x 2.0)")),
            ExprKind::Call(head, args) => {
                self.check_call(head, args, (span, false), scope, expected)
            }
            ExprKind::UnsafeCall(call) => match &call.kind {
                ExprKind::Call(head, args) => {
                    self.check_call(head, args, (call.span, true), scope, expected)
                }
                _ => Err(Diagnostic::error(Code::BadForm, "`unsafe` needs a call").at(span)),
            },
            ExprKind::If(cond, then, other) => {
                // a value made for the condition is dropped before a branch runs, as Rust
                // drops the temporaries of an `if`'s condition
                let before = scope.locals.len();
                let cond = self.check_condition(cond, scope)?;
                let cond = Self::scoped(cond, self.made_since(scope, before));
                let ((then_ty, then_node), (other_ty, other_node)) =
                    self.check_branches(then, other, scope, expected, use_)?;
                let ty = match (then_ty, other_ty) {
                    (Type::Never, ty) | (ty, Type::Never) => ty,
                    (a, b) if a == b => a,
                    (a, b) => {
                        return Err(mismatch(other.span, "the branches of `if` differ", &a, &b));
                    }
                };
                Ok(typed(
                    ty,
                    NodeKind::If(Box::new(cond), Box::new(then_node), Box::new(other_node)),
                ))
            }
            ExprKind::Do(body) => self.check_body(body, scope, expected, use_),
            ExprKind::Fn(function) => {
                let expected_fn = match expected {
                    Some(Type::Function(f)) => Some(f.as_ref()),
                    _ => None,
                };
                self.check_closure(function, expected_fn, span, scope)
            }
            ExprKind::Def {
                binder,
                value,
                mutable,
                storage,
            } => {
                if *storage != Storage::default() {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        "`@static` and `@lazy` go on a top-level def",
                    )
                    .at(span)
                    .label("this def is inside a form, and ends with it")
                    .help("move it to the top level: @static (def name ...)"));
                }
                let annotated = match &binder.ty {
                    Some(text) => Some(self.resolve_local(text, binder.span, scope)?),
                    None => None,
                };
                self.check_def(binder, value, *mutable, annotated, scope)
            }
            ExprKind::Set(binder, value) => self.check_set(&binder.name, binder.span, value, scope),
            ExprKind::Replace(binder, value) => {
                self.check_replace(&binder.name, binder.span, value, scope)
            }
            ExprKind::ReplacePart(target, key, value) => {
                self.check_replace_part("replace!", target, key, value, span, scope)
            }
            ExprKind::Loop(body) => {
                // a loop with no break of its own is left only by a
                // return or a panic: it gives no value, as Rust's does
                let ends = body.iter().any(Expr::breaks_out);
                let cond = NodeKind::Const(Const::Bool(true)).of(Type::Bool);
                scope.loop_depth += 1;
                scope.loop_starts.push(scope.locals.len());
                let body = self.check_body(body, scope, None, Use::Read);
                scope.loop_starts.pop();
                scope.loop_depth -= 1;
                let (body_ty, body) = body?;
                // what a round gives is thrown away, so it is dropped
                let body = match self.needs_drop(&body_ty) {
                    true => match crate::drops::ownership(&body) {
                        crate::drops::Ownership::Owned => {
                            let hook = Rc::new(self.drop_hook(&body_ty));
                            NodeKind::Discard(Box::new(body), hook).of(Type::Nil)
                        }
                        crate::drops::Ownership::Borrowed => body,
                        crate::drops::Ownership::Mixed => {
                            self.leave_to_rustc(mixed(span, &body_ty))?;
                            body
                        }
                    },
                    false => body,
                };
                let ty = match ends {
                    true => Type::Nil,
                    false => Type::Never,
                };
                Ok(typed(
                    ty,
                    NodeKind::Loop {
                        cond: Box::new(cond),
                        body: Box::new(body),
                        step: None,
                    },
                ))
            }
            ExprKind::Select(cases, default) => {
                self.check_select(cases, default.as_deref(), span, scope, expected, use_)
            }
            ExprKind::Break | ExprKind::Continue => {
                if scope.loop_depth == 0 {
                    let word = if matches!(expr.kind, ExprKind::Break) {
                        "break"
                    } else {
                        "continue"
                    };
                    return Err(Diagnostic::error(
                        Code::OutsideLoop,
                        format!("`{word}` is not inside a loop"),
                    )
                    .at(span)
                    .label("no loop to steer")
                    .help(format!("put ({word}) inside a while, for or each")));
                }
                let node = if matches!(expr.kind, ExprKind::Break) {
                    NodeKind::Break
                } else {
                    NodeKind::Continue
                };
                // what the loop's round made goes before it is left
                let start = scope.loop_starts.last().copied().unwrap_or(0);
                let drops = self.drops_since(scope, start);
                if drops.is_empty() {
                    return Ok(typed(Type::Never, node));
                }
                let nothing = NodeKind::Const(Const::Nil).of(Type::Nil);
                let left = vec![Self::scoped(nothing, drops), node.of(Type::Never)];
                Ok(typed(Type::Never, NodeKind::Do(left)))
            }
            ExprKind::Try(value) => self.check_try(value, span, scope),
            ExprKind::Yield => Ok(typed(Type::Nil, NodeKind::Yield(span))),
            ExprKind::Return(value) => {
                let ret = match &scope.returns {
                    Returns::Known(ret) => ret.clone(),
                    Returns::Nothing => {
                        return Err(Diagnostic::error(
                            Code::BadForm,
                            "`return` is not inside a function",
                        )
                        .at(span)
                        .label("nothing to return from")
                        .help("use return inside a fn"));
                    }
                    // the first look at a fn with no contract: what it
                    // returns early is noted, to work its result type out
                    Returns::Finding(seen) => {
                        let seen = seen.clone();
                        let nothing = NodeKind::Const(Const::Nil).of(Type::Nil);
                        let node = match self.infer(value, scope, None, Use::Move) {
                            Ok((ty, node)) => {
                                seen.borrow_mut().push(ty);
                                node
                            }
                            // an `(Err e)` or an `(Ok a)` alone: one half
                            // of the result type, the rest found elsewhere
                            Err(_) => {
                                seen.borrow_mut().extend(self.half_of(value, scope));
                                nothing
                            }
                        };
                        return Ok(typed(Type::Never, NodeKind::Return(Box::new(node))));
                    }
                    Returns::Unknown => {
                        return Err(Diagnostic::error(
                            Code::BadForm,
                            "a fn with no contract cannot return early",
                        )
                        .at(span)
                        .label("its result type is not known yet")
                        .help("give it a contract, or end it with the value"));
                    }
                };
                // a returned borrow must point into a parameter, here as at
                // the end of the body
                if let Type::Ref { .. } = &ret {
                    let params = scope.params.clone();
                    let node = self.ref_result(value, &params, &ret, scope)?;
                    // the borrow points into a parameter the caller owns,
                    // so what the function holds goes here too
                    let node = Self::scoped(node, self.drops_since(scope, 0));
                    return Ok(typed(Type::Never, NodeKind::Return(Box::new(node))));
                }
                let (_, node) = self.check(value, scope, Some(&ret), Use::Move)?;
                // the value is worked out, then what the function holds goes
                let node = Self::scoped(node, self.drops_since(scope, 0));
                Ok(typed(Type::Never, NodeKind::Return(Box::new(node))))
            }
            ExprKind::Match(value, arms) => self.check_match(value, arms, scope, expected, use_),
            ExprKind::Contract(_)
            | ExprKind::Trait(_)
            | ExprKind::Impl(_)
            | ExprKind::Import(_) => Err(top_level_only(span)),
        }
    }

    pub(super) fn check_condition(
        &self,
        cond: &Expr,
        scope: &mut Scope,
    ) -> Result<Node, Diagnostic> {
        if let Some((lent, node)) = self.item_lent(cond, Some(&Type::Bool), scope)? {
            return Ok(strip(lent, node, cond.span).1);
        }
        let (ty, node) = self.infer(cond, scope, Some(&Type::Bool), Use::Read)?;
        if !ty.fits(&Type::Bool) {
            return Err(mismatch(
                cond.span,
                "the condition must be `bool`",
                &Type::Bool,
                &ty,
            ));
        }
        Ok(node)
    }

    /// `set!` of `target` to `value`: for a value that needs dropping, one
    /// that drops the old value once the new one is in.
    fn set_node(&self, place: Place, target: Named, value: Node, ty: &Type) -> NodeKind {
        match self.drop_hook(ty) {
            Hook::Plain => NodeKind::Set {
                place,
                target,
                value: Box::new(value),
            },
            hook => NodeKind::Replace {
                place,
                target,
                value: Box::new(value),
                hook: Rc::new(hook),
            },
        }
    }

    /// `(replace! name value)`, as Rust's `std::mem::replace`: the value goes where
    /// `name` is, and the old one comes back, owned, so nothing is dropped.
    fn check_replace(&self, name: &str, span: Span, value: &Expr, scope: &mut Scope) -> Checked {
        let (place, target, ty, through) = match self.find(name, scope) {
            Found::Local {
                slot, ty, mutable, ..
            } => (Place::Local(slot), written(name, span), ty, mutable),
            Found::Global {
                key,
                slot,
                ty,
                mutable,
                ..
            } => {
                scope.uses.insert(key.clone());
                let target = Named {
                    written: name.into(),
                    held: key.as_str().into(),
                    span,
                };
                (Place::Global(slot), target, ty, mutable)
            }
            Found::Ambiguous(ambiguous) => return Err(ambiguous.at(span)),
            Found::Captured(_) => {
                *self.wanted_capture.borrow_mut() = Some(name.to_string());
                return Err(Diagnostic::error(
                    Code::SetNotVar,
                    format!("`{name}` cannot change here"),
                )
                .at(span)
                .label("captured from around this fn, which only reads it")
                .help("pass it in as a mut parameter to change it"));
            }
            _ => return Err(self.unknown(span, name)),
        };
        // `through` is whether it is a var; a Ref<mut> is changed where it points
        let (held, through) = match (&ty, through) {
            (
                Type::Ref {
                    mutable: true,
                    inner,
                    ..
                },
                _,
            ) => (inner.as_ref().clone(), true),
            (_, true) => (ty.clone(), false),
            (_, false) => {
                self.leave_to_rustc(
                    Diagnostic::error(Code::SetNotVar, format!("`{name}` cannot change"))
                        .at(span)
                        .label("made with def, not var")
                        .help(format!("make it with var: (var {name} ...)")),
                )?;
                (ty.clone(), false)
            }
        };
        if held.holds_borrow() {
            self.leave_to_rustc(bad_borrow(
                span,
                "`replace!` would give out a borrow",
                "what it holds borrows something",
                "set! it instead",
            ))?;
        }
        let (_, node) = self.check(value, scope, Some(&held), Use::Move)?;
        Ok(typed(
            held,
            NodeKind::Swap {
                place,
                target,
                value: Box::new(node),
                through,
            },
        ))
    }

    fn check_set(&self, name: &str, span: Span, value: &Expr, scope: &mut Scope) -> Checked {
        let not_var = || {
            Diagnostic::error(Code::SetNotVar, format!("`{name}` cannot change"))
                .at(span)
                .label("made with def, not var")
                .help(format!("make it with var: (var {name} ...)"))
        };
        let through = |ty: &Type| match ty {
            Type::Ref {
                mutable: true,
                inner,
                ..
            } => Some(inner.as_ref().clone()),
            _ => None,
        };
        match self.find(name, scope) {
            Found::Local {
                slot, ty, mutable, ..
            } if through(&ty).is_some() => {
                let inner = through(&ty);
                // a value that is itself a borrow to change of the same type: the var
                // points there, even where a Copy value could be read through it
                let mut looking = scope.clone();
                let points = mutable
                    && matches!(
                        self.infer(value, &mut looking, None, Use::Move),
                        Ok((found, _)) if matches!(found, Type::Ref { mutable: true, .. }) && found.fits(&ty)
                    );
                if points {
                    let (_, node) = self.check(value, scope, Some(&ty), Use::Move)?;
                    let target = written(name, span);
                    let set = self.set_node(Place::Local(slot), target, node, &ty);
                    return Ok(typed(Type::Nil, set));
                }
                // the name borrows a place that holds a borrow to change: a value that is not
                // such a borrow is written through both, as Rust's `**b = n`; the name stays
                if let Some(Type::Ref {
                    mutable: true,
                    inner: deeper,
                    ..
                }) = &inner
                {
                    let mut looking = scope.clone();
                    let own = self.infer(value, &mut looking, None, Use::Move);
                    let plain = matches!(
                        &own,
                        Ok((found, _)) if !matches!(found, Type::Ref { mutable: true, .. })
                            && found.read().fits(deeper)
                    );
                    if plain {
                        let (_, node) = self.check(value, scope, Some(deeper), Use::Move)?;
                        let kept = inner.clone().expect("matched above");
                        let read = NodeKind::Use {
                            place: Place::Local(slot),
                            named: written(name, span),
                            gives: false,
                            takes: false,
                        }
                        .of(ty.clone());
                        let pointer = NodeKind::Deref(Box::new(read), span).of(kept.clone());
                        // a name with a space in it is one no code can write
                        let hidden: Rc<str> = format!(" through{}", scope.next_slot).into();
                        let through = scope.bind(&hidden, kept, false);
                        if let Some(local) = scope.locals.last_mut() {
                            local.lent = true;
                        }
                        let def = NodeKind::Def(through, Box::new(pointer), span).of(Type::Nil);
                        let hook = Rc::new(self.drop_hook(deeper));
                        let target = Named {
                            written: hidden.clone(),
                            held: hidden,
                            span,
                        };
                        let set =
                            NodeKind::SetRef(Place::Local(through), Box::new(node), target, hook);
                        return Ok(typed(Type::Nil, NodeKind::Do(vec![def, set.of(Type::Nil)])));
                    }
                }
                let mut writing = scope.clone();
                let wrote = self.check(value, &mut writing, inner.as_ref(), Use::Move);
                let node = match wrote {
                    Ok((_, node)) => {
                        *scope = writing;
                        node
                    }
                    Err(error) if !mutable => return Err(error),
                    // a var holding a borrow to change, set to another: it points there from
                    // now on, as Rust's `at = rest` does. Nothing is written through it
                    Err(error) => {
                        let mut pointing = scope.clone();
                        let pointed = self.check(value, &mut pointing, Some(&ty), Use::Move);
                        let kind = |error: &Diagnostic, code: Code| {
                            error.kind == aba_core::errors::diagnostic::Kind::Error(code)
                        };
                        match pointed {
                            Ok((_, node)) => {
                                *scope = pointing;
                                let target = written(name, span);
                                let set = self.set_node(Place::Local(slot), target, node, &ty);
                                return Ok(typed(Type::Nil, set));
                            }
                            // the value is a borrow that only reads: say
                            // that, so a match may lend its names to change
                            Err(why)
                                if kind(&why, Code::MutArgumentNotVar)
                                    && kind(&error, Code::UseAfterMove) =>
                            {
                                return Err(why);
                            }
                            Err(_) => return Err(error),
                        }
                    }
                };
                // the value it points at is replaced, so the old one drops
                let hook = Rc::new(self.drop_hook(inner.as_ref().expect("checked above")));
                let target = written(name, span);
                Ok(typed(
                    Type::Nil,
                    NodeKind::SetRef(Place::Local(slot), Box::new(node), target, hook),
                ))
            }
            Found::Global { key, slot, ty, .. } if through(&ty).is_some() => {
                let inner = through(&ty);
                let (_, node) = self.check(value, scope, inner.as_ref(), Use::Move)?;
                let hook = Rc::new(self.drop_hook(inner.as_ref().expect("checked above")));
                let target = Named {
                    written: name.into(),
                    held: key.as_str().into(),
                    span,
                };
                Ok(typed(
                    Type::Nil,
                    NodeKind::SetRef(Place::Global(slot), Box::new(node), target, hook),
                ))
            }
            Found::Local {
                slot, ty, mutable, ..
            } => {
                if !mutable {
                    self.leave_to_rustc(not_var())?;
                }
                let (_, node) = self.check(value, scope, Some(&ty), Use::Move)?;
                Ok(typed(
                    Type::Nil,
                    self.set_node(Place::Local(slot), written(name, span), node, &ty),
                ))
            }
            Found::Global {
                key,
                slot,
                ty,
                mutable,
                ..
            } => {
                if !mutable {
                    self.leave_to_rustc(not_var())?;
                }
                scope.uses.insert(key.clone());
                let (_, node) = self.check(value, scope, Some(&ty), Use::Move)?;
                let target = Named {
                    written: name.into(),
                    held: key.as_str().into(),
                    span,
                };
                Ok(typed(
                    Type::Nil,
                    self.set_node(Place::Global(slot), target, node, &ty),
                ))
            }
            Found::Captured(_) => {
                *self.wanted_capture.borrow_mut() = Some(name.to_string());
                Err(
                    Diagnostic::error(Code::SetNotVar, format!("`{name}` cannot change here"))
                        .at(span)
                        .label("captured from around this fn, which only reads it")
                        .help("pass it in as a mut parameter to change it"),
                )
            }
            Found::Ambiguous(ambiguous) => Err(ambiguous.at(span)),
            _ => Err(self.unknown(span, name)),
        }
    }

    fn check_tuple(&self, items: &[Expr], scope: &mut Scope, expected: Option<&Type>) -> Checked {
        let expected = match expected {
            Some(Type::Tuple(types)) if types.len() == items.len() => types.as_slice(),
            _ => &[],
        };
        let mut types = Vec::with_capacity(items.len());
        let mut nodes = Vec::with_capacity(items.len());
        let mut held = Vec::new();
        let later = Self::to_hold(&items.iter().collect::<Vec<_>>());
        for (index, (item, later_leaves)) in items.iter().zip(later).enumerate() {
            let (ty, node) = self.check(item, scope, expected.get(index), Use::Move)?;
            types.push(ty);
            nodes.push(self.hold_if_leaving(node, later_leaves, item.span, scope, &mut held));
        }
        let ty = Type::Tuple(types);
        let node = Self::with_held(held, NodeKind::MakeVector(nodes).of(ty.clone()));
        Ok((ty, node))
    }

    pub(super) fn check_dictionary_key(&self, key: &Type, span: Span) -> Result<(), Diagnostic> {
        if self.equal_hook(key).is_none() || self.hash_hook(key).is_none() {
            return Err(Diagnostic::error(
                Code::MissingTrait,
                format!("dictionary key type `{key}` needs Equal and Hash"),
            )
            .at(span)
            .help("choose a key type that supports equality and hashing"));
        }
        Ok(())
    }

    fn check_dictionary(
        &self,
        entries: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Checked {
        if !entries.len().is_multiple_of(2) {
            return Err(Diagnostic::error(
                Code::BadForm,
                "dictionary entries come in key and value pairs",
            )
            .at(span)
            .help("write !{key value ...}"));
        }
        let hints = match expected {
            Some(Type::Dict(key, value)) => [Some(key.as_ref()), Some(value.as_ref())],
            _ => [None, None],
        };
        let mut types =
            hints.map(|hint| hint.filter(|ty| !crate::generics::unknown_in(ty)).cloned());
        let mut keys = Vec::new();
        let mut literal_equality = false;
        let mut nodes = Vec::with_capacity(entries.len());
        let mut held = Vec::new();
        let later = Self::to_hold(&entries.iter().collect::<Vec<_>>());
        for (index, (expr, later_leaves)) in entries.iter().zip(later).enumerate() {
            let side = index % 2;
            let item_type = &mut types[side];
            let (ty, node) = match (item_type.as_ref(), hints[side]) {
                (None, Some(hint)) => self.infer_open(expr, hint, scope, Use::Move)?,
                (known, _) => self.check(expr, scope, known, Use::Move)?,
            };
            if index == 0 {
                self.check_dictionary_key(&ty, expr.span)?;
                literal_equality = matches!(self.equal_hook(&ty), Some(Hook::Plain));
            }
            if side == 0
                && literal_equality
                && let Some(key) = LiteralKey::of(&node)
            {
                if keys.contains(&key) {
                    return Err(Diagnostic::error(Code::BadForm, "duplicate dictionary key")
                        .at(expr.span)
                        .label("this key already appears in the literal"));
                }
                keys.push(key);
            }
            item_type.get_or_insert(ty);
            nodes.push(self.hold_if_leaving(node, later_leaves, expr.span, scope, &mut held));
        }
        let [Some(key), Some(value)] = types else {
            return Err(unknown_item(
                span,
                "`!{}`",
                "give it a type, such as Dict<str i32>",
            ));
        };
        let ty = Type::Dict(Box::new(key), Box::new(value));
        let made = NodeKind::Builtin {
            op: Op::MakeDict,
            args: nodes,
            span,
        }
        .of(ty.clone());
        Ok((ty, Self::with_held(held, made)))
    }

    fn check_vector(
        &self,
        items: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
        growable: bool,
    ) -> Checked {
        let fixed = !growable && self.v1_scripts;
        let (expected_item, expected_length) = match expected {
            Some(Type::Array(item, length)) if !growable => {
                (Some(item.as_ref().clone()), Some(*length))
            }
            Some(Type::Vector(item)) if !fixed => (Some(item.as_ref().clone()), None),
            _ => (None, None),
        };
        let length = expected_length.or_else(|| fixed.then_some(items.len()));
        if let Some(length) = length
            && items.len() != length
        {
            let found = Type::Array(
                Box::new(
                    expected_item
                        .clone()
                        .unwrap_or_else(|| self.default_integer.clone()),
                ),
                items.len(),
            );
            return Err(mismatch(
                span,
                format!("this array needs {length} items"),
                expected.expect("a length comes only from an expected type"),
                &found,
            ));
        }
        let mut nodes = Vec::with_capacity(items.len());
        let mut item_ty = expected_item;
        let mut held = Vec::new();
        let later = Self::to_hold(&items.iter().collect::<Vec<_>>());
        for (item, later_leaves) in items.iter().zip(later) {
            let (ty, node) = self.check(item, scope, item_ty.as_ref(), Use::Move)?;
            if item_ty.is_none() {
                item_ty = Some(ty);
            }
            nodes.push(self.hold_if_leaving(node, later_leaves, item.span, scope, &mut held));
        }
        let Some(item) = item_ty.or_else(|| self.open_type()) else {
            return Err(unknown_item(
                span,
                if fixed { "`[]`" } else { "`![]`" },
                "give it a type, such as Array<i32 0> or Vector<i32>",
            ));
        };
        let ty = match length {
            Some(length) => Type::Array(Box::new(item), length),
            None => Type::Vector(Box::new(item)),
        };
        let node = Self::with_held(held, NodeKind::MakeVector(nodes).of(ty.clone()));
        Ok((ty, node))
    }

    /// A `def` or a `var` in a body: the name it makes, of the type
    /// written on it, or said for it by a later use, or its value's own.
    fn check_def(
        &self,
        binder: &Binder,
        value: &Expr,
        mutable: bool,
        annotated: Option<Type>,
        scope: &mut Scope,
    ) -> Checked {
        // while reading ahead, a name holding an untyped number stands open too, so
        // two of them compared are settled together by a later use
        let open = match annotated {
            None => self.open_number_for(value),
            Some(_) => None,
        };
        if let Some(open) = open {
            let (_, node) = self.check(value, scope, None, Use::Move)?;
            let slot = scope.bind(&binder.name, open, mutable);
            return Ok(typed(
                Type::Nil,
                NodeKind::Def(slot, Box::new(node), binder.span),
            ));
        }
        let (ty, node) = self.check(value, scope, annotated.as_ref(), Use::Move)?;
        // a fn kept under a fn type written on the name is of that type: a plain fn
        // kept as a `(fn mut ..)` is one, as Rust's `let mut f: &mut dyn FnMut()` is
        let ty = match (&annotated, &ty) {
            (Some(written @ Type::Function(_)), Type::Function(_)) => written.clone(),
            _ => ty,
        };
        self.check_name_rules(&binder.name, &ty, binder.span)?;
        let slot = scope.bind(&binder.name, ty, mutable);
        let made = NodeKind::Def(slot, Box::new(node), binder.span);
        Ok(typed(Type::Nil, made))
    }

    /// A `def` or `var` whose value does not say all of its type, as `(var out [])`:
    /// typed by a later use in its block. `None` when nothing after it says.
    fn check_def_typed_later(
        &self,
        expr: &Expr,
        rest: &[Expr],
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Option<Checked> {
        let ty = self.typed_later(expr, rest, scope, expected, use_)?;
        let ExprKind::Def {
            binder,
            value,
            mutable,
            ..
        } = &expr.kind
        else {
            return None;
        };
        Some(self.check_def(binder, value, *mutable, Some(ty), scope))
    }

    /// The forms of a body in order, in their own block. The last gives the value.
    pub(super) fn check_body(
        &self,
        body: &[Expr],
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        let (depth, next) = (scope.locals.len(), scope.next_slot);
        let mut nodes = Vec::with_capacity(body.len());
        let mut ty = Type::Nil;
        for (index, expr) in body.iter().enumerate() {
            let last = index + 1 == body.len();
            let before = scope.locals.len();
            let (names, prelude) = (scope.bound.len(), scope.prelude.len());
            // a name made to hold a number written with no type is typed
            // by a later use in the block, as Rust's `let mut i = 0;` is
            let typed_by_use = match !last && !self.reading_ahead() {
                true if crate::ahead::holds_number_written(expr) => {
                    let rest = &body[index + 1..];
                    self.check_def_typed_later(expr, rest, scope, expected, use_)
                }
                _ => None,
            };
            let result = match (typed_by_use, last) {
                (Some(result), _) => result,
                (None, true) => self.check(expr, scope, expected, use_),
                (None, false) => self.infer(expr, scope, None, Use::Read),
            };
            let result = match result {
                // a name whose value does not say what it holds is typed
                // by a later use in the block
                Err(error) if !last && nothing_says(&error) && !self.reading_ahead() => {
                    // what the failed check left is taken back first
                    scope.locals.truncate(before);
                    scope.bound.truncate(names);
                    scope.prelude.truncate(prelude);
                    let rest = &body[index + 1..];
                    self.check_def_typed_later(expr, rest, scope, expected, use_)
                        .unwrap_or(Err(error))
                }
                // read ahead, a form that cannot be checked yet says nothing. One that asks
                // to change a name is heard by the fn or arm around it, which checks again
                Err(error) if self.reading_ahead() && !asks_to_change(&error) => {
                    scope.locals.truncate(before);
                    Ok(typed(Type::Never, NodeKind::Const(Const::Nil)))
                }
                other => other,
            };
            self.settle_names(scope);
            match result {
                Ok((form_ty, node)) => {
                    // a value made for a call in this form is dropped as the form ends, as Rust
                    // drops a statement's temporaries; in the last form it goes with the block
                    let node = match last {
                        true => node,
                        false => Self::scoped(node, self.made_since(scope, before)),
                    };
                    // a value made and thrown away is dropped at once
                    let node = match !last && self.needs_drop(&form_ty) {
                        true => match crate::drops::ownership(&node) {
                            crate::drops::Ownership::Owned => {
                                let hook = Rc::new(self.drop_hook(&form_ty));
                                NodeKind::Discard(Box::new(node), hook).of(Type::Nil)
                            }
                            crate::drops::Ownership::Borrowed => node,
                            crate::drops::Ownership::Mixed => {
                                if let Err(error) = self.leave_to_rustc(mixed(expr.span, &form_ty))
                                {
                                    scope.close(depth, next);
                                    return Err(error);
                                }
                                node
                            }
                        },
                        false => node,
                    };
                    // a block's own local, read as its value, would be
                    // dropped at its end before the value is used
                    if last
                        && use_ == Use::Read
                        && let NodeKind::Use {
                            place: Place::Local(slot),
                            gives: false,
                            ..
                        } = &node.kind
                        && scope.locals[depth..].iter().any(|l| l.slot == *slot)
                        && self.needs_drop(&form_ty)
                    {
                        let dropped = Diagnostic::error(
                            Code::UseAfterMove,
                            "this is dropped at the end of its block",
                        )
                        .at(expr.span)
                        .label("the block's value would be gone before it is used")
                        .help("give it a name outside the block, and move it there");
                        if let Err(error) = self.leave_to_rustc(dropped) {
                            scope.close(depth, next);
                            return Err(error);
                        }
                    }
                    ty = form_ty;
                    nodes.push(node);
                }
                Err(error) => {
                    scope.close(depth, next);
                    return Err(error);
                }
            }
        }
        let drops = self.drops_since(scope, depth);
        scope.close(depth, next);
        if let Some(expected) = expected
            && body.is_empty()
            && !Type::Nil.fits(expected)
        {
            return Err(
                Diagnostic::error(Code::TypeMismatch, "an empty body gives nil")
                    .help(format!("end it with a `{expected}`")),
            );
        }
        let block = NodeKind::Do(nodes).of(ty.clone());
        Ok((ty, Self::scoped(block, drops)))
    }

    /// An error when an arm's pattern leaves part of a value that needs
    /// dropping without a name: it would have no owner to drop it.
    fn every_part_named(&self, pat: &Pat, ty: &Type, span: Span) -> Result<(), Diagnostic> {
        let unnamed = |part: &Type| {
            Diagnostic::error(
                Code::UseAfterMove,
                format!("this leaves a `{part}` unnamed"),
            )
            .at(span)
            .label("it needs dropping, so the arm must own it")
            .help("name it in the pattern, as (Some x) instead of (Some _)")
        };
        let needs = |part: &Type| self.needs_drop(part);
        // Rust leaves a part a pattern does not name where it is, and
        // drops it with the whole: rustc judges a form that does
        let left = match (pat, ty.read()) {
            (Pat::Wild, whole) if needs(whole) => Err(unnamed(whole)),
            (Pat::Wrapped(wrap, None), Type::Option(item)) if needs(item) => {
                let _ = wrap;
                Err(unnamed(item))
            }
            (Pat::Wrapped(Wrap::Ok, None), Type::Result(ok, _)) if needs(ok) => Err(unnamed(ok)),
            (Pat::Wrapped(Wrap::Err, None), Type::Result(_, err)) if needs(err) => {
                Err(unnamed(err))
            }
            (Pat::Case(case, slots), Type::Variant(def)) => {
                let held = self.cases_of(def);
                let types = held.get(*case as usize).cloned().unwrap_or_default();
                match slots
                    .iter()
                    .zip(&types)
                    .find(|(slot, t)| slot.is_none() && needs(t))
                {
                    Some((_, t)) => Err(unnamed(t)),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        };
        left.or_else(|error| self.leave_to_rustc(error))
    }

    fn check_match(
        &self,
        value: &Expr,
        arms: &[Arm],
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        // an item by its index matched against the items' own type, as Rust's
        // `match nums[0] { 1 => .. }`: read into a checker's name, which is matched
        let literal = arms
            .iter()
            .any(|arm| matches!(arm.pattern, Pattern::Literal(_)));
        if literal && crate::builtins::by_index(value) {
            let mut probe = scope.clone();
            if let Ok(Some((lent, node))) = self.item_lent(value, None, &mut probe)
                && lent.read().is_copy()
            {
                *scope = probe;
                let (ty, node) = strip(lent, node, value.span);
                let name = format!(" item{}", scope.next_slot);
                let slot = scope.bind(&name, ty, false);
                let made = NodeKind::Def(slot, Box::new(node), value.span).of(Type::Nil);
                let item = Expr {
                    kind: ExprKind::Name(name),
                    span: value.span,
                };
                let (ty, matched) = self.check_match(&item, arms, scope, expected, use_)?;
                return Ok(typed(ty.clone(), NodeKind::Do(vec![made, matched])));
            }
        }
        // a value that needs dropping is moved into the arm's names, which
        // then own its parts: worked out on a copy of the scope first
        let mut probe = scope.clone();
        let (probed, probe_node) = self.check(value, &mut probe, None, Use::Read)?;
        // nothing is taken through a borrow: as_value refuses that
        let taken = |scope: &mut Scope| -> Checked {
            let (ty, node) = self.check(value, scope, None, Use::Move)?;
            self.as_value(ty, node, value.span, Use::Move)
        };
        let owned = crate::drops::ownership(&probe_node) == crate::drops::Ownership::Owned;
        // a borrow, or a name or a part of one read where it is: its parts
        // can be lent. A call's result is its own unless it is a borrow
        let borrowed = matches!(probed, Type::Ref { .. });
        let place = borrowed
            || matches!(
                probe_node.kind,
                NodeKind::Use { .. }
                    | NodeKind::Field(..)
                    | NodeKind::Deref(..)
                    | NodeKind::Captured(_)
            );
        // a struct pattern reads the struct where it is when it can, a
        // dropped one too: only a field reads it, and that drops nothing
        let apart = arms
            .iter()
            .any(|arm| matches!(arm.pattern, Pattern::Struct(..)));
        // a field matched is lent to the arms, not moved out
        let field = matches!(probe_node.kind, NodeKind::Field(..));
        if self.needs_drop(&probed) && !(apart && place) {
            let named = matches!(value.kind, ExprKind::Name(_));
            if let Some(done) = self.taken_by_arm(value, arms, scope, expected, use_) {
                return Ok(done);
            }
            let mut taking = scope.clone();
            // a value that is only lent is not taken: its parts are lent to the arms,
            // as Rust's `match o` on an `&Option<Res>` lends them
            let tried = match field {
                true => None,
                false => Some(taken(&mut taking)),
            };
            let whole = match tried {
                Some(Ok(whole)) => whole,
                Some(Err(error)) if !place => return Err(error),
                _ => {
                    let mut lending = scope.clone();
                    let read = self.check_read(value, &mut lending)?;
                    let lent = self.match_arms(
                        value,
                        read,
                        arms,
                        &mut lending,
                        expected,
                        use_,
                        true,
                        false,
                    );
                    return match lent {
                        Ok(done) => {
                            *scope = lending;
                            Ok(done)
                        }
                        // what is wrong is in an arm: the value could
                        // not be taken whatever the arms did
                        Err(error) => Err(error),
                    };
                }
            };
            let took = self.match_arms(
                value,
                whole,
                arms,
                &mut taking,
                expected,
                use_,
                false,
                false,
            );
            let error = match took {
                Ok(done) => {
                    *scope = taking;
                    return Ok(done);
                }
                Err(error) => error,
            };
            // an arm that changes a part needs the value where it is: its
            // parts are lent, to change, and it is not taken
            let changes = matches!(
                error.kind,
                aba_core::errors::diagnostic::Kind::Error(
                    Code::MutArgumentNotVar | Code::SetNotVar
                )
            );
            if !(changes && named && place) {
                return Err(error);
            }
            let mut lending = scope.clone();
            let read = self.check_read(value, &mut lending)?;
            let lent =
                self.match_arms(value, read, arms, &mut lending, expected, use_, true, false);
            return match lent {
                Ok(done) => {
                    *scope = lending;
                    Ok(done)
                }
                Err(_) => Err(error),
            };
        }
        if probed.read().is_copy() || (owned && !place) {
            let read = self.check_read(value, scope)?;
            return self.match_arms(value, read, arms, scope, expected, use_, false, false);
        }
        // a block or an `if` that reads a name gives it to the match, as
        // Rust's `match { a }` does: the arms then own its parts
        if !place {
            let whole = taken(scope)?;
            return self.match_arms(value, whole, arms, scope, expected, use_, false, false);
        }
        // a value read where it is lends its parts to the arms' names. When an arm
        // gives a part away, the match takes the value, as Rust's `match x` does
        let mut lending = scope.clone();
        let read = self.check_read(value, &mut lending)?;
        let lent = self.match_arms(value, read, arms, &mut lending, expected, use_, true, false);
        let reading = match lent {
            Ok(done) => {
                // the arms give a lent part to a place that asks for no borrow: the match
                // takes the value when it can. A name to be a borrow says so: (def n:Ref<T> ..)
                let gives_part = use_ == Use::Move
                    && expected.is_none()
                    && !borrowed
                    && matches!(
                        done.0,
                        Type::Ref {
                            mutable: false,
                            source: None,
                            ..
                        }
                    );
                if gives_part
                    && let Some(taken) = self.taken_by_arm(value, arms, scope, expected, use_)
                {
                    return Ok(taken);
                }
                *scope = lending;
                return Ok(done);
            }
            Err(reading) => reading,
        };
        if let Some(done) = self.taken_by_arm(value, arms, scope, expected, use_) {
            return Ok(done);
        }
        let mut taking = scope.clone();
        // a value that cannot be taken at all is only lent: the first
        // error says which part an arm gave away
        let Ok(whole) = taken(&mut taking) else {
            return Err(reading);
        };
        let done = self.match_arms(
            value,
            whole,
            arms,
            &mut taking,
            expected,
            use_,
            false,
            false,
        )?;
        *scope = taking;
        Ok(done)
    }

    /// A match on a name where an arm that names a part takes it, and one that names
    /// none leaves the value whole. `None` when not a name, or the arms do not check so.
    fn taken_by_arm(
        &self,
        value: &Expr,
        arms: &[Arm],
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Option<(Type, Node)> {
        let apart = arms
            .iter()
            .any(|arm| matches!(arm.pattern, Pattern::Struct(..)));
        if apart || !matches!(value.kind, ExprKind::Name(_)) {
            return None;
        }
        let mut each = scope.clone();
        let read = self.check_read(value, &mut each).ok()?;
        // what a fn captured is the fn's for every call: an arm is lent its parts,
        // as a Rust closure called again cannot move out of what it captured
        let mut from = &read.1;
        while let NodeKind::Scoped { body, .. } = &from.kind {
            from = body;
        }
        if matches!(from.kind, NodeKind::Captured(_)) {
            return None;
        }
        let done = self
            .match_arms(value, read, arms, &mut each, expected, use_, false, true)
            .ok()?;
        *scope = each;
        Some(done)
    }

    /// The type an arm's result has, checked on its own with no type
    /// asked for: `None` when it has none to say, or leaves.
    #[allow(clippy::too_many_arguments)]
    fn arm_type(
        &self,
        arm: &Arm,
        value_ty: &Type,
        scope: &Scope,
        depth: usize,
        next: Slot,
        lend: bool,
        use_: Use,
    ) -> Option<Type> {
        // the arm being checked has its names in the scope: start without
        let mut probe = scope.clone();
        probe.close(depth, next);
        let mut covered = (false, false, false);
        let mut cases = HashSet::new();
        let at = probe.locals.len();
        self.check_pattern(
            &arm.pattern,
            arm.span,
            value_ty,
            &mut probe,
            &mut covered,
            &mut cases,
        )
        .ok()?;
        if lend {
            probe.lend_since(at);
        }
        let (ty, _) = self.check(&arm.result, &mut probe, None, use_).ok()?;
        (ty != Type::Never).then_some(ty)
    }

    /// The arms of a match on `whole`'s type. Their names own their parts, or are lent
    /// them when `lend`. When `each_takes`, each arm that names a part takes the value.
    #[allow(clippy::too_many_arguments)]
    fn match_arms(
        &self,
        value: &Expr,
        whole: (Type, Node),
        arms: &[Arm],
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
        lend: bool,
        each_takes: bool,
    ) -> Checked {
        if arms
            .iter()
            .any(|arm| matches!(arm.pattern, Pattern::Struct(..)))
        {
            return self.take_apart(value, whole, arms, scope, expected, use_, lend);
        }
        let (value_ty, value_node) = whole;
        let mut result_ty: Option<Type> = expected.cloned();
        let mut nodes = Vec::with_capacity(arms.len());
        let mut covered = (false, false, false);
        let mut cases = HashSet::new();
        let mut wild = false;
        for arm in arms {
            let (depth, next) = (scope.locals.len(), scope.next_slot);
            // kept to check the arm again with names that may change the
            // value, when the arm needs that
            let before = match lend && self.named_place(value, scope) {
                true => Some(scope.clone()),
                false => None,
            };
            let pat = self.check_pattern(
                &arm.pattern,
                arm.span,
                &value_ty,
                scope,
                &mut covered,
                &mut cases,
            );
            let mut pat = match pat {
                Ok(pat) => pat,
                Err(error) => {
                    scope.close(depth, next);
                    return Err(error);
                }
            };
            wild |= matches!(pat, Pat::Wild);
            let parts: Vec<(String, Type, Slot)> = scope
                .locals
                .iter()
                .skip(depth)
                .map(|local| (local.name.clone(), local.ty.clone(), local.slot))
                .collect();
            if lend {
                scope.lend_since(depth);
            }
            // an arm that names a part takes the value the match only read, into a
            // checker's name that drops nothing: the parts have their owners
            let takes = each_takes && !parts.is_empty();
            let mut taken = Vec::new();
            if takes {
                let whole = self
                    .infer(value, scope, None, Use::Move)
                    .and_then(|(ty, node)| self.as_value(ty, node, value.span, Use::Move));
                let (ty, node) = match whole {
                    Ok(whole) => whole,
                    Err(error) => {
                        scope.close(depth, next);
                        return Err(error);
                    }
                };
                let name = format!(" whole{}", scope.next_slot);
                let slot = scope.bind(&name, ty, false);
                if let Some(local) = scope.locals.last_mut() {
                    local.lent = true;
                }
                taken.push(NodeKind::Def(slot, Box::new(node), arm.span).of(Type::Nil));
            }
            // a lent part is dropped by its owner, so it needs no name;
            // nor does a part of a value the arm leaves whole
            let named = match lend || (each_takes && !takes) {
                true => Ok(()),
                false => self.every_part_named(&pat, &value_ty, arm.span),
            };
            if let Err(error) = named {
                scope.close(depth, next);
                return Err(error);
            }
            let mut result = self.check(&arm.result, scope, result_ty.as_ref(), use_);
            // an arm that cannot say its type, as `[]` cannot, takes it
            // from the first later arm that can
            let unknown = matches!(
                &result,
                Err(error) if error.kind
                    == aba_core::errors::diagnostic::Kind::Error(Code::UnknownItemType)
            );
            if unknown && result_ty.is_none() {
                let later = arms.iter().skip(nodes.len() + 1);
                let hint = later
                    .filter_map(|arm| self.arm_type(arm, &value_ty, scope, depth, next, lend, use_))
                    .next();
                if let Some(hint) = hint {
                    result = self.check(&arm.result, scope, Some(&hint), use_);
                    result_ty = Some(hint);
                }
            }
            // an arm that changes one of its names: the names are parts of the value, each
            // lent to change. Checked so only when the arm needs it, as Rust works out
            let cannot_change = |error: &Diagnostic| {
                matches!(
                    error.kind,
                    aba_core::errors::diagnostic::Kind::Error(
                        Code::MutArgumentNotVar | Code::SetNotVar
                    )
                )
            };
            let mut borrows = Vec::new();
            if let (Err(error), Some(before)) = (&result, before)
                && cannot_change(error)
                && !parts.is_empty()
            {
                *scope = before;
                match self.lend_parts(value, &value_ty, &pat, &parts, arm.span, scope) {
                    Ok((bare, defs)) => {
                        pat = bare;
                        borrows = defs;
                        result = self.check(&arm.result, scope, result_ty.as_ref(), use_);
                    }
                    Err(why) => {
                        scope.close(depth, next);
                        let note = why.label.unwrap_or_default();
                        return Err(error.clone().note(format!(
                            "a pattern's names are parts of the matched value, which cannot change here: {note}"
                        )));
                    }
                }
            }
            let drops = self.drops_since(scope, depth);
            scope.close(depth, next);
            let (ty, node) = result?;
            taken.extend(borrows);
            let mut borrows = taken;
            let node = match borrows.is_empty() {
                true => node,
                // the arm's own forms follow the borrows in one block,
                // so each borrow ends at the last form that uses its name
                false => {
                    match node.kind {
                        NodeKind::Do(forms) => borrows.extend(forms),
                        kind => borrows.push(kind.of(node.ty)),
                    }
                    NodeKind::Do(borrows).of(ty.clone())
                }
            };
            let node = Self::scoped(node, drops);
            if result_ty.is_none() && ty != Type::Never {
                result_ty = Some(ty);
            }
            nodes.push((pat, node));
        }
        let complete = wild
            || match &value_ty {
                Type::Option(_) => covered.0 && covered.1,
                Type::Result(..) => covered.0 && covered.2,
                Type::Bool => covered.0 && covered.1,
                Type::Enum(def) => cases.len() == def.cases.len(),
                Type::Variant(def) => cases.len() == def.cases.len(),
                Type::Tuple(_) | Type::Nil => cases.contains(&0),
                _ => false,
            };
        if !complete {
            return Err(
                Diagnostic::error(Code::MatchNotExhaustive, "this match misses a case")
                    .at(value.span)
                    .label(format!("not every `{value_ty}` is covered"))
                    .help("add the missing case, or _ for everything else"),
            );
        }
        let ty = result_ty.unwrap_or(Type::Never);
        Ok(typed(
            ty,
            NodeKind::Match {
                value: Box::new(value_node),
                arms: nodes,
                span: value.span,
            },
        ))
    }

    /// A match whose pattern is a struct, as Rust's `let Entry { key, value } = e`:
    /// each field goes to a name, owned or lent when `lend`. It is the match's one arm.
    #[allow(clippy::too_many_arguments)]
    fn take_apart(
        &self,
        value: &Expr,
        whole: (Type, Node),
        arms: &[Arm],
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
        lend: bool,
    ) -> Checked {
        let (value_ty, value_node) = whole;
        let (arm, fields, name) = match arms {
            [arm] => match &arm.pattern {
                Pattern::Struct(name, fields) => (arm, fields, name),
                _ => unreachable!("one of the arms is a struct pattern"),
            },
            _ => {
                let other = arms
                    .iter()
                    .find(|arm| !matches!(arm.pattern, Pattern::Struct(..)));
                let at = other.or(arms.get(1)).map_or(value.span, |arm| arm.span);
                return Err(Diagnostic::error(Code::BadForm, "this arm can never run")
                    .at(at)
                    .label("a struct pattern always matches")
                    .help("keep the struct pattern alone, as the match's one arm"));
            }
        };
        let wrong = || {
            Diagnostic::error(
                Code::TypeMismatch,
                format!("`{name}` cannot match a `{value_ty}`"),
            )
            .at(arm.span)
            .label(format!("the value is a `{value_ty}`"))
            .help("use a pattern of that type, or _")
        };
        let Type::Struct(def) = &value_ty else {
            return Err(wrong());
        };
        let Found::Struct(key) = self.find(name, scope) else {
            return Err(self.unknown(arm.span, name));
        };
        let of = def.generic.of.as_ref().map(|(generic, _)| generic.as_str());
        if def.name != key && of != Some(key.as_str()) {
            return Err(wrong());
        }
        let owns_parts = !lend && self.needs_drop(&value_ty);
        if owns_parts {
            // its own drop! runs on the whole value, as rustc's E0509 says
            if self
                .impl_slot(crate::drops::DROP, &value_ty, "drop!")
                .is_some()
            {
                self.leave_to_rustc(
                    Diagnostic::error(
                        Code::UseAfterMove,
                        format!("a `{value_ty}` cannot be taken apart"),
                    )
                    .at(arm.span)
                    .label("its drop! runs on the whole value, so no part can leave it")
                    .help("read its fields where they are, or give a copy of one with clone"),
                )?;
            }
            // each part that is dropped goes to a name, which drops it
            let named = |field: &String| {
                let bound =
                    |(name, binder): &(String, Option<Binder>)| name == field && binder.is_some();
                fields.iter().any(bound)
            };
            let parts = def.fields.iter().zip(self.fields_of(def));
            let left = parts
                .filter(|(field, ty)| self.needs_drop(ty) && !named(field))
                .map(|(field, ty)| (field.clone(), ty))
                .next();
            if let Some((field, ty)) = left {
                self.leave_to_rustc(
                    Diagnostic::error(Code::UseAfterMove, format!("this leaves a `{ty}` unnamed"))
                        .at(arm.span)
                        .label("it needs dropping, so the arm must own it")
                        .help(format!("name it in the pattern: ({name} :{field} name)")),
                )?;
            }
        }
        let (depth, next) = (scope.locals.len(), scope.next_slot);
        let mut steps = Vec::new();
        // a value read where it is, is read once for each field; one made
        // here, or taken, is kept under a name of the checker's own first
        let read = match lend {
            true => value_node,
            false => {
                let kept: Rc<str> = format!(" whole{}", scope.next_slot).into();
                let slot = scope.bind(&kept, value_ty.clone(), false);
                // its parts are the names' now: they drop them, not this
                if owns_parts && let Some(local) = scope.locals.last_mut() {
                    local.lent = true;
                }
                steps.push(NodeKind::Def(slot, Box::new(value_node), value.span).of(Type::Nil));
                NodeKind::Use {
                    place: Place::Local(slot),
                    named: Named {
                        written: kept.clone(),
                        held: kept,
                        span: value.span,
                    },
                    gives: false,
                    takes: false,
                }
                .of(value_ty.clone())
            }
        };
        let mut seen: Vec<&String> = Vec::new();
        for (field, binder) in fields {
            let Some((index, field_ty)) = self.field_of(def, field) else {
                scope.close(depth, next);
                return Err(self.unknown_field(def, field, arm.span));
            };
            // two names for one field would be two owners of one value
            if seen.contains(&field) {
                scope.close(depth, next);
                return Err(
                    Diagnostic::error(Code::BadForm, format!("`:{field}` is named twice"))
                        .at(arm.span)
                        .label("a field goes to one name")
                        .help("name each field once"),
                );
            }
            seen.push(field);
            let Some(binder) = binder else {
                continue;
            };
            let ty = match lend {
                true => crate::builtins::lent(field_ty),
                false => field_ty,
            };
            let part = NodeKind::Field(Box::new(read.clone()), index as u32).of(ty.clone());
            let slot = scope.bind(&binder.name, ty, false);
            steps.push(NodeKind::Def(slot, Box::new(part), binder.span).of(Type::Nil));
        }
        let result = self.check(&arm.result, scope, expected, use_);
        let drops = self.drops_since(scope, depth);
        scope.close(depth, next);
        let (ty, node) = result?;
        steps.push(node);
        let taken = NodeKind::Do(steps).of(ty.clone());
        Ok(typed(ty, Self::scoped(taken, drops).kind))
    }

    /// One pattern against the matched type. `covered` records, in order: Some, true
    /// or Ok; None or false; Err. `cases` records the enum or variant cases matched.
    fn check_pattern(
        &self,
        pattern: &Pattern,
        span: Span,
        ty: &Type,
        scope: &mut Scope,
        covered: &mut (bool, bool, bool),
        cases: &mut HashSet<usize>,
    ) -> Result<Pat, Diagnostic> {
        let wrong = |what: &str| {
            Diagnostic::error(
                Code::TypeMismatch,
                format!("`{what}` cannot match a `{ty}`"),
            )
            .at(span)
            .label(format!("the value is a `{ty}`"))
            .help("use a pattern of that type, or _")
        };
        let wrapped = |wrap: Wrap, inner: &Type, binder: &Option<Binder>, scope: &mut Scope| {
            let slot = binder
                .as_ref()
                .map(|b| scope.bind(&b.name, inner.clone(), false));
            Pat::Wrapped(wrap, slot)
        };
        Ok(match (pattern, ty) {
            (Pattern::Wild, _) => Pat::Wild,
            (Pattern::Tuple(binders), Type::Nil) if binders.is_empty() => {
                cases.insert(0);
                Pat::Case(0, Vec::new())
            }
            (Pattern::Tuple(binders), Type::Tuple(types)) => {
                if binders.len() != types.len() {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("this tuple has {} positions", types.len()),
                    )
                    .at(span)
                    .help("name each position, or use _ to skip one"));
                }
                cases.insert(0);
                let slots = binders
                    .iter()
                    .zip(types)
                    .map(|(binder, ty)| {
                        binder
                            .as_ref()
                            .map(|binder| scope.bind(&binder.name, ty.clone(), false))
                    })
                    .collect();
                Pat::Case(0, slots)
            }
            (Pattern::Tuple(_), _) => return Err(wrong("tuple")),
            (Pattern::Case(name, binders), _) => {
                let Some(case) = self.find_case(name, span) else {
                    return Err(self.unknown(span, name));
                };
                match (case?, ty) {
                    (Case::Enum(def, index), Type::Enum(of)) if def == *of => {
                        if !binders.is_empty() {
                            return Err(Diagnostic::error(
                                Code::BadForm,
                                format!("`{name}` holds no values"),
                            )
                            .at(span)
                            .help(format!("match it bare: {name}")));
                        }
                        cases.insert(index);
                        Pat::Case(index as u32, Vec::new())
                    }
                    (Case::Variant(def, index), Type::Variant(of)) if of.family() == def.name => {
                        let types = &self.cases_of(of)[index];
                        if binders.len() != types.len() {
                            return Err(Diagnostic::error(
                                Code::BadForm,
                                format!("`{name}` holds {}", values(types.len())),
                            )
                            .at(span)
                            .label(format!("{} named here", binders.len()))
                            .help("name each value, or _ for one you skip"));
                        }
                        cases.insert(index);
                        let slots = binders
                            .iter()
                            .zip(types)
                            .map(|(binder, ty)| {
                                binder
                                    .as_ref()
                                    .map(|b| scope.bind(&b.name, ty.clone(), false))
                            })
                            .collect();
                        Pat::Case(index as u32, slots)
                    }
                    _ => return Err(wrong(name)),
                }
            }
            (Pattern::None, Type::Option(_)) => {
                covered.1 = true;
                Pat::None
            }
            (Pattern::Some(binder), Type::Option(item)) => {
                covered.0 = true;
                wrapped(Wrap::Some, item, binder, scope)
            }
            (Pattern::Ok(binder), Type::Result(ok, _)) => {
                covered.0 = true;
                wrapped(Wrap::Ok, ok, binder, scope)
            }
            (Pattern::Err(binder), Type::Result(_, err)) => {
                covered.2 = true;
                wrapped(Wrap::Err, err, binder, scope)
            }
            (Pattern::Literal(literal), _) => {
                let (lit_ty, node) = self.check(literal, scope, Some(ty), Use::Read)?;
                let NodeKind::Const(value) = node.kind else {
                    unreachable!("a literal pattern checks to a constant");
                };
                if lit_ty == Type::Bool {
                    match value {
                        Const::Bool(true) => covered.0 = true,
                        _ => covered.1 = true,
                    }
                }
                Pat::Literal(value)
            }
            (Pattern::Struct(name, _), _) => return Err(wrong(name)),
            (Pattern::None, _) => return Err(wrong("None")),
            (Pattern::Some(_), _) => return Err(wrong("Some")),
            (Pattern::Ok(_), _) => return Err(wrong("Ok")),
            (Pattern::Err(_), _) => return Err(wrong("Err")),
        })
    }

    /// Checks a `fn`. One that changes a name from around it is checked again with
    /// the name captured as a `Ref<mut>`, as a Rust closure captures by `&mut`.
    pub(super) fn check_fn(
        &self,
        function: &FnExpr,
        expected: Option<&FnType>,
        span: Span,
        name: Option<&str>,
        outer: &mut Scope,
    ) -> Result<(Type, Rc<FnNode>, Vec<Node>), Diagnostic> {
        let mut changes: Vec<String> = Vec::new();
        let mut first: Option<Diagnostic> = None;
        loop {
            self.wanted_capture.borrow_mut().take();
            let mut attempt = outer.clone();
            let checked =
                self.check_fn_changing(function, expected, span, name, &mut attempt, &changes);
            let error = match checked {
                Ok(done) => {
                    *outer = attempt;
                    return Ok(done);
                }
                Err(error) => error,
            };
            let wanted = self.wanted_capture.borrow_mut().take();
            let cannot_change = matches!(
                error.kind,
                aba_core::errors::diagnostic::Kind::Error(
                    Code::MutArgumentNotVar | Code::SetNotVar
                )
            );
            match wanted {
                // the name is visible around the fn: borrow it to change
                Some(wanted)
                    if cannot_change
                        && !changes.contains(&wanted)
                        && outer.visible().iter().any(|(n, _)| *n == wanted) =>
                {
                    first.get_or_insert(error);
                    changes.push(wanted);
                }
                // the name is one the code around this fn captured in
                // its turn: that fn is the one to borrow it first
                Some(wanted) if changes.contains(&wanted) => {
                    *self.wanted_capture.borrow_mut() = Some(wanted);
                    return Err(first.unwrap_or(error));
                }
                // a name around the fn that cannot change says so first; one that can, in
                // a fn with something else wrong, says what that is
                _ => {
                    let not_var = error.kind
                        == aba_core::errors::diagnostic::Kind::Error(Code::MutArgumentNotVar);
                    return Err(match first {
                        Some(first) if not_var => first,
                        _ => error,
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_fn_changing(
        &self,
        function: &FnExpr,
        expected: Option<&FnType>,
        span: Span,
        name: Option<&str>,
        outer: &mut Scope,
        changes: &[String],
    ) -> Result<(Type, Rc<FnNode>, Vec<Node>), Diagnostic> {
        if let Some(expected) = expected
            && expected.params.len() != function.params.len()
        {
            let name = name.unwrap_or("this fn");
            return Err(Diagnostic::error(
                Code::ContractMismatch,
                format!("`{name}` does not match its contract"),
            )
            .at(span)
            .label(format!(
                "{} here, {} in the contract",
                function.params.len(),
                expected.params.len()
            ))
            .help("give it one parameter per type in the contract"));
        }
        if let Some(last) = function.body.last()
            && matches!(last.kind, ExprKind::Return(_))
        {
            return Err(
                Diagnostic::error(Code::ReturnAtEnd, "`return` as the last form")
                    .at(last.span)
                    .label("the last form is already the result")
                    .help("drop the return and keep the value"),
            );
        }
        // a lambda passed to a generic function may know its parameter
        // types but not yet its result
        let ret = expected
            .map(|e| e.ret.clone())
            .filter(|ret| !crate::generics::unknown_in(ret));
        let returns = match &ret {
            Some(ret) => Returns::Known(ret.clone()),
            None => Returns::Unknown,
        };
        // a fn with no contract that leaves early is looked at twice: once to find
        // its result type, as Rust works a closure's out, then for good
        let finding = ret.is_none() && function.body.iter().any(Expr::may_leave);
        let mut scope = Scope::new(returns);
        scope.owns = function.owns;
        scope.once = function.once;
        scope.enclosing = outer.visible();
        scope.type_names = outer.type_names.clone();
        let mut params = Vec::new();
        for (index, binder) in function.params.iter().enumerate() {
            let (mode, ty) = match (expected, &binder.ty) {
                (Some(expected), written) => {
                    let ty = expected.params[index].ty.clone();
                    // a type written on the parameter says the same
                    if let Some(text) = written {
                        let said = self.resolve_local(text, binder.span, &scope)?;
                        if !said.same_but_sources(&ty) && !crate::generics::unknown_in(&ty) {
                            return Err(mismatch(
                                binder.span,
                                "this parameter has another type",
                                &ty,
                                &said,
                            ));
                        }
                    }
                    (expected.params[index].mode, ty)
                }
                (None, Some(text)) => (Mode::Read, self.resolve_local(text, binder.span, &scope)?),
                (None, None) => {
                    let param = &binder.name;
                    return Err(Diagnostic::error(
                        Code::UntypedParameter,
                        format!("`{param}` has no type"),
                    )
                    .at(binder.span)
                    .label("a fn with no contract types each parameter")
                    .help(format!("write it as {param}:i64, with its type")));
                }
            };
            scope.bind(&binder.name, ty.clone(), mode != Mode::Read);
            // read and mut parameters are the caller's to drop
            if let Some(local) = scope.locals.last_mut() {
                local.lent = mode != Mode::Own;
            }
            let source = expected.and_then(|e| e.params[index].source.clone());
            params.push(Param { mode, ty, source });
        }
        scope.params = params.clone();
        // a name the fn changes is captured as a borrow of it, and read
        // from a name of the fn's own from its first form on
        let mut borrowed = Vec::new();
        // what a fn made with `own` takes and changes: kept in the fn between calls,
        // as the state of Rust's `move || { n += 1; n }`
        let mut state: Vec<(u32, Slot)> = Vec::new();
        let mut owned: Vec<String> = Vec::new();
        for changed in changes {
            let found = scope.enclosing.iter().find(|(n, _)| n == changed);
            let Some((_, ty)) = found.cloned() else {
                continue;
            };
            if function.owns && !matches!(ty, Type::Ref { .. }) {
                // what it owns may hold a borrow, as the `words` of Rust's
                // `move || words.pop()` may. A borrow to change is the one thing a fn cannot take
                if ty.holds_mut_borrow() {
                    self.leave_to_rustc(bad_borrow(
                        span,
                        &format!("a fn cannot own `{changed}` and change it"),
                        &format!(
                            "a `{ty}` holds a borrow to change, which goes nowhere the checker cannot follow it"
                        ),
                        "leave out own: the fn then borrows the name, and is used where it lives",
                    ))?;
                }
                let index = scope.capture(changed, &ty);
                let slot = scope.bind(changed, ty.clone(), true);
                // it goes back to the fn as the call ends: it cannot be
                // given away, and nothing drops it here
                if let Some(local) = scope.locals.last_mut() {
                    local.lent = true;
                }
                state.push((index, slot));
                owned.push(changed.clone());
                continue;
            }
            let borrow = match ty {
                Type::Ref { mutable: true, .. } => ty,
                other => Type::Ref {
                    mutable: true,
                    source: None,
                    inner: Box::new(other.read().clone()),
                },
            };
            let index = scope.capture(changed, &borrow);
            let slot = scope.bind(changed, borrow.clone(), false);
            scope.changed.push(slot);
            if let Some(local) = scope.locals.last_mut() {
                local.lent = true;
            }
            let read = NodeKind::Captured(index).of(borrow);
            borrowed.push(NodeKind::Def(slot, Box::new(read), span).of(Type::Nil));
        }
        let ret = match (finding, ret) {
            (true, None) => {
                let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
                let mut look = scope.clone();
                look.returns = Returns::Finding(seen.clone());
                let found = self.check_body(&function.body, &mut look, None, Use::Move);
                let found = match found {
                    Ok((ty, _)) if ty != Type::Never => Some(ty),
                    // the body ends with an `(Ok a)` or an `(Err e)` alone, or never ends:
                    // what it returns early says the rest of the `Result`
                    _ => {
                        let last = function.body.last();
                        let tail = last.and_then(|last| self.half_of(last, &look));
                        let mut all = seen.borrow().clone();
                        all.extend(tail);
                        whole_of(&all)
                    }
                };
                // a borrow to change as a result needs a contract to say
                // what it points into
                let found = found.filter(|ty| !ty.holds_mut_borrow());
                if let Some(found) = &found {
                    scope.returns = Returns::Known(found.clone());
                }
                found
            }
            (_, ret) => ret,
        };
        let (body_ty, body) = match &ret {
            Some(ret @ Type::Ref { .. }) => {
                let body = self.check_ref_body(function, &params, ret, &mut scope)?;
                // what the function was given with own, and what it made,
                // go at its end: the borrow points into a lent parameter
                (ret.clone(), Self::scoped(body, self.drops_since(&scope, 0)))
            }
            _ => {
                let (ty, body) =
                    self.check_body(&function.body, &mut scope, ret.as_ref(), Use::Move)?;
                // what the function was given with own goes at its end
                (ty, Self::scoped(body, self.drops_since(&scope, 0)))
            }
        };
        outer.uses.extend(scope.uses);
        if ret.is_none() && body_ty.holds_mut_borrow() {
            self.leave_to_rustc(bad_borrow(
                span,
                "a fn with no contract gives a changeable borrow",
                "where it points cannot be checked",
                "give the fn a contract whose result is Ref<mut ...>",
            ))?;
        }
        // each captured name is read where the fn is made: from the outer
        // code's locals, or captured by it in turn
        let mut captured = Vec::with_capacity(scope.captures.len());
        for (name, _) in &scope.captures {
            let node = if owned.contains(name) {
                // the fn takes it to change it: it must be a name that
                // may change, as Rust's `move` closure needs a `let mut`
                match self.find(name, outer) {
                    Found::Local { mutable: true, .. } => {}
                    _ => {
                        self.leave_to_rustc(
                            Diagnostic::error(Code::SetNotVar, format!("`{name}` cannot change"))
                                .at(span)
                                .label("a fn that owns it changes it, and it is not a var here")
                                .help(format!(
                                    "make it with var, right around the fn: (var {name} ...)"
                                )),
                        )?;
                    }
                }
                self.name(name, span, outer, Use::Move)?.1
            } else if changes.contains(name) {
                // the borrow is made where the fn is: the name must be
                // one that may change there
                let whole = Expr {
                    kind: ExprKind::Name(name.clone()),
                    span,
                };
                self.lend_to_change(&whole, Vec::new(), None, span, outer)?
                    .1
            } else if function.owns {
                // `own` takes what the fn only reads, too
                self.name(name, span, outer, Use::Move)?.1
            } else {
                self.name(name, span, outer, Use::Read)?.1
            };
            captured.push(node);
        }
        // the fn's own names for what it borrowed come before its forms
        let body = match borrowed.is_empty() {
            true => body,
            false => {
                let ty = body.ty.clone();
                borrowed.push(body);
                NodeKind::Do(borrowed).of(ty)
            }
        };
        let ret = ret.unwrap_or(body_ty);
        // a fn made with `own` that took a value with a `drop!` drops it
        // when the fn itself is dropped, so it has one holder
        let drops: Vec<(u32, Hook)> = match function.owns {
            true => scope
                .captures
                .iter()
                .enumerate()
                .map(|(index, (_, ty))| (index as u32, self.drop_hook(ty)))
                .filter(|(_, hook)| !matches!(hook, Hook::Plain))
                .collect(),
            false => Vec::new(),
        };
        let ty = Type::Function(Rc::new(FnType {
            params: params.clone(),
            ret: ret.clone(),
            // a call changes what the fn owns
            changes: !state.is_empty(),
            source: None,
            owns: !drops.is_empty(),
            once: function.once,
        }));
        let node = FnNode {
            name: name.map(Rc::from),
            slots: scope.max_slot,
            params: params.len() as u32,
            owns: params.iter().map(|p| p.mode == Mode::Own).collect(),
            changes: params.iter().map(|p| p.mode == Mode::Mut).collect(),
            captured: scope.captures.iter().map(|(_, ty)| ty.clone()).collect(),
            drops,
            sources: params.iter().map(|p| p.source.clone()).collect(),
            locals: scope.bound,
            ret,
            state,
            body,
        };
        Ok((ty, Rc::new(node), captured))
    }

    /// A `fn` as a value: a plain function, or a closure holding the names
    /// it captured.
    pub(super) fn check_closure(
        &self,
        function: &FnExpr,
        expected: Option<&FnType>,
        span: Span,
        scope: &mut Scope,
    ) -> Checked {
        let (ty, function, captured) = self.check_fn(function, expected, span, None, scope)?;
        let node = if captured.is_empty() {
            NodeKind::Function(function)
        } else {
            NodeKind::MakeClosure(function, captured)
        };
        Ok(typed(ty, node))
    }

    fn check_call(
        &self,
        head: &Expr,
        args: &[Expr],
        (span, explicit_unsafe): (Span, bool),
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Checked {
        if let ExprKind::Name(name) = &head.kind {
            match name.as_str() {
                "Some" | "Ok" | "Err" => return self.check_wrap(name, args, span, scope, expected),
                "Bytes" if args.is_empty() => {
                    let none = NodeKind::Const(Const::UInt(0)).of(Type::Usize);
                    let empty = NodeKind::Builtin {
                        op: Op::ToBytes,
                        args: vec![none],
                        span,
                    };
                    return Ok(typed(Type::Bytes, empty));
                }
                "char" | "str" | "Bytes" => {
                    return self.check_conversion(name, args, span, scope);
                }
                number if Type::number_named(number).is_some() => {
                    return self.check_conversion(name, args, span, scope);
                }
                _ => {}
            }
            if let Some(case) = self.find_case(name, head.span) {
                return self.check_case_call(name, case?, args, span, scope, expected);
            }
            match self.find(name, scope) {
                Found::Global {
                    key,
                    slot,
                    ty: Type::Function(function),
                    ..
                } if explicit_unsafe
                    && self
                        .contracts
                        .get(&key)
                        .is_some_and(|contract| contract.unsafe_call) =>
                {
                    let named = aba_core::trees::resolved::Named {
                        written: name.as_str().into(),
                        held: key.as_str().into(),
                        span: head.span,
                    };
                    scope.uses.insert(key);
                    let callee = NodeKind::Use {
                        place: Place::Global(slot),
                        named,
                        gives: false,
                        takes: false,
                    }
                    .of(Type::Function(function.clone()));
                    return self.check_args(name, callee, &function, args, span, scope);
                }
                Found::Builtin => return self.check_builtin(name, args, span, scope, expected),
                Found::Struct(key) => {
                    let def = self.structs[&key].clone();
                    return self.check_struct(&def, args, span, scope, expected);
                }
                Found::Generic(key) => {
                    return self.check_generic_call(&key, args, span, scope, expected);
                }
                Found::Method(key) => {
                    let trait_name = &self.methods[&key];
                    return self.check_trait_call(&key, trait_name, args, span, scope);
                }
                _ => {}
            }
        }
        let (ty, callee) = self.check_read(head, scope)?;
        let Type::Function(function) = ty else {
            return Err(
                Diagnostic::error(Code::TypeMismatch, "this is not a function")
                    .at(head.span)
                    .label(format!("a `{ty}`"))
                    .help("call a function: (double 2)"),
            );
        };
        let name = match &head.kind {
            ExprKind::Name(name) => name.clone(),
            _ => "this fn".to_string(),
        };
        // a call changes what a `(fn mut ..)` owns: a named one is called through a
        // place that may change, as Rust's `FnMut` is. One made at the call is its own
        if function.changes {
            let (root, _) = self.get_chain(head, scope);
            if matches!(root.kind, ExprKind::Name(_)) {
                let mut probe = scope.clone();
                self.place(head, &mut probe).map_err(|error| {
                    error.note("calling a (fn mut ..) changes what it owns".to_string())
                })?;
            }
        }
        self.check_args(&name, callee, &function, args, span, scope)
    }

    fn plain_c_callback(&self, node: &Node) -> bool {
        match &node.kind {
            NodeKind::Function(function) | NodeKind::MakeClosure(function, _) => {
                function.captured.is_empty()
            }
            NodeKind::Use {
                place: Place::Global(_),
                named,
                ..
            } => self
                .globals
                .get(named.held.as_ref())
                .is_some_and(|global| global.plain_function),
            NodeKind::Scoped { body, .. } => self.plain_c_callback(body),
            _ => false,
        }
    }

    pub(super) fn check_args(
        &self,
        name: &str,
        callee: Node,
        function: &FnType,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
    ) -> Checked {
        let name = name.to_string();
        if function.params.len() != args.len() {
            return Err(count_error(span, &name, &plural(function.params.len())));
        }
        let c_parameters = match &callee.kind {
            NodeKind::Use {
                place: Place::Global(_),
                named,
                ..
            } => self
                .contracts
                .get(named.held.as_ref())
                .and_then(|contract| match &contract.link {
                    Some(Link::C { params, .. }) => Some(params),
                    _ => None,
                }),
            _ => None,
        };
        let mut nodes = Vec::with_capacity(args.len());
        let mut held = Vec::new();
        let later = Self::to_hold(&args.iter().collect::<Vec<_>>());
        for (index, ((param, arg), later_leaves)) in
            function.params.iter().zip(args).zip(later).enumerate()
        {
            let wrong = |found: &Type| {
                let mut error = Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
                    .at(arg.span)
                    .label(format!("expected `{}`, found `{found}`", param.ty))
                    .help(format!("pass a `{}` here", param.ty));
                if let Some(contract) = self.contracts.get(&name) {
                    error = error.note(format!("`{name}` is {}", contract.head));
                }
                error
            };
            let node = match param.mode {
                Mode::Mut => {
                    let (place, ty, target) = self.place(arg, scope)?;
                    // a name typed by a later use is typed by the
                    // function it is lent to, to change
                    if let Type::Struct(required) = &param.ty
                        && required.is_field_requirement()
                    {
                        self.check_required_fields(required, &ty, arg.span)?;
                    } else if !ty.same_but_sources(&param.ty) && !self.learns(&ty, &param.ty) {
                        return Err(wrong(&ty));
                    }
                    Arg::Lend(place, target)
                }
                mode => {
                    // a borrow that only reads is copied in, whoever takes it: a name given to
                    // an `own Ref<^a str>` is lent, as Rust's `or_else(o, &d)` leaves `d` usable
                    let borrowed = matches!(param.ty, Type::Ref { mutable: false, .. });
                    let use_ = if mode == Mode::Own && !borrowed {
                        Use::Move
                    } else {
                        Use::Read
                    };
                    // an item by its index, where the parameter asks for
                    // one: the item where it is, as Rust's `size(&ws[1])`
                    let item = match &param.ty {
                        Type::Ref {
                            mutable: false,
                            inner,
                            ..
                        } => self.item_lent(arg, Some(inner), scope)?,
                        wanted if wanted.is_copy() || use_ == Use::Read => self
                            .item_lent(arg, Some(wanted), scope)?
                            .map(|(lent, node)| strip(lent, node, arg.span)),
                        _ => None,
                    };
                    let (found, node) = match item {
                        Some(item) => item,
                        None => self.infer(arg, scope, Some(&param.ty), use_)?,
                    };
                    let (found, node) = self.passed(&param.ty, found, node, arg.span, use_)?;
                    if let Some(CType::Callback { context, .. }) =
                        c_parameters.and_then(|params| params.get(index))
                    {
                        if matches!(&found, Type::Function(function) if function.once) {
                            return Err(Diagnostic::error(
                                Code::WrongArgumentType,
                                "C callbacks must be callable more than once",
                            )
                            .at(arg.span));
                        }
                        if context.is_none() && !self.plain_c_callback(&node) {
                            return Err(Diagnostic::error(Code::WrongArgumentType, "a C callback without a context must be a noncapturing Aba function")
                                .at(arg.span)
                                .help("pass a plain function, or use a C binding with :callback-context"));
                        }
                    }
                    // a parameter that asks for a borrow is lent a value
                    // that has a name, as Rust's `px(&pt)` is
                    let (found, node) = match &param.ty {
                        Type::Ref {
                            mutable: false,
                            inner,
                            ..
                        } if !matches!(found, Type::Ref { .. })
                            && found != Type::Never
                            && found.fits(inner) =>
                        {
                            // a value made here is held under a checker's name, which drops it when
                            // the block ends, and that name is lent
                            let made = !lasts(&node) && !matches!(node.kind, NodeKind::Captured(_));
                            match made {
                                true => {
                                    let (def, read) =
                                        self.kept_here(found.clone(), node, arg.span, scope);
                                    let (lent, read) = self.lent_here(found, read, arg.span)?;
                                    typed(lent.clone(), NodeKind::Do(vec![def, read]))
                                }
                                false => self.lent_here(found, node, arg.span)?,
                            }
                        }
                        _ => (found, node),
                    };
                    if use_ == Use::Move {
                        self.not_copied(&found, &node, arg.span, scope)?;
                    }
                    if let Type::Struct(required) = &param.ty
                        && required.is_field_requirement()
                    {
                        self.check_required_fields(required, &found, arg.span)?;
                    } else if !self.settles(&found, &param.ty) {
                        return Err(wrong(&found));
                    }
                    let node = match mode {
                        Mode::Read => self.kept_to_read(&found, node, arg.span, scope)?,
                        _ => node,
                    };
                    Arg::Value(self.hold_if_leaving(node, later_leaves, arg.span, scope, &mut held))
                }
            };
            nodes.push(node);
        }
        let ty = function.ret.outside_contract();
        let call = NodeKind::Call {
            callee: Box::new(callee),
            args: nodes,
            span,
        };
        let node = Self::with_held(held, call.of(ty.clone()));
        Ok((ty, node))
    }

    /// `select`: each case waits for a take or a send; the first ready
    /// runs its result, and every result has one type.
    fn check_select(
        &self,
        cases: &[SelectCase],
        default: Option<&Expr>,
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
        use_: Use,
    ) -> Checked {
        let mut result_ty: Option<Type> = expected.cloned();
        let mut checked = Vec::with_capacity(cases.len());
        let item_of =
            |this: &Self, chan: &Expr, scope: &mut Scope| -> Result<(Type, Node), Diagnostic> {
                let (ty, node) = this.check_read(chan, scope)?;
                match ty.read() {
                    Type::Chan(item) => Ok((item.as_ref().clone(), node)),
                    _ => Err(
                        Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
                            .at(chan.span)
                            .label(format!("expected a `Chan`, found `{ty}`"))
                            .help("select waits on channels"),
                    ),
                }
            };
        let mut result =
            |this: &Self, node_result: &Expr, scope: &mut Scope| -> Result<Node, Diagnostic> {
                let (ty, node) = this.check(node_result, scope, result_ty.as_ref(), use_)?;
                if result_ty.is_none() && ty != Type::Never {
                    result_ty = Some(ty);
                }
                Ok(node)
            };
        for case in cases {
            let (depth, next) = (scope.locals.len(), scope.next_slot);
            let (op, node) = match &case.op {
                SelectOp::Take(binder, chan) => {
                    let (item, chan) = item_of(self, chan, scope)?;
                    let slot = binder.as_ref().map(|b| scope.bind(&b.name, item, false));
                    let op = SelectNode {
                        chan,
                        value: None,
                        slot,
                    };
                    let node = result(self, &case.result, scope);
                    (op, node)
                }
                SelectOp::Send(chan, value) => {
                    let (item, chan) = item_of(self, chan, scope)?;
                    let (found, value_node) = self.given_to_channel(value, &item, scope)?;
                    if !found.fits(&item) {
                        return Err(Diagnostic::error(
                            Code::WrongArgumentType,
                            "wrong argument type",
                        )
                        .at(value.span)
                        .label(format!("expected `{item}`, found `{found}`"))
                        .help(format!("this channel carries `{item}`")));
                    }
                    let op = SelectNode {
                        chan,
                        value: Some(value_node),
                        slot: None,
                    };
                    (op, result(self, &case.result, scope))
                }
            };
            scope.close(depth, next);
            checked.push((op, node?));
        }
        let default = match default {
            Some(other) => Some(Box::new(result(self, other, scope)?)),
            None => None,
        };
        let ty = result_ty.unwrap_or(Type::Never);
        Ok(typed(
            ty,
            NodeKind::Select {
                cases: checked,
                default,
                span,
            },
        ))
    }

    /// `(try x)`: a match that gives what `Ok` or `Some` holds, and returns
    /// an `Err` or `None` from the function as it is.
    fn check_try(&self, value: &Expr, span: Span, scope: &mut Scope) -> Checked {
        let (ty, value_node) = self.check(value, scope, None, Use::Move)?;
        let ret = match &scope.returns {
            Returns::Known(ret) => ret.clone(),
            _ => {
                return Err(Diagnostic::error(Code::BadForm, "`try` outside a function")
                    .at(span)
                    .label("it returns from the function it is in")
                    .help("use try inside a function whose contract returns a Result or Option"));
            }
        };
        let cannot = |label: String| {
            Diagnostic::error(Code::TypeMismatch, "`try` cannot pass this on")
                .at(value.span)
                .label(label)
                .help("try a Result in a function returning a Result with the same error, or an Option in one returning an Option")
        };
        // what the function holds goes when try passes the error on
        let leaving = self.drops_since(scope, 0);
        // the slots the inside goes in; their names cannot be written
        let (depth, next) = (scope.locals.len(), scope.next_slot);
        let (ok_ty, arms) = match (&ty, &ret) {
            (Type::Result(ok, err), Type::Result(_, want)) if err.fits(want) => {
                let kept = scope.bind(" try ok", (**ok).clone(), false);
                let passed = scope.bind(" try err", (**err).clone(), false);
                let passed_on = NodeKind::Local(passed).of((**err).clone());
                let back = NodeKind::Wrap(Wrap::Err, Box::new(passed_on)).of(ret.clone());
                let arms = vec![
                    (
                        Pat::Wrapped(Wrap::Ok, Some(kept)),
                        NodeKind::Local(kept).of((**ok).clone()),
                    ),
                    (
                        Pat::Wrapped(Wrap::Err, Some(passed)),
                        NodeKind::Return(Box::new(Self::scoped(back, leaving.clone())))
                            .of(Type::Never),
                    ),
                ];
                ((**ok).clone(), arms)
            }
            (Type::Option(item), Type::Option(_)) => {
                let kept = scope.bind(" try some", (**item).clone(), false);
                let none = NodeKind::Const(Const::None).of(ret.clone());
                let arms = vec![
                    (
                        Pat::Wrapped(Wrap::Some, Some(kept)),
                        NodeKind::Local(kept).of((**item).clone()),
                    ),
                    (
                        Pat::None,
                        NodeKind::Return(Box::new(Self::scoped(none, leaving.clone())))
                            .of(Type::Never),
                    ),
                ];
                ((**item).clone(), arms)
            }
            (Type::Result(_, err), Type::Result(_, want)) => {
                return Err(cannot(format!(
                    "an error of `{err}`, but the function returns `{want}`"
                )));
            }
            _ => return Err(cannot(format!("a `{ty}`, in a function returning `{ret}`"))),
        };
        scope.close(depth, next);
        let node = NodeKind::Match {
            value: Box::new(value_node),
            arms,
            span,
        };
        Ok(typed(ok_ty, node))
    }

    /// What a `Type/Case` name refers to, if its type is an enum or variant.
    fn find_case(&self, name: &str, span: Span) -> Option<Result<Case, Diagnostic>> {
        let (written, case_name) = name.rsplit_once('/')?;
        let type_name = &match self.qualify(written) {
            Ok(key) => key,
            Err(ambiguous) => return Some(Err(ambiguous.at(span))),
        };
        let unknown = |cases: Vec<&String>| {
            let names: Vec<String> = cases.iter().map(|c| format!("{type_name}/{c}")).collect();
            Diagnostic::error(
                Code::UnknownName,
                format!("`{type_name}` has no case `{case_name}`"),
            )
            .at(span)
            .label("not one of its cases")
            .help(format!("its cases are {}", names.join(" ")))
        };
        if let Some(def) = self.enums.get(type_name) {
            return Some(match def.case(case_name) {
                Some(index) => Ok(Case::Enum(def.clone(), index)),
                None => Err(unknown(def.cases.iter().map(|(c, _)| c).collect())),
            });
        }
        let def = self.variants.get(type_name)?;
        Some(match def.case(case_name) {
            Some(index) => Ok(Case::Variant(def.clone(), index)),
            None => Err(unknown(def.cases.iter().collect())),
        })
    }

    fn check_case_call(
        &self,
        name: &str,
        case: Case,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Checked {
        let Case::Variant(def, index) = case else {
            return Err(
                Diagnostic::error(Code::TypeMismatch, "this is not a function")
                    .at(span)
                    .label(format!("`{name}` is an enum name"))
                    .help(format!("use it bare: {name}")),
            );
        };
        let types = &self.cases_of(&def)[index];
        if types.is_empty() || types.len() != args.len() {
            let takes = if types.is_empty() {
                format!("no values; write it bare: {name}")
            } else {
                values(types.len())
            };
            return Err(count_error(span, name, &takes));
        }
        let (def, nodes) = if def.generic.params.is_empty() {
            let mut nodes = Vec::with_capacity(args.len());
            let later = Self::to_hold(&args.iter().collect::<Vec<_>>());
            for ((arg, ty), later_leaves) in args.iter().zip(types).zip(later) {
                let (_, node) = self.check(arg, scope, Some(ty), Use::Move)?;
                let mut held = Vec::new();
                let node = self.hold_if_leaving(node, later_leaves, arg.span, scope, &mut held);
                scope.prelude.extend(held);
                // as a struct's field: a value a case holds that borrows is marked with
                // the type the case gives it, in the variant's own source names
                let node = match !ty.sources().is_empty() {
                    true => {
                        let body = Box::new(node);
                        let drops = Vec::new();
                        NodeKind::Scoped { body, drops }.of(ty.clone())
                    }
                    false => node,
                };
                nodes.push(node);
            }
            (def, nodes)
        } else {
            self.check_generic_case(&def, index, args, span, scope, expected)?
        };
        Ok(typed(
            Type::Variant(def.clone()),
            NodeKind::MakeVariant(def, index as u32, nodes),
        ))
    }

    fn check_wrap(
        &self,
        name: &str,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Checked {
        let [arg] = args else {
            return Err(count_error(span, name, "1 argument"));
        };
        let (wrap, inner_expected) = match (name, expected) {
            ("Some", Some(Type::Option(item))) => (Wrap::Some, Some(item.as_ref().clone())),
            ("Some", _) => (Wrap::Some, None),
            ("Ok", Some(Type::Result(ok, _))) => (Wrap::Ok, Some(ok.as_ref().clone())),
            ("Err", Some(Type::Result(_, err))) => (Wrap::Err, Some(err.as_ref().clone())),
            ("Ok", _) if self.reading_ahead() => (Wrap::Ok, None),
            ("Err", _) if self.reading_ahead() => (Wrap::Err, None),
            (word, _) => {
                return Err(unknown_item(
                    span,
                    &format!("this `{word}`"),
                    "use it where the Result type is known, like a contract's result",
                ));
            }
        };
        let (inner, node) = self.check(arg, scope, inner_expected.as_ref(), Use::Move)?;
        let ty = match (wrap, expected) {
            (Wrap::Some, _) => Type::Option(Box::new(inner)),
            (_, Some(ty @ Type::Result(..))) => ty.clone(),
            // read ahead, the half nothing said stands open
            (Wrap::Ok, _) => match self.open_type() {
                Some(other) => Type::Result(Box::new(inner), Box::new(other)),
                None => unreachable!("Ok and Err need a known Result type"),
            },
            (Wrap::Err, _) => match self.open_type() {
                Some(other) => Type::Result(Box::new(other), Box::new(inner)),
                None => unreachable!("Ok and Err need a known Result type"),
            },
        };
        Ok(typed(ty, NodeKind::Wrap(wrap, Box::new(node))))
    }

    /// Calling a type converts: `(f64 3)`, `(i64 'a')`, `(char 97)`,
    /// `(str 1.5)`. A conversion that might not fit gives a `Result`.
    fn check_conversion(
        &self,
        name: &str,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
    ) -> Checked {
        let [arg] = args else {
            return Err(count_error(span, name, "1 argument"));
        };
        // `(Bytes 4)`: a size written with no type is a usize
        let (from, node) = match (name, &arg.kind) {
            ("Bytes", ExprKind::Int(_)) => self.check(arg, scope, Some(&Type::Usize), Use::Read)?,
            _ => self.check_read(arg, scope)?,
        };
        let from = from.read().clone();
        let c_layout = match &from {
            Type::Struct(def) if name == "Bytes" => self.types.borrow().c_layout(def).cloned(),
            _ => None,
        };
        if let Some(layout) = c_layout {
            if !layout.bit_fields.is_empty() {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    "a C bit-field record cannot be converted to raw bytes",
                )
                .at(span));
            }
            let node = NodeKind::CBytes {
                value: Box::new(node),
                layout,
                ty: from,
                from_bytes: false,
                span,
            };
            let ty = Type::Result(Box::new(Type::Bytes), Box::new(Type::Str));
            return Ok(typed(
                ty,
                NodeKind::Wrap(Wrap::Ok, Box::new(node.of(Type::Bytes))),
            ));
        }
        let fits = |to: Type, op: Op| Some((to, op, true));
        let might_not = |to: Type, op: Op| Some((to, op, false));
        let chars = |ty: &Type| ty.item() == Some(&Type::Char);
        let number = Type::number_named(name);
        let found = match (name, &from, number) {
            // an enum's number, a char's code point, or another number:
            // each a `Result`, as Rust's `try_from` gives
            (_, Type::Enum(_) | Type::Char, Some(to)) if to.is_integer() => {
                might_not(to, Op::ToNumber)
            }
            (_, t, Some(to)) if t.is_number() => might_not(to, Op::ToNumber),
            ("char", t, _) if t.is_integer() => might_not(Type::Char, Op::ToChar),
            ("str", t, _) if t.is_number() || chars(t) => fits(Type::Str, Op::ToStr),
            ("str", Type::Char | Type::Bool | Type::Str, _) => fits(Type::Str, Op::ToStr),
            // bytes need not be UTF-8
            ("str", Type::Bytes, _) => might_not(Type::Str, Op::ToStr),
            ("Bytes", Type::Usize | Type::Str, _) => fits(Type::Bytes, Op::ToBytes),
            _ => None,
        };
        let Some((to, op, always_fits)) = found else {
            let takes = match name {
                "char" => "a whole number",
                "str" => "a number, char, bool, Vector<char> or Bytes",
                "Bytes" => "a size as a usize, or a str or String",
                _ => "a number, char or enum",
            };
            return Err(
                Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
                    .at(arg.span)
                    .label(format!("expected {takes}, found `{from}`"))
                    .help(format!("({name} x) converts {takes}")),
            );
        };
        let converted = NodeKind::Builtin {
            op,
            args: vec![node],
            span,
        };
        // `(Bytes 4)` makes four bytes: it builds, so it gives them
        if name == "Bytes" && from == Type::Usize {
            return Ok(typed(to, converted));
        }
        // every conversion gives a Result, as Rust's `try_from` does, even
        // one that always fits: one shape for all of them
        let ty = Type::Result(Box::new(to.clone()), Box::new(Type::Str));
        match always_fits {
            true => Ok(typed(
                ty,
                NodeKind::Wrap(Wrap::Ok, Box::new(converted.of(to))),
            )),
            false => Ok(typed(ty, converted)),
        }
    }

    /// `(Stat b)`: a C struct from its bytes in C's layout, an `Err` when
    /// they are not its size.
    fn c_struct_from(
        &self,
        def: &Rc<StructDef>,
        layout: std::sync::Arc<aba_core::types::CStruct>,
        arg: &Expr,
        span: Span,
        scope: &mut Scope,
    ) -> Checked {
        let (from, node) = self.check_read(arg, scope)?;
        if *from.read() != Type::Bytes {
            return Err(
                Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
                    .at(arg.span)
                    .label(format!("expected Bytes, found `{from}`"))
                    .help(format!(
                        "({} b) makes one from its C bytes; build one with named fields: ({} :field value ...)",
                        def.name, def.name
                    )),
            );
        }
        let made = Type::Struct(def.clone());
        let node = NodeKind::CBytes {
            value: Box::new(node),
            layout,
            ty: made.clone(),
            from_bytes: true,
            span,
        };
        Ok(typed(
            Type::Result(Box::new(made), Box::new(Type::Str)),
            node,
        ))
    }

    pub(super) fn checked_c_bit_field(
        &self,
        record: &Type,
        field: usize,
        value: &Expr,
        node: Node,
    ) -> Result<Node, Diagnostic> {
        let Type::Struct(def) = record else {
            return Ok(node);
        };
        let Some(bits) = self
            .types
            .borrow()
            .c_layout(def)
            .and_then(|layout| layout.bit_fields.get(field).copied())
            .flatten()
        else {
            return Ok(node);
        };
        let (minimum, maximum) = bits.bounds();
        let known = match &node.kind {
            NodeKind::Const(Const::Int(n)) => Some(*n),
            NodeKind::Const(Const::UInt(n)) => i128::try_from(*n).ok(),
            _ => None,
        };
        if let Some(known) = known {
            if (minimum..=maximum).contains(&known) {
                return Ok(node);
            }
            return Err(
                Diagnostic::error(Code::BadForm, "C bit-field value is out of range")
                    .at(value.span)
                    .help(format!("write a value between {minimum} and {maximum}")),
            );
        }
        let ty = node.ty.clone();
        Ok(NodeKind::Builtin {
            op: Op::CBitFieldRange,
            args: vec![
                node,
                NodeKind::Const(Const::Int(minimum)).of(Type::I128),
                NodeKind::Const(Const::Int(maximum)).of(Type::I128),
            ],
            span: value.span,
        }
        .of(ty))
    }

    fn check_required_fields(
        &self,
        required: &StructDef,
        found: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Type::Struct(actual) = found.read() else {
            return Err(Diagnostic::error(
                Code::WrongArgumentType,
                "a field-based parameter needs a struct",
            )
            .at(span)
            .label(format!("found `{found}`")));
        };
        let actual_types = self.fields_of(actual);
        for (field, expected) in required.fields.iter().zip(self.fields_of(required)) {
            let Some(index) = actual.field(field) else {
                return Err(Diagnostic::error(
                    Code::WrongArgumentType,
                    format!("missing required field `:{field}`"),
                )
                .at(span)
                .label(format!("`{found}` needs a field of type `{expected}`")));
            };
            let actual = &actual_types[index];
            if !actual.same_but_sources(&expected) && !self.learns(actual, &expected) {
                return Err(mismatch(
                    span,
                    format!("wrong type for required field `:{field}`"),
                    &expected,
                    actual,
                ));
            }
        }
        Ok(())
    }

    fn struct_fields<'a>(
        &self,
        args: &'a [Expr],
        span: Span,
        help: &str,
    ) -> Result<Vec<(&'a str, &'a Expr, Span)>, Diagnostic> {
        if !args.len().is_multiple_of(2) {
            return Err(
                Diagnostic::error(Code::BadForm, "fields come in name and value pairs")
                    .at(span)
                    .help(help),
            );
        }
        let mut fields = HashSet::new();
        args.as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let ExprKind::Keyword(field) = &pair[0].kind else {
                    return Err(
                        Diagnostic::error(Code::BadForm, "expected a field name like :x")
                            .at(pair[0].span)
                            .help(help),
                    );
                };
                if !fields.insert(field) {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("`:{field}` is given twice"),
                    )
                    .at(pair[0].span)
                    .label("a field takes one value")
                    .help("give each field once"));
                }
                Ok((field.as_str(), &pair[1], pair[0].span))
            })
            .collect()
    }

    fn check_anonymous_struct(&self, args: &[Expr], span: Span, scope: &mut Scope) -> Checked {
        let fields = self.struct_fields(args, span, "write {:field value ...}")?;
        let later = Self::to_hold(
            &fields
                .iter()
                .map(|(_, value, _)| *value)
                .collect::<Vec<_>>(),
        );
        let mut names = Vec::with_capacity(fields.len());
        let mut types = Vec::with_capacity(fields.len());
        let mut nodes = Vec::with_capacity(fields.len());
        let mut held = Vec::new();
        for ((name, value, _), later_leaves) in fields.into_iter().zip(later) {
            let (ty, node) = self.check(value, scope, None, Use::Move)?;
            names.push(name.to_owned());
            types.push(ty);
            nodes.push(self.hold_if_leaving(node, later_leaves, value.span, scope, &mut held));
        }
        let family = self
            .types
            .borrow_mut()
            .structural_family(names, StructKind::Anonymous);
        let ty = self.instance_struct(&family, types);
        let Type::Struct(def) = &ty else {
            unreachable!("anonymous struct type")
        };
        let node = Self::with_held(
            held,
            NodeKind::MakeStruct(def.clone(), nodes.into_iter().enumerate().collect())
                .of(ty.clone()),
        );
        Ok((ty, node))
    }

    fn check_struct(
        &self,
        def: &Rc<StructDef>,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Checked {
        let c_layout = self.types.borrow().c_layout(def).cloned();
        if let (Some(layout), [arg]) = (c_layout, args)
            && !matches!(arg.kind, ExprKind::Keyword(_))
        {
            if !layout.bit_fields.is_empty() {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    "a C bit-field record cannot be made from raw bytes",
                )
                .at(span));
            }
            return self.c_struct_from(def, layout, arg, span, scope);
        }
        self.check_struct_fields(def, args, span, scope, expected, false)
    }

    fn check_struct_fields(
        &self,
        def: &Rc<StructDef>,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
        literal: bool,
    ) -> Checked {
        let help = if literal {
            "write {:field value ...}".to_string()
        } else {
            format!(
                "build it with named fields: ({} :field value ...)",
                def.name
            )
        };
        let fields = self.struct_fields(args, span, &help)?;
        let mut given = Vec::with_capacity(fields.len());
        for (field, value, field_span) in fields {
            let Some(index) = def.field(field) else {
                return Err(self.unknown_field(def, field, field_span));
            };
            given.push((index, value));
        }
        if let Some(field) = def
            .fields
            .iter()
            .enumerate()
            .find(|(index, _)| !given.iter().any(|(g, _)| g == index))
            .map(|(_, field)| field)
        {
            return Err(
                Diagnostic::error(Code::BadForm, format!("missing field `{field}`"))
                    .at(span)
                    .label(format!("`{}` needs every field", def.name))
                    .help(format!("add :{field} and its value")),
            );
        }
        let mut held = Vec::new();
        let (def, mut checked) = if def.generic.params.is_empty() {
            let mut checked = Vec::with_capacity(given.len());
            let fields = self.fields_of(def);
            let later = Self::to_hold(&given.iter().map(|(_, value)| *value).collect::<Vec<_>>());
            for ((index, value), later_leaves) in given.iter().zip(later) {
                let (_, node) = self.check(value, scope, Some(&fields[*index]), Use::Move)?;
                let node =
                    self.checked_c_bit_field(&Type::Struct(def.clone()), *index, value, node)?;
                let node = self.hold_if_leaving(node, later_leaves, value.span, scope, &mut held);
                // each value of a field that borrows is marked with the field's type, so
                // the borrow checker can tell what is borrowed under which source name
                let field = &fields[*index];
                let node = match !field.sources().is_empty() {
                    true => {
                        let body = Box::new(node);
                        let drops = Vec::new();
                        NodeKind::Scoped { body, drops }.of(field.clone())
                    }
                    false => node,
                };
                checked.push((*index, node));
            }
            (def.clone(), checked)
        } else {
            let (ty, checked) = self.check_generic_struct(def, &given, span, scope, expected)?;
            let Type::Struct(def) = ty else {
                unreachable!("an instance of a struct is a struct");
            };
            (def, checked)
        };
        // The named constructor historically evaluates fields in declaration order.
        if !literal {
            checked.sort_unstable_by_key(|(index, _)| *index);
        }
        let ty = Type::Struct(def.clone());
        let node = Self::with_held(held, NodeKind::MakeStruct(def, checked).of(ty.clone()));
        Ok((ty, node))
    }

    pub(super) fn unknown_field(&self, def: &StructDef, field: &str, span: Span) -> Diagnostic {
        let fields: Vec<String> = def.fields.iter().map(|f| format!(":{f}")).collect();
        Diagnostic::error(
            Code::UnknownField,
            format!("`{}` has no field `{field}`", def.name),
        )
        .at(span)
        .label("not a field")
        .help(format!("its fields are {}", fields.join(" ")))
    }
}

/// An enum name or a variant case: its type and which case.
pub(super) enum Case {
    Enum(Rc<EnumDef>, usize),
    Variant(Rc<VariantDef>, usize),
}

/// `1 value`, `2 values`.
fn values(n: usize) -> String {
    match n {
        1 => "1 value".to_string(),
        _ => format!("{n} values"),
    }
}

/// Whether a value lasts long enough to be borrowed where it is: one
/// with a name, a part of one, or one written out.
fn lasts(node: &Node) -> bool {
    match &node.kind {
        NodeKind::Use { .. } | NodeKind::Const(_) | NodeKind::Deref(..) => true,
        // what a fn captured lasts as long as the fn does
        NodeKind::Captured(_) => true,
        NodeKind::Field(inner, _) | NodeKind::Item(inner, _, _) => lasts(inner),
        _ => false,
    }
}

/// A borrow read as what it points at: `Ref<T>` gives `T`.
pub(super) fn strip(ty: Type, node: Node, span: Span) -> (Type, Node) {
    match ty {
        Type::Ref {
            mutable,
            inner,
            source,
        } => {
            // a read-only borrow is already its value, so only its type changes. One a
            // struct holds is kept apart from its field: what is read is not a struct part
            let held = !mutable && source.is_some() && matches!(node.kind, NodeKind::Field(..));
            let kind = if mutable {
                NodeKind::Deref(Box::new(node), span)
            } else if held {
                let borrow = Type::Ref {
                    mutable,
                    source,
                    inner: inner.clone(),
                };
                NodeKind::Scoped {
                    body: Box::new(node.kind.of(borrow)),
                    drops: Vec::new(),
                }
            } else {
                node.kind
            };
            // a borrow to change behind a read-only borrow: what it points at is read
            // through both, as Rust reads `r.len()` through a `&&mut Vec`
            let (ty, read) = typed(*inner, kind);
            match (mutable, &ty) {
                (false, Type::Ref { mutable: true, .. }) => strip(ty, read, span),
                _ => (ty, read),
            }
        }
        other => (other, node),
    }
}

/// A `Ref<mut T>` as the `Ref<T>` of what it points at: read through the
/// borrow, which is all a read-only one is. Any other value is as it was.
fn shared(ty: Type, node: Node, span: Span) -> (Type, Node) {
    match ty {
        Type::Ref {
            mutable: true,
            source,
            inner,
        } => {
            let read_only = Type::Ref {
                mutable: false,
                source,
                inner,
            };
            typed(read_only, NodeKind::Deref(Box::new(node), span))
        }
        other => (other, node),
    }
}

/// The error for a value that is made on one branch and read from a name
/// on another, so nothing says whether to drop it.
fn mixed(span: Span, ty: &Type) -> Diagnostic {
    Diagnostic::error(
        Code::UseAfterMove,
        format!("whether this `{ty}` is dropped depends on the branch"),
    )
    .at(span)
    .label("one branch makes it, another reads a name")
    .help("move the name in each branch, or name what is made")
}

/// The result type of a fn with no contract, from what it returns: the first
/// whole type, or the `Result` an `Ok` half and an `Err` half make between them.
fn whole_of(found: &[Type]) -> Option<Type> {
    let half = |ty: &Type| matches!(ty, Type::Result(ok, err) if **ok == Type::Never || **err == Type::Never);
    if let Some(whole) = found.iter().find(|ty| !half(ty)) {
        return Some(whole.clone());
    }
    let side = |pick: fn(&Type) -> Option<&Type>| {
        found
            .iter()
            .filter_map(pick)
            .find(|ty| **ty != Type::Never)
            .cloned()
    };
    let ok = side(|ty| match ty {
        Type::Result(ok, _) => Some(ok.as_ref()),
        _ => None,
    })?;
    let err = side(|ty| match ty {
        Type::Result(_, err) => Some(err.as_ref()),
        _ => None,
    })?;
    Some(Type::Result(Box::new(ok), Box::new(err)))
}
