//! Finding what a name refers to, telling the borrow checker how it is
//! used, and what to say when nothing has the name.

use crate::builtins::{BUILTINS, COMMANDS, FORMS, LIBRARY_MACROS, TYPES, is_builtin};
use crate::checker::{Checker, typed, written};
use crate::scope::{Scope, Use};
use aba_core::errors::ambiguous::Ambiguous;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::resolved::{Named, Node, NodeKind, Place, Slot};
use aba_core::types::Type;
use std::rc::Rc;

/// How many letters can differ for an unknown name to suggest a known one.
const MAX_SUGGESTION_DISTANCE: usize = 2;

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitute = previous[j] + usize::from(ca != *cb);
            current.push(substitute.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

pub(super) enum Found {
    Local {
        index: usize,
        slot: Slot,
        ty: Type,
        mutable: bool,
        /// A parameter the function was only lent.
        lent: bool,
    },
    Global {
        /// The name it is stored under: `queue/count` for `count` in queue.
        key: String,
        slot: Slot,
        ty: Type,
        mutable: bool,
    },
    /// A name from the code around a `fn`, which its body captures.
    Captured(Type),
    Builtin,
    Struct(String),
    /// A trait's contract, by the name it is stored under.
    Method(String),
    /// A generic function, by the name it is stored under.
    Generic(String),
    Ambiguous(Ambiguous),
    Missing,
}

impl Checker {
    pub(super) fn unknown(&self, span: Span, name: &str) -> Diagnostic {
        Diagnostic::error(Code::UnknownName, format!("unknown name `{name}`"))
            .at(span)
            .label("nothing has this name")
            .help(self.unknown_help(name))
    }

    fn unknown_help(&self, name: &str) -> String {
        if let Some(private) = self.private_match(name) {
            return format!("`{private}` is private; mark its contract @public");
        }
        // a module's name, written out in full
        if let Some(owner) = self.owners.get(name) {
            return self.full_path_help(name, owner);
        }
        if FORMS.iter().any(|(form, _)| *form == name) {
            return format!("`{name}` is a form; (doc {name}) shows how to use it");
        }
        if COMMANDS.iter().any(|(command, _)| *command == name) {
            return format!("`{name}` is a session command; (doc {name}) shows how to use it");
        }
        if let Some((_, module)) = LIBRARY_MACROS.iter().find(|(m, _)| *m == name) {
            return format!("`{name}` is a macro in {module}: write (use {module}) first");
        }
        if TYPES.iter().any(|(ty, _)| *ty == name) {
            return format!("`{name}` is a type; write it after a name, as n:{name}");
        }
        if name == "help" {
            return "for docs, write (doc NAME); for an error code, (explain CODE)".to_string();
        }
        let stored = self.close_candidates();
        let known = stored.iter().map(String::as_str).chain(
            BUILTINS
                .iter()
                .chain(&FORMS)
                .chain(&COMMANDS)
                .chain(&TYPES)
                .map(|(known, _)| *known),
        );
        let closest = known
            .map(|known| (edit_distance(name, known), known))
            .filter(|(distance, _)| *distance <= MAX_SUGGESTION_DISTANCE && *distance < name.len())
            .min();
        // def refuses a name with / in it, so that one is told of its
        // module, as rustc says "cannot find `x` in module `io`"
        match (closest, name.rsplit_once('/')) {
            (Some((_, similar)), _) => format!("a similar name exists: `{similar}`"),
            (None, Some((prefix, rest))) => match self.module_named(prefix) {
                Some(path) => format!("`{path}` exports no name `{rest}`"),
                None => format!(
                    "nothing is imported as `{prefix}`: (import MODULE :as {prefix}) brings one in"
                ),
            },
            (None, None) => format!("define it first: (def {name} ...)"),
        }
    }

    /// What to say about `key`, a name `owner` defines, written by its full path:
    /// a name is reached through a `use` or an import, never by its path.
    fn full_path_help(&self, key: &str, owner: &str) -> String {
        let last = key.rsplit('/').next().unwrap_or(key);
        if !self.exports.contains(key) {
            return format!("`{key}` is private; mark its contract @public");
        }
        match self.reachable_names(key).into_iter().find(|way| way != key) {
            Some(way) => format!("a name is not written by its module's path: write it as `{way}`"),
            None => format!("write (use {owner}) first, then `{last}`"),
        }
    }

    /// The names an unknown name may be a misspelling of, besides the built-ins:
    /// each as it is stored, and as the code checked now can write it.
    fn close_candidates(&self) -> Vec<String> {
        let mut names = Vec::new();
        let stored = self
            .globals
            .keys()
            .chain(self.contracts.keys())
            .chain(self.methods.keys());
        for key in stored {
            names.push(key.clone());
            names.extend(self.reachable_names(key));
        }
        let is_macro = |key: &str| self.macro_keys.contains(key);
        for key in &self.macro_keys {
            names.extend(self.written_names(key, &is_macro));
        }
        names
    }

    /// Records a macro the session defined, by its key, so a misspelt
    /// call to it is told of it.
    pub fn add_macro(&mut self, key: &str) {
        self.macro_keys.insert(key.to_string());
    }

    pub(super) fn find(&self, name: &str, scope: &Scope) -> Found {
        if let Some(index) = scope.locals.iter().rposition(|l| l.name == name) {
            let local = &scope.locals[index];
            return Found::Local {
                index,
                slot: local.slot,
                ty: local.ty.clone(),
                mutable: local.mutable,
                lent: local.lent,
            };
        }
        if let Some((_, ty)) = scope.enclosing.iter().find(|(n, _)| n == name) {
            return Found::Captured(ty.clone());
        }
        let key = match self.qualify(name) {
            Ok(key) => key,
            Err(ambiguous) => return Found::Ambiguous(ambiguous),
        };
        let name = key.as_str();
        if let Some(global) = self.globals.get(name) {
            // A top-level name that is not `@static` is a local of the
            // program's main, as in Rust: a function that names one is
            // refused by rustc, which cannot find it there.
            return Found::Global {
                key: key.clone(),
                slot: global.slot,
                ty: global.ty.clone(),
                mutable: global.mutable,
            };
        }
        let generic_fn = |c: &crate::checker::ContractInfo| {
            !c.params.is_empty() && matches!(c.ty, Type::Function(_))
        };
        if self.contracts.get(name).is_some_and(generic_fn) {
            return Found::Generic(key);
        }
        if let Some(contract) = self.contracts.get(name)
            && let Some(slot) = contract.slot
        {
            return Found::Global {
                key: key.clone(),
                slot,
                ty: contract.ty.clone(),
                mutable: false,
            };
        }
        if self.structs.contains_key(name) {
            return Found::Struct(key);
        }
        if let Some((Type::Struct(def), _)) = self.aliases.get(name)
            && self.types.borrow().c_layout(def).is_some()
        {
            return Found::Struct(def.name.clone());
        }
        // `==` is both a built-in and Equal's contract: the built-in wins,
        // and finds the impl itself
        if is_builtin(name) {
            return Found::Builtin;
        }
        if self.methods.contains_key(name) {
            return Found::Method(key);
        }
        Found::Missing
    }

    /// A name used as a value. A non-`Copy` value that is given away moves.
    pub(super) fn name(
        &self,
        name: &str,
        span: Span,
        scope: &mut Scope,
        use_: Use,
    ) -> Result<(Type, Node), Diagnostic> {
        match self.find(name, scope) {
            Found::Local { slot, ty, lent, .. } => {
                // a name a fn captured to change is a borrow of the
                // name around it, and stands for it: its value is what
                // the borrow points at, as the `n` of Rust's
                // `|| { n += 1; n }` is the number
                if let Type::Ref {
                    mutable: true,
                    inner,
                    ..
                } = &ty
                    && inner.is_copy()
                    && scope.changed.contains(&slot)
                {
                    let used = NodeKind::Use {
                        place: Place::Local(slot),
                        named: written(name, span),
                        gives: false,
                        takes: false,
                    };
                    return Ok(crate::expr::strip(ty.clone(), used.of(ty), span));
                }
                let giving = use_ == Use::Move && !ty.is_copy();
                // a value given away leaves its place, so what holds it
                // next is its only owner and changes it without a copy. A
                // lent value stays with its owner: what is given is a copy
                let takes = giving && !lent;
                if giving && lent {
                    let help = match self.needs_drop(&ty) {
                        true => {
                            format!("`{name}` is only lent here; take it with own to give it away")
                        }
                        false => format!(
                            "`{name}` is only lent here: take it with own, give a copy with (clone {name}), or pass the borrow on to a name that says so, (def name:Ref<{ty}> {name})"
                        ),
                    };
                    self.refuse_copy(span, &ty, &format!("giving away `{name}`"), &help)?;
                }
                let used = NodeKind::Use {
                    place: Place::Local(slot),
                    named: written(name, span),
                    gives: giving,
                    takes,
                };
                Ok(typed(ty, used))
            }
            Found::Global { key, .. }
                if self
                    .contracts
                    .get(&key)
                    .is_some_and(|contract| contract.unsafe_call) =>
            {
                Err(
                    Diagnostic::error(Code::BadForm, format!("`{name}` is unsafe"))
                        .at(span)
                        .help(format!("call it explicitly: (unsafe ({name} ...))")),
                )
            }
            Found::Global { key, slot, ty, .. } => {
                let giving = use_ == Use::Move && !ty.is_copy();
                let takes = giving;
                let used = NodeKind::Use {
                    place: Place::Global(slot),
                    named: Named {
                        written: name.into(),
                        held: key.as_str().into(),
                        span,
                    },
                    gives: giving,
                    takes,
                };
                scope.uses.insert(key);
                Ok(typed(ty, used))
            }
            // a captured value is shared with the fn, never moved into it. A fn
            // made without `own` borrows it, as Rust's `|| res.name.len()` borrows
            // `res`, and the name still drops it; one made with `own` takes it
            Found::Captured(ty) => {
                let index = scope.capture(name, &ty);
                Ok(typed(ty, NodeKind::Captured(index)))
            }
            Found::Generic(_) => Err(Diagnostic::error(
                Code::BadForm,
                format!("`{name}` is generic"),
            )
            .at(span)
            .label("it is made for its types when called, so it can only be called")
            .help(format!("call it: ({name} ...)"))),
            Found::Method(_) => Err(Diagnostic::error(
                Code::BadForm,
                format!("`{name}` is a trait's contract"),
            )
            .at(span)
            .label("it has one function per type, so it can only be called")
            .help(format!("call it: ({name} ...)"))),
            Found::Struct(_) => Err(Diagnostic::error(
                Code::BadForm,
                format!("`{name}` is a type"),
            )
            .at(span)
            .label("a struct, not a value")
            .help(format!("build one: ({name} :field value)"))),
            Found::Builtin => Err(Diagnostic::error(
                Code::BadForm,
                format!("`{name}` can only be called"),
            )
            .at(span)
            .label("a built-in, not a value")
            .help(format!("call it: ({name} ...)"))),
            Found::Ambiguous(ambiguous) => Err(ambiguous.at(span)),
            Found::Missing => Err(self.unknown(span, name)),
        }
    }

    /// The place a part of a value is at, to change it where it is, as Rust's
    /// `&mut s.items`: a chain of `get`s from a place, or any form that gives a
    /// `Ref<mut>`. The borrow is made just before the form that changes it runs.
    fn part_place(
        &self,
        arg: &aba_core::trees::ast::Expr,
        scope: &mut Scope,
    ) -> Result<(Place, Type, Named), Diagnostic> {
        let error = |label: &str, help: &str| {
            Diagnostic::error(Code::MutArgumentNotVar, "this cannot change")
                .at(arg.span)
                .label(label.to_string())
                .note("changing a value needs a place: a var, a part of one, or a Ref<mut>")
                .help(help.to_string())
        };
        // a name of the checker's own for the borrow, held until the form
        // that asked for it has run
        let hold = |scope: &mut Scope, node: Node| {
            let name: Rc<str> = format!(" part{}", scope.next_slot).into();
            let slot = scope.bind(&name, node.ty.clone(), false);
            scope
                .prelude
                .push(NodeKind::Def(slot, Box::new(node), arg.span).of(Type::Nil));
            let named = Named {
                written: name.clone(),
                held: name,
                span: arg.span,
            };
            (Place::Local(slot), named)
        };
        let (whole, keys) = self.get_chain(arg, scope);
        if keys.is_empty() {
            let (ty, node) = self.infer(arg, scope, None, Use::Move)?;
            let Type::Ref {
                mutable: true,
                inner,
                ..
            } = &ty
            else {
                // a value made here is changed where it is made, as Rust
                // changes a temporary in `make().push(1)`: rustc judges it
                self.leave_to_rustc(error("not a place", "give it a name first: (var name ...)"))?;
                let (place, named) = hold(scope, node);
                return Ok((place, ty, named));
            };
            let inner = inner.as_ref().clone();
            let (place, named) = hold(scope, node);
            return Ok((place, inner, named));
        }
        let (ty, call) = self.lend_to_change(whole, keys, None, arg.span, scope)?;
        let (place, named) = hold(scope, call);
        Ok((place, ty, named))
    }

    /// The whole value a chain of `get`s starts from, and the key of each
    /// `get`, from the whole value in: none when `arg` is not a `get`.
    pub(super) fn get_chain<'a>(
        &self,
        arg: &'a aba_core::trees::ast::Expr,
        scope: &Scope,
    ) -> (
        &'a aba_core::trees::ast::Expr,
        Vec<&'a aba_core::trees::ast::Expr>,
    ) {
        use aba_core::trees::ast::ExprKind;
        let mut keys = Vec::new();
        let mut whole = arg;
        while let ExprKind::Call(head, args) = &whole.kind
            && matches!(&head.kind, ExprKind::Name(n) if n == "get")
            && args.len() == 2
            && matches!(self.find("get", scope), Found::Builtin)
        {
            keys.push(&args[1]);
            whole = &args[0];
        }
        keys.reverse();
        (whole, keys)
    }

    /// A `Ref<mut>` to the place `whole`, or to the part of it the `keys` lead to:
    /// the type it points at, and the call that makes it, to the function a user
    /// would write for the borrow: `(defn items! [s] (get s :items))`.
    pub(super) fn lend_to_change(
        &self,
        whole: &aba_core::trees::ast::Expr,
        keys: Vec<&aba_core::trees::ast::Expr>,
        then: Option<(aba_core::trees::resolved::RefStep, Type)>,
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        use aba_core::trees::ast::ExprKind;
        use aba_core::trees::resolved::{Arg, Bound, FnNode, RefStep};
        use aba_core::types::{FnType, Mode, Param};
        let error = |label: &str, help: &str| {
            Diagnostic::error(Code::MutArgumentNotVar, "this cannot change")
                .at(span)
                .label(label.to_string())
                .note("changing a value needs a place: a var, a part of one, or a Ref<mut>")
                .help(help.to_string())
        };
        let (place, mut ty, target) = self.place(whole, scope)?;
        // a mut parameter is the caller's value: a borrow of part of it is
        // made here, as the result of a function that gives a Ref<mut>
        // is, so it points into the caller's value and not this call's
        let direct = match &whole.kind {
            ExprKind::Name(name) => match self.find(name, scope) {
                Found::Local { index, slot, .. }
                    if scope.params.get(index).is_some_and(|p| p.mode == Mode::Mut) =>
                {
                    Some(slot)
                }
                _ => None,
            },
            _ => None,
        };
        let mut params = vec![Param {
            mode: Mode::Mut,
            ty: ty.clone(),
            source: None,
        }];
        let mut given = vec![Arg::Lend(place, target)];
        let mut steps = Vec::with_capacity(keys.len());
        for key in keys {
            match (&ty, &key.kind) {
                (Type::Struct(def), ExprKind::Keyword(field)) => {
                    let Some((index, field_ty)) = self.field_of(def, field) else {
                        return Err(self.unknown_field(def, field, key.span));
                    };
                    if self
                        .types
                        .borrow()
                        .c_layout(def)
                        .and_then(|layout| layout.bit_fields.get(index))
                        .is_some_and(Option::is_some)
                    {
                        return Err(error(
                            "a C bit-field needs a checked write",
                            "change the field with put!",
                        ));
                    }
                    steps.push(RefStep::Field(index as u32));
                    ty = field_ty;
                }
                _ => {
                    let Some(item) = ty.item().cloned() else {
                        return Err(error(
                            "not a part of a struct, a Vector or an Array",
                            "get a field with :name, or an item with a usize",
                        ));
                    };
                    let (index_ty, index) =
                        self.check(key, scope, Some(&Type::Usize), Use::Read)?;
                    if !self.settles(&index_ty, &Type::Usize) {
                        return Err(error("not a usize index", "an item is at a usize"));
                    }
                    if direct.is_some() {
                        steps.push(RefStep::Index(index));
                        ty = item;
                        continue;
                    }
                    // the index goes in as a parameter of its own
                    let slot = params.len() as Slot;
                    params.push(Param {
                        mode: Mode::Read,
                        ty: Type::Usize,
                        source: None,
                    });
                    given.push(Arg::Value(index));
                    steps.push(RefStep::Index(NodeKind::Local(slot).of(Type::Usize)));
                    ty = item;
                }
            }
        }
        // a last step the caller knows: into what a matched case holds
        if let Some((step, part)) = then {
            steps.push(step);
            ty = part;
        }
        let ret = Type::Ref {
            mutable: true,
            source: None,
            inner: Box::new(ty.clone()),
        };
        if let Some(root) = direct {
            let made = NodeKind::MakeRef { root, steps, span };
            return Ok((ty, made.of(ret)));
        }
        let made = NodeKind::MakeRef {
            root: 0,
            steps,
            span,
        };
        let locals = params
            .iter()
            .enumerate()
            .map(|(slot, param)| Bound {
                slot: slot as Slot,
                ty: param.ty.clone(),
                name: format!(" in{slot}").into(),
                mutable: false,
            })
            .collect();
        let function = FnNode {
            name: None,
            slots: params.len() as u32,
            params: params.len() as u32,
            owns: vec![false; params.len()],
            changes: params.iter().map(|p| p.mode == Mode::Mut).collect(),
            captured: Vec::new(),
            drops: Vec::new(),
            sources: vec![None; params.len()],
            locals,
            ret: ret.clone(),
            body: NodeKind::Do(vec![made.of(ret.clone())]).of(ret.clone()),
            state: Vec::new(),
        };
        let callee = NodeKind::Function(Rc::new(function)).of(Type::Function(Rc::new(FnType {
            params,
            ret: ret.clone(),
            changes: false,
            source: None,
            owns: false,
            once: false,
        })));
        let call = NodeKind::Call {
            callee: Box::new(callee),
            args: given,
            span,
        };
        Ok((ty, call.of(ret)))
    }

    /// The place a changing operation works on: a name made with `var`, or a
    /// `mut` or `own` parameter.
    pub(super) fn place(
        &self,
        arg: &aba_core::trees::ast::Expr,
        scope: &mut Scope,
    ) -> Result<(Place, Type, Named), Diagnostic> {
        let error = |label: &str, help: String| {
            Diagnostic::error(Code::MutArgumentNotVar, "this cannot change")
                .at(arg.span)
                .label(label.to_string())
                .note("changing a value needs a name made with var")
                .help(help)
        };
        let aba_core::trees::ast::ExprKind::Name(name) = &arg.kind else {
            return self.part_place(arg, scope);
        };
        // a changeable borrow is a place: changing it changes what it points at
        let through = |ty: &Type| -> Result<Option<Type>, Diagnostic> {
            match ty {
                Type::Ref {
                    mutable: true,
                    inner,
                    ..
                } => Ok(Some(inner.as_ref().clone())),
                Type::Ref { inner, .. } => {
                    self.leave_to_rustc(error(
                        "a read-only borrow",
                        format!("borrow it as Ref<mut ...> to change it through `{name}`"),
                    ))?;
                    Ok(Some(inner.as_ref().clone()))
                }
                _ => Ok(None),
            }
        };
        match self.find(name, scope) {
            Found::Local {
                slot,
                ty,
                mutable,
                lent,
                ..
            } => {
                if let Some(inner) = through(&ty)? {
                    return Ok((Place::Local(slot), inner, written(name, arg.span)));
                }
                if !mutable && lent {
                    self.leave_to_rustc(error(
                        "a parameter that is only lent to read",
                        format!("mark `{name}` mut in the contract to change it"),
                    ))?;
                }
                if !mutable && !lent {
                    self.leave_to_rustc(error(
                        "made with def, not var",
                        format!("make it with var: (var {name} ...)"),
                    ))?;
                }
                Ok((Place::Local(slot), ty, written(name, arg.span)))
            }
            Found::Global {
                key,
                slot,
                ty,
                mutable,
            } => {
                let target = Named {
                    written: name.as_str().into(),
                    held: key.as_str().into(),
                    span: arg.span,
                };
                scope.uses.insert(key);
                if let Some(inner) = through(&ty)? {
                    return Ok((Place::Global(slot), inner, target));
                }
                if !mutable {
                    self.leave_to_rustc(error(
                        "made with def, not var",
                        format!("make it with var: (var {name} ...)"),
                    ))?;
                }
                Ok((Place::Global(slot), ty, target))
            }
            Found::Captured(_) => {
                *self.wanted_capture.borrow_mut() = Some(name.to_string());
                Err(error(
                    "captured from around this fn",
                    format!("a fn reads `{name}`; pass it in as a mut parameter to change it"),
                ))
            }
            _ => {
                self.name(name, arg.span, scope, Use::Read)?;
                Err(error("not a var", "put it in a var first".to_string()))
            }
        }
    }
}
