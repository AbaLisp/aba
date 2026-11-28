//! Traits: checking `trait` and `impl`, finding the impl a trait call
//! goes to, and the hooks `==`, `show` and batch evaluation uses when a type has a
//! user's impl inside it.

use std::collections::BTreeSet;
use std::rc::Rc;

use crate::checker::{Checker, count_error, plural, typed};
use crate::generics::{Bindings, bound_to, mentions, unknowns, worked_out};
use crate::plan::Plan;
use crate::scope::{Scope, Use};
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Expr, ImplExpr, TraitExpr};
use aba_core::trees::resolved::{Const, FnNode, Hook, Node, NodeKind, Op, Slot};
use aba_core::types::{
    Bound, FnType, Method, Mode, Param, SELF, StructDef, TraitDef, Type, TypeParam, TypeText,
    VariantDef, trait_key, trait_of_key,
};

/// The traits every session starts with. `Copy` is not one: a type
/// derives it, `@(derive Copy)`.
pub const BUILTIN_TRAITS: [&str; 7] = ["Equal", "Comp", "Show", "Repr", "Hash", ITER, DROP];

use crate::drops::DROP;

/// The trait whose `next!` gives items one at a time: what `each` goes over.
pub const ITER: &str = "Iter";

/// The item type of a built-in iterator: `Items<T>` from `(iter xs)`, and a
/// channel, which is its own.
pub(super) fn builtin_iter_item(ty: &Type) -> Option<Type> {
    match ty.read() {
        Type::Items(item) | Type::Chan(item) => Some(item.as_ref().clone()),
        _ => None,
    }
}

/// An impl the session has: the type it is for, and the global slot of
/// each of its functions.
#[derive(Debug, Clone)]
pub struct ImplInfo {
    /// The module the impl is in, so it goes if the module fails.
    pub module: Option<String>,
    pub ty: Type,
    pub type_name: String,
    /// The types it gives a generic trait: `[i64]` for `Iter<i64>`.
    pub trait_args: Vec<Type>,
    pub slots: Vec<(String, Slot)>,
    /// The top-level names its functions use, so `clear` can refuse.
    pub uses: BTreeSet<String>,
}

/// One impl for every instance of a generic type: `(impl Show Stack<T>
/// [T:Show] ...)`. Each instance it is used for gets copies of its functions.
#[derive(Debug, Clone)]
pub struct GenericImpl {
    /// The instance it gives, with the parameters open: `Iter<T>`.
    pub trait_name: String,
    /// The trait itself: `Iter`.
    pub trait_base: String,
    /// The types it gives the trait, with the parameters open: `[T]`.
    pub trait_args: Vec<Type>,
    pub params: Vec<Rc<TypeParam>>,
    /// The type, with the parameters open: `Stack<T>`.
    pub ty: Type,
    /// The functions it gives, by the trait's names for them; the rest are
    /// the trait's defaults.
    pub functions: Vec<(String, Rc<aba_core::trees::ast::FnExpr>, Span)>,
    pub module: Option<String>,
    pub head: String,
}

/// A checked impl, ready to put its functions in their slots.
#[derive(Debug)]
pub struct ImplPlan {
    pub trait_name: String,
    pub trait_args: Vec<Type>,
    pub ty: Type,
    pub type_name: String,
    pub head: String,
    pub methods: Vec<(String, Slot, Rc<FnNode>)>,
    /// The top-level names its functions use.
    pub uses: BTreeSet<String>,
}

fn method(name: &str, params: Vec<Type>, ret: Type, doc: &str) -> Method {
    let ty = FnType {
        params: params
            .into_iter()
            .map(|ty| Param {
                mode: Mode::Read,
                ty,
                source: None,
            })
            .collect(),
        ret,
        changes: false,
        source: None,
        owns: false,
        once: false,
    };
    Method {
        name: name.to_string(),
        head: format!("(contract {name} {ty})"),
        ty,
        doc: Some(doc.to_string()),
    }
}

pub(super) fn builtin_traits(order: &Type) -> Vec<TraitDef> {
    let one = |name: &str, doc: &str, m: Method| TraitDef {
        name: name.to_string(),
        params: Vec::new(),
        doc: Some(doc.to_string()),
        export: false,
        methods: vec![m],
    };
    vec![
        one(
            "Equal",
            "Things == and != work on.",
            method(
                "==",
                vec![self_of("Equal"), self_of("Equal")],
                Type::Bool,
                "Whether two values are equal.",
            ),
        ),
        one(
            "Comp",
            "Things < > <= >= work on, all built from compare.",
            method(
                "compare",
                vec![self_of("Comp"), self_of("Comp")],
                order.clone(),
                "Whether the first is less than, equal to or greater than the second.",
            ),
        ),
        one(
            "Hash",
            "Things a map can key by: equal values hash the same.",
            method(
                "hash",
                vec![self_of("Hash")],
                Type::U64,
                "A number for the value, the same for equal values.",
            ),
        ),
        one(
            "Show",
            "Things with their own text for a person, like Python's __str__.",
            method(
                "show",
                vec![self_of("Show")],
                Type::Str,
                "Its text for a person: (println (show x)) prints it.",
            ),
        ),
        iter_trait(),
        one(
            DROP,
            "Things that let something go when they go away, as a File closes.",
            Method {
                name: "drop!".to_string(),
                head: "(contract drop! [mut Self] nil)".to_string(),
                ty: FnType {
                    params: vec![Param {
                        mode: Mode::Mut,
                        ty: self_of(DROP),
                        source: None,
                    }],
                    ret: Type::Nil,
                    changes: false,
                    source: None,
                    owns: false,
                    once: false,
                },
                doc: Some("Let go of what the value holds. It runs by itself, once.".to_string()),
            },
        ),
        one(
            "Repr",
            "Things with their own display representation, like Python's __repr__.",
            method(
                "repr",
                vec![self_of("Repr")],
                Type::Str,
                "The text batch evaluation shows.",
            ),
        ),
    ]
}

/// `Self` in a trait's contracts: a parameter bound to the trait.
pub(super) fn self_of(trait_name: &str) -> Type {
    Type::Param(Rc::new(TypeParam {
        name: SELF.to_string(),
        bounds: vec![Bound::plain(trait_name)],
    }))
}

fn iter_trait() -> TraitDef {
    let item = Rc::new(TypeParam {
        name: "T".to_string(),
        bounds: Vec::new(),
    });
    let ty = FnType {
        params: vec![Param {
            mode: Mode::Mut,
            ty: self_of(ITER),
            source: None,
        }],
        ret: Type::Option(Box::new(Type::Param(item.clone()))),
        changes: false,
        source: None,
        owns: false,
        once: false,
    };
    TraitDef {
        name: ITER.to_string(),
        params: vec![item],
        doc: Some("Things that give items one at a time, as each goes over them.".to_string()),
        export: false,
        methods: vec![Method {
            name: "next!".to_string(),
            head: format!("(contract next! {ty})"),
            ty,
            doc: Some("The next item, or None when there are no more.".to_string()),
        }],
    }
}

/// `Plain` stays `Plain`: a hook only when something inside needs one.
fn items(item: Hook) -> Hook {
    match item {
        Hook::Plain => Hook::Plain,
        item => Hook::Items(Box::new(item)),
    }
}

/// Which of the two traits a hook is being made for.
#[derive(Clone, Copy, PartialEq)]
enum Made {
    Equal,
    Hash,
}

impl Checker {
    pub(super) fn check_trait(&self, expr: &TraitExpr, span: Span) -> Result<Plan, Diagnostic> {
        self.with_signature(&expr.name, expr.public, || {
            self.check_trait_signature(expr, span)
        })
    }

    fn check_trait_signature(&self, expr: &TraitExpr, span: Span) -> Result<Plan, Diagnostic> {
        let name = &expr.name;
        if let Some(error) = self.taken(name, span) {
            return Err(error);
        }
        let mut methods: Vec<Method> = Vec::new();
        let trait_params = self.type_params(&expr.params, span)?;
        let Type::Param(me) = self_of(name) else {
            unreachable!("self_of gives a parameter");
        };
        // Self, and the types a generic trait takes
        let me: Vec<Rc<TypeParam>> = std::iter::once(me)
            .chain(trait_params.iter().cloned())
            .collect();
        for (contract, contract_span) in &expr.contracts {
            let method_name = &contract.name;
            let aba_core::trees::ast::ContractKind::Function(params, ret) = &contract.kind else {
                unreachable!("lowering keeps only function contracts in a trait");
            };
            if let Some(error) = self.taken(method_name, *contract_span) {
                return Err(error);
            }
            if self.contracts.contains_key(method_name)
                || methods.iter().any(|m| m.name == *method_name)
            {
                return Err(Diagnostic::error(
                    Code::AlreadyDefined,
                    format!("`{method_name}` already has a contract"),
                )
                .at(*contract_span)
                .label("a second contract")
                .help("pick another name"));
            }
            let params = self.params_of(params, &me)?;
            if !params.iter().any(|p| p.ty.is_self()) {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{method_name}` has no Self parameter"),
                )
                .at(*contract_span)
                .label("a call finds its impl by the Self argument")
                .help(format!("take Self: (contract {method_name} [Self] ...)")));
            }
            let ty = FnType {
                params,
                ret: self.resolve_in(ret, *contract_span, &me)?,
                changes: false,
                source: None,
                owns: false,
                once: false,
            };
            self.check_name_rules(
                method_name,
                &Type::Function(Rc::new(ty.clone())),
                *contract_span,
            )?;
            methods.push(Method {
                name: method_name.clone(),
                head: format!("(contract {method_name} {ty})"),
                ty,
                doc: contract.doc.clone(),
            });
        }
        let shown = match trait_params.is_empty() {
            true => name.clone(),
            false => {
                let names: Vec<&str> = trait_params.iter().map(|p| p.name.as_str()).collect();
                format!("{name}<{}>", names.join(" "))
            }
        };
        let def = TraitDef {
            name: name.clone(),
            params: trait_params,
            doc: expr.doc.clone(),
            export: expr.public.is_some(),
            methods,
        };
        let defaults = expr
            .defaults
            .iter()
            .map(|f| {
                let method = def
                    .method_named(&f.binder.name)
                    .expect("lowering pairs each default");
                (method.name.clone(), f.function.clone(), f.span)
            })
            .collect();
        Ok(Plan::Trait(
            Rc::new(def),
            format!("(trait {shown})"),
            defaults,
        ))
    }

    pub(super) fn check_impl(&self, expr: &ImplExpr, span: Span) -> Result<Plan, Diagnostic> {
        // `Iter<i64>`: the trait, and the types given a generic one
        let written = &expr.trait_name.name;
        let (base, arg_texts) = match TypeText::parse(written) {
            Some(TypeText::Name(name, args)) => (name, args),
            _ => (written.clone(), Vec::new()),
        };
        let trait_name = &self
            .qualify(&base)
            .map_err(|a| a.at(expr.trait_name.span))?;
        if trait_name == "Copy" {
            return Err(
                Diagnostic::error(Code::BadForm, "`Copy` is not given by an impl")
                    .at(expr.trait_name.span)
                    .label("Copy has no functions")
                    .help("derive it on the type's contract: @(derive Copy)"),
            );
        }
        let Some(def) = self.traits.get(trait_name) else {
            return Err(Diagnostic::error(
                Code::UnknownName,
                format!("unknown trait `{trait_name}`"),
            )
            .at(expr.trait_name.span)
            .label("no trait has this name")
            .help(format!("define it first: (trait {trait_name} \"doc\" ...)")));
        };
        let params = self.type_params(&expr.params, expr.ty_span)?;
        let trait_args = self.type_args(
            &base,
            &def.params,
            &arg_texts,
            expr.trait_name.span,
            &params,
        )?;
        let key = trait_key(trait_name, &trait_args);
        let ty = self.resolve_in(&expr.ty, expr.ty_span, &params)?;
        if let Some(unused) = params.iter().find(|p| !mentions(&ty, &p.name)) {
            return Err(Diagnostic::error(
                Code::BadForm,
                format!("`{}` is not in `{ty}`", unused.name),
            )
            .at(expr.ty_span)
            .label("a type parameter of an impl names part of its type")
            .help(format!("drop `{}`, or use it in the type", unused.name)));
        }
        let type_name = ty.to_string();
        if trait_name == DROP {
            if let Type::Struct(def) = &ty
                && self.types.borrow().c_layout(def).is_some()
            {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{type_name}` is a C struct, so it cannot give Drop"),
                )
                .at(expr.ty_span)
                .label("plain C data, copied as C copies it")
                .help(format!(
                    "hold it in an Aba struct, and give that one Drop: (contract Owned (struct [c:{type_name}]) \"...\")"
                )));
            }
            if ty.is_copy() {
                return Err(Diagnostic::error(
                    Code::CopyNotAllowed,
                    format!("`{type_name}` is Copy, so it is never dropped"),
                )
                .at(span)
                .label("a Copy value is copied, not let go")
                .help("leave Copy out of its @(derive ...) to give it Drop"));
            }
            if !matches!(ty, Type::Struct(_) | Type::Variant(_)) {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{type_name}` cannot give Drop"),
                )
                .at(expr.ty_span)
                .label("only a struct or a variant can")
                .help("put what needs letting go in a struct, and give it Drop"));
            }
        }
        // an impl for every type would stand in for what each type has
        // built in, and so would one for a type that shows itself
        let own_type = matches!(
            ty,
            Type::Struct(_) | Type::Variant(_) | Type::Enum(_) | Type::Param(_)
        );
        let built_in = match trait_name.as_str() {
            "Equal" | "Hash" | "Comp" | "Show" | "Repr" if matches!(&ty, Type::Param(param) if param.bounds.is_empty()) => {
                true
            }
            "Equal" => self.equal_hook(&ty).is_some(),
            "Hash" => self.hash_hook(&ty).is_some(),
            "Comp" => ty.is_comp(),
            "Show" | "Repr" => !own_type,
            _ => false,
        };
        let already = match built_in {
            true => Some(trait_name.clone()),
            false => self.overlaps(trait_name, &params, &ty),
        };
        if let Some(already) = already {
            return Err(Diagnostic::error(
                Code::AlreadyDefined,
                format!("`{type_name}` is already {already}"),
            )
            .at(span)
            .label("a second way to do the same thing")
            .help("keep one impl, or leave Equal out of the contract's @(derive ...)"));
        }
        let head = format!("(impl {key} {type_name})");
        if let Some(extra) = expr
            .functions
            .iter()
            .enumerate()
            .find(|(index, f)| {
                def.method_named(&f.binder.name).is_none()
                    || expr.functions[..*index]
                        .iter()
                        .any(|g| g.binder.name == f.binder.name)
            })
            .map(|(_, f)| f)
        {
            return Err(Diagnostic::error(
                Code::ContractMismatch,
                format!(
                    "`{}` is not a contract of `{trait_name}`",
                    extra.binder.name
                ),
            )
            .at(extra.span)
            .label("not in the trait, or given twice")
            .help(format!("(doc {trait_name}) lists what it needs")));
        }
        let mut functions = Vec::with_capacity(def.methods.len());
        for method in &def.methods {
            let given = expr
                .functions
                .iter()
                .find(|f| f.binder.name == method.bare())
                .map(|f| (f.function.clone(), f.span, false));
            let default = self
                .defaults
                .get(&method.name)
                .map(|(f, s)| (f.clone(), *s, true));
            let Some(function) = given.or(default) else {
                return Err(Diagnostic::error(
                    Code::ContractMismatch,
                    format!("`{head}` has no `{}`", method.name),
                )
                .at(span)
                .label("every contract of the trait without a default needs a defn")
                .note(format!("`{}` is {}", method.name, method.head))
                .help(format!("add (defn {} [...] ...)", method.bare())));
            };
            functions.push((method.name.clone(), function));
        }
        // the impl's slots are known before its bodies are checked, so they
        // can call each other, and themselves, through the trait
        let pending = (key.clone(), type_name.clone());
        let slots: Vec<(String, Slot)> = functions
            .iter()
            .map(|(name, _)| {
                // code checked before this impl calls the type's `show`
                // or `repr` through a slot: the impl's function takes it
                let through = match (trait_name.as_str(), name.as_str()) {
                    ("Show", "show") | ("Repr", "repr") => {
                        let id = Self::text_key(trait_name, &ty);
                        self.fn_instances.borrow().get(&id).copied()
                    }
                    _ => None,
                };
                (name.clone(), through.unwrap_or_else(|| self.fresh_slot()))
            })
            .collect();
        self.pending_impl
            .replace(Some((pending, slots.clone(), trait_args.clone())));
        let names: Bindings = params
            .iter()
            .map(|p| (p.name.clone(), Type::Param(p.clone())))
            .collect();
        let uses = std::cell::RefCell::new(BTreeSet::new());
        let checked = functions.iter().zip(&slots).try_fold(
            Vec::new(),
            |mut methods, ((name, (function, at, default)), (_, slot))| {
                let method = def
                    .method(name)
                    .expect("functions follow the trait's contracts");
                let (node, used) = self.check_impl_fn(
                    method,
                    &ty,
                    &names,
                    function,
                    (*at, *default),
                    trait_name,
                    &trait_args,
                )?;
                uses.borrow_mut().extend(used);
                methods.push((name.clone(), *slot, node));
                Ok(methods)
            },
        );
        self.pending_impl.replace(None);
        let methods = checked?;
        if !params.is_empty() {
            // checked with its parameters open; each instance gets copies
            let functions = expr
                .functions
                .iter()
                .map(|f| {
                    let method = def.method_named(&f.binder.name).expect("checked above");
                    (method.name.clone(), f.function.clone(), f.span)
                })
                .collect();
            return Ok(Plan::GenericImpl(GenericImpl {
                trait_name: key,
                trait_base: trait_name.clone(),
                trait_args,
                params,
                ty,
                functions,
                module: self.module.borrow().clone(),
                head,
            }));
        }
        Ok(Plan::Impl(ImplPlan {
            trait_name: key,
            trait_args,
            ty,
            type_name,
            head,
            methods,
            uses: uses.into_inner(),
        }))
    }

    /// One function of an impl, checked for `ty`. A default is checked in the
    /// trait's module, where it was written.
    #[allow(clippy::too_many_arguments)]
    fn check_impl_fn(
        &self,
        method: &Method,
        ty: &Type,
        names: &Bindings,
        function: &Rc<aba_core::trees::ast::FnExpr>,
        (at, default): (Span, bool),
        trait_name: &str,
        trait_args: &[Type],
    ) -> Result<(Rc<FnNode>, BTreeSet<String>), Diagnostic> {
        let expected = self.subst_fn(&method.ty, &self.instance_names(trait_name, ty, trait_args));
        let module = match default {
            true => self.owners.get(trait_name).cloned(),
            false => self.module.borrow().clone(),
        };
        self.in_module(module, || {
            let mut scope = Scope::new(crate::scope::Returns::Nothing);
            scope.type_names = Rc::new(names.clone());
            self.check_fn(
                function,
                Some(&expected),
                at,
                Some(&method.name),
                &mut scope,
            )
            .map(|(_, node, _)| (node, std::mem::take(&mut scope.uses)))
        })
    }

    /// The instance of the trait an impl already gives some of `ty`, whose
    /// parameters are `params`. A type gives one instance of a generic
    /// trait, so a call always knows which.
    fn overlaps(&self, trait_name: &str, params: &[Rc<TypeParam>], ty: &Type) -> Option<String> {
        let mine = self.subst(ty, &unknowns(params));
        let concrete = self
            .impls
            .iter()
            .filter(|((key, _), _)| trait_of_key(key) == trait_name)
            .find(|(_, info)| self.unify(&mine, &info.ty, &mut Bindings::new()))
            .map(|((key, _), _)| key.clone());
        concrete.or_else(|| {
            self.generic_impls
                .iter()
                .filter(|g| g.trait_base == trait_name)
                .find(|g| {
                    let theirs = self.subst(&g.ty, &unknowns(&g.params));
                    self.unify(&theirs, &mine, &mut Bindings::new())
                })
                .map(|g| g.trait_name.clone())
        })
    }

    /// What `Self` and a generic trait's own parameters stand for in its
    /// contracts, for `ty` and the types `args` its instance is given.
    fn instance_names(&self, trait_name: &str, ty: &Type, args: &[Type]) -> Bindings {
        let params = &self.traits[trait_of_key(trait_name)].params;
        std::iter::once((SELF.to_string(), ty.clone()))
            .chain(
                params
                    .iter()
                    .map(|p| p.name.clone())
                    .zip(args.iter().cloned()),
            )
            .collect()
    }

    /// The types the impl of the generic trait `trait_name` for `ty` gives
    /// it: `[i64]` for a type with `(impl Iter<i64> ...)`, or what a type
    /// parameter's bound says. A type gives one instance, so there is one.
    pub(super) fn instance_args(&self, trait_name: &str, ty: &Type) -> Option<Vec<Type>> {
        let ty = ty.read();
        if let Type::Param(param) = ty {
            return param.bound_to(trait_name).map(|b| b.args.clone());
        }
        if trait_name == ITER
            && let Some(item) = builtin_iter_item(ty)
        {
            return Some(vec![item]);
        }
        let type_name = ty.to_string();
        let written = self
            .impls
            .iter()
            .find(|((key, t), _)| trait_of_key(key) == trait_name && *t == type_name)
            .map(|(_, info)| info.trait_args.clone());
        if written.is_some() {
            return written;
        }
        if let Some(((key, t), _, args)) = &*self.pending_impl.borrow()
            && trait_of_key(key) == trait_name
            && *t == type_name
        {
            return Some(args.clone());
        }
        self.generic_impls
            .iter()
            .filter(|g| g.trait_base == trait_name)
            .find_map(|g| {
                let pattern = self.subst(&g.ty, &unknowns(&g.params));
                let mut bound = Bindings::new();
                if !self.unify(&pattern, ty, &mut bound) {
                    return None;
                }
                let names = bound_to(&g.params, worked_out(&g.params, &bound).ok()?);
                Some(g.trait_args.iter().map(|a| self.subst(a, &names)).collect())
            })
    }

    /// Whether a trait has an impl for `ty`: one written for it, the one
    /// being checked, or a generic impl that fits it.
    pub(super) fn impl_exists(&self, trait_name: &str, ty: &Type) -> bool {
        let ty = &self.as_defined(ty);
        let ty = ty.read();
        let key = (trait_name.to_string(), ty.to_string());
        if self.impls.contains_key(&key) {
            return true;
        }
        if matches!(&*self.pending_impl.borrow(), Some((pending, _, _)) if *pending == key) {
            return true;
        }
        self.fitting_impl(trait_name, ty).is_some()
    }

    /// The generic impl of a trait that fits `ty`, and the types its
    /// parameters take.
    fn fitting_impl(&self, trait_name: &str, ty: &Type) -> Option<(&GenericImpl, Vec<Type>)> {
        // an impl whose bound needs the very thing being asked, as in
        // `(impl Foo T [T:Foo])`, would ask without end: it does not fit
        let question = (trait_name.to_string(), ty.to_string());
        if self.asking.borrow().contains(&question) {
            return None;
        }
        self.asking.borrow_mut().push(question);
        let found = self
            .generic_impls
            .iter()
            .filter(|g| g.trait_base == trait_of_key(trait_name))
            .find_map(|g| {
                let open = unknowns(&g.params);
                let pattern = self.subst(&g.ty, &open);
                let mut bound = Bindings::new();
                if !self.unify(&pattern, ty, &mut bound) {
                    return None;
                }
                let types = worked_out(&g.params, &bound).ok()?;
                let names = bound_to(&g.params, types.iter().cloned());
                // the instance this impl gives `ty` is the one asked for
                let args: Vec<Type> = g.trait_args.iter().map(|a| self.subst(a, &names)).collect();
                if trait_key(&g.trait_base, &args) != trait_name {
                    return None;
                }
                let fits = g.params.iter().zip(&types).all(|(p, t)| {
                    p.bounds
                        .iter()
                        .all(|b| self.has_trait(t, &self.bound_key(b, &names)))
                });
                fits.then_some((g, types))
            });
        self.asking.borrow_mut().pop();
        found
    }

    /// A generic impl's function made for `ty`, checked the first time it
    /// is needed, as a generic function's copy is.
    fn generic_impl_slot(&self, trait_name: &str, ty: &Type, method: &str) -> Option<Slot> {
        let (generic, types) = self.fitting_impl(trait_name, ty)?;
        let id = format!("{method} for {ty}");
        if let Some(slot) = self.fn_instances.borrow().get(&id) {
            return Some(*slot);
        }
        let def = &self.traits[trait_of_key(trait_name)];
        let found = def.method(method)?;
        let given = generic
            .functions
            .iter()
            .find(|(name, _, _)| name == method)
            .map(|(_, f, at)| (f.clone(), *at, false));
        let default = self
            .defaults
            .get(method)
            .map(|(f, at)| (f.clone(), *at, true));
        let (function, at, is_default) = given.or(default)?;
        let names = bound_to(&generic.params, types);
        let trait_args: Vec<Type> = generic
            .trait_args
            .iter()
            .map(|a| self.subst(a, &names))
            .collect();
        // code checked before the impl calls the type's `show` or `repr`
        // through a slot: the function made for the type takes it
        let through = match method {
            "show" | "repr" => {
                let key = Self::text_key(trait_of_key(trait_name), ty);
                self.fn_instances.borrow().get(&key).copied()
            }
            _ => None,
        };
        let slot = through.unwrap_or_else(|| self.fresh_slot());
        self.fn_instances.borrow_mut().insert(id.clone(), slot);
        let made_before = self.pending.borrow().len();
        let module = generic.module.clone();
        let checked = self.in_module(module, || {
            self.check_impl_fn(
                found,
                ty,
                &names,
                &function,
                (at, is_default),
                trait_of_key(trait_name),
                &trait_args,
            )
        });
        match checked {
            Ok((node, uses)) => {
                let made_from = crate::checker::CopyOf {
                    generic: None,
                    uses,
                };
                self.copies.borrow_mut().insert(id.clone(), made_from);
                self.pending.borrow_mut().push((id, slot, node));
                Some(slot)
            }
            Err(error) => {
                // the copies made while checking it may call this one,
                // whose slot is never filled: they go too
                let made = self.pending.borrow_mut().split_off(made_before);
                let mut instances = self.fn_instances.borrow_mut();
                for (made_id, _, _) in made {
                    instances.remove(&made_id);
                }
                instances.remove(&id);
                // the impl is there and cannot be used: the form fails,
                // instead of taking the built-in way without saying so
                self.failed_impl.borrow_mut().get_or_insert(error);
                None
            }
        }
    }

    /// Checks each default body in a trait once, with `Self` left open.
    pub(super) fn check_trait_defaults(&self, trait_name: &str) -> Result<(), Diagnostic> {
        let def = &self.traits[trait_name];
        for method in &def.methods {
            let Some((function, at)) = self.defaults.get(&method.name) else {
                continue;
            };
            let me = self_of(trait_name);
            let names: Bindings = std::iter::once((SELF.to_string(), me))
                .chain(
                    def.params
                        .iter()
                        .map(|p| (p.name.clone(), Type::Param(p.clone()))),
                )
                .collect();
            let mut scope = Scope::new(crate::scope::Returns::Nothing);
            scope.type_names = Rc::new(names);
            self.check_fn(
                function,
                Some(&method.ty),
                *at,
                Some(&method.name),
                &mut scope,
            )?;
        }
        Ok(())
    }

    /// The node that reads a type's impl function for a trait's method,
    /// from the slot it is kept in.
    pub(super) fn impl_fn(&self, trait_name: &str, method: &str, ty: &Type, slot: Slot) -> Node {
        let method = self.traits[trait_name]
            .method(method)
            .expect("the trait has the method");
        let function = self.subst_fn(&method.ty, &[(SELF.to_string(), ty.read().clone())]);
        NodeKind::Global(slot).of(Type::Function(Rc::new(function)))
    }

    /// A struct written with source names of a contract's own, as
    /// `Watcher<^a>`, is the struct: its impls are those of the type as it
    /// was defined, whatever the names say it borrows.
    fn as_defined(&self, ty: &Type) -> Type {
        match ty.read() {
            Type::Struct(def) => match self.structs.get(&def.name) {
                Some(base) if base.id == def.id && base.sources != def.sources => {
                    Type::Struct(base.clone())
                }
                _ => ty.read().clone(),
            },
            Type::Variant(def) => match self.variants.get(&def.name) {
                Some(base) if base.id == def.id && base.sources != def.sources => {
                    Type::Variant(base.clone())
                }
                _ => ty.read().clone(),
            },
            other => other.clone(),
        }
    }

    pub(super) fn impl_slot(&self, trait_name: &str, ty: &Type, method: &str) -> Option<Slot> {
        let ty = &self.as_defined(ty);
        let ty = ty.read();
        let key = (trait_name.to_string(), ty.to_string());
        let find =
            |slots: &[(String, Slot)]| slots.iter().find(|(m, _)| m == method).map(|(_, s)| *s);
        if let Some(info) = self.impls.get(&key) {
            return find(&info.slots);
        }
        if let Some((pending, slots, _)) = &*self.pending_impl.borrow()
            && *pending == key
        {
            return find(slots);
        }
        if ty.has_params() {
            return None;
        }
        self.generic_impl_slot(trait_name, ty, method)
    }

    /// How `==` works on a type, or `None` when the type is not `Equal`.
    pub(super) fn equal_hook(&self, ty: &Type) -> Option<Hook> {
        self.made_hook(Made::Equal, ty)
    }

    /// How a type hashes, or `None` when it is not `Hash`.
    pub(super) fn hash_hook(&self, ty: &Type) -> Option<Hook> {
        self.made_hook(Made::Hash, ty)
    }

    /// The hook for `==` or `hash` on a type: built in, by a user's impl
    /// wherever there is one, field by field for a type marked for it.
    fn made_hook(&self, made: Made, ty: &Type) -> Option<Hook> {
        let (trait_name, method) = match made {
            Made::Equal => ("Equal", "=="),
            Made::Hash => ("Hash", "hash"),
        };
        let marked = |equal: bool, hash: bool| match made {
            Made::Equal => equal,
            Made::Hash => hash,
        };
        if let Some(slot) = self.impl_slot(trait_name, ty, method) {
            return Some(Hook::Call(slot));
        }
        // a generic body: a generic impl will have a copy for real types
        if ty.has_params() && !matches!(ty, Type::Param(_)) && self.impl_exists(trait_name, ty) {
            return Some(Hook::Plain);
        }
        let all = |types: &[Type]| -> Option<Vec<Hook>> {
            types.iter().map(|t| self.made_hook(made, t)).collect()
        };
        Some(match ty {
            Type::Char
            | Type::Bool
            | Type::Nil
            | Type::Str
            | Type::String
            | Type::Bytes
            | Type::Enum(_) => Hook::Plain,
            integer if integer.is_integer() => Hook::Plain,
            // a float or a pointer compares but does not hash
            float if float.is_float() && made == Made::Equal => Hook::Plain,
            Type::Ptr if made == Made::Equal => Hook::Plain,
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
                items(self.made_hook(made, item)?)
            }
            Type::Result(ok, err) => {
                match (self.made_hook(made, ok)?, self.made_hook(made, err)?) {
                    (Hook::Plain, Hook::Plain) => Hook::Plain,
                    (ok, err) => Hook::Result(Box::new(ok), Box::new(err)),
                }
            }
            Type::Ref { inner, .. } => self.made_hook(made, inner)?,
            Type::Param(param) if param.has(trait_name) => Hook::Plain,
            Type::Struct(def) if marked(def.equal, def.hash) && self.unfilled_struct(def) => {
                Hook::Plain
            }
            Type::Variant(def) if marked(def.equal, def.hash) && self.unfilled_variant(def) => {
                Hook::Plain
            }
            Type::Struct(def) if marked(def.equal, def.hash) => {
                if let Some(again) = self.walked_again(&def.name) {
                    return Some(again);
                }
                let types = self.fields_of(def);
                let hooks = self.walking(&def.name, || all(&types))?;
                if Hook::any_needed(&hooks) {
                    Hook::Fields(hooks)
                } else {
                    Hook::Plain
                }
            }
            Type::Variant(def) if marked(def.equal, def.hash) => {
                if let Some(again) = self.walked_again(&def.name) {
                    return Some(again);
                }
                let cases = self.walking(&def.name, || {
                    let held = self.cases_of(def);
                    held.iter()
                        .map(|types| all(types))
                        .collect::<Option<Vec<_>>>()
                })?;
                if Hook::any_needed(cases.iter().flatten()) {
                    Hook::Cases(cases)
                } else {
                    Hook::Plain
                }
            }
            _ => return None,
        })
    }

    /// Whether a struct's contract is still being checked, so what it
    /// holds is not known yet.
    fn unfilled_struct(&self, def: &StructDef) -> bool {
        self.types.borrow().fields(def).is_none()
    }

    /// Whether a variant's contract is still being checked.
    fn unfilled_variant(&self, def: &VariantDef) -> bool {
        self.types.borrow().cases(def).is_none()
    }

    /// The hook for a struct or variant met again inside its own walk: it points
    /// back out to the hook being built for it, so a value that holds itself is
    /// compared, hashed or shown the same way at every level.
    pub(super) fn walked_again(&self, name: &str) -> Option<Hook> {
        let walking = self.walking.borrow();
        let at = walking.iter().rposition(|n| n == name)?;
        Some(Hook::Outer(walking.len() - at))
    }

    pub(super) fn walking<T>(&self, name: &str, walk: impl FnOnce() -> T) -> T {
        self.walking.borrow_mut().push(name.to_string());
        let result = walk();
        self.walking.borrow_mut().pop();
        result
    }

    /// How batch evaluation displays a type: generated, with a user's `repr` wherever
    /// one is. Only a type of its own takes one: a struct, variant or enum.
    pub(super) fn repr_hook(&self, ty: &Type) -> Hook {
        match self.text_slot("Repr", ty, "repr") {
            Some((slot, true)) => Hook::Call(slot),
            Some((slot, false)) => Hook::Late(slot, Box::new(self.repr_inside(ty))),
            None => self.repr_inside(ty),
        }
    }

    /// How batch evaluation displays a value of `ty` with no `repr` of its own: by
    /// its parts, each shown its own way.
    fn repr_inside(&self, ty: &Type) -> Hook {
        let all =
            |types: &[Type]| -> Vec<Hook> { types.iter().map(|t| self.repr_hook(t)).collect() };
        match ty {
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
                items(self.repr_hook(item))
            }
            Type::Result(ok, err) => match (self.repr_hook(ok), self.repr_hook(err)) {
                (Hook::Plain, Hook::Plain) => Hook::Plain,
                (ok, err) => Hook::Result(Box::new(ok), Box::new(err)),
            },
            Type::Ref { inner, .. } => self.repr_hook(inner),
            Type::Struct(def) if self.unfilled_struct(def) => Hook::Plain,
            Type::Variant(def) if self.unfilled_variant(def) => Hook::Plain,
            Type::Struct(def) => {
                if let Some(again) = self.walked_again(&def.name) {
                    return again;
                }
                let types = self.fields_of(def);
                let hooks = self.walking(&def.name, || all(&types));
                if Hook::any_needed(&hooks) {
                    Hook::Fields(hooks)
                } else {
                    Hook::Plain
                }
            }
            Type::Variant(def) => {
                if let Some(again) = self.walked_again(&def.name) {
                    return again;
                }
                let cases: Vec<Vec<Hook>> = self.walking(&def.name, || {
                    self.cases_of(def).iter().map(|types| all(types)).collect()
                });
                if Hook::any_needed(cases.iter().flatten()) {
                    Hook::Cases(cases)
                } else {
                    Hook::Plain
                }
            }
            _ => Hook::Plain,
        }
    }

    /// How `show` gives a type: its `show`, else the default representation.
    pub(super) fn show_hook(&self, ty: &Type) -> Hook {
        match self.text_slot("Show", ty, "show") {
            Some((slot, true)) => Hook::Call(slot),
            // with no `show` of its own yet, a value shows as its `repr`
            Some((slot, false)) => Hook::Late(slot, Box::new(self.repr_hook(ty))),
            None => self.repr_hook(ty),
        }
    }

    /// The name the slot for a type's `show` or `repr` is kept under: no
    /// function has a name with a space in it.
    pub(super) fn text_key(trait_name: &str, ty: &Type) -> String {
        format!(" {trait_name} of {}", ty.read())
    }

    /// The slot a struct's, a variant's or an enum's `show` or `repr` is called
    /// through, and whether an impl's function is in it now. With none yet the slot
    /// is kept for an impl written later, so code checked before it calls it too.
    /// A built-in type's text is always Aba's, and has no slot.
    fn text_slot(&self, trait_name: &str, ty: &Type, method: &str) -> Option<(Slot, bool)> {
        let ty = &self.as_defined(ty);
        let read = ty.read();
        let filled = match read {
            Type::Struct(def) => !self.unfilled_struct(def),
            Type::Variant(def) => !self.unfilled_variant(def),
            Type::Enum(_) => true,
            _ => false,
        };
        if !filled || read.has_params() {
            return None;
        }
        if let Some(slot) = self.impl_slot(trait_name, ty, method) {
            return Some((slot, true));
        }
        let id = Self::text_key(trait_name, read);
        if let Some(slot) = self.fn_instances.borrow().get(&id) {
            return Some((*slot, false));
        }
        let slot = self.fresh_slot();
        self.fn_instances.borrow_mut().insert(id, slot);
        self.late_text
            .borrow_mut()
            .push((trait_name.to_string(), read.clone(), slot));
        Some((slot, false))
    }

    /// Puts a generic impl's `show` or `repr` into the slot of each type shown
    /// before the impl was written. Done before each form is checked: nothing runs
    /// between an impl and the form after it.
    pub(super) fn fill_late_text(&self) {
        let waiting: Vec<(String, Type, Slot)> = self.late_text.borrow().clone();
        for (trait_name, ty, _) in waiting {
            let method = match trait_name.as_str() {
                "Show" => "show",
                _ => "repr",
            };
            let made = format!("{method} for {ty}");
            let fits = self.fitting_impl(&trait_name, &ty).is_some();
            if fits && !self.fn_instances.borrow().contains_key(&made) {
                // one that does not check says so where it is first used
                let before = self.failed_impl.borrow().is_some();
                let _ = self.generic_impl_slot(&trait_name, &ty, method);
                if !before {
                    self.failed_impl.borrow_mut().take();
                }
            }
        }
    }

    /// `(show x)` or `(repr x)`: any value as text, by its own impl where
    /// it has one, else as Aba writes it.
    fn text_of(
        &self,
        name: &str,
        trait_name: &str,
        self_ty: &Type,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        let [value] = args else {
            unreachable!("show and repr take one argument, counted above");
        };
        if !self.has_trait(self_ty, trait_name) {
            return Err(
                Diagnostic::error(Code::MissingTrait, format!("`{self_ty}` has no text"))
                    .at(value.span)
                    .label(format!(
                        "`{name}` turns a value into text, and a function is not one"
                    ))
                    .help(format!("call the function, and {name} what it gives")),
            );
        }
        let repr = trait_name == "Repr";
        let hook = match repr {
            true => self.repr_hook(self_ty),
            false => self.show_hook(self_ty),
        };
        let (_, node) = self.check_read(value, scope)?;
        let node = self.kept_to_read(self_ty, node, value.span, scope)?;
        let node = NodeKind::Text {
            hook: Rc::new(hook),
            value: Box::new(node),
            repr,
            span,
        };
        Ok(typed(Type::Str, node))
    }

    /// A call to a trait's contract, such as `(area p)`: it goes to the impl
    /// for the type of its `Self` argument, found here, before it runs.
    pub(super) fn check_trait_call(
        &self,
        name: &str,
        trait_name: &str,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        if trait_name == DROP {
            return Err(Diagnostic::error(Code::BadForm, "`drop!` runs by itself")
                .at(span)
                .label("a value is dropped once, when its owner lets it go")
                .help("let it go out of scope, or pass it to a function taking it with own"));
        }
        let def = &self.traits[trait_name];
        let method = def
            .method(name)
            .expect("the method map names the trait's own");
        if method.ty.params.len() != args.len() {
            return Err(count_error(span, name, &plural(method.ty.params.len())));
        }
        let index = method
            .ty
            .params
            .iter()
            .position(|p| p.ty.is_self())
            .expect("a trait contract takes Self");
        // the Self argument is checked once to learn its type, on a copy of
        // the scope so its moves are not counted twice
        let mut probe = scope.clone();
        let (found, _) = self.check_read(&args[index], &mut probe)?;
        let self_ty = found.read().clone();
        // a generic trait: the instance the Self type gives, or its bound
        let given = match def.params.is_empty() {
            true => Some(Vec::new()),
            false => self.instance_args(trait_name, &self_ty),
        };
        let Some(trait_args) = given else {
            return Err(match self_ty {
                Type::Param(_) => self.missing_bound(&args[index], &self_ty, trait_name),
                _ => Diagnostic::error(
                    Code::MissingTrait,
                    format!("`{self_ty}` is not {trait_name}"),
                )
                .at(args[index].span)
                .label(format!("`{name}` needs {trait_name}"))
                .help(format!(
                    "add (impl {trait_name}<...> {self_ty} (defn {name} ...))"
                )),
            });
        };
        let key = &trait_key(trait_name, &trait_args);
        let function = self.subst_fn(
            &method.ty,
            &self.instance_names(trait_name, &self_ty, &trait_args),
        );
        let trait_name = key;
        if self_ty.has_params() {
            // inside a generic body: a bound or a generic impl promises an
            // impl, and the copy made for real types calls it
            if !self.has_trait(&self_ty, trait_name) {
                return Err(match self_ty {
                    Type::Param(_) => self.missing_bound(&args[index], &self_ty, trait_name),
                    _ => Diagnostic::error(
                        Code::MissingTrait,
                        format!("`{self_ty}` is not {trait_name}"),
                    )
                    .at(args[index].span)
                    .label(format!("`{name}` needs {trait_name}"))
                    .help(format!("add (impl {trait_name} {self_ty} ...)")),
                });
            }
            let (ty, _) = self.check_args(
                name,
                NodeKind::Const(Const::Nil).of(Type::Nil),
                &function,
                args,
                span,
                scope,
            )?;
            return Ok(typed(ty, NodeKind::Const(Const::Nil)));
        }
        if trait_name == "Show" || trait_name == "Repr" {
            return self.text_of(name, trait_name, &self_ty, args, span, scope);
        }
        if trait_name == "Hash"
            && let Some(hook) = self.hash_hook(&self_ty)
            && !matches!(hook, Hook::Call(_))
        {
            let [value] = args else {
                unreachable!("hash takes one argument, counted above");
            };
            let (_, node) = self.check_read(value, scope)?;
            let node = NodeKind::Hash {
                hook: Rc::new(hook),
                value: Box::new(node),
                span,
            };
            return Ok(typed(Type::U64, node));
        }
        if trait_name == "Comp" && self_ty.is_comp() {
            return self.builtin_compare(&self_ty, args, span, scope);
        }
        if trait_of_key(trait_name) == ITER
            && let Some(item) = builtin_iter_item(&self_ty)
        {
            return self.builtin_next(&self_ty, item, &args[index], span, scope);
        }
        let Some(slot) = self.impl_slot(trait_name, &self_ty, name) else {
            return Err(Diagnostic::error(
                Code::MissingTrait,
                format!("`{self_ty}` is not {trait_name}"),
            )
            .at(args[index].span)
            .label(format!("`{name}` needs {trait_name}"))
            .help(format!(
                "add (impl {trait_name} {self_ty} (defn {name} ...))"
            )));
        };
        let callee = NodeKind::Global(slot).of(Type::Function(Rc::new(function.clone())));
        self.check_args(name, callee, &function, args, span, scope)
    }

    /// `next!` on `Items` or a channel: built in. `Items` moves on, so it
    /// is changed in place, through a `var`; a channel is shared.
    fn builtin_next(
        &self,
        ty: &Type,
        item: Type,
        arg: &Expr,
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        let gives = Type::Option(Box::new(item));
        if let Type::Chan(_) = ty {
            let (_, node) = self.check_read(arg, scope)?;
            let take = NodeKind::Builtin {
                op: Op::TakeNext,
                args: vec![node],
                span,
            };
            return Ok(typed(gives, take));
        }
        let (place, held, target) = self.place(arg, scope)?;
        let next = NodeKind::Change {
            op: aba_core::trees::resolved::PlaceOp::Next,
            place,
            target,
            held,
            args: Vec::new(),
            span,
        };
        Ok(typed(gives, next))
    }

    fn builtin_compare(
        &self,
        ty: &Type,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        let order = self.enums[crate::checker::ORDER].clone();
        let mut nodes = Vec::with_capacity(3);
        for arg in args {
            let (_, node) = self.check(arg, scope, Some(ty), Use::Read)?;
            nodes.push(node);
        }
        nodes.push(NodeKind::Const(Const::Enum(order.clone(), 0)).of(Type::Enum(order.clone())));
        Ok(typed(
            Type::Enum(order),
            NodeKind::Builtin {
                op: Op::Compare,
                args: nodes,
                span,
            },
        ))
    }

    /// The text `contract_head` gives for a trait's contract.
    pub fn method_head(&self, name: &str) -> Option<String> {
        let owner = self.methods.get(name)?;
        self.traits[owner].method(name).map(|m| m.head.clone())
    }
}
