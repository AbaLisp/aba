//! Generics. A generic call works out its type parameters from its arguments,
//! then calls the copy of the function made for those types. A generic body is
//! also checked once with its parameters left open, to find a missing bound.

use std::cell::Cell;
use std::rc::Rc;

use crate::checker::{Checker, count_error, plural, typed};
use crate::scope::{Returns, Scope, Use};
use crate::traits::{ITER, builtin_iter_item};
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Expr, ExprKind, ParamDecl};
use aba_core::trees::resolved::{Arg, Const, Node, NodeKind, Slot};
use aba_core::types::{
    Bound, FnType, Generic, Mode, Param, SELF, StructDef, Type, TypeParam, TypeText, VariantDef,
    trait_key, trait_of_key,
};

impl Checker {
    pub(super) fn fields_of(&self, def: &StructDef) -> Vec<Type> {
        let fields = self.fields_as_defined(def);
        // a struct written with other source names than its own, as
        // `Pairing<^x ^y>` in a contract: its fields borrow under those
        // names there, so `left:Ref<^a str>` is a `Ref<^x str>`
        match self.structs.get(&def.name) {
            Some(base)
                if base.id == def.id
                    && base.sources != def.sources
                    && base.sources.len() == def.sources.len() =>
            {
                let renamed = |field: &Type| field.with_sources(&base.sources, &def.sources);
                fields.iter().map(renamed).collect()
            }
            _ => fields,
        }
    }

    /// The types of a struct's fields with its own source names.
    fn fields_as_defined(&self, def: &StructDef) -> Vec<Type> {
        if let Some(fields) = self.types.borrow().fields(def) {
            return fields.to_vec();
        }
        // an instance made while its generic type was still being defined
        // is filled the first time it is asked what it holds
        let made_of = def.generic.of.as_ref();
        let (family, args) = made_of.expect("a type is filled before it is used");
        let generic = self.generic_struct(family);
        let generic = generic.expect("an instance's generic type is known");
        let fields = self.fields_as_defined(&generic);
        if def.name.len() > crate::checker::LONGEST_TYPE {
            return fields;
        }
        let bound = bound_to(&generic.generic.params, args.iter().cloned());
        let held: Vec<Type> = fields.iter().map(|ty| self.subst(ty, &bound)).collect();
        if held.iter().any(Type::may_hold_borrow) {
            def.holds.set(true);
        }
        // filling what it holds may have asked for this very type
        if self.types.borrow().fields(def).is_none() {
            self.types.borrow_mut().hold_fields(def.id, held.clone());
        }
        held
    }

    pub(super) fn cases_of(&self, def: &VariantDef) -> Vec<Vec<Type>> {
        let cases = self.cases_as_defined(def);
        // as a struct's fields: a variant written with other source names
        // than its own holds its borrows under those names there
        match self.variants.get(&def.name) {
            Some(base)
                if base.id == def.id
                    && base.sources != def.sources
                    && base.sources.len() == def.sources.len() =>
            {
                let renamed = |held: &Type| held.with_sources(&base.sources, &def.sources);
                let each = |types: &Vec<Type>| types.iter().map(renamed).collect();
                cases.iter().map(each).collect()
            }
            _ => cases,
        }
    }

    /// The types each case of a variant holds, with its own source names.
    fn cases_as_defined(&self, def: &VariantDef) -> Vec<Vec<Type>> {
        if let Some(cases) = self.types.borrow().cases(def) {
            return cases.to_vec();
        }
        // as `fields_of`: an instance that waited for its generic type
        let made_of = def.generic.of.as_ref();
        let (family, args) = made_of.expect("a type is filled before it is used");
        let generic = self.generic_variant(family);
        let generic = generic.expect("an instance's generic type is known");
        let cases = self.cases_as_defined(&generic);
        if def.name.len() > crate::checker::LONGEST_TYPE {
            return cases;
        }
        let bound = bound_to(&generic.generic.params, args.iter().cloned());
        let subst_all = |types: &Vec<Type>| types.iter().map(|t| self.subst(t, &bound)).collect();
        let held: Vec<Vec<Type>> = cases.iter().map(subst_all).collect();
        if held.iter().flatten().any(Type::may_hold_borrow) {
            def.holds.set(true);
        }
        if self.types.borrow().cases(def).is_none() {
            self.types.borrow_mut().hold_cases(def.id, held.clone());
        }
        held
    }

    pub(super) fn field_of(&self, def: &StructDef, name: &str) -> Option<(usize, Type)> {
        let index = def.field(name)?;
        Some((index, self.fields_of(def).swap_remove(index)))
    }
}

/// Each type parameter worked out so far, by name.
pub(super) type Bindings = Vec<(String, Type)>;

/// Each of `params` beside the type it stands for.
pub(super) fn bound_to(
    params: &[Rc<TypeParam>],
    types: impl IntoIterator<Item = Type>,
) -> Bindings {
    params.iter().map(|p| p.name.clone()).zip(types).collect()
}

/// How many copies of generic functions may be made one inside another,
/// before a function that calls itself with ever bigger types is stopped.
const MAX_DEPTH: u32 = 64;

/// How long the types a copy is made for may be when written. A function
/// that calls itself with `Result<T T>` doubles them each time, and fills
/// memory long before it is `MAX_DEPTH` copies deep.
pub(super) const MAX_TYPES_TEXT: usize = 4096;

/// A parameter still being worked out at a call is renamed `?T`, so it is
/// never mistaken for a `T` of the code making the call.
const UNKNOWN: char = '?';

pub(super) fn unknown_in(ty: &Type) -> bool {
    ty.any_param(&|param| param.name.starts_with(UNKNOWN))
}

/// Whether the type parameter `name` appears anywhere in `ty`.
pub(super) fn mentions(ty: &Type, name: &str) -> bool {
    ty.any_param(&|param| param.name == name)
}

/// Each parameter, renamed to be worked out: `T` stands for `?T`.
pub(super) fn unknowns(params: &[Rc<TypeParam>]) -> Bindings {
    params
        .iter()
        .map(|p| {
            let fresh = TypeParam {
                name: format!("{UNKNOWN}{}", p.name),
                bounds: p.bounds.clone(),
            };
            (p.name.clone(), Type::Param(Rc::new(fresh)))
        })
        .collect()
}

/// The types worked out for `params`, in order, or the first one nothing
/// said.
pub(super) fn worked_out(params: &[Rc<TypeParam>], bound: &Bindings) -> Result<Vec<Type>, String> {
    params
        .iter()
        .map(|p| worked(p, bound).ok_or_else(|| p.name.clone()))
        .collect()
}

fn worked(param: &TypeParam, bound: &Bindings) -> Option<Type> {
    let unknown = format!("{UNKNOWN}{}", param.name);
    bound
        .iter()
        .find(|(name, _)| *name == unknown)
        .map(|(_, ty)| ty.clone())
}

fn cannot_tell(span: Span, param: &str, what: &str) -> Diagnostic {
    Diagnostic::error(
        Code::UnknownItemType,
        format!("cannot tell what `{param}` is in {what}"),
    )
    .at(span)
    .label("nothing here says")
    .help("write the type where the result goes: (def x:Vector<i64> ...)")
}

fn types_text(types: &[Type]) -> String {
    let types: Vec<String> = types.iter().map(Type::to_string).collect();
    types.join(" ")
}

impl Checker {
    /// As `worked_out`, but while a block is read ahead for a name's type, one
    /// nothing said stands open for a later use to say.
    fn worked_or_open(
        &self,
        params: &[Rc<TypeParam>],
        bound: &Bindings,
    ) -> Result<Vec<Type>, String> {
        params
            .iter()
            .map(|p| {
                worked(p, bound)
                    .or_else(|| self.open_type())
                    .ok_or_else(|| p.name.clone())
            })
            .collect()
    }

    pub(super) fn type_params(
        &self,
        decls: &[ParamDecl],
        span: Span,
    ) -> Result<Vec<Rc<TypeParam>>, Diagnostic> {
        let mut params: Vec<Rc<TypeParam>> = Vec::new();
        // a bound may name any parameter of the list: `<T I:Iter<T>>`
        let names: Vec<Rc<TypeParam>> = decls
            .iter()
            .map(|d| {
                Rc::new(TypeParam {
                    name: d.name.clone(),
                    bounds: Vec::new(),
                })
            })
            .collect();
        for decl in decls {
            if decl.name == SELF || params.iter().any(|p| p.name == decl.name) {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{}` cannot name a type parameter here", decl.name),
                )
                .at(span)
                .label("Self, or a name given twice")
                .help("give each type parameter its own name, like T and U"));
            }
            let mut bounds = Vec::new();
            for bound in &decl.bounds {
                let (written, arg_texts) = match TypeText::parse(bound) {
                    Some(TypeText::Name(name, args)) => (name, args),
                    _ => (bound.clone(), Vec::new()),
                };
                let key = self.qualify(&written).map_err(|a| a.at(span))?;
                self.check_signature_name(&written, &key, span)?;
                if key == "Copy" {
                    bounds.push(Bound::plain(key));
                    continue;
                }
                let Some(def) = self.traits.get(&key) else {
                    return Err(Diagnostic::error(
                        Code::UnknownName,
                        format!("unknown trait `{bound}`"),
                    )
                    .at(span)
                    .label("a bound names a trait")
                    .help("bounds look like T:Equal or T:Equal+Show"));
                };
                let args = self.type_args(&written, &def.params, &arg_texts, span, &names)?;
                bounds.push(Bound { name: key, args });
            }
            params.push(Rc::new(TypeParam {
                name: decl.name.clone(),
                bounds,
            }));
        }
        Ok(params)
    }

    /// The types written for a generic type's parameters: `i64` in `Stack<i64>`.
    pub(super) fn type_args(
        &self,
        name: &str,
        wanted: &[Rc<TypeParam>],
        args: &[TypeText],
        span: Span,
        params: &[Rc<TypeParam>],
    ) -> Result<Vec<Type>, Diagnostic> {
        if wanted.len() != args.len() {
            let takes = match wanted.len() {
                0 => "no types".to_string(),
                1 => "1 type".to_string(),
                n => format!("{n} types"),
            };
            return Err(
                Diagnostic::error(Code::UnknownType, format!("`{name}` takes {takes}"))
                    .at(span)
                    .label(format!("{} given", args.len()))
                    .help(format!("give one type for each of its parameters: {takes}")),
            );
        }
        let types = args
            .iter()
            .map(|arg| self.resolve_in(arg, span, params))
            .collect::<Result<Vec<_>, _>>()?;
        self.check_bounds(wanted, &types, span)?;
        Ok(types)
    }

    /// Whether a type has a trait, built in, by impl, or by a bound.
    pub(super) fn has_trait(&self, ty: &Type, trait_name: &str) -> bool {
        if let Type::Param(param) = ty {
            return param.has(trait_name);
        }
        match trait_name {
            "Copy" => ty.is_copy(),
            "Equal" => self.equal_hook(ty).is_some() || self.impl_exists("Equal", ty),
            "Hash" => self.hash_hook(ty).is_some() || self.impl_exists("Hash", ty),
            "Comp" => ty.is_comp() || self.impl_exists("Comp", ty),
            // every value but a function has text; a parameter inside needs
            // the bound, as a body may only use what its bounds give
            "Show" | "Repr" => {
                let generated = !matches!(ty.read(), Type::Function(_))
                    && !ty.any_param(&|p| !p.has(trait_name));
                generated || self.impl_exists(trait_name, ty)
            }
            key if trait_of_key(key) == ITER && builtin_iter_item(ty).is_some() => {
                builtin_iter_item(ty).is_some_and(|item| trait_key(ITER, &[item]) == key)
            }
            _ => self.impl_exists(trait_name, ty),
        }
    }

    pub(super) fn check_bounds(
        &self,
        params: &[Rc<TypeParam>],
        types: &[Type],
        span: Span,
    ) -> Result<(), Diagnostic> {
        let names = bound_to(params, types.iter().cloned());
        for (param, ty) in params.iter().zip(types) {
            // a type a later use is still to say is held to its bounds
            // once it is said
            if self.is_open(ty) {
                continue;
            }
            if let Some(bound) = param
                .bounds
                .iter()
                .map(|b| self.bound_key(b, &names))
                .find(|key| !self.has_trait(ty, key))
            {
                return Err(Diagnostic::error(
                    Code::MissingTrait,
                    format!("`{ty}` is not {bound}"),
                )
                .at(span)
                .label(format!("`{}` must be {bound}", param.name))
                .help(format!(
                    "use a type that is {bound}, or give `{ty}` an impl"
                )));
            }
        }
        Ok(())
    }

    /// A trait a type parameter is not bound to, used in a generic body.
    pub(super) fn missing_bound(&self, arg: &Expr, ty: &Type, trait_name: &str) -> Diagnostic {
        Diagnostic::error(
            Code::MissingTrait,
            format!("`{ty}` is not known to be {trait_name}"),
        )
        .at(arg.span)
        .label("a type parameter has only what its bounds give")
        .help(format!("add the bound to the contract: {ty}:{trait_name}"))
    }

    /// The key of the trait instance `bound` asks for, with its parameters as
    /// `names` say: `Iter<i64>` for `Iter<T>` with `T` an `i64`.
    pub(super) fn bound_key(&self, bound: &Bound, names: &[(String, Type)]) -> String {
        let args: Vec<Type> = bound.args.iter().map(|a| self.subst(a, names)).collect();
        trait_key(&bound.name, &args)
    }

    /// Works out parameters only a bound names, from the impl of the type another
    /// parameter stands for: `first-of<T I:Iter<T>>` called with a `Counter`,
    /// whose impl is `Iter<i64>`, has `T` an `i64`.
    fn bind_from_bounds(&self, params: &[Rc<TypeParam>], bound: &mut Bindings) {
        let open = unknowns(params);
        // each round may work out what the next one needs
        for _ in 0..params.len() {
            let before = bound.len();
            for param in params {
                let unknown = format!("{UNKNOWN}{}", param.name);
                let Some(ty) = bound
                    .iter()
                    .find(|(name, _)| *name == unknown)
                    .map(|(_, ty)| ty.clone())
                else {
                    continue;
                };
                if unknown_in(&ty) {
                    continue;
                }
                for b in param.bounds.iter().filter(|b| !b.args.is_empty()) {
                    let wanted: Vec<Type> = b
                        .args
                        .iter()
                        .map(|a| self.subst(&self.subst(a, &open), bound))
                        .collect();
                    if !wanted.iter().any(unknown_in) {
                        continue;
                    }
                    let Some(found) = self.instance_args(&b.name, &ty) else {
                        continue;
                    };
                    for (want, have) in wanted.iter().zip(&found) {
                        self.unify(want, have, bound);
                    }
                }
            }
            if bound.len() == before {
                break;
            }
        }
    }

    /// The type with each bound parameter replaced.
    pub(super) fn subst(&self, ty: &Type, bound: &[(String, Type)]) -> Type {
        // an item is lent only when it is not `Copy`, so inside another
        // type a `Ref<T>` whose `T` turns out `Copy` is the item itself:
        // `Option<Ref<T>>` is `Option<i64>` for a vector of numbers
        let go = |inner: &Type| {
            let filled = self.subst(inner, bound);
            let item = match (inner, &filled) {
                (
                    Type::Ref {
                        mutable: false,
                        source: None,
                        inner: open,
                    },
                    Type::Ref { inner: item, .. },
                ) if open.has_params() && item.is_copy() => Some(item.as_ref().clone()),
                _ => None,
            };
            Box::new(item.unwrap_or(filled))
        };
        match ty {
            Type::Param(param) => bound
                .iter()
                .find(|(name, _)| *name == param.name)
                .map_or_else(|| ty.clone(), |(_, to)| to.clone()),
            Type::Tuple(items) => {
                Type::Tuple(items.iter().map(|item| self.subst(item, bound)).collect())
            }
            Type::Array(item, len) => Type::Array(go(item), *len),
            Type::Vector(item) => Type::Vector(go(item)),
            Type::Items(item) => Type::Items(go(item)),
            Type::Chan(item) => Type::Chan(go(item)),
            Type::Dread(item) => Type::Dread(go(item)),
            Type::Option(item) => Type::Option(go(item)),
            Type::Result(ok, err) => Type::Result(go(ok), go(err)),
            Type::Dict(key, value) => Type::Dict(go(key), go(value)),
            Type::Ref {
                mutable,
                source,
                inner,
            } => {
                let filled = go(inner);
                // a borrow of a type parameter that stands for a borrow
                // is that borrow: reading through both gives what the
                // inner one points at, and nothing can tell them apart
                let both = !mutable
                    && inner.has_params()
                    && matches!(filled.as_ref(), Type::Ref { mutable: false, .. });
                match both {
                    true => *filled,
                    false => Type::Ref {
                        mutable: *mutable,
                        source: source.clone(),
                        inner: filled,
                    },
                }
            }
            Type::Function(function) => Type::Function(Rc::new(self.subst_fn(function, bound))),
            Type::Struct(def) => match (&def.generic.of, ty.has_params()) {
                (Some((name, args)), true) => match self.generic_struct(name) {
                    Some(generic) => {
                        let args = args.iter().map(|a| self.subst(a, bound)).collect();
                        self.instance_struct(&generic, args)
                    }
                    None => ty.clone(),
                },
                _ => ty.clone(),
            },
            Type::Variant(def) => match (&def.generic.of, ty.has_params()) {
                (Some((name, args)), true) => match self.generic_variant(name) {
                    Some(generic) => {
                        let args = args.iter().map(|a| self.subst(a, bound)).collect();
                        self.instance_variant(&generic, args)
                    }
                    None => ty.clone(),
                },
                _ => ty.clone(),
            },
            other => other.clone(),
        }
    }

    pub(super) fn subst_fn(&self, function: &FnType, bound: &[(String, Type)]) -> FnType {
        FnType {
            params: function
                .params
                .iter()
                .map(|p| Param {
                    mode: p.mode,
                    ty: self.subst(&p.ty, bound),
                    source: p.source.clone(),
                })
                .collect(),
            ret: self.subst(&function.ret, bound),
            changes: function.changes,
            source: function.source.clone(),
            owns: function.owns,
            once: function.once,
        }
    }

    /// Matches `actual` against `pattern`, binding each `?T` the pattern
    /// holds; false when they cannot match.
    pub(super) fn unify(&self, pattern: &Type, actual: &Type, bound: &mut Bindings) -> bool {
        if *actual == Type::Never {
            return true;
        }
        match (pattern, actual) {
            (Type::Param(param), _) if param.name.starts_with(UNKNOWN) => {
                match bound.iter().find(|(name, _)| *name == param.name) {
                    Some((_, known)) => self.settles(actual, known),
                    None => {
                        bound.push((param.name.clone(), actual.clone()));
                        true
                    }
                }
            }
            (Type::Tuple(a), Type::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.unify(a, b, bound))
            }
            (Type::Array(a, n), Type::Array(b, m)) => n == m && self.unify(a, b, bound),
            (Type::Vector(a), Type::Vector(b))
            | (Type::Option(a), Type::Option(b))
            | (Type::Items(a), Type::Items(b))
            | (Type::Chan(a), Type::Chan(b))
            | (Type::Dread(a), Type::Dread(b)) => self.unify(a, b, bound),
            (Type::Dict(a, c), Type::Dict(b, d)) | (Type::Result(a, c), Type::Result(b, d)) => {
                self.unify(a, b, bound) && self.unify(c, d, bound)
            }
            (
                Type::Ref {
                    mutable: m,
                    inner: a,
                    ..
                },
                Type::Ref {
                    mutable: n,
                    inner: b,
                    ..
                },
            ) => m == n && self.unify(a, b, bound),
            (Type::Function(f), Type::Function(g)) => {
                f.params.len() == g.params.len()
                    && f.params.iter().zip(&g.params).all(|(p, q)| {
                        // for a `Copy` type, taking and reading are one thing
                        let lent = p.mode == Mode::Mut || q.mode == Mode::Mut;
                        self.unify(&p.ty, &q.ty, bound)
                            && (p.mode == q.mode || (q.ty.is_copy() && !lent))
                    })
                    && self.unify(&f.ret, &g.ret, bound)
            }
            (Type::Struct(a), Type::Struct(b)) if a.is_field_requirement() => {
                let fields = self.fields_of(b);
                a.fields
                    .iter()
                    .zip(self.fields_of(a))
                    .all(|(name, expected)| {
                        b.field(name)
                            .is_some_and(|index| self.unify(&expected, &fields[index], bound))
                    })
            }
            (Type::Struct(a), Type::Struct(b)) => {
                self.unify_args(&a.generic, &b.generic, bound) || actual.fits(pattern)
            }
            (Type::Variant(a), Type::Variant(b)) => {
                self.unify_args(&a.generic, &b.generic, bound) || actual.fits(pattern)
            }
            _ => self.settles(actual, pattern),
        }
    }

    fn unify_args(&self, a: &Generic, b: &Generic, bound: &mut Bindings) -> bool {
        match (&a.of, &b.of) {
            (Some((x, xs)), Some((y, ys))) if x == y && xs.len() == ys.len() => {
                xs.iter().zip(ys).all(|(p, q)| self.unify(p, q, bound))
            }
            _ => false,
        }
    }

    /// `Stack<i64>`: the generic struct with its parameters filled in.
    pub(super) fn instance_struct(&self, generic: &Rc<StructDef>, args: Vec<Type>) -> Type {
        let name = format!("{}<{}>", generic.name, types_text(&args));
        let open = args.iter().any(Type::has_params);
        if !open && let Some(made) = self.type_instances.borrow().get(&name) {
            return made.clone();
        }
        if let Some((_, made)) = self.building.borrow().iter().find(|(n, _)| *n == name) {
            return made.clone();
        }
        let bound = bound_to(&generic.generic.params, args.iter().cloned());
        let def = StructDef {
            name: name.clone(),
            kind: generic.kind,
            id: self.types.borrow_mut().fresh(),
            fields: generic.fields.clone(),
            copy: generic.copy,
            equal: generic.equal,
            hash: generic.hash,
            comp: generic.comp,
            sources: generic.sources.clone(),
            generic: Generic {
                params: Vec::new(),
                of: Some((generic.name.clone(), args)),
                param_uses: generic.generic.param_uses.clone(),
            },
            holds: Cell::new(false),
        };
        let id = def.id;
        let def = Rc::new(def);
        let ty = Type::Struct(def.clone());
        self.note_made(ty.clone());
        // a type that grows each time it holds itself has no end: it is
        // left unfilled, and the form that made it is refused
        if name.len() > crate::checker::LONGEST_TYPE {
            self.endless.set(true);
            return ty;
        }
        // an instance over open parameters belongs to one generic body
        if !open {
            self.type_instances.borrow_mut().insert(name, ty.clone());
        }
        // the generic type is still being defined: this is filled once it
        // is whole, or when it is first asked what it holds
        if self.types.borrow().fields(generic).is_none() {
            self.awaited.borrow_mut().push(ty.clone());
            return ty;
        }
        // what it holds comes last, so a field that holds this very type
        // finds it made
        self.building
            .borrow_mut()
            .push((def.name.clone(), ty.clone()));
        let fields = self.fields_of(generic);
        let held: Vec<Type> = fields.iter().map(|ty| self.subst(ty, &bound)).collect();
        self.building.borrow_mut().pop();
        def.holds.set(held.iter().any(Type::may_hold_borrow));
        self.types.borrow_mut().hold_fields(id, held);
        ty
    }

    /// `Tree<i64>`: the generic variant with its parameters filled in.
    pub(super) fn instance_variant(&self, generic: &Rc<VariantDef>, args: Vec<Type>) -> Type {
        let name = format!("{}<{}>", generic.name, types_text(&args));
        let open = args.iter().any(Type::has_params);
        if !open && let Some(made) = self.type_instances.borrow().get(&name) {
            return made.clone();
        }
        if let Some((_, made)) = self.building.borrow().iter().find(|(n, _)| *n == name) {
            return made.clone();
        }
        let bound = bound_to(&generic.generic.params, args.iter().cloned());
        let def = VariantDef {
            name: name.clone(),
            id: self.types.borrow_mut().fresh(),
            cases: generic.cases.clone(),
            copy: generic.copy,
            equal: generic.equal,
            hash: generic.hash,
            comp: generic.comp,
            sources: generic.sources.clone(),
            generic: Generic {
                params: Vec::new(),
                of: Some((generic.name.clone(), args)),
                param_uses: generic.generic.param_uses.clone(),
            },
            holds: Cell::new(false),
        };
        let id = def.id;
        let def = Rc::new(def);
        let ty = Type::Variant(def.clone());
        self.note_made(ty.clone());
        if name.len() > crate::checker::LONGEST_TYPE {
            self.endless.set(true);
            return ty;
        }
        if !open {
            self.type_instances.borrow_mut().insert(name, ty.clone());
        }
        if self.types.borrow().cases(generic).is_none() {
            self.awaited.borrow_mut().push(ty.clone());
            return ty;
        }
        self.building
            .borrow_mut()
            .push((def.name.clone(), ty.clone()));
        let cases = self.cases_of(generic);
        let subst_all = |types: &Vec<Type>| types.iter().map(|t| self.subst(t, &bound)).collect();
        let held: Vec<Vec<Type>> = cases.iter().map(subst_all).collect();
        self.building.borrow_mut().pop();
        def.holds
            .set(held.iter().flatten().any(Type::may_hold_borrow));
        self.types.borrow_mut().hold_cases(id, held);
        ty
    }

    /// What the place a result goes says about its `?T`s, so arguments such
    /// as `[]` can take their type from it. Nothing, when the two differ.
    fn bind_expected(&self, result: &Type, expected: Option<&Type>) -> Bindings {
        let mut bound = Bindings::new();
        if let Some(expected) = expected
            && !self.unify(result, expected, &mut bound)
        {
            bound.clear();
        }
        bound
    }

    /// Checks arguments against parameter types that may hold `?T`s,
    /// binding each from the arguments in order.
    pub(super) fn infer_args(
        &self,
        wanted: &[Param],
        args: &[Expr],
        scope: &mut Scope,
        bound: &mut Bindings,
    ) -> Result<Vec<Arg>, Diagnostic> {
        let mut nodes = Vec::with_capacity(args.len());
        // a value made for one argument is held when a later one may
        // leave, so leaving drops it: worked out before the call, in order
        let later = Self::to_hold(&args.iter().collect::<Vec<_>>());
        // an empty `[]` or a `None` says nothing of its type: the other
        // arguments are read first for it, wherever they are written, as
        // Rust types `count(vec![], &v)` from `v`
        let says_nothing = |arg: &Expr| match &arg.kind {
            ExprKind::Vector(items)
            | ExprKind::GrowableVector(items)
            | ExprKind::Dictionary(items) => items.is_empty(),
            ExprKind::Name(name) => name == "None",
            _ => false,
        };
        if args.iter().any(says_nothing) {
            for (param, arg) in wanted.iter().zip(args) {
                let want = self.subst(&param.ty, bound);
                if says_nothing(arg) || !unknown_in(&want) {
                    continue;
                }
                let mut probe = scope.clone();
                let Ok((found, _)) = self.infer(arg, &mut probe, None, Use::Read) else {
                    continue;
                };
                let mut trial = bound.clone();
                if self.unify(&want, found.read(), &mut trial) {
                    *bound = trial;
                }
            }
        }
        for ((param, arg), later_leaves) in wanted.iter().zip(args).zip(later) {
            let want = self.subst(&param.ty, bound);
            let wrong = |found: &Type| {
                let shown = want.to_string().replace(UNKNOWN, "");
                Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
                    .at(arg.span)
                    .label(format!("expected `{shown}`, found `{found}`"))
                    .help(format!("pass a `{shown}` here"))
            };
            let node = match param.mode {
                Mode::Mut => {
                    let (place, ty, target) = self.place(arg, scope)?;
                    if !self.unify(&want, &ty, bound) {
                        return Err(wrong(&ty));
                    }
                    Arg::Lend(place, target)
                }
                mode => {
                    // a borrow that only reads, given where a type still
                    // open is taken with `own`: the borrow is the value
                    // given, as Rust's `apply(&s, f)` has `T` be `&String`
                    if mode == Mode::Own
                        && matches!(&want, Type::Param(open) if open.name.starts_with(UNKNOWN))
                    {
                        let mut probe = scope.clone();
                        let mut trial = bound.clone();
                        if let Ok((found, _)) = self.infer(arg, &mut probe, None, Use::Read)
                            && matches!(&found, Type::Ref { mutable: false, inner, .. } if !inner.is_copy())
                            && self.unify(&want, &found, &mut trial)
                        {
                            *bound = trial;
                        }
                    }
                    let want = self.subst(&param.ty, bound);
                    // a borrow that only reads is copied in, whoever
                    // takes it
                    let borrowed = matches!(want, Type::Ref { mutable: false, .. });
                    let use_ = if mode == Mode::Own && !borrowed {
                        Use::Move
                    } else {
                        Use::Read
                    };
                    let giving = use_ == Use::Move;
                    // a value lent where a borrow of a type still open is
                    // asked for, as the `x` of `(Wrap :item x)` is for a
                    // field `Ref<^a T>`: its own type says what `T` is,
                    // and it is lent as it would be to a type written out
                    let mut lends = false;
                    if let Type::Ref {
                        mutable: false,
                        inner,
                        ..
                    } = &want
                        && unknown_in(&want)
                    {
                        let mut probe = scope.clone();
                        let lent = self.infer(arg, &mut probe, None, Use::Read);
                        let mut trial = bound.clone();
                        if let Ok((lent, _)) = lent
                            && self.unify(inner, lent.read(), &mut trial)
                        {
                            *bound = trial;
                            lends = true;
                        }
                    }
                    // an item by its index where a type still open is
                    // asked for: another argument of that type says
                    // whether the item is meant, as in Rust's
                    // `max(nums[0], 0)`. One that is not a literal says
                    // it first
                    let item = crate::builtins::by_index(arg);
                    if item && matches!(&want, Type::Param(open) if open.name.starts_with(UNKNOWN))
                    {
                        let others = wanted.iter().zip(args);
                        let mut same: Vec<&Expr> = others
                            .filter(|(other, value)| {
                                other.ty == param.ty && !crate::builtins::by_index(value)
                            })
                            .map(|(_, value)| value)
                            .collect();
                        same.sort_by_key(|value| {
                            matches!(
                                value.kind,
                                ExprKind::Int(_) | ExprKind::UInt(_) | ExprKind::Float(_)
                            )
                        });
                        if let Some(value) = same.first() {
                            let mut probe = scope.clone();
                            let mut trial = bound.clone();
                            if let Ok((said, _)) = self.infer(value, &mut probe, None, Use::Read)
                                && self.unify(&want, said.read(), &mut trial)
                            {
                                *bound = trial;
                            }
                        }
                        // no other argument says: the bounds of the type
                        // do. `(> (get v j) (get v k))` asks for a `Comp`,
                        // which an `Option<i64>` is not and an `i64` is, so
                        // the items are meant, as Rust's `v[j] > v[k]`
                        if same.is_empty()
                            && let Type::Param(open) = &want
                        {
                            let mut probe = scope.clone();
                            let read = self.infer(arg, &mut probe, None, Use::Read);
                            if let Ok((Type::Option(inner), _)) = read {
                                let whole = Type::Option(inner.clone());
                                let plain = |held: &aba_core::types::Bound| held.args.is_empty();
                                let asked: Vec<&str> = open
                                    .bounds
                                    .iter()
                                    .filter(|held| plain(held))
                                    .map(|held| held.name.as_str())
                                    .collect();
                                let lacks = asked.iter().any(|name| !self.has_trait(&whole, name));
                                let has = asked.iter().all(|name| self.has_trait(&inner, name));
                                let mut trial = bound.clone();
                                if lacks && has && self.unify(&want, inner.read(), &mut trial) {
                                    *bound = trial;
                                }
                            }
                        }
                    }
                    let want = self.subst(&param.ty, bound);
                    // a borrow whose type is known, from where the value
                    // goes: the value is lent to it the same way. An item
                    // by its index is the item where its type is asked for
                    lends |= matches!(want, Type::Ref { mutable: false, .. });
                    lends |= item && !matches!(want, Type::Option(_));
                    let (found, node) = if unknown_in(&want) {
                        self.infer_open(arg, &want, scope, use_)?
                    } else if lends {
                        self.check(arg, scope, Some(&want), use_)?
                    } else {
                        self.infer(arg, scope, Some(&want), use_)?
                    };
                    let (found, node) = match want {
                        Type::Ref { .. } => (found, node),
                        _ => self.as_value(found, node, arg.span, use_)?,
                    };
                    if !self.unify(&want, &found, bound) {
                        return Err(wrong(&found));
                    }
                    if giving {
                        self.not_copied(&found, &node, arg.span, scope)?;
                    }
                    // a value made here and only read has no one to drop it
                    let node = match mode {
                        Mode::Read => self.kept_to_read(&found, node, arg.span, scope)?,
                        _ => node,
                    };
                    let mut held = Vec::new();
                    let node = self.hold_if_leaving(node, later_leaves, arg.span, scope, &mut held);
                    scope.prelude.extend(held);
                    Arg::Value(node)
                }
            };
            nodes.push(node);
        }
        Ok(nodes)
    }

    /// An argument whose wanted type still holds `?T`s, checked on its own;
    /// but a `fn` whose parameter types are known takes them, so
    /// `(map v (fn [x] (* x 2)))` needs no types written.
    pub(super) fn infer_open(
        &self,
        arg: &Expr,
        want: &Type,
        scope: &mut Scope,
        use_: Use,
    ) -> Result<(Type, Node), Diagnostic> {
        if let (ExprKind::Fn(function), Type::Function(wanted)) = (&arg.kind, want)
            && wanted.params.iter().all(|p| !unknown_in(&p.ty))
        {
            return self.check_closure(function, Some(wanted), arg.span, scope);
        }
        if matches!((&arg.kind, want), (ExprKind::Dictionary(_), Type::Dict(..))) {
            return self.infer(arg, scope, Some(want), use_);
        }
        self.infer(arg, scope, None, use_)
    }

    /// A call to a generic function: it calls the copy for the types its
    /// arguments give.
    pub(super) fn check_generic_call(
        &self,
        key: &str,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Result<(Type, Node), Diagnostic> {
        let contract = &self.contracts[key];
        let Type::Function(function) = &contract.ty else {
            unreachable!("a generic contract is a function's");
        };
        if function.params.len() != args.len() {
            return Err(count_error(span, key, &plural(function.params.len())));
        }
        let open = self.subst_fn(function, &unknowns(&contract.params));
        let mut bound = self.bind_expected(&open.ret, expected);
        // the type asked for is a hint: where the arguments do not go
        // with it they say the types alone, as Rust's
        // `let r: &str = get_inner(&w)` has `T` be the `&str` that `w`
        // holds, and reads the `&&str` it gives as a `&str`
        let hinted = !bound.is_empty();
        let before = hinted.then(|| scope.clone());
        let nodes = match self.infer_args(&open.params, args, scope, &mut bound) {
            Ok(nodes) => nodes,
            Err(error) => {
                let Some(before) = before else {
                    return Err(error);
                };
                *scope = before;
                bound = Bindings::new();
                let alone = self.infer_args(&open.params, args, scope, &mut bound);
                alone.map_err(|_| error)?
            }
        };
        self.bind_from_bounds(&contract.params, &mut bound);
        let types = self
            .worked_or_open(&contract.params, &bound)
            .map_err(|param| cannot_tell(span, &param, &format!("`{key}`")))?;
        self.check_bounds(&contract.params, &types, span)?;
        scope.uses.insert(key.to_string());
        // a parameter that stands for a borrow: the copy is made with
        // the borrow under the parameter's own name, so what the copy
        // gives back as a `T` is held to what it was given as a `T`
        let mut written = function.ret.sources();
        for param in &function.params {
            written.extend(param.ty.sources());
            written.extend(param.source.clone());
        }
        let types: Vec<Type> = contract
            .params
            .iter()
            .zip(types)
            .map(|(param, ty)| match written.contains(&param.name) {
                true => ty,
                false => ty.borrows_named(&param.name),
            })
            .collect();
        let callee = if types.iter().any(Type::has_params) {
            // inside a generic body; the copy made for real types calls it
            NodeKind::Const(Const::Nil).of(Type::Nil)
        } else {
            let made = self.subst_fn(function, &bound_to(&contract.params, types.iter().cloned()));
            NodeKind::Global(self.instance_fn(key, &types, span)?).of(Type::Function(Rc::new(made)))
        };
        let ret = self.subst(&open.ret, &bound).outside_contract();
        Ok(typed(
            ret,
            NodeKind::Call {
                callee: Box::new(callee),
                args: nodes,
                span,
            },
        ))
    }

    /// The slot of the copy of a generic function for `types`, made and
    /// checked the first time it is needed.
    fn instance_fn(&self, key: &str, types: &[Type], span: Span) -> Result<Slot, Diagnostic> {
        let id = format!("{key}<{}>", types_text(types));
        if let Some(slot) = self.fn_instances.borrow().get(&id) {
            return Ok(*slot);
        }
        let Some((function, defined)) = self.generics.get(key) else {
            return Err(
                Diagnostic::error(Code::BadForm, format!("`{key}` has no def yet"))
                    .at(span)
                    .label("a generic function is made for its types when called")
                    .help(format!(
                        "define it with (def {key} (fn ...)) before calling it"
                    )),
            );
        };
        if id.len() > MAX_TYPES_TEXT {
            return Err(Diagnostic::error(
                Code::BadForm,
                format!("`{key}` makes copies without end"),
            )
            .at(span)
            .label("each call needs a copy for types many times bigger")
            .help("call it with the same types it was given"));
        }
        if self.depth.get() >= MAX_DEPTH {
            return Err(Diagnostic::error(
                Code::BadForm,
                format!("`{id}` makes copies without end"),
            )
            .at(span)
            .label("each call needs a copy for bigger types")
            .help("call it with the same types it was given"));
        }
        let contract = &self.contracts[key];
        let Type::Function(open) = &contract.ty else {
            unreachable!("a generic contract is a function's");
        };
        let bound = bound_to(&contract.params, types.iter().cloned());
        let made = self.subst_fn(open, &bound);
        // the slot is taken first, so a copy that calls itself finds it
        let slot = self.fresh_slot();
        self.fn_instances.borrow_mut().insert(id.clone(), slot);
        self.depth.set(self.depth.get() + 1);
        let mut scope = Scope::new(Returns::Nothing);
        scope.type_names = Rc::new(bound);
        // a generic function's copy is checked in the module that defined it:
        // its body names what its own module has
        let result = self.in_module(self.owners.get(key).cloned(), || {
            self.check_fn(function, Some(&made), *defined, Some(&id), &mut scope)
        });
        self.depth.set(self.depth.get() - 1);
        match result {
            Ok((_, node, _)) => {
                let made_from = crate::checker::CopyOf {
                    generic: Some(key.to_string()),
                    uses: std::mem::take(&mut scope.uses),
                };
                self.copies.borrow_mut().insert(id.clone(), made_from);
                self.pending.borrow_mut().push((id, slot, node));
                Ok(slot)
            }
            Err(error) => {
                self.fn_instances.borrow_mut().remove(&id);
                Err(error)
            }
        }
    }

    /// A generic struct built from its fields, `(Stack :items [1])`: its
    /// parameters come from the field values, or from where it goes.
    pub(super) fn check_generic_struct(
        &self,
        generic: &Rc<StructDef>,
        fields: &[(usize, &Expr)],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Result<(Type, Vec<(usize, Node)>), Diagnostic> {
        let open = unknowns(&generic.generic.params);
        let held = self.fields_of(generic);
        let wanted: Vec<Param> = fields
            .iter()
            .map(|(index, _)| Param {
                mode: Mode::Own,
                ty: self.subst(&held[*index], &open),
                source: None,
            })
            .collect();
        let values: Vec<Expr> = fields.iter().map(|(_, e)| (*e).clone()).collect();
        let open_args: Vec<Type> = open.iter().map(|(_, t)| t.clone()).collect();
        let pattern = self.instance_struct(generic, open_args);
        let mut bound = self.bind_expected(&pattern, expected);
        let nodes = self.infer_args(&wanted, &values, scope, &mut bound)?;
        let types = self
            .worked_or_open(&generic.generic.params, &bound)
            .map_err(|param| cannot_tell(span, &param, &format!("`{}`", generic.name)))?;
        self.check_bounds(&generic.generic.params, &types, span)?;
        let ty = self.instance_struct(generic, types);
        let nodes = fields
            .iter()
            .zip(nodes)
            .map(|((index, _), arg)| match arg {
                Arg::Value(node) => (*index, node),
                Arg::Lend(..) => unreachable!("fields are given, not lent"),
            })
            .collect();
        Ok((ty, nodes))
    }

    /// The instance a case of a generic variant builds: its parameters come
    /// from the case's values, or from where it goes.
    pub(super) fn check_generic_case(
        &self,
        generic: &Rc<VariantDef>,
        index: usize,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Result<(Rc<VariantDef>, Vec<Node>), Diagnostic> {
        let open = unknowns(&generic.generic.params);
        let wanted: Vec<Param> = self.cases_of(generic)[index]
            .iter()
            .map(|ty| Param {
                mode: Mode::Own,
                ty: self.subst(ty, &open),
                source: None,
            })
            .collect();
        let open_args: Vec<Type> = open.iter().map(|(_, t)| t.clone()).collect();
        let pattern = self.instance_variant(generic, open_args);
        let mut bound = self.bind_expected(&pattern, expected);
        let nodes = self.infer_args(&wanted, args, scope, &mut bound)?;
        let case = format!("`{}/{}`", generic.name, generic.cases[index]);
        let types = self
            .worked_or_open(&generic.generic.params, &bound)
            .map_err(|param| cannot_tell(span, &param, &case))?;
        self.check_bounds(&generic.generic.params, &types, span)?;
        let Type::Variant(def) = self.instance_variant(generic, types) else {
            unreachable!("an instance of a variant is a variant");
        };
        let nodes = nodes
            .into_iter()
            .map(|arg| match arg {
                Arg::Value(node) => node,
                Arg::Lend(..) => unreachable!("case values are given, not lent"),
            })
            .collect();
        Ok((def, nodes))
    }
}
