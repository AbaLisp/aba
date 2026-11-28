//! Prepares a top-level form for checking without committing declarations.

use aba_core::errors::{codes::Code, diagnostic::Diagnostic, span::Span};
use aba_core::lower::{Command, command};
use aba_core::macros;
use aba_core::trees::ast::{ContractKind, Expr, ExprKind};
use aba_core::trees::form::{Form, FormKind};

use crate::annotations::{self, Annotations};
use crate::toolchain::c::{Header, RecordId};

use super::{Compiler, contract_file_error};

// Expressions are the common case. Keep them inline so ordinary forms need no extra allocation.
#[allow(clippy::large_enum_variant)]
pub(super) enum Prepared {
    AnnotationDefinition(Form),
    Command(Command, Span),
    Expression {
        expr: Expr,
        c_type: Option<(Header, RecordId)>,
    },
    Ignored,
}

impl Compiler {
    /// Lookahead checks only type declarations and never probes unresolved C headers.
    /// A preparation failure is relevant to lookahead if the expanded form names the
    /// contract it was looking for.
    pub(super) fn prepare_form(
        &self,
        form: &Form,
        annotations: &Annotations,
        sites: &mut Vec<macros::Expansion>,
        wanted: Option<&str>,
    ) -> Result<Prepared, (Diagnostic, bool)> {
        let resolve = &|name: &str| self.macro_key(name);
        let form = if self.mode.uses_script_rules() {
            self.macros.expand_with_sites(form, resolve, sites)
        } else {
            self.macros.expand(form, resolve)
        }
        .map_err(|error| (error, false))?;
        let requested = wanted.is_some_and(|name| written_contract_name(&form) == Some(name));
        let result = (|| {
            let expanded = annotations.expand(form, &self.checker, sites)?;
            if wanted.is_none() {
                if annotations::definition(&expanded.form).is_some() {
                    return Ok(Prepared::AnnotationDefinition(expanded.form));
                }
                if let Some(command) = command(&expanded.form)? {
                    return Ok(Prepared::Command(command, expanded.form.span));
                }
            }
            let mut expr = expanded.lower()?;
            if wanted.is_some()
                && matches!(&expr.kind, ExprKind::Contract(contract)
                    if matches!(contract.kind, ContractKind::CHeaderType | ContractKind::CHeaderFunction))
            {
                return Ok(Prepared::Ignored);
            }
            let c_type = self.resolve_extern_dependency(&mut expr)?;
            if wanted.is_some()
                && !matches!(&expr.kind, ExprKind::Contract(contract)
                    if matches!(contract.kind, ContractKind::Struct(_) | ContractKind::Variant(_)
                        | ContractKind::Enum(_) | ContractKind::Alias(_) | ContractKind::Handle
                        | ContractKind::RustType))
            {
                return Ok(Prepared::Ignored);
            }
            self.check_contract_placement(&expr)?;
            Ok(Prepared::Expression { expr, c_type })
        })();
        result.map_err(|error| (error, requested))
    }

    fn check_contract_placement(&self, expr: &Expr) -> Result<(), Diagnostic> {
        if self.modules.in_contract_file()
            && !matches!(
                expr.kind,
                ExprKind::Contract(_) | ExprKind::Trait(_) | ExprKind::Import(_)
            )
        {
            return Err(contract_file_error(expr.span));
        }
        let annotation = match &expr.kind {
            ExprKind::Contract(contract) => contract.public.or(contract.c_export),
            ExprKind::Trait(trait_expr) => trait_expr.public,
            _ => None,
        };
        if annotation.is_some() && self.modules.in_paired_implementation() {
            return Err(Diagnostic::error(
                Code::BadForm,
                "public and foreign-exported declarations belong in the module's contract file",
            )
            .at(expr.span.with_annotation(annotation)));
        }
        Ok(())
    }
}

fn written_contract_name(mut form: &Form) -> Option<&str> {
    while let FormKind::Annotated(_, target) = &form.kind {
        form = target;
    }
    let FormKind::List(items) = &form.kind else {
        return None;
    };
    let [head, name, ..] = items.as_slice() else {
        return None;
    };
    match (&head.kind, &name.kind) {
        (FormKind::Symbol(head), FormKind::Symbol(name)) if head == "contract" => {
            Some(name.split_once('<').map_or(name, |(name, _)| name))
        }
        _ => None,
    }
}
