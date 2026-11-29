//! The type a written type stands for.

use std::cell::Cell;
use std::rc::Rc;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::ParamText;
use aba_core::types::{
    BASE_TYPES, FnType, Mode, Param, StructDef, StructKind, Type, TypeParam, TypeText,
};

use crate::checker::{Checker, plural_sources};
use crate::plan::{NewType, Plan};
use crate::scope::Scope;

impl Checker {
    /// Type resolution also checks visibility while resolving a public signature.
    /// A type resolved ahead of its declaration has its own signature policy.
    pub(crate) fn with_signature<T>(
        &self,
        name: &str,
        public: Option<Span>,
        check: impl FnOnce() -> T,
    ) -> T {
        self.signatures
            .borrow_mut()
            .push((name.to_string(), public));
        let result = check();
        self.signatures.borrow_mut().pop();
        result
    }

    pub(crate) fn check_signature_name(
        &self,
        name: &str,
        key: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let signatures = self.signatures.borrow();
        let Some((_, Some(annotation))) = signatures.last() else {
            return Ok(());
        };
        let own = self.module().map(|module| format!("{module}/{name}"));
        let named = |stored: &str| stored == key || own.as_deref() == Some(stored);
        let public = self
            .contracts
            .get(key)
            .map(|info| info.export)
            .or_else(|| {
                self.owners
                    .get(key)
                    .and_then(|_| self.traits.get(key).map(|info| info.export))
            })
            .or_else(|| {
                signatures
                    .iter()
                    .rev()
                    .find(|(stored, _)| named(stored))
                    .map(|(_, public)| public.is_some())
            })
            .or_else(|| {
                self.early.borrow().iter().find_map(|(_, plan)| match plan {
                    Plan::Contract(stored, info, _) if named(stored) => Some(info.export),
                    _ => None,
                })
            });
        if public == Some(false) {
            return Err(Diagnostic::error(
                Code::BadForm,
                format!("public signature exposes private type or trait `{name}`"),
            )
            .at(span.with_annotation(Some(*annotation)))
            .help("use an accessible type or mark its declaration @public"));
        }
        Ok(())
    }

    pub(crate) fn resolve(&self, text: &TypeText, span: Span) -> Result<Type, Diagnostic> {
        self.resolve_in(text, span, &[])
    }

    /// A type written inside a body, which may name the type parameters in
    /// reach: `out:Vector<U>` in a generic function.
    pub(crate) fn resolve_local(
        &self,
        text: &TypeText,
        span: Span,
        scope: &Scope,
    ) -> Result<Type, Diagnostic> {
        let names: Vec<Rc<TypeParam>> = scope
            .type_names
            .iter()
            .map(|(name, _)| {
                Rc::new(TypeParam {
                    name: name.clone(),
                    bounds: Vec::new(),
                })
            })
            .collect();
        let ty = self.resolve_in(text, span, &names)?;
        Ok(self.subst(&ty, &scope.type_names))
    }

    /// A function contract's parameters as written, each with its type
    /// found among `type_params`.
    pub(crate) fn params_of(
        &self,
        params: &[ParamText],
        type_params: &[Rc<TypeParam>],
    ) -> Result<Vec<Param>, Diagnostic> {
        let typed = |(index, p): (usize, &ParamText)| {
            let ty = self.resolve_in(&p.ty, p.span, type_params)?;
            if self.v1_scripts && p.mode == Mode::Mut && ty == Type::Str {
                return Err(Diagnostic::error(
                    Code::BadForm,
                    "cannot lend read-only text to change",
                )
                .at(p.span)
                .help("use mut String for an owned, writable buffer"));
            }
            // a fn taken for good with no source written may borrow for the length
            // of the call, as Rust's `f: impl Fn()`: its own source name lets the
            // function call it and pass it on, and keep it nowhere
            let ty = match (&ty, p.mode) {
                (Type::Function(function), Mode::Own) if function.source.is_none() => {
                    Type::Function(Rc::new(FnType {
                        params: function.params.clone(),
                        ret: function.ret.clone(),
                        changes: function.changes,
                        source: Some(format!("{}fn{index}", aba_core::types::UNWRITTEN)),
                        owns: function.owns,
                        once: function.once,
                    }))
                }
                _ => ty,
            };
            Ok(Param {
                mode: p.mode,
                ty,
                source: p.source.clone(),
            })
        };
        params.iter().enumerate().map(typed).collect()
    }

    pub(crate) fn resolve_in(
        &self,
        text: &TypeText,
        span: Span,
        params: &[Rc<TypeParam>],
    ) -> Result<Type, Diagnostic> {
        let params_in = params;
        let unknown = |name: &str| {
            Diagnostic::error(Code::UnknownType, format!("unknown type `{name}`"))
                .at(span)
                .label("not a type")
                .help(format!("base types: {BASE_TYPES}"))
        };
        let (name, args) = match text {
            TypeText::Name(name, args) => (name, args),
            TypeText::Number(_) => return Err(unknown("a number")),
            TypeText::Fields(fields) => {
                let names = fields.iter().map(|(name, _)| name.clone()).collect();
                let types = fields
                    .iter()
                    .map(|(_, ty)| self.resolve_in(ty, span, params))
                    .collect::<Result<Vec<_>, _>>()?;
                let family = self
                    .types
                    .borrow_mut()
                    .structural_family(names, StructKind::FieldRequirement);
                return Ok(self.instance_struct(&family, types));
            }
            TypeText::Function(params, ret, changes, source, owns, once) => {
                let params = params
                    .iter()
                    .map(|(mode, p)| {
                        Ok(Param {
                            mode: *mode,
                            ty: self.resolve_in(p, span, params_in)?,
                            source: None,
                        })
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let ret = self.resolve_in(ret, span, params_in)?;
                let changes = *changes;
                return Ok(Type::Function(Rc::new(FnType {
                    params,
                    ret,
                    changes,
                    source: source.clone(),
                    owns: *owns,
                    once: *once,
                })));
            }
        };
        let one = |args: &[TypeText]| -> Result<Box<Type>, Diagnostic> {
            match args {
                [item] => {
                    let item = self.resolve_in(item, span, params)?;
                    Ok(Box::new(item))
                }
                _ => Err(
                    Diagnostic::error(Code::UnknownType, format!("`{name}` takes one type"))
                        .at(span)
                        .help(format!("write it as {name}<i64>")),
                ),
            }
        };
        if name == "Ref" {
            return self.resolve_ref(args, span, params);
        }
        if let Some(param) = params.iter().find(|p| p.name == *name)
            && args.is_empty()
        {
            return Ok(Type::Param(param.clone()));
        }
        if name == aba_core::types::SELF && args.is_empty() {
            return Err(
                Diagnostic::error(Code::UnknownType, "`Self` outside a trait")
                    .at(span)
                    .label("only a trait's contracts have a Self")
                    .help("name the type itself"),
            );
        }
        if name.starts_with('^') {
            return Err(Diagnostic::error(
                Code::BadForm,
                format!("`{name}` is a source name, not a type"),
            )
            .at(span)
            .label("a source name goes inside Ref< >")
            .help(format!("write it as Ref<{name} str>")));
        }
        if args.is_empty()
            && let Some(number) = Type::number_named(name)
        {
            return Ok(number);
        }
        Ok(match (name.as_str(), args.as_slice()) {
            ("char", []) => Type::Char,
            ("bool", []) => Type::Bool,
            ("nil", []) => Type::Nil,
            ("str", []) => Type::Str,
            ("String", []) => Type::String,
            ("Ptr", []) => Type::Ptr,
            ("Bytes", []) => Type::Bytes,
            ("Vector", [item]) => {
                let item = self.resolve_in(item, span, params)?;
                Type::Vector(Box::new(item))
            }
            ("Vector", _) => Type::Vector(one(args)?),
            ("Dict", [key, value]) => {
                let key = self.resolve_in(key, span, params)?;
                self.check_dictionary_key(&key, span)?;
                let value = self.resolve_in(value, span, params)?;
                Type::Dict(Box::new(key), Box::new(value))
            }
            ("Dict", _) => {
                return Err(Diagnostic::error(
                    Code::UnknownType,
                    "`Dict` needs a key and value type",
                )
                .at(span)
                .help("write Dict<str i32>"));
            }
            ("Option", [item]) => {
                let item = self.resolve_in(item, span, params)?;
                Type::Option(Box::new(item))
            }
            ("Option", _) => Type::Option(one(args)?),
            ("Dread", _) => Type::Dread(one(args)?),
            ("Chan", _) => {
                let item = one(args)?;
                // what a borrow points into may be gone when it is taken
                if item.holds_borrow() {
                    self.leave_to_rustc(
                        Diagnostic::error(Code::BadBorrow, "a channel cannot carry a borrow")
                            .at(span)
                            .label(format!("a `{item}` holds one"))
                            .help("send the value itself, or a copy of it with clone"),
                    )?;
                }
                Type::Chan(item)
            }
            ("Items", _) => Type::Items(one(args)?),
            ("Tuple", []) => Type::Nil,
            ("Tuple", items) => Type::Tuple(
                items
                    .iter()
                    .map(|item| self.resolve_in(item, span, params))
                    .collect::<Result<_, _>>()?,
            ),
            ("Array", [item, TypeText::Number(len)]) => {
                let item = self.resolve_in(item, span, params)?;
                Type::Array(Box::new(item), *len)
            }
            ("Array", _) => {
                return Err(Diagnostic::error(
                    Code::UnknownType,
                    "`Array` takes a type and a length",
                )
                .at(span)
                .help("write it as Array<f64 3>"));
            }
            ("Result", [ok, err]) => {
                let ok = self.resolve_in(ok, span, params)?;
                let err = self.resolve_in(err, span, params)?;
                Type::Result(Box::new(ok), Box::new(err))
            }
            ("Result", _) => {
                return Err(
                    Diagnostic::error(Code::UnknownType, "`Result` takes two types")
                        .at(span)
                        .help("write it as Result<i64 str>"),
                );
            }
            (name, args) => {
                let key = self.qualify(name).map_err(|a| a.at(span))?;
                self.check_signature_name(name, &key, span)?;
                // a type being defined now, or one this form made, comes
                // before one of the same name made earlier
                let made = self.in_progress(name, &key);
                let struct_def = match &made {
                    Some(NewType::Struct(def)) => Some(def.clone()),
                    Some(_) => None,
                    None => self.structs.get(&key).cloned(),
                };
                let variant_def = match &made {
                    Some(NewType::Variant(def)) => Some(def.clone()),
                    Some(_) => None,
                    None => self.variants.get(&key).cloned(),
                };
                let enum_def = match &made {
                    Some(NewType::Enum(def)) => Some(def.clone()),
                    Some(_) => None,
                    None => self.enums.get(&key).cloned(),
                };
                let alias = match &made {
                    Some(NewType::Alias(ty, _)) => Some(ty.clone()),
                    Some(_) => None,
                    None => self.aliases.get(&key).map(|(ty, _)| ty.clone()),
                };
                let handle_def = match &made {
                    Some(NewType::Handle(def)) => Some(def.clone()),
                    Some(_) => None,
                    None => self.handles.get(&key).cloned(),
                };
                let sources_only = args.iter().all(|a| {
                    matches!(a, TypeText::Name(s, inner) if s.starts_with('^') && inner.is_empty())
                });
                if let Some(def) = &struct_def {
                    if def.generic.params.is_empty() && sources_only {
                        // the source names written here stand for the
                        // struct's own, so `Token<^a>` borrows what `^a`
                        // names in this contract
                        let written: Vec<String> = args
                            .iter()
                            .filter_map(|arg| match arg {
                                TypeText::Name(source, _) => {
                                    source.strip_prefix('^').map(str::to_string)
                                }
                                _ => None,
                            })
                            .collect();
                        match written.len() == def.sources.len() && written != def.sources {
                            true => Type::Struct(Rc::new(StructDef {
                                name: def.name.clone(),
                                kind: def.kind,
                                id: def.id,
                                fields: def.fields.clone(),
                                copy: def.copy,
                                equal: def.equal,
                                hash: def.hash,
                                comp: def.comp,
                                sources: written,
                                generic: def.generic.clone(),
                                holds: Cell::new(def.holds.get()),
                            })),
                            false => Type::Struct(def.clone()),
                        }
                    } else {
                        // a generic struct that holds a borrow says its
                        // source names first, then its types, as
                        // `View<^a T>`: Rust's `View<'a, T>`
                        let source = |arg: &TypeText| match arg {
                            TypeText::Name(source, inner) if inner.is_empty() => {
                                source.strip_prefix('^').map(str::to_string)
                            }
                            _ => None,
                        };
                        let written: Vec<String> = args.iter().filter_map(source).collect();
                        let types: Vec<TypeText> = args
                            .iter()
                            .filter(|arg| source(arg).is_none())
                            .cloned()
                            .collect();
                        let types =
                            self.type_args(name, &def.generic.params, &types, span, params)?;
                        let made = self.instance_struct(def, types);
                        match written.len() == def.sources.len() {
                            true => made.with_sources(&def.sources, &written),
                            false => made,
                        }
                    }
                } else if let Some(def) = &variant_def {
                    // as a struct: the source names written here stand
                    // for the variant's own, and come before its types
                    let source = |arg: &TypeText| match arg {
                        TypeText::Name(source, inner) if inner.is_empty() => {
                            source.strip_prefix('^').map(str::to_string)
                        }
                        _ => None,
                    };
                    let written: Vec<String> = args.iter().filter_map(source).collect();
                    let types: Vec<TypeText> = args
                        .iter()
                        .filter(|arg| source(arg).is_none())
                        .cloned()
                        .collect();
                    let made = if def.generic.params.is_empty() && types.is_empty() {
                        Type::Variant(def.clone())
                    } else {
                        let types =
                            self.type_args(name, &def.generic.params, &types, span, params)?;
                        self.instance_variant(def, types)
                    };
                    match written.len() == def.sources.len() && written != def.sources {
                        true => made.with_sources(&def.sources, &written),
                        false => made,
                    }
                } else if let Some(def) = enum_def.filter(|_| args.is_empty()) {
                    Type::Enum(def)
                } else if let Some(ty) = alias.clone().filter(|_| args.is_empty()) {
                    ty
                } else if let Some(ty) = alias.filter(|_| sources_only) {
                    // an alias of a type that borrows is written with its
                    // source names, as `Run<^x>` for an alias `Run<^a>` of
                    // `(fn ^a [] i64)`
                    let own = ty.sources_once();
                    let written: Vec<String> = args
                        .iter()
                        .filter_map(|arg| match arg {
                            TypeText::Name(source, _) => {
                                source.strip_prefix('^').map(str::to_string)
                            }
                            _ => None,
                        })
                        .collect();
                    if written.len() != own.len() {
                        return Err(Diagnostic::error(
                            Code::UnknownType,
                            format!("`{name}` takes {}", plural_sources(own.len())),
                        )
                        .at(span)
                        .help(format!(
                            "write {name}<{}>",
                            own.iter()
                                .map(|s| format!("^{s}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )));
                    }
                    ty.with_sources(&own, &written)
                } else if let Some(def) = handle_def.filter(|_| args.is_empty()) {
                    Type::Handle(def)
                } else {
                    // a type whose contract comes later in the file is
                    // checked here, where it is first named
                    if self.check_later(name)? {
                        return self.resolve_in(text, span, params);
                    }
                    self.unknown.replace(Some(name.to_string()));
                    return Err(unknown(name));
                }
            }
        })
    }
}
