//! Module-scoped aliases for built-in annotations.

use std::collections::HashMap;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::lower::{annotation_name, apply_annotations, builtin_annotation, lower};
use aba_core::macros::{Expansion, Macro, Macros};
use aba_core::trees::ast::{ContractKind, Expr, ExprKind};
use aba_core::trees::form::{Form, FormKind};
use type_checker::Checker;

const TARGETS: &[&str] = &[
    "contract",
    "function-contract",
    "value-contract",
    "type-contract",
    "struct-contract",
    "variant-contract",
    "enum-contract",
    "alias-contract",
    "handle-contract",
    "trait",
    "def",
    "annotation-definition",
];

fn bad(span: Span, headline: impl Into<String>) -> Diagnostic {
    Diagnostic::error(Code::BadForm, headline).at(span)
}

#[derive(Clone)]
struct Annotation {
    template: Macro,
    targets: Vec<String>,
    public: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Annotations {
    definitions: HashMap<String, Annotation>,
}

fn is_definition(form: &Form) -> bool {
    matches!(&form.kind, FormKind::List(items)
        if matches!(items.first().map(|head| &head.kind), Some(FormKind::Symbol(name)) if name == "defannotation"))
}

pub(crate) fn definition(form: &Form) -> Option<(&Form, &[Form])> {
    match &form.kind {
        FormKind::Annotated(entries, inner) if is_definition(inner) => Some((inner, entries)),
        _ if is_definition(form) => Some((form, &[])),
        _ => None,
    }
}

fn target_kinds(expr: &Expr) -> &'static [&'static str] {
    match &expr.kind {
        ExprKind::Contract(contract) => match contract.kind {
            ContractKind::Function(..) | ContractKind::CHeaderFunction => {
                &["contract", "function-contract"]
            }
            ContractKind::Value(_) => &["contract", "value-contract"],
            ContractKind::Struct(_) => &["contract", "type-contract", "struct-contract"],
            ContractKind::Variant(_) => &["contract", "type-contract", "variant-contract"],
            ContractKind::Enum(_) => &["contract", "type-contract", "enum-contract"],
            ContractKind::Alias(_) | ContractKind::CHeaderAlias(_) => {
                &["contract", "type-contract", "alias-contract"]
            }
            ContractKind::Handle | ContractKind::CHeaderHandle => {
                &["contract", "type-contract", "handle-contract"]
            }
            ContractKind::RustType | ContractKind::CHeaderType => &["contract", "type-contract"],
        },
        ExprKind::Trait(_) => &["trait"],
        ExprKind::Def { mutable: false, .. } => &["def"],
        _ => &[],
    }
}

pub(crate) struct Expanded {
    pub(crate) form: Form,
    lowered_target: Option<Expr>,
}

impl Expanded {
    pub(crate) fn lower(self) -> Result<Expr, Diagnostic> {
        match (self.lowered_target, &self.form.kind) {
            (Some(target), FormKind::Annotated(entries, _)) => apply_annotations(target, entries),
            _ => lower(&self.form),
        }
    }
}

impl Annotations {
    pub(crate) fn define(
        &mut self,
        checker: &Checker,
        form: &Form,
        entries: &[Form],
    ) -> Result<String, Diagnostic> {
        let mut public = false;
        for entry in entries {
            if !matches!(&entry.kind, FormKind::Symbol(name) if name == "public") {
                return Err(bad(
                    entry.span,
                    "only @public goes on a custom annotation definition",
                ));
            }
            if public {
                return Err(bad(entry.span, "duplicate public annotation"));
            }
            public = true;
        }
        let (name, template, targets) = Macros::read_annotation(form)?;
        let key = checker
            .module()
            .map_or_else(|| name.clone(), |module| format!("{module}/{name}"));
        if builtin_annotation(&name) || self.definitions.contains_key(&key) {
            return Err(Diagnostic::error(
                Code::AlreadyDefined,
                format!("annotation `{name}` is already defined"),
            )
            .at(form.span));
        }
        let targets = targets
            .iter()
            .map(|target| match &target.kind {
                FormKind::Symbol(name) if TARGETS.contains(&name.as_str()) => Ok(name.clone()),
                _ => Err(bad(target.span, "unknown annotation target kind")
                    .help(format!("choose from {}", TARGETS.join(", ")))),
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.definitions.insert(
            key,
            Annotation {
                template,
                targets,
                public,
            },
        );
        Ok(name)
    }

    pub(crate) fn forget_module(&mut self, module: &str) {
        self.definitions
            .retain(|key, _| key.rsplit_once('/').map(|(owner, _)| owner) != Some(module));
    }

    pub(crate) fn expand(
        &self,
        form: Form,
        checker: &Checker,
        sites: &mut Vec<Expansion>,
    ) -> Result<Expanded, Diagnostic> {
        let FormKind::Annotated(mut entries, mut target) = form.kind else {
            return Ok(Expanded {
                form,
                lowered_target: None,
            });
        };
        while let FormKind::Annotated(inner_entries, inner_target) = target.kind {
            entries.extend(inner_entries);
            target = inner_target;
        }
        let known = |key: &str| self.definitions.contains_key(key);
        let public = |key: &str| self.definitions.get(key).is_some_and(|found| found.public);
        let mut expanded = Vec::with_capacity(entries.len());
        let mut kinds = None;
        let mut lowered_target = None;
        for entry in entries {
            let Some(name) = annotation_name(&entry) else {
                return Err(bad(entry.span, "an annotation needs a name"));
            };
            if builtin_annotation(name) {
                expanded.push(entry);
                continue;
            }
            let key = checker
                .resolve_annotation(name, &known, &public)
                .map_err(|ambiguous| ambiguous.at(entry.span))?;
            let Some(key) = key else {
                let headline = if checker
                    .resolve_name(name, &known)
                    .ok()
                    .flatten()
                    .is_some_and(|key| !public(&key))
                {
                    format!("annotation `{name}` is private")
                } else {
                    format!("unknown annotation `{name}`")
                };
                return Err(bad(entry.span, headline));
            };
            let found = &self.definitions[&key];
            let kinds = match kinds {
                Some(kinds) => kinds,
                None => {
                    let allowed: &'static [&'static str] = if is_definition(&target) {
                        &["annotation-definition"]
                    } else {
                        let expr = lower(&target)?;
                        let allowed = target_kinds(&expr);
                        lowered_target = Some(expr);
                        allowed
                    };
                    kinds = Some(allowed);
                    allowed
                }
            };
            if !found
                .targets
                .iter()
                .any(|allowed| kinds.contains(&allowed.as_str()))
            {
                return Err(bad(
                    entry.span,
                    format!("annotation `{name}` expects {}", found.targets.join(" or ")),
                ));
            }
            let args = match &entry.kind {
                FormKind::List(items) => &items[1..],
                _ => &[],
            };
            for produced in
                Macros::annotation_entries(name, &found.template, args, entry.span, sites)?
            {
                if !annotation_name(&produced).is_some_and(builtin_annotation) {
                    return Err(bad(
                        produced.span,
                        "an annotation template can produce only built-in annotation entries",
                    ));
                }
                expanded.push(produced);
            }
        }
        Ok(Expanded {
            form: Form {
                kind: FormKind::Annotated(expanded, target),
                span: form.span,
            },
            lowered_target,
        })
    }
}
