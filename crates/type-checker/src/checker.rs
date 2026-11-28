//! The checker: what a session has defined, and checking each top-level form.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Binder, Expr, ExprKind, FnExpr, Storage};
use aba_core::trees::resolved::{FnNode, Hook, Named, Node, NodeKind, Slot};
use aba_core::types::{
    CType, EnumDef, FnType, HandleDef, Link, Mode, StructDef, TraitDef, Type, TypeId, TypeParam,
    TypeText, Types, VariantDef,
};

use crate::builtins::{BUILTINS, COMMANDS, FORMS, TYPES, is_builtin};
use crate::generics;
use crate::modules::Imports;
use crate::plan::{Checked, Instances, NewType, Plan};
use crate::scope::{Returns, Scope, Use};
use crate::traits::{self, BUILTIN_TRAITS, GenericImpl, ImplInfo};

#[derive(Debug, Clone)]
pub struct ContractInfo {
    pub ty: Type,
    pub doc: Option<String>,
    pub head: String,
    /// The global slot the definition will fill. A struct has none.
    pub slot: Option<Slot>,
    pub export: bool,
    pub c_export: Option<Span>,
    pub unsafe_call: bool,
    pub test: bool,
    /// A generic function's type parameters; its type mentions them.
    pub params: Vec<Rc<TypeParam>>,
    /// For an extern contract: what its name is bound to.
    pub link: Option<Link>,
}

#[derive(Debug, Clone)]
pub struct GlobalInfo {
    pub slot: Slot,
    pub ty: Type,
    pub mutable: bool,
    pub plain_function: bool,
    /// How it is kept: a `@static` is what a function may read.
    pub storage: Storage,
    pub test: bool,
    /// The top-level names its value uses, so `clear` can refuse.
    pub uses: BTreeSet<String>,
}

/// The impl being checked: its trait instance and type, its functions'
/// slots, and the types it gives a generic trait.
type ImplSlots = ((String, String), Vec<(String, Slot)>, Vec<Type>);

/// How many global slots a top-level value of a type takes.
pub type SlotWidth = Rc<dyn Fn(&Type) -> Slot>;

pub struct Checker {
    pub contracts: HashMap<String, ContractInfo>,
    pub globals: HashMap<String, GlobalInfo>,
    pub structs: HashMap<String, Rc<StructDef>>,
    pub enums: HashMap<String, Rc<EnumDef>>,
    pub variants: HashMap<String, Rc<VariantDef>>,
    pub handles: HashMap<String, Rc<HandleDef>>,
    pub aliases: HashMap<String, (Type, Option<CType>)>,
    pub traits: HashMap<String, Rc<TraitDef>>,
    /// Each trait contract's name, and the trait it belongs to.
    pub methods: HashMap<String, String>,
    /// Each impl, by trait name and type as written.
    pub(crate) impls: HashMap<(String, String), ImplInfo>,
    pub(crate) generic_impls: Vec<GenericImpl>,
    /// Each trait contract's default body, by the contract's name.
    pub(crate) defaults: HashMap<String, (Rc<FnExpr>, Span)>,
    /// The impl being checked and its slots, so its functions can call
    /// each other through the trait.
    pub(crate) pending_impl: RefCell<Option<ImplSlots>>,
    /// The module being checked; `None` for typed code. A `RefCell`, as it
    /// changes while a generic function's copy is made.
    pub(crate) module: RefCell<Option<String>>,
    /// What each module, and typed code, has imported.
    pub(crate) imports: HashMap<Option<String>, Imports>,
    pub(crate) exports: HashSet<String>,
    /// The module each stored name came from.
    pub(crate) owners: HashMap<String, String>,
    /// The key of each macro the session has, `aba/flow/when`, for the help an
    /// unknown name gets.
    pub(crate) macro_keys: HashSet<String>,
    /// Each generic function's body and where it is defined.
    pub generics: HashMap<String, (Rc<FnExpr>, Span)>,
    /// Each copy of a generic function made, `first<i64>`, and its slot.
    /// Copies are made while checking, which only reads the checker.
    pub(crate) fn_instances: RefCell<HashMap<String, Slot>>,
    /// What each copy in `fn_instances` was made from, so `clear` forgets
    /// only the copies a name takes with it.
    pub(crate) copies: RefCell<HashMap<String, CopyOf>>,
    /// Copies made by the form being checked, not yet handed out.
    pub(crate) pending: RefCell<Vec<(String, Slot, Rc<FnNode>)>>,
    /// What each struct and variant holds, by the type's number. Whatever
    /// runs or compiles the tree reads it too.
    pub types: Rc<RefCell<Types>>,
    /// Each (trait, type) whose generic impl is being looked for, one
    /// inside the next, so a bound that needs itself is seen.
    pub(crate) asking: RefCell<Vec<(String, String)>>,
    /// Why a generic impl's copy could not be made while checking this
    /// form: the form's own error, as the impl exists and cannot be used.
    pub(crate) failed_impl: RefCell<Option<Diagnostic>>,
    /// The name a fn tried to change that it only captured: said by the
    /// error, so the fn can be checked again borrowing it to change.
    pub(crate) wanted_capture: RefCell<Option<String>>,
    /// The types whose `show` or `repr` is called through a slot with no
    /// impl in it yet: the trait, the type and the slot.
    pub(crate) late_text: RefCell<Vec<(String, Type, Slot)>>,
    /// Each generic type's instance made, `Stack<i64>`.
    pub(crate) type_instances: RefCell<HashMap<String, Type>>,
    /// The instances over open parameters being made now: one that holds
    /// itself finds itself here, as the others find themselves made.
    pub(crate) building: RefCell<Vec<(String, Type)>>,
    /// How many copies are being made inside one another.
    pub(crate) depth: Cell<u32>,
    pub(crate) next_slot: Cell<Slot>,
    /// How wide a top-level value is: whatever runs the tree may keep a struct as
    /// its fields, one slot each. One when nothing says otherwise.
    pub slot_width: Option<SlotWidth>,
    pub default_integer: Type,
    pub v1_scripts: bool,
    pub legacy_library_sources: HashSet<usize>,
    /// The type whose contract is being checked, which its fields may name.
    pub(crate) defining: RefCell<Vec<NewType>>,
    pub(crate) signatures: RefCell<Vec<(String, Option<Span>)>>,
    /// The type contracts after the form being checked, in its file.
    pub(crate) later: RefCell<Vec<Expr>>,
    /// The contracts of `later` this form named, checked early, by name.
    pub(crate) early: RefCell<Vec<(String, Plan)>>,
    /// Each type whose contract this form finished, by its written name.
    pub(crate) finished: RefCell<Vec<(String, NewType)>>,
    /// The type name the check did not know.
    pub(crate) unknown: RefCell<Option<String>>,
    /// Instances of a generic type made while it was still being defined:
    /// filled once it is whole.
    pub(crate) awaited: RefCell<Vec<Type>>,
    /// Every struct and variant made while this form is checked.
    pub(crate) made_now: RefCell<Vec<Type>>,
    /// Set while the rest of a block is read ahead for a name's type: each open
    /// part of a type that a use has settled, and what it is.
    pub(crate) ahead: RefCell<Option<generics::Bindings>>,
    /// While reading ahead: each open part only a number written with no type
    /// has said, and that number's own type. A later use that says more wins.
    pub(crate) unless_said: RefCell<generics::Bindings>,
    /// The number the next open part of a type is named by.
    pub(crate) next_open: Cell<usize>,
    /// Set while two types with open parts are matched part by part.
    pub(crate) matching: Cell<bool>,
    /// Set when a type made from a generic one grew past `LONGEST_TYPE`.
    pub(crate) endless: Cell<bool>,
    /// Set while a form is checked a second time for rustc to judge: what would
    /// give away a lent or shared value is written as asked.
    pub(crate) for_rustc: Cell<bool>,
    /// Set when the form was refused by a rule rustc also makes: it is checked
    /// again for rustc to judge.
    pub(crate) left_to_rustc: Cell<bool>,
    /// The structs and variants a hook is being made for, so one that holds
    /// itself is not walked forever.
    pub(crate) walking: RefCell<Vec<String>>,
    /// Each drop hook worked out while one form is checked, by the type's number.
    /// Emptied between forms, as an impl or a `clear` changes the answers.
    pub(crate) drop_hooks: RefCell<HashMap<TypeId, Hook>>,
    /// The structs and variants code let go with no `drop!` of their own:
    /// by the form being checked, and by the forms that ran. An impl of
    /// Drop for one would not be seen by that code.
    pub(crate) let_go_now: RefCell<std::collections::HashSet<TypeId>>,
    let_go: RefCell<std::collections::HashSet<TypeId>>,
    /// How many times a hook met a type whose contract is still being
    /// checked: a hook that did is not kept.
    pub(crate) unfilled_met: Cell<u32>,
}

/// What a copy of a generic function, or of a generic impl's function,
/// was made from.
pub(crate) struct CopyOf {
    /// The generic function it is a copy of; `None` for an impl's.
    pub(crate) generic: Option<String>,
    /// The top-level names its body uses.
    pub(crate) uses: BTreeSet<String>,
}

/// The longest name a type made from a generic one may have. One that
/// holds itself with a type that grows, as `Grow<Vector<T>>` inside
/// `Grow<T>`, has no end; Rust stops at a depth too.
pub(crate) const LONGEST_TYPE: usize = 2048;

/// The enum `compare` gives.
pub(crate) const ORDER: &str = "Order";

impl Default for Checker {
    /// A checker that knows only the built-ins: the `Order` enum and the
    /// traits `Equal`, `Comp`, `Show` and `Repr`.
    fn default() -> Checker {
        let mut checker = Checker {
            contracts: HashMap::new(),
            globals: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            variants: HashMap::new(),
            handles: HashMap::new(),
            aliases: HashMap::new(),
            traits: HashMap::new(),
            methods: HashMap::new(),
            impls: HashMap::new(),
            generic_impls: Vec::new(),
            defaults: HashMap::new(),
            pending_impl: RefCell::new(None),
            module: RefCell::new(None),
            imports: HashMap::new(),
            exports: HashSet::new(),
            owners: HashMap::new(),
            macro_keys: HashSet::new(),
            generics: HashMap::new(),
            fn_instances: RefCell::new(HashMap::new()),
            copies: RefCell::new(HashMap::new()),
            pending: RefCell::new(Vec::new()),
            types: Rc::default(),
            asking: RefCell::new(Vec::new()),
            failed_impl: RefCell::new(None),
            wanted_capture: RefCell::new(None),
            late_text: RefCell::new(Vec::new()),
            type_instances: RefCell::new(HashMap::new()),
            building: RefCell::new(Vec::new()),
            depth: Cell::new(0),
            next_slot: Cell::new(0),
            slot_width: None,
            default_integer: Type::I64,
            v1_scripts: false,
            legacy_library_sources: HashSet::new(),
            defining: RefCell::new(Vec::new()),
            signatures: RefCell::new(Vec::new()),
            later: RefCell::new(Vec::new()),
            early: RefCell::new(Vec::new()),
            finished: RefCell::new(Vec::new()),
            unknown: RefCell::new(None),
            awaited: RefCell::new(Vec::new()),
            made_now: RefCell::new(Vec::new()),
            ahead: RefCell::new(None),
            unless_said: RefCell::new(Vec::new()),
            next_open: Cell::new(0),
            matching: Cell::new(false),
            endless: Cell::new(false),
            for_rustc: Cell::new(false),
            left_to_rustc: Cell::new(false),
            walking: RefCell::new(Vec::new()),
            drop_hooks: RefCell::new(HashMap::new()),
            let_go_now: RefCell::default(),
            let_go: RefCell::default(),
            unfilled_met: Cell::new(0),
        };
        let order = Rc::new(EnumDef {
            name: ORDER.to_string(),
            cases: ["Less", "Equal", "Greater"]
                .iter()
                .enumerate()
                .map(|(n, case)| (case.to_string(), n as i64))
                .collect(),
        });
        checker.contracts.insert(
            ORDER.to_string(),
            ContractInfo {
                ty: Type::Enum(order.clone()),
                doc: Some(
                    "What compare gives: Order/Less, Order/Equal or Order/Greater.".to_string(),
                ),
                head: "(contract Order (enum [Less Equal Greater]))".to_string(),
                slot: None,
                export: false,
                c_export: None,
                unsafe_call: false,
                test: false,
                params: Vec::new(),
                link: None,
            },
        );
        checker.enums.insert(ORDER.to_string(), order.clone());
        for def in traits::builtin_traits(&Type::Enum(order)) {
            for method in &def.methods {
                checker
                    .methods
                    .insert(method.name.clone(), def.name.clone());
            }
            checker.traits.insert(def.name.clone(), Rc::new(def));
        }
        checker
    }
}

/// A local's name where it is written: it is kept under the same name.
pub(crate) fn written(name: &str, span: Span) -> Named {
    let name: Rc<str> = name.into();
    Named {
        written: name.clone(),
        held: name,
        span,
    }
}

pub(crate) fn typed(ty: Type, kind: NodeKind) -> (Type, Node) {
    (ty.clone(), kind.of(ty))
}

pub(crate) fn plural_sources(count: usize) -> String {
    match count {
        1 => "1 source name".to_string(),
        count => format!("{count} source names"),
    }
}

pub(crate) fn mismatch(
    span: Span,
    headline: impl Into<String>,
    expected: &Type,
    found: &Type,
) -> Diagnostic {
    Diagnostic::error(Code::TypeMismatch, headline)
        .at(span)
        .label(format!("expected `{expected}`, found `{found}`"))
        .help(format!("make this a `{expected}`"))
}

pub(crate) fn count_error(span: Span, name: &str, takes: &str) -> Diagnostic {
    Diagnostic::error(
        Code::WrongArgumentCount,
        format!("wrong number of arguments to `{name}`"),
    )
    .at(span)
    .label(format!("`{name}` takes {takes}"))
    .help(format!("pass {takes}"))
}

pub(crate) fn plural(n: usize) -> String {
    match n {
        1 => "1 argument".to_string(),
        _ => format!("{n} arguments"),
    }
}

/// What lets `function` change an argument, as the error's label says it,
/// or `None` when nothing does.
pub(crate) fn changes(function: &FnType) -> Option<&'static str> {
    let changeable = |ty: &Type| matches!(ty, Type::Ref { mutable: true, .. });
    if function.params.iter().any(|p| p.mode == Mode::Mut) {
        Some("a `mut` parameter")
    } else if function.params.iter().any(|p| changeable(&p.ty)) {
        Some("a `Ref<mut>` parameter")
    } else if changeable(&function.ret) {
        Some("a `Ref<mut>` given back")
    } else {
        None
    }
}

impl Checker {
    pub(super) fn v1_at(&self, span: Span) -> bool {
        self.v1_scripts && !self.legacy_library_sources.contains(&span.source)
    }

    /// Checks one top-level form and says what running it will do. One refused
    /// only by a rule rustc also makes is checked again as written, and rustc
    /// judges it: Aba refuses nothing there that rustc would take.
    pub fn check_top(&self, expr: &Expr) -> Result<Checked, Diagnostic> {
        self.left_to_rustc.set(false);
        let error = match self.check_top_once(expr) {
            Ok(checked) => return Ok(checked),
            Err(error) => error,
        };
        if !self.left_to_rustc.get() {
            return Err(error);
        }
        self.for_rustc.set(true);
        let again = self.check_top_once(expr);
        self.for_rustc.set(false);
        again.map_err(|_| error)
    }

    fn check_top_once(&self, expr: &Expr) -> Result<Checked, Diagnostic> {
        self.unknown.replace(None);
        self.endless.set(false);
        self.made_now.borrow_mut().clear();
        let result = self.with_instances(|| {
            self.fill_late_text();
            let checked = self.check_form(expr)?;
            self.settle();
            match self.endless.get() {
                true => Err(
                    Diagnostic::error(Code::UnknownType, "a type here grows without end")
                        .at(expr.span)
                        .label("a generic type holds itself with a type that grows each time")
                        .help("hold it with its own parameters, as List<T> inside List<T>"),
                ),
                false => Ok(checked),
            }
        });
        self.later.borrow_mut().clear();
        self.awaited.borrow_mut().clear();
        let early = std::mem::take(&mut *self.early.borrow_mut());
        let finished = std::mem::take(&mut *self.finished.borrow_mut());
        let made = std::mem::take(&mut *self.made_now.borrow_mut());
        match result {
            Ok((mut checked, instances)) => {
                checked.instances = instances;
                checked.early = early;
                Ok(checked)
            }
            Err(error) => {
                // an instance of a type this form did not get to define is
                // not kept for the next form to find
                if !finished.is_empty() || !early.is_empty() {
                    let mut kept = self.type_instances.borrow_mut();
                    for ty in &made {
                        kept.remove(&ty.to_string());
                    }
                }
                Err(error)
            }
        }
    }

    /// Checks each default body of a trait just added, once, with `Self`
    /// open. Gives the copies of generic functions they needed.
    pub fn check_defaults(&self, trait_name: &str) -> Result<Instances, Diagnostic> {
        self.with_instances(|| self.check_trait_defaults(trait_name))
            .map(|((), instances)| instances)
    }

    /// Removes a trait whose defaults failed their check.
    pub fn drop_trait(&mut self, trait_name: &str) {
        self.apply_clear(trait_name);
    }

    /// Runs a check, and hands out the copies of generic functions it made; when
    /// it fails, those copies are forgotten, as their slots are never filled.
    fn with_instances<T>(
        &self,
        check: impl FnOnce() -> Result<T, Diagnostic>,
    ) -> Result<(T, Instances), Diagnostic> {
        // a hook kept from an earlier form may call a copy that form's
        // failure forgot
        self.drop_hooks.borrow_mut().clear();
        self.let_go_now.borrow_mut().clear();
        let result = check();
        let result = match self.failed_impl.take() {
            Some(error) => result.and(Err(error)),
            None => result,
        };
        let made = self.pending.take();
        match result {
            Ok(value) => Ok((
                value,
                made.into_iter().map(|(_, s, node)| (s, node)).collect(),
            )),
            Err(error) => {
                let mut instances = self.fn_instances.borrow_mut();
                for (id, _, _) in made {
                    instances.remove(&id);
                }
                Err(error)
            }
        }
    }

    pub(crate) fn fresh_slot(&self) -> Slot {
        let slot = self.next_slot.get();
        self.next_slot.set(slot + 1);
        slot
    }

    /// The first of the slots no global has yet that a top-level value of
    /// type `ty` takes.
    pub(crate) fn fresh_slots(&self, ty: &Type) -> Slot {
        let slot = self.next_slot.get();
        self.next_slot.set(slot + self.width_of(ty));
        slot
    }

    /// How many global slots a top-level value of type `ty` takes.
    pub fn width_of(&self, ty: &Type) -> Slot {
        self.slot_width.as_ref().map_or(1, |width| width(ty).max(1))
    }

    fn check_form(&self, expr: &Expr) -> Result<Checked, Diagnostic> {
        let expr = &self.qualify_definitions(expr)?;
        let plan = match &expr.kind {
            ExprKind::Contract(contract) => self.check_contract(contract, expr.span)?,
            ExprKind::Def {
                binder,
                value,
                mutable,
                storage,
            } => {
                let mut scope = Scope::new(Returns::Nothing);
                self.check_global(binder, value, *mutable, *storage, &mut scope)?
            }
            ExprKind::Trait(trait_expr) => self.check_trait(trait_expr, expr.span)?,
            ExprKind::Impl(impl_expr) => self.check_impl(impl_expr, expr.span)?,
            ExprKind::Import(_) => unreachable!("the session runs imports itself"),
            _ => {
                let mut scope = Scope::new(Returns::Nothing);
                let (ty, node) = self.check(expr, &mut scope, None, Use::Read)?;
                // what the form made only to read is dropped as it ends
                let node = Self::scoped(node, self.drops_since(&scope, 0));
                Plan::Value {
                    repr: Rc::new(self.repr_hook(&ty)),
                    ty,
                    node,
                    frame: scope.max_slot,
                    locals: scope.bound,
                    uses: scope.uses,
                }
            }
        };
        Ok(Checked {
            plan,
            instances: Vec::new(),
            early: Vec::new(),
        })
    }

    pub(crate) fn taken(&self, name: &str, span: Span) -> Option<Diagnostic> {
        let error = |what: &str| {
            Diagnostic::error(Code::AlreadyDefined, format!("`{name}` is already {what}"))
                .at(span)
                .label("defined again here")
        };
        // a module's `queue/len` is still `len`, which no module may take
        let bare = name.rsplit('/').next().unwrap_or(name);
        let fixed = is_builtin(bare)
            || FORMS.iter().chain(&COMMANDS).any(|(form, _)| *form == bare)
            || TYPES.iter().any(|(ty, _)| *ty == bare)
            || [
                "Some", "None", "Ok", "Err", "nil", "Self", "Copy", "Ref", ORDER,
            ]
            .contains(&bare)
            || BUILTIN_TRAITS.contains(&bare)
            || self
                .methods
                .get(bare)
                .is_some_and(|t| BUILTIN_TRAITS.contains(&t.as_str()));
        if fixed {
            return Some(error("built in").help("pick another name"));
        }
        if let Some(owner) = self.methods.get(name) {
            return Some(
                error(&format!("a contract of the trait `{owner}`"))
                    .note("one name is one function; each type gives its own in an impl")
                    .help("pick another name"),
            );
        }
        let defined = self.globals.contains_key(name)
            || self.structs.contains_key(name)
            || self.enums.contains_key(name)
            || self.variants.contains_key(name)
            || self.handles.contains_key(name)
            || self.aliases.contains_key(name)
            || self.traits.contains_key(name);
        defined.then(|| error("defined").help(format!("(clear {name}) frees the name first")))
    }
}

impl Checker {
    pub(crate) fn check_name_rules(
        &self,
        name: &str,
        ty: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let returns = match ty {
            Type::Function(function) => &function.ret,
            other => other,
        };
        if name.ends_with('?') && *returns != Type::Bool {
            return Err(Diagnostic::error(
                Code::PredicateNotBool,
                format!("`{name}` must return `bool`"),
            )
            .at(span)
            .label(format!("returns `{returns}`"))
            .note("a name ending in ? asks a question")
            .help("return `bool`, or drop the ? from the name"));
        }
        if let Type::Function(function) = ty
            && !name.ends_with('!')
            && let Some(label) = changes(function)
        {
            return Err(Diagnostic::error(
                Code::MutWithoutBang,
                format!("`{name}` changes an argument"),
            )
            .at(span)
            .label(label)
            .note("only a name ending in ! may change its arguments")
            .help(format!("rename it `{name}!`")));
        }
        Ok(())
    }

    fn check_global(
        &self,
        binder: &Binder,
        value: &Expr,
        mutable: bool,
        storage: Storage,
        scope: &mut Scope,
    ) -> Result<Plan, Diagnostic> {
        if let Some(error) = self.taken(&binder.name, binder.span) {
            return Err(error);
        }
        let misplaced = |annotation, headline: &str, label: &str, help: &str| {
            Err(Diagnostic::error(Code::BadForm, headline.to_string())
                .at(binder.span.with_annotation(annotation))
                .label(label.to_string())
                .help(help.to_string()))
        };
        if storage.is_static && mutable {
            return misplaced(
                storage.static_at,
                "a `@static` cannot change",
                "made with var",
                "make it with def; pass what changes in as a mut parameter",
            );
        }
        if storage.is_lazy && !storage.is_static {
            return misplaced(
                storage.lazy_at,
                "`@lazy` goes with `@static`",
                "a lazy value is made on its first read, wherever that is",
                "write both: @[static lazy]",
            );
        }
        if storage.is_static && matches!(value.kind, ExprKind::Fn(_)) {
            return misplaced(
                storage.static_at,
                "a function needs no `@static`",
                "every function can call it already",
                "leave out @static",
            );
        }
        let name = &binder.name;
        let contract = self.contracts.get(name);
        if contract.is_some_and(|c| c.link.is_some()) {
            return Err(Diagnostic::error(
                Code::AlreadyDefined,
                format!("`{name}` is bound by extern"),
            )
            .at(binder.span)
            .label("its contract already says where it comes from")
            .help(format!("drop this defn, or (clear {name}) first")));
        }
        let needs_contract = || {
            Diagnostic::error(Code::MissingContract, format!("`{name}` has no contract"))
                .at(binder.span)
                .label("a top-level function needs one")
                .help(format!("add (contract {name} [types] type \"doc\") first"))
        };
        let annotated = match &binder.ty {
            Some(text) => Some(self.resolve(text, binder.span)?),
            None => None,
        };
        let (ty, node) = match (&value.kind, contract) {
            (ExprKind::Fn(_), None) => return Err(needs_contract()),
            (ExprKind::Fn(function), Some(contract)) => {
                let Type::Function(expected) = &contract.ty else {
                    return Err(Diagnostic::error(
                        Code::ContractMismatch,
                        format!("`{name}` is not a function"),
                    )
                    .at(binder.span)
                    .label(format!("its contract says `{}`", contract.ty))
                    .help("give it a value of that type, or a function contract"));
                };
                scope.type_names = Rc::new(
                    contract
                        .params
                        .iter()
                        .map(|p| (p.name.clone(), Type::Param(p.clone())))
                        .collect(),
                );
                let (ty, checked, _) =
                    self.check_fn(function, Some(expected), value.span, Some(name), scope)?;
                if !contract.params.is_empty() {
                    // checked once with its parameters left open; each call
                    // makes the copy that runs
                    return Ok(Plan::Generic {
                        name: name.clone(),
                        function: function.clone(),
                        span: value.span,
                        checked,
                    });
                }
                typed(ty, NodeKind::Function(checked))
            }
            _ => {
                let expected = contract.map(|c| c.ty.clone()).or_else(|| annotated.clone());
                let (ty, node) = self.check(value, scope, expected.as_ref(), Use::Move)?;
                // what the value's form made only to read is dropped once
                // the value is worked out
                let node = Self::scoped(node, self.drops_since(scope, 0));
                if matches!(ty, Type::Function(_)) && contract.is_none() {
                    return Err(needs_contract());
                }
                self.check_name_rules(name, &ty, binder.span)?;
                (ty, node)
            }
        };
        if let (Some(annotated), Some(contract)) = (&annotated, contract)
            && *annotated != contract.ty
        {
            return Err(mismatch(
                binder.span,
                "the type differs from the contract",
                &contract.ty,
                annotated,
            ));
        }
        let slot = match contract.and_then(|c| c.slot) {
            Some(slot) => slot,
            None => self.fresh_slots(contract.map_or(&ty, |c| &c.ty)),
        };
        let info = GlobalInfo {
            slot,
            ty: contract.map_or(ty, |c| c.ty.clone()),
            mutable,
            plain_function: !mutable
                && matches!(&node.kind, NodeKind::Function(function) if function.captured.is_empty()),
            storage,
            test: contract.is_some_and(|c| c.test),
            uses: std::mem::take(&mut scope.uses),
        };
        Ok(Plan::Define {
            name: name.clone(),
            at: binder.span,
            info,
            node,
            frame: scope.max_slot,
            locals: scope.bound.clone(),
        })
    }

    /// `Ref<T>`, `Ref<mut T>` or `Ref<^a T>`.
    pub(crate) fn resolve_ref(
        &self,
        args: &[TypeText],
        span: Span,
        params: &[Rc<TypeParam>],
    ) -> Result<Type, Diagnostic> {
        let mut mutable = false;
        let mut source = None;
        let mut inner = None;
        for arg in args {
            match arg {
                TypeText::Name(word, rest) if word == "mut" && rest.is_empty() => mutable = true,
                TypeText::Name(word, rest) if word.starts_with('^') && rest.is_empty() => {
                    source = Some(word[1..].to_string());
                }
                other if inner.is_none() => {
                    inner = Some(self.resolve_in(other, span, params)?);
                }
                _ => {
                    return Err(Diagnostic::error(Code::UnknownType, "`Ref` takes one type")
                        .at(span)
                        .help("write it as Ref<str>, Ref<mut Point> or Ref<^a str>"));
                }
            }
        }
        let Some(inner) = inner else {
            return Err(
                Diagnostic::error(Code::UnknownType, "`Ref` needs a type to borrow")
                    .at(span)
                    .help("write it as Ref<str>"),
            );
        };
        if self.v1_at(span) && mutable && inner == Type::Str {
            return Err(
                Diagnostic::error(Code::BadForm, "cannot borrow read-only text to change")
                    .at(span)
                    .help("use Ref<mut String> for a writable buffer"),
            );
        }
        Ok(Type::Ref {
            mutable,
            source,
            inner: Box::new(inner),
        })
    }

    /// Removes a name from what has been defined, unless something still uses it.
    /// Gives the global slots it held, for whatever runs the session to empty.
    pub fn clear(&mut self, name: &str, span: Span) -> Result<Vec<Slot>, Diagnostic> {
        let name = self.clearable(name, span)?;
        // every slot a value kept as its fields takes
        let slots = |slot: Slot, ty: &Type| slot..slot + self.width_of(ty);
        let global = self.globals.get(&name).map(|g| slots(g.slot, &g.ty));
        let bound = self
            .contracts
            .get(&name)
            .and_then(|c| Some(slots(c.slot?, &c.ty)));
        let held: Vec<Slot> = global.into_iter().chain(bound).flatten().collect();
        self.apply_clear(&name);
        Ok(held)
    }

    /// The key `name` is stored under, as `clear` finds it.
    pub fn stored_name(&self, name: &str) -> String {
        self.qualify(name).unwrap_or_else(|_| name.to_string())
    }

    /// The stored name of `name`, when nothing stops it being cleared.
    fn clearable(&self, name: &str, span: Span) -> Result<String, Diagnostic> {
        let name = &self.qualify(name).map_err(|a| a.at(span))?;
        let fixed = name == ORDER || BUILTIN_TRAITS.contains(&name.as_str());
        if fixed {
            return Err(
                Diagnostic::error(Code::BadForm, format!("`{name}` is built in"))
                    .at(span)
                    .label("built-in names cannot be cleared")
                    .help("clear a name you defined"),
            );
        }
        let user = self
            .impls
            .iter()
            .find(|((t, _), _)| t == name)
            .map(|(_, info)| {
                (
                    format!("(impl {name} {})", info.type_name),
                    info.type_name.clone(),
                )
            })
            .or_else(|| {
                let g = self.generic_impls.iter().find(|g| g.trait_name == *name)?;
                Some((g.head.clone(), g.ty.to_string()))
            });
        if let Some((user, type_name)) = user {
            return Err(Diagnostic::error(
                Code::ClearWhileUsed,
                format!("`{name}` is used by `{user}`"),
            )
            .at(span)
            .label(format!("`{user}` still uses it"))
            .help(format!(
                "clear the type first, which drops its impls: (clear {type_name})"
            )));
        }
        let known = self.globals.contains_key(name)
            || self.generics.contains_key(name)
            || self.contracts.contains_key(name)
            || self.traits.contains_key(name);
        if !known {
            return Err(self.unknown(span, name));
        }
        // A value or a function another uses may be cleared: the name goes,
        // and what uses it keeps it. A value of main's own is dropped
        // where it is cleared, and rustc refuses that while a borrow of it
        // is still used; one a function reaches lasts as long as the
        // program, as a Rust `static` does.
        // an impl's function that calls the name would find nothing
        let mut callers: Vec<String> = self
            .impls
            .iter()
            .filter(|(_, info)| info.uses.contains(name))
            .map(|((of, ty), _)| format!("{of} for {ty}"))
            .collect();
        callers.sort();
        if let Some(user) = callers.first() {
            return Err(Diagnostic::error(
                Code::ClearWhileUsed,
                format!("`{name}` is used by the impl of `{user}`"),
            )
            .at(span)
            .label("a function of that impl uses it")
            .help("clear the type the impl is for first, which drops its impls"));
        }
        // a value or a contract of the type would meet its redefinition
        let types = self.types.borrow();
        let mut holders: Vec<&String> = self
            .globals
            .iter()
            .filter(|(other, info)| *other != name && info.ty.mentions(name, &types))
            .map(|(other, _)| other)
            .chain(
                self.contracts
                    .iter()
                    .filter(|(other, info)| *other != name && info.ty.mentions(name, &types))
                    .map(|(other, _)| other),
            )
            .collect();
        holders.sort();
        holders.dedup();
        if let Some(holder) = holders.first() {
            return Err(Diagnostic::error(
                Code::ClearWhileUsed,
                format!("`{name}` is still the type of `{holder}`"),
            )
            .at(span)
            .label(format!("`{holder}` has a value or a contract of this type"))
            .help(format!("clear `{holder}` first: (clear {holder})")));
        }
        // a trait's contract or an impl that names the type would meet its
        // redefinition too, and take the new type for the old
        let in_fn = |function: &FnType| {
            let mut parts = function.params.iter().map(|p| &p.ty).chain([&function.ret]);
            parts.any(|ty| ty.mentions(name, &types))
        };
        let mut traits: Vec<&String> = self
            .traits
            .iter()
            .filter(|(_, def)| def.methods.iter().any(|method| in_fn(&method.ty)))
            .map(|(other, _)| other)
            .collect();
        traits.sort();
        if let Some(user) = traits.first() {
            return Err(Diagnostic::error(
                Code::ClearWhileUsed,
                format!("`{name}` is used by the trait `{user}`"),
            )
            .at(span)
            .label(format!("a contract of `{user}` has this type in it"))
            .help(format!("clear `{user}` first: (clear {user})")));
        }
        let mut impls: Vec<String> = self
            .impls
            .iter()
            .filter(|(_, info)| {
                let built_from = info.type_name != *name && info.ty.mentions(name, &types);
                built_from || info.trait_args.iter().any(|ty| ty.mentions(name, &types))
            })
            .map(|((of, ty), _)| format!("{of} for {ty}"))
            .collect();
        impls.sort();
        if let Some(user) = impls.first() {
            return Err(Diagnostic::error(
                Code::ClearWhileUsed,
                format!("`{name}` is used by the impl of `{user}`"),
            )
            .at(span)
            .label("that impl has this type in it, and lasts as long as its own type")
            .help("clear the type the impl is for first, which drops its impls"));
        }
        Ok(name.clone())
    }

    /// The docs of a name, form or type.
    pub fn doc(&self, name: &str, span: Span) -> Result<String, Diagnostic> {
        let type_name = name.split('<').next().unwrap_or(name);
        let fixed = TYPES
            .iter()
            .chain(&FORMS)
            .chain(&COMMANDS)
            .chain(&BUILTINS)
            .find(|(known, _)| *known == name || *known == type_name);
        if let Some((_, doc)) = fixed {
            return Ok(doc.to_string());
        }
        let name = &self.qualify(name).map_err(|a| a.at(span))?;
        match self.contracts.get(name) {
            Some(contract) => Ok(contract
                .doc
                .clone()
                .unwrap_or_else(|| format!("`{name}` has no doc string."))),
            None if self.globals.contains_key(name) => Ok(format!("`{name}` has no contract.")),
            None if self.traits.contains_key(name) || self.methods.contains_key(name) => {
                let doc = match self.traits.get(name) {
                    Some(def) => def.doc.clone(),
                    None => self.traits[&self.methods[name]]
                        .method(name)
                        .and_then(|m| m.doc.clone()),
                };
                Ok(doc.unwrap_or_else(|| format!("`{name}` has no doc string.")))
            }
            None => Err(self.unknown(span, name)),
        }
    }

    /// Records what a top-level form changed, once it has run.
    pub fn apply(&mut self, checked: &Checked) {
        self.drop_hooks.borrow_mut().clear();
        // the form ran: what it let go without a drop! stays so
        let now = std::mem::take(&mut *self.let_go_now.borrow_mut());
        self.let_go.borrow_mut().extend(now);
        self.record_owner(&checked.plan);
        match &checked.plan {
            Plan::Contract(name, info, def) => {
                match def {
                    Some(NewType::Struct(def)) => {
                        self.structs.insert(name.clone(), def.clone());
                    }
                    Some(NewType::Enum(def)) => {
                        self.enums.insert(name.clone(), def.clone());
                    }
                    Some(NewType::Variant(def)) => {
                        self.variants.insert(name.clone(), def.clone());
                    }
                    Some(NewType::Handle(def)) => {
                        self.handles.insert(name.clone(), def.clone());
                    }
                    Some(NewType::Alias(ty, c)) => {
                        self.aliases.insert(name.clone(), (ty.clone(), c.clone()));
                    }
                    None => {}
                }
                self.contracts.insert(name.clone(), info.clone());
            }
            Plan::Trait(def, _, defaults) => {
                for method in &def.methods {
                    self.methods.insert(method.name.clone(), def.name.clone());
                }
                for (name, function, span) in defaults {
                    self.defaults
                        .insert(name.clone(), (function.clone(), *span));
                }
                self.traits.insert(def.name.clone(), def.clone());
            }
            Plan::GenericImpl(generic) => self.generic_impls.push(generic.clone()),
            Plan::Impl(plan) => {
                self.impls.insert(
                    (plan.trait_name.clone(), plan.type_name.clone()),
                    ImplInfo {
                        module: self.module.borrow().clone(),
                        ty: plan.ty.clone(),
                        type_name: plan.type_name.clone(),
                        trait_args: plan.trait_args.clone(),
                        slots: plan
                            .methods
                            .iter()
                            .map(|(m, s, _)| (m.clone(), *s))
                            .collect(),
                        uses: plan.uses.clone(),
                    },
                );
            }
            Plan::Define { name, info, .. } => {
                self.globals.insert(name.clone(), info.clone());
            }
            Plan::Generic {
                name,
                function,
                span,
                ..
            } => {
                self.generics
                    .insert(name.clone(), (function.clone(), *span));
            }
            // a fn the form made may now be kept by a top-level name it
            // names, as one pushed onto a vector or sent on a channel is:
            // that name then uses whatever the form does
            Plan::Value { uses, .. } => {
                let keepers: Vec<String> = uses
                    .iter()
                    .filter(|name| {
                        // a var that can hold a borrow may have been put
                        // one of a top-level name a function of the form
                        // names, as `(push! rs (look))` is: it then uses
                        // that function, which cannot be cleared under it
                        self.globals.get(*name).is_some_and(|info| {
                            let borrows = info.mutable && info.ty.may_hold_borrow();
                            borrows
                                || info.ty.holds_mut_borrow()
                                || self.holds_fn(&info.ty, &mut Vec::new())
                        })
                    })
                    .cloned()
                    .collect();
                for keeper in keepers {
                    let others = uses.iter().filter(|name| **name != keeper).cloned();
                    if let Some(info) = self.globals.get_mut(&keeper) {
                        info.uses.extend(others);
                    }
                }
            }
        }
    }

    /// Whether a value of `ty` can hold a fn, or a dread, which runs one. `seen`
    /// holds the structs and variants already looked into, as one may hold itself.
    fn holds_fn(&self, ty: &Type, seen: &mut Vec<u32>) -> bool {
        match ty {
            Type::Function(_) | Type::Dread(_) => true,
            Type::Array(item, _)
            | Type::Vector(item)
            | Type::Option(item)
            | Type::Chan(item)
            | Type::Items(item) => self.holds_fn(item, seen),
            Type::Result(ok, err) => self.holds_fn(ok, seen) || self.holds_fn(err, seen),
            Type::Struct(def) => {
                if seen.contains(&def.id) {
                    return false;
                }
                seen.push(def.id);
                let fields = self.fields_of(def);
                fields.iter().any(|field| self.holds_fn(field, seen))
            }
            Type::Variant(def) => {
                if seen.contains(&def.id) {
                    return false;
                }
                seen.push(def.id);
                let cases = self.cases_of(def);
                cases.iter().flatten().any(|part| self.holds_fn(part, seen))
            }
            _ => false,
        }
    }

    /// Forgets the copies of generic functions that use the function or value
    /// `name`, and the copies that call those: the next use makes them again. The
    /// other copies stay, so a `clear` costs nothing that does not use the name.
    fn forget_copies_using(&self, name: &str) {
        let mut instances = self.fn_instances.borrow_mut();
        let mut copies = self.copies.borrow_mut();
        copies.retain(|id, _| instances.contains_key(id));
        let mut gone = vec![name.to_string()];
        loop {
            let uses_gone = |id: &String| match copies.get(id) {
                Some(copy) => {
                    let of_gone = copy.generic.as_ref().is_some_and(|g| gone.contains(g));
                    of_gone || gone.iter().any(|name| copy.uses.contains(name))
                }
                // made some way that kept no record: it may use anything
                None => true,
            };
            let stale: Vec<String> = instances
                .keys()
                .filter(|id| uses_gone(id))
                .cloned()
                .collect();
            if stale.is_empty() {
                return;
            }
            for id in stale {
                instances.remove(&id);
                match copies.remove(&id).and_then(|copy| copy.generic) {
                    Some(generic) if !gone.contains(&generic) => gone.push(generic),
                    Some(_) => {}
                    // nothing says which copies call an impl's function,
                    // or one with no record: they all go
                    None => {
                        instances.clear();
                        copies.clear();
                        return;
                    }
                }
            }
        }
    }

    /// Removes a name, and a type's impls or a trait's contracts with it.
    pub(crate) fn apply_clear(&mut self, name: &str) {
        self.drop_hooks.borrow_mut().clear();
        let shapes_types = self.structs.contains_key(name)
            || self.enums.contains_key(name)
            || self.variants.contains_key(name)
            || self.handles.contains_key(name)
            || self.aliases.contains_key(name)
            || self.traits.contains_key(name);
        if shapes_types {
            // nothing says which bodies name a type or call a trait's
            // functions: every copy was made for the old definitions, and
            // the next use makes new ones
            self.fn_instances.borrow_mut().clear();
            self.copies.borrow_mut().clear();
            self.type_instances.borrow_mut().clear();
        } else {
            self.forget_copies_using(name);
        }
        self.globals.remove(name);
        self.generics.remove(name);
        self.contracts.remove(name);
        self.structs.remove(name);
        self.enums.remove(name);
        self.variants.remove(name);
        self.handles.remove(name);
        self.aliases.remove(name);
        if let Some(def) = self.traits.remove(name) {
            for method in &def.methods {
                self.methods.remove(&method.name);
                self.defaults.remove(&method.name);
            }
        }
        self.impls.retain(|_, info| info.type_name != name);
        self.generic_impls.retain(|g| {
            let family = match &g.ty {
                Type::Struct(def) => def.family().to_string(),
                Type::Variant(def) => def.family().to_string(),
                other => other.to_string(),
            };
            family != name
        });
    }
}
