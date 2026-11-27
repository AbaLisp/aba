//! Returning a borrow: there is no `ref` form, so a function whose contract
//! says `Ref<T>` gives back part of a parameter. This checks that it does,
//! and builds the node that makes the borrow.

use crate::checker::{Checker, mismatch, written};
use crate::names::Found;
use crate::scope::{Scope, Use};
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Expr, ExprKind, FnExpr};
use aba_core::trees::resolved::{Node, NodeKind, Place, RefStep};
use aba_core::types::{Mode, Param, Type};

pub(super) fn bad_borrow(span: Span, headline: &str, label: &str, help: &str) -> Diagnostic {
    Diagnostic::error(Code::BadBorrow, headline.to_string())
        .at(span)
        .label(label.to_string())
        .help(help.to_string())
}

impl Checker {
    /// The body of a function whose contract returns a `Ref`: its last form
    /// must be a parameter, a field of one, or an item of one.
    pub(super) fn check_ref_body(
        &self,
        function: &FnExpr,
        params: &[Param],
        ret: &Type,
        scope: &mut Scope,
    ) -> Result<Node, Diagnostic> {
        let (last, rest) = function.body.split_last().expect("a fn has a body");
        let mut nodes = Vec::with_capacity(function.body.len());
        for form in rest {
            nodes.push(self.check(form, scope, None, Use::Read)?.1);
        }
        nodes.push(self.ref_result(last, params, ret, scope)?);
        Ok(NodeKind::Do(nodes).of(ret.clone()))
    }

    /// `expr` given back as the `Ref` result `ret`: it must point into the right
    /// parameter. Gives the node that makes the borrow, or reads a read-only one.
    pub(super) fn ref_result(
        &self,
        expr: &Expr,
        params: &[Param],
        ret: &Type,
        scope: &mut Scope,
    ) -> Result<Node, Diagnostic> {
        let Type::Ref { mutable, inner, .. } = ret else {
            unreachable!("ref_result is only called for a Ref result");
        };
        // a read-only borrow may be any form that gives one: the borrow checker
        // follows what it points into, and refuses one not the caller's to keep
        let mut probe = scope.clone();
        let simple = self.borrow_place(expr, params.len(), &mut probe);
        // a result that is only a value written out borrows nothing: the
        // contract would then give the value itself
        let written = matches!(
            expr.kind,
            ExprKind::Int(_) | ExprKind::UInt(_) | ExprKind::Float(_) | ExprKind::Str(_)
        );
        // a borrow the parameter holds, as a field that is a `Ref`, is
        // given as it is: it points where it did, not into the parameter
        let held = matches!(&simple, Ok((_, Type::Ref { .. }, _, _)));
        // and so is a parameter that is itself a borrow, taken with own:
        // the function owns the borrow, not what it points at
        let own_borrow = |root: &usize| {
            let param = &params[*root];
            param.mode == Mode::Own && matches!(param.ty, Type::Ref { mutable: false, .. })
        };
        let held = held || matches!(&simple, Ok((root, ..)) if own_borrow(root));
        // a value written out is no part of a parameter; Rust gives a
        // borrow of a constant as `&5`, and rustc judges it
        if written && !*mutable {
            self.leave_to_rustc(bad_borrow(
                expr.span,
                "a borrow must point into a parameter",
                "this is a value written out, not part of a parameter",
                "give back the value itself: the contract's result without Ref",
            ))?;
            let (_, node) = self.check(expr, scope, Some(ret), Use::Read)?;
            return Ok(node);
        }
        if let (false, true) = (*mutable, simple.is_err() || held) {
            let (_, node) = self.check(expr, scope, Some(ret), Use::Read)?;
            return Ok(node);
        }
        // a changeable borrow that a call or a branch gives is moved out
        if let (true, Err(_)) = (*mutable, &simple) {
            let (_, node) = self.check(expr, scope, Some(ret), Use::Move)?;
            return Ok(node);
        }
        let (root, ty, read, steps) = self.borrow_place(expr, params.len(), scope)?;
        if !ty.fits(inner) {
            return Err(mismatch(
                expr.span,
                "this borrows the wrong type",
                inner,
                &ty,
            ));
        }
        // A borrow of a parameter the function has its own copy of, or
        // took with own, or of another parameter than the contract names,
        // is rustc's to refuse, as it refuses Rust's
        // `fn px(p: Point) -> &i64 { &p.x }`.
        let param = &params[root];
        if *mutable && param.mode != Mode::Mut {
            self.leave_to_rustc(bad_borrow(
                expr.span,
                "a `Ref<mut>` must point into a `mut` parameter",
                "this parameter is only read",
                "mark the parameter mut in the contract",
            ))?;
        }
        Ok(if *mutable {
            NodeKind::MakeRef {
                root: root as u32,
                steps,
                span: expr.span,
            }
            .of(ret.clone())
        } else {
            read
        })
    }

    /// Where `expr` points: which parameter, the type there, the node that
    /// reads it, and the steps a changeable borrow follows.
    fn borrow_place(
        &self,
        expr: &Expr,
        param_count: usize,
        scope: &mut Scope,
    ) -> Result<(usize, Type, Node, Vec<RefStep>), Diagnostic> {
        let nowhere = || {
            bad_borrow(
                expr.span,
                "a borrow must point into a parameter",
                "this is not part of a parameter",
                "return a parameter, (get param :field) or (get param i)",
            )
        };
        match &expr.kind {
            ExprKind::Name(name) => match self.find(name, scope) {
                Found::Local {
                    index, slot, ty, ..
                } if index < param_count => {
                    // a `Ref<mut>` parameter is read through its borrow;
                    // the name read keeps where it was written, for rustc's
                    // word on it
                    let local = NodeKind::Use {
                        place: Place::Local(slot),
                        named: written(name, expr.span),
                        gives: false,
                        takes: false,
                    }
                    .of(ty.clone());
                    let read = match &ty {
                        Type::Ref { mutable: true, .. } => {
                            NodeKind::Deref(Box::new(local), expr.span).of(ty.read().clone())
                        }
                        _ => local,
                    };
                    Ok((index, ty.read().clone(), read, Vec::new()))
                }
                _ => Err(nowhere()),
            },
            // the built-in `get`, not a name of the function's own
            ExprKind::Call(head, args)
                if matches!(&head.kind, ExprKind::Name(n) if n == "get")
                    && args.len() == 2
                    && matches!(self.find("get", scope), Found::Builtin) =>
            {
                let (root, ty, read, mut steps) =
                    self.borrow_place(&args[0], param_count, scope)?;
                match (&ty, &args[1].kind) {
                    (Type::Struct(def), ExprKind::Keyword(field)) => {
                        let Some((index, field_ty)) = self.field_of(def, field) else {
                            return Err(self.unknown_field(def, field, args[1].span));
                        };
                        steps.push(RefStep::Field(index as u32));
                        let field = NodeKind::Field(Box::new(read), index as u32);
                        Ok((root, field_ty.clone(), field.of(field_ty.clone()), steps))
                    }
                    _ => {
                        let Some(item) = ty.item().cloned() else {
                            return Err(nowhere());
                        };
                        let (_, index) =
                            self.check(&args[1], scope, Some(&Type::Usize), Use::Read)?;
                        steps.push(RefStep::Index(index.clone()));
                        let at = NodeKind::Item(Box::new(read), Box::new(index), expr.span);
                        Ok((root, item.clone(), at.of(item), steps))
                    }
                }
            }
            _ => Err(nowhere()),
        }
    }
}
