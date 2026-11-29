//! Walking the resolved tree.

use std::collections::{HashMap, HashSet};

use aba_core::trees::resolved::{Arg, FnNode, Node, NodeKind, Op, Pat, Place, RefStep, Slot};

/// Calls `visit` on each node directly inside `node`, the bodies of fns
/// included.
pub fn each_child(node: &Node, visit: &mut dyn FnMut(&Node)) {
    match &node.kind {
        NodeKind::Const(_)
        | NodeKind::Local(_)
        | NodeKind::Global(_)
        | NodeKind::Use { .. }
        | NodeKind::Captured(_)
        | NodeKind::Break
        | NodeKind::Continue
        | NodeKind::Yield(_) => {}
        NodeKind::Def(_, value, _)
        | NodeKind::Set { value, .. }
        | NodeKind::Replace { value, .. }
        | NodeKind::Scoped { body: value, .. }
        | NodeKind::Discard(value, _)
        | NodeKind::SetRef(_, value, _, _)
        | NodeKind::Swap { value, .. }
        | NodeKind::SetLocal(_, value)
        | NodeKind::SetGlobal(_, value)
        | NodeKind::Return(value)
        | NodeKind::Wrap(_, value)
        | NodeKind::Field(value, _)
        | NodeKind::Deref(value, _)
        | NodeKind::Borrow(value, _)
        | NodeKind::Hash { value, .. }
        | NodeKind::Text { value, .. }
        | NodeKind::CBytes { value, .. } => visit(value),
        NodeKind::If(condition, then, other) => {
            visit(condition);
            visit(then);
            visit(other);
        }
        NodeKind::Do(nodes)
        | NodeKind::Builtin { args: nodes, .. }
        | NodeKind::Change { args: nodes, .. }
        | NodeKind::MakeVector(nodes)
        | NodeKind::MakeVariant(_, _, nodes) => {
            for inner in nodes {
                visit(inner);
            }
        }
        NodeKind::MakeStruct(_, fields) => {
            for (_, value) in fields {
                visit(value);
            }
        }
        NodeKind::Loop { cond, body, step } => {
            visit(cond);
            visit(body);
            if let Some(step) = step {
                visit(step);
            }
        }
        NodeKind::Select { cases, default, .. } => {
            for (operation, result) in cases {
                visit(&operation.chan);
                if let Some(value) = &operation.value {
                    visit(value);
                }
                visit(result);
            }
            if let Some(default) = default {
                visit(default);
            }
        }
        NodeKind::Call { callee, args, .. } => {
            visit(callee);
            for arg in args {
                if let Arg::Value(value) = arg {
                    visit(value);
                }
            }
        }
        NodeKind::Equal { args, .. } => {
            visit(&args[0]);
            visit(&args[1]);
        }
        NodeKind::Match { value, arms, .. } => {
            visit(value);
            for (_, result) in arms {
                visit(result);
            }
        }
        NodeKind::Function(function) => visit(&function.body),
        NodeKind::MakeClosure(function, captured) => {
            visit(&function.body);
            for held in captured {
                visit(held);
            }
        }
        NodeKind::MakeRef { steps, .. } => {
            for step in steps {
                if let RefStep::Index(index) = step {
                    visit(index);
                }
            }
        }
        NodeKind::Item(from, index, _) => {
            visit(from);
            visit(index);
        }
    }
}

/// Adds to `found` each top-level slot `node` names, anywhere inside it.
pub fn globals_named(node: &Node, found: &mut HashSet<Slot>) {
    let mut add = |place: &Place| {
        if let Place::Global(slot) = place {
            found.insert(*slot);
        }
    };
    match &node.kind {
        NodeKind::Global(slot) | NodeKind::SetGlobal(slot, _) => {
            found.insert(*slot);
        }
        NodeKind::Use { place, .. }
        | NodeKind::Set { place, .. }
        | NodeKind::Replace { place, .. }
        | NodeKind::Change { place, .. }
        | NodeKind::SetRef(place, ..)
        | NodeKind::Swap { place, .. } => add(place),
        NodeKind::Call { args, .. } => {
            for arg in args {
                if let Arg::Lend(place, _) = arg {
                    add(place);
                }
            }
        }
        _ => {}
    }
    each_child(node, &mut |inner| globals_named(inner, found));
}

/// Whether `node` names the local in `slot`, anywhere inside it.
pub fn names_local(node: &Node, slot: Slot) -> bool {
    let is_slot = |place: &Place| matches!(place, Place::Local(named) if *named == slot);
    let here = match &node.kind {
        NodeKind::Local(named) | NodeKind::SetLocal(named, _) => *named == slot,
        NodeKind::MakeRef { root, .. } => *root == slot,
        NodeKind::Use { place, .. }
        | NodeKind::Set { place, .. }
        | NodeKind::Replace { place, .. }
        | NodeKind::Change { place, .. }
        | NodeKind::SetRef(place, ..)
        | NodeKind::Swap { place, .. } => is_slot(place),
        NodeKind::Call { args, .. } => args
            .iter()
            .any(|arg| matches!(arg, Arg::Lend(place, _) if is_slot(place))),
        _ => false,
    };
    if here {
        return true;
    }
    let mut found = false;
    each_child(node, &mut |inner| found = found || names_local(inner, slot));
    found
}

/// Adds to `found` each local `node` gives a new value with `set!`,
/// anywhere inside it.
pub fn locals_set(node: &Node, found: &mut HashSet<Slot>) {
    match &node.kind {
        NodeKind::SetLocal(slot, _) => {
            found.insert(*slot);
        }
        NodeKind::Set {
            place: Place::Local(slot),
            ..
        }
        | NodeKind::Replace {
            place: Place::Local(slot),
            ..
        }
        | NodeKind::Swap {
            place: Place::Local(slot),
            ..
        } => {
            found.insert(*slot);
        }
        _ => {}
    }
    each_child(node, &mut |inner| locals_set(inner, found));
}

/// Whether `node`'s value is, or holds part of, the local in `slot`. A copy
/// of it, its length or its text is a value of its own, and does not count.
fn passes_on(node: &Node, slot: Slot) -> bool {
    match &node.kind {
        NodeKind::Local(named) => *named == slot,
        NodeKind::Use {
            place: Place::Local(named),
            ..
        } => *named == slot,
        NodeKind::Text { .. } | NodeKind::Equal { .. } | NodeKind::Hash { .. } => false,
        NodeKind::Builtin { op, .. } if !matches!(op, Op::Get | Op::Iter) => false,
        _ => {
            let mut found = false;
            each_child(node, &mut |inner| found = found || passes_on(inner, slot));
            found
        }
    }
}

/// Whether `node` may keep the local in `slot` somewhere that outlives a call:
/// it puts it into a place, or passes it beside a place lent to change.
fn may_keep(node: &Node, slot: Slot) -> bool {
    let here = match &node.kind {
        NodeKind::Change { args, .. } => args.iter().any(|arg| passes_on(arg, slot)),
        NodeKind::Set { value, .. }
        | NodeKind::Replace { value, .. }
        | NodeKind::SetRef(_, value, ..)
        | NodeKind::Swap { value, .. }
        | NodeKind::SetLocal(_, value) => passes_on(value, slot),
        NodeKind::Call { args, .. } => {
            let lends = args.iter().any(|arg| matches!(arg, Arg::Lend(..)));
            let passes = args
                .iter()
                .any(|arg| matches!(arg, Arg::Value(value) if passes_on(value, slot)));
            lends && passes
        }
        _ => false,
    };
    if here {
        return true;
    }
    let mut found = false;
    each_child(node, &mut |inner| found = found || may_keep(inner, slot));
    found
}

/// Whether a fn may keep what one of its parameters is given past the
/// call, as `(fn own [s] (push! words s))` does.
pub fn keeps_a_parameter(function: &FnNode) -> bool {
    let parameters = function.locals.iter().take(function.params as usize);
    let mut slots = parameters.map(|bound| bound.slot);
    slots.any(|slot| may_keep(&function.body, slot))
}

/// Counts, for each local, how many times `node` names it, not looking
/// into the bodies of fns made inside it, whose locals are their own.
pub fn count_locals(node: &Node, counts: &mut HashMap<Slot, usize>) {
    let mut add = |slot: Slot| *counts.entry(slot).or_default() += 1;
    match &node.kind {
        NodeKind::Local(slot) | NodeKind::SetLocal(slot, _) => add(*slot),
        NodeKind::MakeRef { root, .. } => add(*root),
        NodeKind::Use { place, .. }
        | NodeKind::Set { place, .. }
        | NodeKind::Replace { place, .. }
        | NodeKind::Change { place, .. }
        | NodeKind::SetRef(place, ..)
        | NodeKind::Swap { place, .. } => {
            if let Place::Local(slot) = place {
                add(*slot);
            }
        }
        NodeKind::Call { args, .. } => {
            for arg in args {
                if let Arg::Lend(Place::Local(slot), _) = arg {
                    add(*slot);
                }
            }
        }
        _ => {}
    }
    match &node.kind {
        NodeKind::MakeClosure(_, captured) => {
            for held in captured {
                count_locals(held, counts);
            }
        }
        NodeKind::Function(_) => {}
        _ => each_child(node, &mut |inner| count_locals(inner, counts)),
    }
}

/// Adds to `found` each local a form that chooses or groups makes itself and
/// gives at one of its ends: a pattern's name, a `def` in a block, or what a
/// `select` case takes. It ends with its end, as `s` in `match t { Ok(s) => s }`.
pub fn names_made_at_ends(node: &Node, found: &mut Vec<Slot>) {
    made_at_ends(node, &mut Vec::new(), found);
}

/// `names_made_at_ends`, with `made` the names the forms around `node`
/// have made so far.
fn made_at_ends(node: &Node, made: &mut Vec<Slot>, found: &mut Vec<Slot>) {
    let before = made.len();
    match &node.kind {
        NodeKind::If(_, then, other) => {
            made_at_ends(then, made, found);
            made_at_ends(other, made, found);
        }
        NodeKind::Do(forms) => {
            if let Some((last, first)) = forms.split_last() {
                made.extend(first.iter().filter_map(def_slot));
                made_at_ends(last, made, found);
            }
        }
        NodeKind::Scoped { body, .. } => made_at_ends(body, made, found),
        NodeKind::Match { arms, .. } => {
            for (pattern, result) in arms {
                match pattern {
                    Pat::Wrapped(_, slot) => made.extend(slot),
                    Pat::Case(_, slots) => made.extend(slots.iter().flatten()),
                    Pat::Wild | Pat::Literal(_) | Pat::None => {}
                }
                made_at_ends(result, made, found);
                made.truncate(before);
            }
        }
        NodeKind::Select { cases, default, .. } => {
            for (operation, result) in cases {
                made.extend(operation.slot);
                made_at_ends(result, made, found);
                made.truncate(before);
            }
            if let Some(default) = default {
                made_at_ends(default, made, found);
            }
        }
        NodeKind::Local(slot)
        | NodeKind::Use {
            place: Place::Local(slot),
            ..
        } if made.contains(slot) => found.push(*slot),
        _ => {}
    }
    made.truncate(before);
}

fn def_slot(node: &Node) -> Option<Slot> {
    match &node.kind {
        NodeKind::Def(slot, ..) => Some(*slot),
        NodeKind::Scoped { body, .. } => def_slot(body),
        _ => None,
    }
}

/// Whether `node` makes a fn that captures names, not looking into the
/// bodies of fns made inside it.
pub fn makes_closure(node: &Node) -> bool {
    match &node.kind {
        NodeKind::MakeClosure(..) => true,
        NodeKind::Function(_) => false,
        _ => {
            let mut found = false;
            each_child(node, &mut |inner| found = found || makes_closure(inner));
            found
        }
    }
}
