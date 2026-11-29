//! Checking a contract, and the type it defines.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{ContractExpr, ContractKind, Expr, ExprKind};
use aba_core::types::{
    EnumDef, FnType, Generic, HandleDef, StructDef, StructKind, Type, TypeParam, VariantDef,
};

use crate::checker::{Checker, ContractInfo};
use crate::plan::{NewType, Plan};
use crate::{externs, generics};

/// Ends a type's definition when dropped, on every way out of its check.
pub(crate) struct Defining<'a>(&'a RefCell<Vec<NewType>>);

impl Drop for Defining<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().pop();
    }
}

impl Checker {
    pub(crate) fn check_borrow_sources(
        &self,
        params: &[aba_core::types::Param],
        ret: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if !self.v1_scripts || !ret.has_unnamed_borrow() {
            return Ok(());
        }
        let mutable = ret.holds_mut_borrow();
        let can_lend = |parameter: &&aba_core::types::Param| {
            use aba_core::types::Mode;
            match parameter.mode {
                Mode::Mut => true,
                Mode::Read if !mutable => parameter.ty.holds_borrow() || !parameter.ty.is_copy(),
                Mode::Own if mutable => parameter.ty.holds_mut_borrow(),
                Mode::Own => parameter.ty.holds_borrow(),
                _ => false,
            }
        };
        if params.iter().filter(can_lend).nth(1).is_some() {
            return Err(Diagnostic::error(
                Code::BadBorrow,
                "name the source of the returned borrow",
            )
            .at(span)
            .label("more than one parameter can supply a borrow")
            .help(
                "use a source name on the parameter and result, such as [^a str str] Ref<^a str>",
            ));
        }
        Ok(())
    }

    pub(crate) fn check_contract(
        &self,
        contract: &ContractExpr,
        span: Span,
    ) -> Result<Plan, Diagnostic> {
        self.with_signature(&contract.name, contract.public, || {
            self.check_contract_signature(contract, span)
        })
    }

    fn check_contract_signature(
        &self,
        contract: &ContractExpr,
        span: Span,
    ) -> Result<Plan, Diagnostic> {
        let name = &contract.name;
        if let Some(error) = self.taken(name, span) {
            return Err(error);
        }
        if self.contracts.contains_key(name) {
            return Err(Diagnostic::error(
                Code::AlreadyDefined,
                format!("`{name}` already has a contract"),
            )
            .at(span)
            .label("a second contract")
            .help("keep one contract per name"));
        }
        if contract.c_export.is_some()
            && (!matches!(contract.kind, ContractKind::Function(..))
                || contract.link.is_some()
                || !contract.params.is_empty())
        {
            return Err(Diagnostic::error(
                Code::BadForm,
                "only a nongeneric Aba function can be exported to C",
            )
            .at(span.with_annotation(contract.c_export)));
        }
        if contract.test.is_some() && contract.link.is_some() {
            return Err(
                Diagnostic::error(Code::BadForm, "an extern contract cannot be a test")
                    .at(span.with_annotation(contract.test))
                    .help("mark a function defined in Aba with @test"),
            );
        }
        let c_struct = match (&contract.link, &contract.kind) {
            (Some(link), ContractKind::Struct(_)) => Some(link),
            _ => None,
        };
        if let Some(link) = &contract.link
            && c_struct.is_none()
            && !matches!(contract.kind, ContractKind::RustType)
        {
            let (function, link) = self.check_extern(contract, link, span)?;
            let head = format!("(contract {} {function})", contract.name);
            let ty = Type::Function(Rc::new(function));
            self.check_name_rules(name, &ty, span)?;
            let info = ContractInfo {
                ty,
                doc: contract.doc.clone(),
                head,
                slot: Some(self.fresh_slot()),
                export: contract.public.is_some(),
                c_export: None,
                unsafe_call: contract.unsafe_call,
                test: false,
                params: Vec::new(),
                link: Some(link),
            };
            return Ok(Plan::Contract(name.clone(), info, None));
        }
        let generic = self.type_params(&contract.params, span)?;
        let titled = match generic.as_slice() {
            [] => name.clone(),
            params => {
                let params: Vec<String> = params.iter().map(|p| p.to_string()).collect();
                format!("{name}<{}>", params.join(" "))
            }
        };
        let not_generic = |what: &str| {
            Diagnostic::error(Code::BadForm, format!("{what} cannot take type parameters"))
                .at(span)
                .label("only functions, structs and variants are generic")
                .help(format!("drop the < > after `{name}`"))
        };
        let (ty, head, def) = match &contract.kind {
            ContractKind::CHeaderType | ContractKind::CHeaderFunction => {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    "a C header contract needs a named C dependency",
                )
                .at(span));
            }
            ContractKind::Function(params, ret) => {
                let params = self.params_of(params, &generic)?;
                let ret = self.resolve_in(ret, span, &generic)?;
                self.check_borrow_sources(&params, &ret, span)?;
                let function = FnType {
                    params,
                    ret,
                    changes: false,
                    source: None,
                    owns: false,
                    once: false,
                };
                let head = format!("(contract {titled} {function})");
                (Type::Function(Rc::new(function)), head, None)
            }
            ContractKind::Alias(_) | ContractKind::CHeaderAlias(_) if !generic.is_empty() => {
                return Err(not_generic("an alias"));
            }
            ContractKind::CHeaderAlias(ty) => {
                let head = format!("(contract {name} (alias {ty}))");
                (ty.clone(), head, Some(NewType::Alias(ty.clone(), None)))
            }
            ContractKind::Alias(text) => {
                let c = self.c_type(text, span).ok();
                let ty = match &c {
                    Some((_, ty)) => ty.clone(),
                    None => self.resolve(text, span)?,
                };
                // an alias is written once and stands for its whole type,
                // so one that names others twice doubles at each step
                if ty.to_string().len() > generics::MAX_TYPES_TEXT {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("`{name}` stands for a type too big to use"),
                    )
                    .at(span)
                    .label("the type this alias names is written out in full wherever it is used")
                    .help("name the parts with a struct, not an alias"));
                }
                // an alias of a type that borrows says the source names,
                // in the order the type writes them
                let own = ty.sources_once();
                if own != contract.sources {
                    let wanted: Vec<String> = own.iter().map(|s| format!("^{s}")).collect();
                    let help = match own.is_empty() {
                        true => format!("write (contract {name} ...), with no source name"),
                        false => format!("write (contract {name}<{}> ...)", wanted.join(" ")),
                    };
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("`{name}` does not name the sources its type has"),
                    )
                    .at(span)
                    .label("an alias is written with the source names of its type, in order")
                    .help(help));
                }
                let head = format!("(contract {name} (alias {}))", externs::written(text));
                let c = c.map(|(c, _)| c);
                (ty.clone(), head, Some(NewType::Alias(ty, c)))
            }
            ContractKind::Value(_) if !generic.is_empty() => return Err(not_generic("a value")),
            ContractKind::Handle | ContractKind::RustType | ContractKind::CHeaderHandle
                if !generic.is_empty() =>
            {
                return Err(not_generic("an opaque type"));
            }
            ContractKind::Handle | ContractKind::RustType | ContractKind::CHeaderHandle => {
                let rust_path = if matches!(contract.kind, ContractKind::RustType) {
                    let Some(path) = contract
                        .link
                        .as_ref()
                        .filter(|link| link.abi == "Rust" && link.named_dependency)
                        .and_then(|link| link.args.get(1))
                    else {
                        return Err(Diagnostic::error(
                            Code::BadForm,
                            "a Rust type needs a named Rust dependency",
                        )
                        .at(span));
                    };
                    Some(path.clone())
                } else {
                    None
                };
                let kind = if rust_path.is_some() {
                    "rust-type"
                } else {
                    "handle"
                };
                let def = Rc::new(HandleDef {
                    name: name.clone(),
                    rust_path,
                    c_pointer: matches!(contract.kind, ContractKind::CHeaderHandle),
                });
                let head = format!("(contract {name} ({kind}))");
                (Type::Handle(def.clone()), head, Some(NewType::Handle(def)))
            }
            ContractKind::Enum(_) if !generic.is_empty() => return Err(not_generic("an enum")),
            ContractKind::Value(ty) => {
                let ty = self.resolve(ty, span)?;
                let head = format!("(contract {name} {ty})");
                (ty, head, None)
            }
            ContractKind::Struct(fields) => {
                if let Some(link) = c_struct {
                    self.check_c_struct_link(contract, link)?;
                }
                // made before its fields, so a field may hold the struct
                let def = Rc::new(StructDef {
                    name: name.clone(),
                    kind: StructKind::Named,
                    id: self.types.borrow_mut().fresh(),
                    fields: fields.iter().map(|field| field.name.clone()).collect(),
                    copy: contract.copy,
                    equal: contract.equal,
                    hash: contract.hash,
                    comp: contract.comp,
                    sources: contract.sources.clone(),
                    generic: Generic {
                        params: generic.clone(),
                        ..Generic::default()
                    },
                    holds: Cell::new(false),
                });
                let _defining = self.defining(&generic, NewType::Struct(def.clone()));
                let mut resolved = Vec::new();
                let mut c_fields = Vec::new();
                for field in fields {
                    let text = field
                        .ty
                        .as_ref()
                        .expect("lowering gives every field a type");
                    let ty = match c_struct {
                        Some(_) => {
                            let (c, ty) = self.c_field(text, field.span)?;
                            c_fields.push(c);
                            ty
                        }
                        None => self.resolve_in(text, field.span, &generic)?,
                    };
                    let named = ty.sources();
                    if ty.holds_borrow() && named.is_empty() {
                        return Err(Diagnostic::error(
                            Code::BadForm,
                            format!("field `{}` borrows from nowhere named", field.name),
                        )
                        .at(field.span)
                        .label("a struct that holds a Ref names its source")
                        .help(format!(
                            "write {}<^src> and {}:Ref<^src ...>",
                            name, field.name
                        )));
                    }
                    if let Some(source) = named.iter().find(|s| !contract.sources.contains(s)) {
                        return Err(Diagnostic::error(
                            Code::BadForm,
                            format!("`^{source}` is not a source of `{name}`"),
                        )
                        .at(field.span)
                        .label("not in the contract's name")
                        .help(format!("name it in the contract: {name}<^{source}>")));
                    }
                    self.check_marks(contract, &ty, field.span)?;
                    resolved.push((field.name.clone(), ty));
                }
                let written: Vec<String> =
                    resolved.iter().map(|(f, ty)| format!("{f}:{ty}")).collect();
                let held: Vec<Type> = resolved.into_iter().map(|(_, ty)| ty).collect();
                def.holds.set(held.iter().any(Type::may_hold_borrow));
                def.generic.note_param_uses(held.iter());
                if let Some(link) = c_struct {
                    let layout = self.c_layout(name, c_fields, link)?;
                    self.types.borrow_mut().hold_c_layout(def.id, layout);
                }
                self.types.borrow_mut().hold_fields(def.id, held);
                let shown = match generic.is_empty() {
                    true => Type::Struct(def.clone()).to_string(),
                    false => titled.clone(),
                };
                let head = format!("(contract {shown} (struct [{}]))", written.join(" "));
                (Type::Struct(def.clone()), head, Some(NewType::Struct(def)))
            }
            ContractKind::Enum(cases) => {
                let def = Rc::new(self.check_enum(name, cases)?);
                let written: Vec<String> = if cases.iter().any(|c| c.number.is_some()) {
                    def.cases.iter().map(|(c, n)| format!("{c} {n}")).collect()
                } else {
                    def.cases.iter().map(|(c, _)| c.clone()).collect()
                };
                let head = format!("(contract {name} (enum [{}]))", written.join(" "));
                (Type::Enum(def.clone()), head, Some(NewType::Enum(def)))
            }
            ContractKind::Variant(cases) => {
                let def = Rc::new(VariantDef {
                    name: name.clone(),
                    id: self.types.borrow_mut().fresh(),
                    cases: cases.iter().map(|case| case.name.clone()).collect(),
                    copy: contract.copy,
                    equal: contract.equal,
                    hash: contract.hash,
                    comp: contract.comp,
                    sources: contract.sources.clone(),
                    holds: Cell::new(false),
                    generic: Generic {
                        params: generic.clone(),
                        ..Generic::default()
                    },
                });
                let _defining = self.defining(&generic, NewType::Variant(def.clone()));
                let checked = self.check_variant(contract, cases, &generic)?;
                let written: Vec<String> = checked
                    .iter()
                    .map(|(case, types)| match types.as_slice() {
                        [] => case.clone(),
                        types => {
                            let types: Vec<String> = types.iter().map(Type::to_string).collect();
                            format!("({case} {})", types.join(" "))
                        }
                    })
                    .collect();
                let held: Vec<Vec<Type>> = checked.into_iter().map(|(_, types)| types).collect();
                def.holds
                    .set(held.iter().flatten().any(Type::may_hold_borrow));
                def.generic.note_param_uses(held.iter().flatten());
                self.types.borrow_mut().hold_cases(def.id, held);
                let head = format!("(contract {titled} (variant {}))", written.join(" "));
                (
                    Type::Variant(def.clone()),
                    head,
                    Some(NewType::Variant(def)),
                )
            }
        };
        // a name for a type is not a function: `Changer` may name the
        // type of fns that change an argument
        if !matches!(
            contract.kind,
            ContractKind::Alias(_) | ContractKind::CHeaderAlias(_)
        ) {
            self.check_name_rules(name, &ty, span)?;
        }
        let slot = (def.is_none() && generic.is_empty()).then(|| self.fresh_slots(&ty));
        // a test takes nothing and gives nil, as Rust's `#[test] fn` does:
        // it passes when it returns, and fails when it panics
        let runs_alone =
            matches!(&ty, Type::Function(f) if f.params.is_empty() && f.ret == Type::Nil);
        if contract.test.is_some() && (!runs_alone || !generic.is_empty()) {
            return Err(
                Diagnostic::error(Code::BadForm, format!("`{name}` cannot be a test"))
                    .at(span.with_annotation(contract.test))
                    .label("a test takes nothing and gives nil")
                    .help(format!(
                        "@test\n(contract {name} [] nil \"What it shows.\")"
                    )),
            );
        }
        let info = ContractInfo {
            ty,
            doc: contract.doc.clone(),
            head,
            slot,
            export: contract.public.is_some(),
            c_export: contract.c_export,
            unsafe_call: contract.unsafe_call,
            test: contract.test.is_some(),
            params: generic,
            link: None,
        };
        if let Some(def) = &def {
            let finished = (name.clone(), def.clone());
            self.finished.borrow_mut().push(finished);
        }
        Ok(Plan::Contract(name.clone(), info, def))
    }

    /// What a struct or variant derives, `@(derive Copy Equal Hash Comp)`: each
    /// field or value must have the trait.
    fn check_marks(
        &self,
        contract: &ContractExpr,
        ty: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let name = &contract.name;
        let span = span.with_annotation(contract.derive_at);
        if contract.copy && !ty.is_copy() {
            return Err(Diagnostic::error(
                Code::CopyNotAllowed,
                format!("`{name}` cannot derive Copy"),
            )
            .at(span)
            .label(format!("`{ty}` is not Copy"))
            .help("leave Copy out of @(derive ...), or make every field Copy"));
        }
        if contract.hash && self.hash_hook(ty).is_none() {
            return Err(Diagnostic::error(
                Code::MissingTrait,
                format!("`{name}` cannot derive Hash"),
            )
            .at(span)
            .label(format!("`{ty}` is not Hash"))
            .help(format!(
                "leave Hash out of @(derive ...), or give `{ty}` Hash first"
            )));
        }
        if contract.equal && self.equal_hook(ty).is_none() {
            return Err(Diagnostic::error(
                Code::MissingTrait,
                format!("`{name}` cannot derive Equal"),
            )
            .at(span)
            .label(format!("`{ty}` is not Equal"))
            .help(format!(
                "leave Equal out of @(derive ...), or give `{ty}` Equal first"
            )));
        }
        if contract.comp && !contract.equal {
            return Err(Diagnostic::error(
                Code::MissingTrait,
                format!("`{name}` cannot derive Comp without Equal"),
            )
            .at(span)
            .label("what compares by order compares by ==, as Rust's PartialOrd needs PartialEq")
            .help("derive both: @(derive Equal Comp)"));
        }
        // a part that is the type itself compares as the whole does
        let itself = match ty {
            Type::Struct(def) => def.name == *name,
            Type::Variant(def) => def.name == *name,
            _ => false,
        };
        if contract.comp && !itself && !matches!(ty, Type::Param(_)) && !self.has_trait(ty, "Comp")
        {
            return Err(Diagnostic::error(
                Code::MissingTrait,
                format!("`{name}` cannot derive Comp"),
            )
            .at(span)
            .label(format!("`{ty}` is not Comp"))
            .help("leave Comp out of @(derive ...), or hold only what compares"));
        }
        Ok(())
    }

    fn check_enum(
        &self,
        name: &str,
        cases: &[aba_core::trees::ast::EnumCase],
    ) -> Result<EnumDef, Diagnostic> {
        let help = "(enum [North East]) or (enum [Low 1 High 10])";
        let numbered = cases.iter().filter(|c| c.number.is_some()).count();
        if numbered != 0
            && let Some(bare) = cases.iter().find(|c| c.number.is_none())
        {
            return Err(
                Diagnostic::error(Code::BadForm, format!("`{}` has no number", bare.name))
                    .at(bare.span)
                    .label("the other names have one")
                    .help("give every name a number, or none"),
            );
        }
        let mut seen: Vec<(String, i64)> = Vec::new();
        for (index, case) in cases.iter().enumerate() {
            let number = case.number.unwrap_or(index as i64);
            if seen.iter().any(|(other, _)| *other == case.name) {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{}` is in `{name}` twice", case.name),
                )
                .at(case.span)
                .help(help));
            }
            if let Some((other, _)) = seen.iter().find(|(_, n)| *n == number) {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{}` and `{other}` have the same number", case.name),
                )
                .at(case.span)
                .label(format!("{number} is taken"))
                .help("give each name its own number"));
            }
            seen.push((case.name.clone(), number));
        }
        Ok(EnumDef {
            name: name.to_string(),
            cases: seen,
        })
    }

    /// A variant's cases, resolved; a case may hold the variant itself.
    fn check_variant(
        &self,
        contract: &ContractExpr,
        cases: &[aba_core::trees::ast::VariantCase],
        generic: &[Rc<TypeParam>],
    ) -> Result<Vec<(String, Vec<Type>)>, Diagnostic> {
        let name = &contract.name;
        let mut resolved: Vec<(String, Vec<Type>)> = Vec::new();
        for case in cases {
            if resolved.iter().any(|(other, _)| *other == case.name) {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    format!("`{}` is in `{name}` twice", case.name),
                )
                .at(case.span)
                .help("give each case its own name"));
            }
            let mut types = Vec::new();
            for text in &case.types {
                let ty = self.resolve_in(text, case.span, generic)?;
                // a case holds a borrow as a struct's field does: one
                // that may not change, under a source name of the variant
                let named = ty.sources();
                if ty.holds_borrow() && (named.is_empty() || ty.has_unnamed_borrow()) {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("`{}` borrows from nowhere named", case.name),
                    )
                    .at(case.span)
                    .label("a variant that holds a Ref names its source")
                    .help(format!(
                        "write {name}<^src> and ({} Ref<^src ...>)",
                        case.name
                    )));
                }
                if let Some(source) = named.iter().find(|s| !contract.sources.contains(s)) {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("`^{source}` is not a source of `{name}`"),
                    )
                    .at(case.span)
                    .label("not in the contract's name")
                    .help(format!("name it in the contract: {name}<^{source}>")));
                }
                self.check_marks(contract, &ty, case.span)?;
                types.push(ty);
            }
            resolved.push((case.name.clone(), types));
        }
        Ok(resolved)
    }

    /// Marks a type as being defined, so its own fields can name it, until
    /// the guard it gives is dropped. A type checked early, from inside
    /// another's contract, is defined on top of that one.
    pub(crate) fn defining(&self, _generic: &[Rc<TypeParam>], def: NewType) -> Defining<'_> {
        self.note_made(match &def {
            NewType::Struct(def) => Type::Struct(def.clone()),
            NewType::Variant(def) => Type::Variant(def.clone()),
            _ => Type::Nil,
        });
        self.defining.borrow_mut().push(def);
        Defining(&self.defining)
    }

    /// A type made in the form being checked: one being defined, or one
    /// whose contract is done. `key` is the name as it is stored.
    pub(crate) fn in_progress(&self, name: &str, key: &str) -> Option<NewType> {
        // inside a module the type is stored with its path
        let own = self.module.borrow().as_ref().map(|m| format!("{m}/{name}"));
        let named = |stored: &str| stored == key || own.as_deref() == Some(stored);
        let is = |def: &NewType| match def {
            NewType::Struct(def) => named(&def.name),
            NewType::Variant(def) => named(&def.name),
            NewType::Enum(def) => named(&def.name),
            NewType::Handle(def) => named(&def.name),
            NewType::Alias(..) => false,
        };
        if let Some(found) = self.defining.borrow().iter().rev().find(|def| is(def)) {
            return Some(found.clone());
        }
        let finished = self.finished.borrow();
        let found = finished.iter().find(|(written, def)| match def {
            NewType::Alias(..) => named(written),
            def => is(def),
        });
        found.map(|(_, def)| def.clone())
    }

    /// The generic struct stored as `stored`: one made in the form being
    /// checked before one made earlier.
    pub(crate) fn generic_struct(&self, stored: &str) -> Option<Rc<StructDef>> {
        match self.in_progress(stored, stored) {
            Some(NewType::Struct(def)) => Some(def),
            Some(_) => None,
            None => self.structs.get(stored).cloned().or_else(|| {
                self.types
                    .borrow()
                    .anonymous_structs()
                    .iter()
                    .find(|def| def.name == stored)
                    .cloned()
            }),
        }
    }

    /// The generic variant stored as `stored`, as `generic_struct`.
    pub(crate) fn generic_variant(&self, stored: &str) -> Option<Rc<VariantDef>> {
        match self.in_progress(stored, stored) {
            Some(NewType::Variant(def)) => Some(def),
            Some(_) => None,
            None => self.variants.get(stored).cloned(),
        }
    }

    /// Checks the contract of the type `name` now, when it comes later in the
    /// file: types may name each other whatever their order, as Rust's items do.
    /// Says whether there was one.
    pub(crate) fn check_later(&self, name: &str) -> Result<bool, Diagnostic> {
        let found = {
            let mut later = self.later.borrow_mut();
            let at = later.iter().position(
                |expr| matches!(&expr.kind, ExprKind::Contract(contract) if contract.name == name),
            );
            at.map(|at| later.remove(at))
        };
        let Some(expr) = found else {
            return Ok(false);
        };
        let expr = self.qualify_definitions(&expr)?;
        let ExprKind::Contract(contract) = &expr.kind else {
            return Ok(false);
        };
        let plan = self.check_contract(contract, expr.span)?;
        self.early.borrow_mut().push((name.to_string(), plan));
        Ok(true)
    }

    /// Notes a type made while a form is checked, so what it holds can be
    /// settled once every type the form defines is whole.
    pub(crate) fn note_made(&self, ty: Type) {
        if matches!(ty, Type::Struct(_) | Type::Variant(_)) {
            self.made_now.borrow_mut().push(ty);
        }
    }

    /// Finishes the types a form made: fills each instance that waited for a type
    /// still being defined, then works out again which hold a borrow, since one
    /// made first could not yet see what a later one holds.
    pub(crate) fn settle(&self) {
        let awaited = std::mem::take(&mut *self.awaited.borrow_mut());
        for ty in &awaited {
            match ty {
                Type::Struct(def) => drop(self.fields_of(def)),
                Type::Variant(def) => drop(self.cases_of(def)),
                _ => {}
            }
        }
        let made = self.made_now.borrow().clone();
        loop {
            let mut changed = false;
            for ty in &made {
                let types = self.types.borrow();
                let holds = match ty {
                    Type::Struct(def) if !def.holds.get() => {
                        let fields = types.fields(def);
                        let any = fields.is_some_and(|f| f.iter().any(Type::may_hold_borrow));
                        any.then_some(&def.holds)
                    }
                    Type::Variant(def) if !def.holds.get() => {
                        let cases = types.cases(def);
                        let any =
                            cases.is_some_and(|c| c.iter().flatten().any(Type::may_hold_borrow));
                        any.then_some(&def.holds)
                    }
                    _ => None,
                };
                if let Some(holds) = holds {
                    holds.set(true);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// The type contracts that come after the form about to be checked,
    /// in its file: the form may name their types.
    pub fn expect_later(&self, contracts: Vec<Expr>) {
        self.later.replace(contracts);
    }

    /// The type name the last check did not know, once.
    pub fn take_unknown_type(&self) -> Option<String> {
        self.unknown.take()
    }
}
