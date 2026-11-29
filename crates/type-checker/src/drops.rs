//! Drop: which types need dropping, how a value of one is dropped, and the
//! rules that keep each such value with one owner, so it is dropped once.
//! Where drops run is decided where each scope is checked.

use std::rc::Rc;

use crate::checker::Checker;
use crate::scope::Scope;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::Expr;
use aba_core::trees::resolved::{Drops, Hook, Named, Node, NodeKind, Place};
use aba_core::types::Type;

/// The trait whose `drop!` runs when a value goes away.
pub const DROP: &str = "Drop";

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Ownership {
    /// Made here, by a call or a constructor: no name holds it.
    Owned,
    /// A name's value, read where it is: the name still holds it.
    Borrowed,
    /// One branch makes it and another reads a name: no one way to drop it.
    Mixed,
}

pub(super) fn ownership(node: &Node) -> Ownership {
    match &node.kind {
        // an item read where it is, by its index, is the vector's still
        NodeKind::Use { gives: false, .. }
        | NodeKind::Captured(_)
        | NodeKind::Field(..)
        | NodeKind::Item(..)
        | NodeKind::Deref(..)
        | NodeKind::Borrow(..) => Ownership::Borrowed,
        NodeKind::Do(nodes) => nodes.last().map_or(Ownership::Owned, ownership),
        NodeKind::Scoped { body, .. } => ownership(body),
        NodeKind::If(_, then, other) => both(ownership(then), ownership(other)),
        NodeKind::Match { arms, .. } => arms
            .iter()
            .filter(|(_, node)| node.ty != Type::Never)
            .map(|(_, node)| ownership(node))
            .reduce(both)
            .unwrap_or(Ownership::Owned),
        NodeKind::Select { cases, default, .. } => cases
            .iter()
            .map(|(_, node)| node)
            .chain(default.as_deref())
            .filter(|node| node.ty != Type::Never)
            .map(ownership)
            .reduce(both)
            .unwrap_or(Ownership::Owned),
        _ => Ownership::Owned,
    }
}

fn both(a: Ownership, b: Ownership) -> Ownership {
    match a == b {
        true => a,
        false => Ownership::Mixed,
    }
}

/// The error for a value that is not `Copy` being copied where the code
/// did not ask: it has one owner, so it moves or it is lent.
pub(super) fn copied(span: Span, ty: &Type, how: &str, help: &str) -> Diagnostic {
    Diagnostic::error(Code::UseAfterMove, format!("{how} would copy a `{ty}`"))
        .at(span)
        .label("it is not Copy, so it has one owner")
        .help(help.to_string())
}

impl Checker {
    /// Refuses giving a value of `ty` away where that would copy it, unless the
    /// form is checked again for rustc to judge.
    pub(super) fn refuse_copy(
        &self,
        span: Span,
        ty: &Type,
        how: &str,
        help: &str,
    ) -> Result<(), Diagnostic> {
        self.leave_to_rustc(copied(span, ty, how, help))
    }

    /// Refuses with `error`, a rule rustc also makes, unless the form is checked
    /// again for rustc to judge: then rustc refuses it if Rust would.
    pub(super) fn leave_to_rustc(&self, error: Diagnostic) -> Result<(), Diagnostic> {
        if self.for_rustc.get() {
            return Ok(());
        }
        self.left_to_rustc.set(true);
        Err(error)
    }

    /// How a value of `ty` is dropped: its `drop!`, then what it holds.
    /// `Hook::Plain` when nothing in it needs dropping.
    pub fn drop_hook(&self, ty: &Type) -> Hook {
        let id = match ty {
            Type::Struct(def) => def.id,
            Type::Variant(def) => def.id,
            // a fn that owns what must be dropped: dropped with it
            Type::Function(function) if function.owns => return Hook::Owned,
            _ => return self.dropped_inside(ty),
        };
        if let Some(kept) = self.drop_hooks.borrow().get(&id) {
            return kept.clone();
        }
        let unfilled_before = self.unfilled_met.get();
        let own = self.impl_slot(DROP, ty, "drop!");
        if own.is_none() {
            self.let_go_now.borrow_mut().insert(id);
        }
        let hook = match (own, self.dropped_inside(ty)) {
            (Some(slot), Hook::Plain) => Hook::Call(slot),
            (Some(slot), inside) => Hook::Then(slot, Box::new(inside)),
            (None, inside) => inside,
        };
        // one that points out to a type around it means something else
        // elsewhere, and one that met a type not yet filled may change
        if hook.closed() && self.unfilled_met.get() == unfilled_before {
            self.drop_hooks.borrow_mut().insert(id, hook.clone());
        }
        hook
    }

    /// Notes that a hook met a type whose contract is still being checked.
    fn met_unfilled(&self) -> Hook {
        self.unfilled_met.set(self.unfilled_met.get() + 1);
        Hook::Plain
    }

    /// How what a value of `ty` holds is dropped, not counting its own `drop!`.
    fn dropped_inside(&self, ty: &Type) -> Hook {
        let wrap = |inner: Hook| match inner {
            Hook::Plain => Hook::Plain,
            inner => Hook::Items(Box::new(inner)),
        };
        match ty {
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
                wrap(self.drop_hook(item))
            }
            Type::Dict(key, value) => match (self.drop_hook(key), self.drop_hook(value)) {
                (Hook::Plain, Hook::Plain) => Hook::Plain,
                (key, value) => Hook::Dict(Box::new(key), Box::new(value)),
            },
            Type::Result(ok, err) => match (self.drop_hook(ok), self.drop_hook(err)) {
                (Hook::Plain, Hook::Plain) => Hook::Plain,
                (ok, err) => Hook::Result(Box::new(ok), Box::new(err)),
            },
            Type::Struct(def) => {
                if self.types.borrow().fields(def).is_none() {
                    return self.met_unfilled();
                }
                if let Some(again) = self.walked_again(&def.name) {
                    return again;
                }
                let fields = self.fields_of(def);
                let hooks: Vec<Hook> = self.walking(&def.name, || {
                    fields.iter().map(|t| self.drop_hook(t)).collect()
                });
                match Hook::any_needed(&hooks) {
                    true => Hook::Fields(hooks),
                    false => Hook::Plain,
                }
            }
            Type::Variant(def) => {
                if self.types.borrow().cases(def).is_none() {
                    return self.met_unfilled();
                }
                if let Some(again) = self.walked_again(&def.name) {
                    return again;
                }
                let held = self.cases_of(def);
                let cases: Vec<Vec<Hook>> = self.walking(&def.name, || {
                    held.iter()
                        .map(|types| types.iter().map(|t| self.drop_hook(t)).collect())
                        .collect()
                });
                match Hook::any_needed(cases.iter().flatten()) {
                    true => Hook::Cases(cases),
                    false => Hook::Plain,
                }
            }
            _ => Hook::Plain,
        }
    }

    pub fn needs_drop(&self, ty: &Type) -> bool {
        !matches!(self.drop_hook(ty), Hook::Plain)
    }

    /// Whether a value of this type is, or holds, a fn that owns what it
    /// changes, a `(fn mut ..)`: it has one holder.
    pub(super) fn owns_state(&self, ty: &Type) -> bool {
        self.owns_state_in(ty, &mut Vec::new())
    }

    fn owns_state_in(&self, ty: &Type, seen: &mut Vec<aba_core::types::TypeId>) -> bool {
        match ty {
            Type::Function(function) => function.changes || function.owns,
            Type::Vector(item)
            | Type::Array(item, _)
            | Type::Option(item)
            | Type::Chan(item)
            | Type::Items(item)
            | Type::Dread(item) => self.owns_state_in(item, seen),
            Type::Dict(key, value) | Type::Result(key, value) => {
                self.owns_state_in(key, seen) || self.owns_state_in(value, seen)
            }
            // a type that holds itself is looked into once
            Type::Struct(def) if !seen.contains(&def.id) => {
                seen.push(def.id);
                let fields = self.fields_of(def);
                fields.iter().any(|field| self.owns_state_in(field, seen))
            }
            Type::Variant(def) if !seen.contains(&def.id) => {
                seen.push(def.id);
                let cases = self.cases_of(def);
                cases
                    .iter()
                    .flatten()
                    .any(|held| self.owns_state_in(held, seen))
            }
            _ => false,
        }
    }

    /// The locals made since `depth` that a scope drops when it ends, last
    /// made first. A parameter the function was only lent is its caller's.
    pub(super) fn drops_since(&self, scope: &Scope, depth: usize) -> Drops {
        scope.locals[depth..]
            .iter()
            .rev()
            .filter(|local| !local.lent)
            .filter_map(|local| match self.drop_hook(&local.ty) {
                Hook::Plain => None,
                hook => Some((local.slot, Rc::new(hook))),
            })
            .collect()
    }

    /// `node`, ending a scope: worked out, then each of `drops` dropped.
    pub(super) fn scoped(node: Node, drops: Drops) -> Node {
        match drops.is_empty() {
            true => node,
            false => {
                let ty = node.ty.clone();
                NodeKind::Scoped {
                    body: Box::new(node),
                    drops,
                }
                .of(ty)
            }
        }
    }

    /// `node`, an argument, put in a local of its own when `hold`: if a later
    /// argument leaves, by `return`, `try` or `break`, it must still be dropped.
    /// One only read from a name is held as lent. `held` gathers the `def`s.
    pub(super) fn hold_if_leaving(
        &self,
        node: Node,
        hold: bool,
        span: Span,
        scope: &mut Scope,
        held: &mut Vec<Node>,
    ) -> Node {
        if !hold {
            return node;
        }
        let ty = node.ty.clone();
        let borrowed = ownership(&node) == Ownership::Borrowed;
        // a name with a space in it is one no code can write
        let name = format!(" held{}", scope.next_slot);
        let slot = scope.bind(&name, ty.clone(), false);
        if let Some(local) = scope.locals.last_mut() {
            local.lent = borrowed;
        }
        held.push(NodeKind::Def(slot, Box::new(node), span).of(Type::Nil));
        let name: Rc<str> = name.into();
        NodeKind::Use {
            place: Place::Local(slot),
            named: Named {
                written: name.clone(),
                held: name,
                span,
            },
            gives: true,
            takes: true,
        }
        .of(ty)
    }

    /// `made`, after the `def`s `hold_if_leaving` gathered.
    pub(super) fn with_held(mut held: Vec<Node>, made: Node) -> Node {
        if held.is_empty() {
            return made;
        }
        let ty = made.ty.clone();
        held.push(made);
        NodeKind::Do(held).of(ty)
    }

    /// For each of a call's `args`, whether to hold it: each up to the last
    /// that may leave, when one before that could need dropping.
    pub(super) fn to_hold(args: &[&Expr]) -> Vec<bool> {
        let last = args.iter().rposition(|arg| arg.may_leave());
        (0..args.len())
            .map(|index| last.is_some_and(|last| last > 0 && index <= last))
            .collect()
    }

    /// A value made here, kept under a name of the checker's own: the `def` that
    /// keeps it, and a read of the name. The block drops it when it ends.
    pub(super) fn kept_here(
        &self,
        ty: Type,
        node: Node,
        span: Span,
        scope: &mut Scope,
    ) -> (Node, Node) {
        // a name with a space in it is one no code can write
        let name: Rc<str> = format!(" made{}", scope.next_slot).into();
        let slot = scope.bind(&name, ty.clone(), false);
        let def = NodeKind::Def(slot, Box::new(node), span).of(Type::Nil);
        let read = NodeKind::Use {
            place: Place::Local(slot),
            named: Named {
                written: name.clone(),
                held: name,
                span,
            },
            gives: false,
            takes: false,
        };
        (def, read.of(ty))
    }

    /// A value that needs dropping, where it is only read. One made here has no
    /// owner, so it is kept under a name of the checker's own: the block drops it
    /// when it ends, as Rust drops a temporary that was borrowed.
    pub(super) fn kept_to_read(
        &self,
        ty: &Type,
        node: Node,
        span: Span,
        scope: &mut Scope,
    ) -> Result<Node, Diagnostic> {
        if !self.needs_drop(ty) {
            return Ok(node);
        }
        match ownership(&node) {
            Ownership::Borrowed => Ok(node),
            Ownership::Owned => {
                let (def, read) = self.kept_here(ty.clone(), node, span, scope);
                Ok(NodeKind::Do(vec![def, read]).of(ty.clone()))
            }
            // one branch made it and another read a name: holding it
            // would drop the name's value too
            // rustc judges how long what one branch makes lasts
            Ownership::Mixed => {
                self.leave_to_rustc(
                    Diagnostic::error(
                        Code::UseAfterMove,
                        format!("a `{ty}` made here would have no owner"),
                    )
                    .at(span)
                    .label("it is only read, so nothing would drop it")
                    .help("name it first: (def x ...), then pass x"),
                )?;
                Ok(node)
            }
        }
    }
}
