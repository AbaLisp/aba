//! One function's names in reach while it is checked.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use aba_core::trees::resolved::{Bound, Node, Slot};
use aba_core::types::{Param, Type};

use crate::builtins;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    Read,
    Move,
}

#[derive(Debug, Clone)]
pub(crate) enum Returns {
    /// Top-level code: `return` is not allowed.
    Nothing,
    Known(Type),
    /// A `fn` with no contract: its result type is not known up front.
    Unknown,
    /// A `fn` with no contract, checked once to find its result type: the
    /// type of each value it returns early is noted here.
    Finding(Rc<RefCell<Vec<Type>>>),
}

#[derive(Clone)]
pub(crate) struct Local {
    pub(crate) name: String,
    pub(crate) ty: Type,
    pub(crate) mutable: bool,
    pub(crate) slot: Slot,
    /// A parameter the function was only lent, read or `mut`: its caller
    /// owns the value, and drops it.
    pub(crate) lent: bool,
}

#[derive(Clone)]
pub(crate) struct Scope {
    pub(crate) locals: Vec<Local>,
    pub(crate) next_slot: Slot,
    pub(crate) max_slot: Slot,
    pub(crate) loop_depth: u32,
    pub(crate) returns: Returns,
    pub(crate) uses: BTreeSet<String>,
    /// Every name bound so far, in the order made: its slot and its type.
    pub(crate) bound: Vec<Bound>,
    /// The names of the code around a `fn`, innermost first, with their
    /// types: what its body may capture.
    pub(crate) enclosing: Vec<(String, Type)>,
    /// The names the body captured, in the order of their indexes.
    pub(crate) captures: Vec<(String, Type)>,
    /// The slots of the names a fn captured to change: each is a borrow
    /// of the name around the fn, and stands for that name in the body.
    pub(crate) changed: Vec<Slot>,
    /// The type names in reach in a generic function's body: its open
    /// parameters, or in a copy, the types the copy is for.
    pub(crate) type_names: Rc<Vec<(String, Type)>>,
    /// The function's parameters, which a returned borrow must point into.
    pub(crate) params: Vec<Param>,
    /// Where each loop around the code starts in `locals`, innermost last:
    /// what a `break` or `continue` leaves.
    pub(crate) loop_starts: Vec<usize>,
    /// What the form being checked needs worked out before it runs, in
    /// order: a borrow of the part it changes, and values held for it.
    pub(crate) prelude: Vec<Node>,
    /// Whether the fn being checked was made with `own`: it takes the
    /// names it uses from around it.
    pub(crate) owns: bool,
    /// Whether the fn being checked was made with `once`: it may give
    /// away what it captured.
    pub(crate) once: bool,
}

impl Scope {
    pub(crate) fn new(returns: Returns) -> Scope {
        Scope {
            params: Vec::new(),
            locals: Vec::new(),
            next_slot: 0,
            max_slot: 0,
            loop_depth: 0,
            returns,
            uses: BTreeSet::new(),
            bound: Vec::new(),
            enclosing: Vec::new(),
            captures: Vec::new(),
            changed: Vec::new(),
            type_names: Rc::new(Vec::new()),
            loop_starts: Vec::new(),
            prelude: Vec::new(),
            owns: false,
            once: false,
        }
    }

    /// The names a `fn` made here can capture: these locals, then what this
    /// scope could capture itself.
    pub(crate) fn visible(&self) -> Vec<(String, Type)> {
        let mut names: Vec<(String, Type)> = self
            .locals
            .iter()
            .rev()
            .map(|l| (l.name.clone(), l.ty.clone()))
            .collect();
        names.extend(self.enclosing.iter().cloned());
        names
    }

    /// The index a captured name is read from, captured on first use.
    pub(crate) fn capture(&mut self, name: &str, ty: &Type) -> u32 {
        let index = match self.captures.iter().position(|(n, _)| n == name) {
            Some(index) => index,
            None => {
                self.captures.push((name.to_string(), ty.clone()));
                self.captures.len() - 1
            }
        };
        index as u32
    }

    pub(crate) fn bind(&mut self, name: &str, ty: Type, mutable: bool) -> Slot {
        let slot = self.next_slot;
        self.next_slot += 1;
        self.max_slot = self.max_slot.max(self.next_slot);
        self.bound.push(Bound {
            slot,
            ty: ty.clone(),
            name: name.into(),
            mutable,
        });
        self.locals.push(Local {
            name: name.to_string(),
            ty,
            mutable,
            slot,
            lent: false,
        });
        slot
    }

    /// Lends the names from `depth` up what they hold: each that is not `Copy`
    /// becomes a `Ref` to it, as in a match on a value that is only read.
    pub(crate) fn lend_since(&mut self, depth: usize) {
        for local in self.locals.iter_mut().skip(depth) {
            local.ty = builtins::lent(local.ty.clone());
            let bound = self.bound.iter_mut().rev().find(|b| b.slot == local.slot);
            if let Some(bound) = bound {
                bound.ty = local.ty.clone();
            }
        }
    }

    /// Ends a block. Slots are not used again in the function: a slot stands for
    /// one binding, which is how the borrow checker tells same-named names apart.
    pub(crate) fn close(&mut self, depth: usize, _next_slot: Slot) {
        self.locals.truncate(depth);
    }
}
