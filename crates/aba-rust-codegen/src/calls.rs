//! Calls, and fns made where they are used, as Rust.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use aba_core::errors::span::Span;
use aba_core::trees::resolved::{Arg, FnNode, Node, NodeKind, Place, Slot};
use aba_core::types::{FnType, Mode, Param, Type};

use crate::body::{self, Body, UsesAfter};
use crate::code::{Code, Kind, Var, Want};
use crate::printer::{self, Unnamed};
use crate::shape;
use crate::tree;

/// The most parameters a fn has for rustc to check it may be called again:
/// the runtime's `Again` is written for each count up to this.
const MOST_CHECKED_AGAIN: usize = 12;

/// The fn type a function's own parameters and result say.
pub fn function_type_of(function: &FnNode) -> FnType {
    let parameters: Vec<Param> = (0..function.params as usize)
        .map(|index| Param {
            mode: match (function.owns.get(index), function.changes.get(index)) {
                (Some(true), _) => Mode::Own,
                (_, Some(true)) => Mode::Mut,
                _ => Mode::Read,
            },
            ty: function.locals[index].ty.clone(),
            source: function.sources.get(index).cloned().flatten(),
        })
        .collect();
    FnType {
        params: parameters,
        ret: function.ret.clone(),
        changes: false,
        source: None,
        owns: false,
        once: false,
    }
}

fn holds_borrow(value_type: &Type) -> bool {
    match shape::normal(value_type) {
        Type::Ref { .. } | Type::Items(_) => true,
        Type::Option(item) | Type::Vector(item) | Type::Array(item, _) => holds_borrow(&item),
        Type::Dict(ok, err) | Type::Result(ok, err) => holds_borrow(&ok) || holds_borrow(&err),
        Type::Struct(definition) => !definition.sources.is_empty(),
        Type::Variant(definition) => !definition.sources.is_empty(),
        _ => false,
    }
}

/// The node that makes the borrow, when `function` is one a form makes to
/// borrow part of a place to change: all it does is make that borrow.
pub fn part_made(function: &FnNode) -> Option<&Node> {
    let made = match &function.body.kind {
        NodeKind::Do(forms) => match forms.as_slice() {
            [made] => made,
            _ => return None,
        },
        _ => &function.body,
    };
    matches!(made.kind, NodeKind::MakeRef { .. }).then_some(made)
}

impl Body<'_, '_> {
    /// A call of the function a form makes to borrow part of a place to
    /// change: in Rust, the place itself with its steps.
    fn part_call(&mut self, function: &FnNode, args: &[Arg]) -> Option<Code> {
        let made = part_made(function)?;
        let NodeKind::MakeRef { root, steps, .. } = &made.kind else {
            return None;
        };
        // The function's parameters are the arguments, where they are.
        let mut inner = Body::new(self.emitter, function.ret.clone(), self.at_top);
        for (index, arg) in args.iter().enumerate() {
            let var = match arg {
                Arg::Lend(place, _) => self.place_var(place),
                Arg::Value(value) => {
                    let code = self.code(value);
                    let want = Want::Value(code.value_type.clone());
                    Var {
                        text: format!("({})", self.coerce(&code, &want)),
                        kind: Kind::Place,
                        value_type: code.value_type,
                        is_closure: false,
                    }
                }
            };
            inner.vars.insert(index as Slot, var);
        }
        let root = inner.var(*root).to_code();
        Some(inner.steps(root, steps))
    }

    fn project_fields(
        &self,
        code: &Code,
        definition: &aba_core::types::StructDef,
        mutable: bool,
    ) -> String {
        let Type::Struct(actual) = &code.value_type else {
            return code.text.clone();
        };
        let name = crate::names::struct_path(definition);
        let base = if mutable {
            code.to_changing_borrow()
        } else {
            code.to_borrow()
        };
        let borrow = if mutable { "&mut " } else { "&" };
        let fields = definition
            .fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let name = crate::names::struct_field(definition, index);
                let actual_index = actual.field(field).expect("checked required field");
                let actual_name = crate::names::struct_field(actual, actual_index);
                let place =
                    self.emitter
                        .field_place(&code.value_type, "(*__aba_source)", &actual_name);
                format!("{name}: {borrow}{place}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("match ({base}) {{ __aba_source => {name} {{ {fields} }} }}")
    }

    pub fn call(&mut self, callee: &Node, args: &[Arg], value_type: &Type, span: Span) -> Code {
        if let NodeKind::Function(function) = &callee.kind
            && function.captured.is_empty()
            && let Some(code) = self.part_call(function, args)
        {
            return code;
        }
        let parameters: Vec<Param> = match &callee.ty {
            Type::Function(function) => function.params.clone(),
            _ => Vec::new(),
        };
        let declared_result: Option<Type> = match &callee.ty {
            Type::Function(function) => match shape::normal(&function.ret) {
                Type::Ref {
                    mutable: false,
                    source,
                    inner,
                } if !matches!(*inner, Type::Param(_)) => Some(Type::Ref {
                    mutable: false,
                    source,
                    inner,
                }),
                _ => None,
            },
            _ => None,
        };
        // A value given beside something lent to change is worked out first, so
        // it may read what is lent, as Rust does in `v.push(v.len())`.
        let lends = args.iter().any(|arg| matches!(arg, Arg::Lend(..)));
        let mut first: Vec<String> = Vec::new();
        let mut given: Vec<String> = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let text = match arg {
                Arg::Lend(place, target) => {
                    let code = self.place_var(place).to_code();
                    let lent = match parameters.get(index).map(|param| &param.ty) {
                        Some(Type::Struct(def)) if def.is_field_requirement() => {
                            self.project_fields(&code, def, true)
                        }
                        _ => code.to_changing_borrow(),
                    };
                    self.mark(target.span, &lent)
                }
                Arg::Value(value)
                    if matches!(
                        parameters.get(index).map(|param| &param.ty),
                        Some(Type::Struct(def)) if def.is_field_requirement()
                    ) =>
                {
                    let Type::Struct(definition) = &parameters[index].ty else {
                        unreachable!()
                    };
                    let code = self.code(value);
                    self.project_fields(&code, definition, false)
                }
                Arg::Value(value) => {
                    let want = match parameters.get(index) {
                        Some(parameter) => Want::of_parameter(parameter),
                        None => Want::of_declared(&value.ty),
                    };
                    let text = self.write(value, &want);
                    let is_plain = matches!(want, Want::Value(_))
                        && !matches!(shape::normal(&value.ty), Type::Function(_))
                        && !matches!(value.kind, NodeKind::Const(_));
                    match lends && is_plain {
                        true => {
                            first.push(format!("let given_{index} = {text};"));
                            format!("given_{index}")
                        }
                        false => text,
                    }
                }
            };
            given.push(text);
        }
        let missing = match &callee.kind {
            NodeKind::Global(slot)
            | NodeKind::Use {
                place: Place::Global(slot),
                ..
            } => self.emitter.is_missing(*slot),
            _ => false,
        };
        if missing {
            let written = crate::printer::type_text(value_type, crate::printer::Unnamed::Hole);
            return Code::given(format!("rt::no_value::<{written}>()"), value_type);
        }
        // A call of a function written in Aba notes where it is, after
        // its arguments have run, for a panic's list of calls.
        let is_aba = match &callee.kind {
            NodeKind::Global(slot)
            | NodeKind::Use {
                place: Place::Global(slot),
                ..
            } => self.emitter.user_function(*slot).is_some(),
            _ => false,
        };
        if is_aba {
            let place = self.emitter.place_number(span);
            match given.last_mut() {
                // A closure's parameters are worked out from where it is
                // given, so one is not passed through.
                Some(last) if !last.contains('|') => {
                    *last = format!("rt::then_calling({last}, {place})");
                }
                _ => first.push(format!("rt::calling({place});")),
            }
        }
        let callee = match &callee.kind {
            NodeKind::Global(slot) => {
                // A C call says where it is, for a value that cannot cross.
                if self.emitter.is_c_function(*slot) {
                    given.push(self.here());
                }
                self.emitter.function_path(*slot)
            }
            NodeKind::Use {
                place: Place::Global(slot),
                ..
            } if self.emitter.is_c_function(*slot) => {
                given.push(self.here());
                self.emitter.function_path(*slot)
            }
            _ => format!("({})", self.code(callee).to_place()),
        };
        let call = format!("{callee}({})", given.join(", "));
        let call = match first.is_empty() {
            true => call,
            false => format!("{{ {} {call} }}", first.join(" ")),
        };
        // A function that gives a borrow to read gives one in Rust too,
        // where the checker's tree already has the value it points at.
        match (&declared_result, shape::normal(value_type)) {
            (_, Type::Ref { .. }) | (None, _) => Code::given(call, value_type),
            (Some(declared), _) => Code::given(call, declared),
        }
    }

    /// Captures one value by hand for a `move` closure: a `Copy` value as it
    /// is, any other as a borrow added to `prelude`. Gives what the body names.
    fn capture_by_hand(
        &self,
        outer: &Code,
        name: &str,
        changes: bool,
        prelude: &mut Vec<String>,
    ) -> Code {
        let value_type = shape::normal(&outer.value_type);
        let is_copied = shape::is_plain_copy(&value_type) && !changes;
        match (outer.kind, is_copied) {
            // Copied in by `move`, as a borrow that only reads is too.
            (_, true) | (Kind::Borrow, _) => outer.clone(),
            (Kind::BorrowMut | Kind::BorrowMutGiven, _) => {
                prelude.push(format!("let {name} = {};", outer.to_changing_borrow()));
                Code {
                    text: name.to_string(),
                    kind: Kind::BorrowMut,
                    ..outer.clone()
                }
            }
            (Kind::Value | Kind::Place, _) if changes => {
                prelude.push(format!("let {name} = {};", outer.to_changing_borrow()));
                Code {
                    text: name.to_string(),
                    kind: Kind::BorrowMut,
                    ..outer.clone()
                }
            }
            (Kind::Value | Kind::Place, _) => {
                prelude.push(format!("let {name} = {};", outer.to_borrow()));
                Code {
                    text: name.to_string(),
                    kind: Kind::Borrow,
                    ..outer.clone()
                }
            }
        }
    }

    /// Whether a fn that captures `held` may take it: the name is this code's
    /// to give, was made in the fn's own loop, and nothing names it again.
    /// `inside` counts the names the fn captures.
    fn is_last_use(&self, held: &Node, inside: &HashMap<Slot, usize>) -> bool {
        let NodeKind::Use {
            place: Place::Local(slot),
            ..
        } = &held.kind
        else {
            return false;
        };
        let var = self.var(*slot);
        if var.kind != Kind::Place || shape::is_plain_copy(&var.value_type) {
            return false;
        }
        if self.local_depth.get(slot).copied().unwrap_or(0) != self.loop_depth {
            return false;
        }
        let here = inside.get(slot).copied().unwrap_or(0);
        // A name another name may still borrow cannot be taken, as Rust's
        // `let pick = || &ws[0];` borrows `ws` beside a `find` that does.
        let still_borrowed = |level: &UsesAfter| {
            level.earlier.iter().any(|(holder, used)| {
                used.contains(slot)
                    && (level.later.contains(holder) || level.here.contains_key(holder))
            })
        };
        self.uses_after.iter().all(|level| {
            !level.later.contains(slot)
                && level.here.get(slot).copied().unwrap_or(0) <= here
                && !still_borrowed(level)
        })
    }

    /// A fn made where it is used, as a boxed Rust closure.
    pub fn closure(&mut self, function: &Rc<FnNode>, captured: &[Node], value_type: &Type) -> Code {
        let takes_globals = std::mem::take(&mut self.fn_takes_globals);
        let mut outer: Vec<Code> = captured.iter().map(|node| self.code(node)).collect();
        // The top-level values the fn names, when it is written at the
        // top level, where they are locals of `main`.
        let mut named: HashSet<Slot> = HashSet::new();
        if self.at_top {
            tree::globals_named(&function.body, &mut named);
        }
        let mut globals: Vec<(Slot, Var)> = Vec::new();
        for slot in named {
            if self.emitter.is_local_of_main(slot) {
                globals.push((slot, self.place_var(&Place::Global(slot))));
            }
        }
        globals.sort_by_key(|(slot, _)| *slot);
        // A fn given to a dread takes each top-level value it names that `main`
        // owns, as a `move` closure does. A value that is copied, or that the fn
        // already has from an outer fn, is captured as below.
        let (taken_globals, globals): (Vec<_>, Vec<_>) =
            globals.into_iter().partition(|(slot, var)| {
                takes_globals
                    && !self.global_overrides.contains_key(slot)
                    && var.kind == Kind::Place
                    && !shape::is_plain_copy(&var.value_type)
            });
        // A closure that takes something it captures is made with `move`, and the
        // rest is captured by hand: borrowed first, as a closure without `move`
        // would. Any other closure is left to Rust.
        let mut prelude: Vec<String> = Vec::new();
        let mut overrides: Vec<(Slot, Var)> = Vec::new();
        let is_taken = |index: usize| {
            matches!(&captured[index].kind, NodeKind::Use { gives: true, .. })
                || function
                    .state
                    .iter()
                    .any(|(held, _)| *held as usize == index)
        };
        let copies_all = !captured.is_empty() && captured.iter().all(|node| node.ty.is_copy());
        // A fn takes a name nothing names again, as Aba says.
        let mut inside: HashMap<Slot, usize> = HashMap::new();
        for held in captured {
            tree::count_locals(held, &mut inside);
        }
        // A fn that gives back a borrow may give one of what it captured,
        // which then stays where it is.
        let lends_out = holds_borrow(&function.ret);
        let taken: Vec<bool> = (0..captured.len())
            .map(|index| {
                let last = !lends_out && self.is_last_use(&captured[index], &inside);
                is_taken(index) || last
            })
            .collect();
        let is_taken = |index: usize| taken[index];
        let takes = copies_all || !taken_globals.is_empty() || (0..captured.len()).any(is_taken);
        if takes {
            for (index, code) in outer.iter_mut().enumerate() {
                if is_taken(index) {
                    continue;
                }
                let name = format!("captured_{index}");
                let changes = matches!(captured[index].ty, Type::Ref { mutable: true, .. });
                *code = self.capture_by_hand(code, &name, changes, &mut prelude);
            }
            for (slot, var) in &globals {
                let name = format!("captured_global_{slot}");
                let code = self.capture_by_hand(&var.to_code(), &name, false, &mut prelude);
                let var = Var {
                    text: code.text,
                    kind: code.kind,
                    value_type: code.value_type,
                    is_closure: code.is_closure,
                };
                overrides.push((*slot, var));
            }
        }
        let mut inner = Body::new(self.emitter, function.ret.clone(), self.at_top);
        inner.global_overrides = self.global_overrides.clone();
        inner.global_overrides.extend(overrides);
        inner.bind_locals(function);
        inner.note_assigned(&function.body);
        // Inside the fn a captured name is the name where the fn is made:
        // Rust captures it the way the body uses it.
        inner.captured = outer
            .into_iter()
            .map(|code| Code {
                kind: match code.kind {
                    Kind::Value => Kind::Place,
                    Kind::BorrowMutGiven => Kind::BorrowMut,
                    kind => kind,
                },
                ..code
            })
            .collect();
        // What a fn made with `own` owns and changes is the captured name
        // too, which `move` put in the fn.
        for (index, slot) in &function.state {
            if let Some(outer) = inner.captured.get(*index as usize).cloned() {
                let var = Var {
                    text: outer.text,
                    kind: Kind::Place,
                    value_type: outer.value_type,
                    is_closure: outer.is_closure,
                };
                inner.vars.insert(*slot, var);
            }
        }
        let function_type = match value_type {
            Type::Function(function_type) => function_type.as_ref().clone(),
            _ => function_type_of(function),
        };
        // A fn that changes what it captured or owns may keep what it is given.
        // Rust takes a borrow typed on a closure's parameter to last only for the
        // call, so the type is written inside the body instead.
        let changes_captured = captured
            .iter()
            .any(|node| matches!(node.ty, Type::Ref { mutable: true, .. }));
        let changes = changes_captured || !function.state.is_empty();
        let may_keep = changes && tree::keeps_a_parameter(function);
        let mut parameters: Vec<String> = Vec::with_capacity(function.params as usize);
        let mut typed_inside: Vec<String> = Vec::new();
        for (index, parameter) in function_type.params.iter().enumerate() {
            let bound = &function.locals[index];
            let name = body::local_name(bound);
            let written = printer::parameter_text(parameter, Unnamed::Hole);
            let word = inner.mut_word(bound.slot);
            match may_keep && written.starts_with('&') {
                true => {
                    parameters.push(name.clone());
                    typed_inside.push(format!("let {word}{name}: {written} = {name};"));
                }
                false => parameters.push(format!("{word}{name}: {written}")),
            }
        }
        let block = inner.write_block(&function.body, &Want::of_declared(&function.ret));
        let body = match typed_inside.is_empty() {
            true => block,
            false => format!("{{ {} {block} }}", typed_inside.join(" ")),
        };
        let word = if takes { "move " } else { "" };
        // The closure itself: Rust works out what it is from its body,
        // and it is boxed only where a fn type is asked for.
        let closure = format!("{word}|{}| {body}", parameters.join(", "));
        // A fn made without `once` may be called again: rustc checks
        // that, as it would a Rust closure asked to be `FnMut`.
        let closure = match function_type.once || parameters.len() > MOST_CHECKED_AGAIN {
            true => closure,
            false => format!("rt::again({closure})"),
        };
        let text = match prelude.is_empty() {
            true => format!("({closure})"),
            false => format!("{{ {} {closure} }}", prelude.join(" ")),
        };
        Code {
            is_closure: true,
            ..Code::value(text, value_type)
        }
    }
}
