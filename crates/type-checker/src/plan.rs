//! What a checked top-level form does when it runs.

use std::collections::BTreeSet;
use std::rc::Rc;

use aba_core::errors::span::Span;
use aba_core::trees::ast::FnExpr;
use aba_core::trees::resolved::{Bound, FnNode, Hook, Node, Root, Slot};
use aba_core::types::{CType, EnumDef, HandleDef, StructDef, TraitDef, Type, VariantDef};

use crate::checker::{ContractInfo, GlobalInfo};
use crate::traits::{GenericImpl, ImplPlan};

/// A type a contract defines.
#[derive(Debug, Clone)]
pub enum NewType {
    Struct(Rc<StructDef>),
    Enum(Rc<EnumDef>),
    Variant(Rc<VariantDef>),
    Handle(Rc<HandleDef>),
    Alias(Type, Option<CType>),
}

impl Checked {
    /// The form's own node, for a pass that runs after this one.
    pub fn root(&self) -> Option<Root<'_>> {
        match &self.plan {
            Plan::Define {
                name,
                at,
                node,
                locals,
                ..
            } => Some(Root {
                node,
                locals,
                defines: Some((name, *at)),
            }),
            Plan::Value { node, locals, .. } => Some(Root {
                node,
                locals,
                defines: None,
            }),
            _ => None,
        }
    }

    /// The function bodies checked with the form that are not inside its
    /// node: an impl's functions, and the copies made of generic ones.
    pub fn functions(&self) -> Vec<&FnNode> {
        let methods = match &self.plan {
            Plan::Impl(plan) => plan.methods.as_slice(),
            _ => &[],
        };
        let methods = methods.iter().map(|(_, _, function)| function.as_ref());
        let open = match &self.plan {
            Plan::Generic { checked, .. } => Some(checked.as_ref()),
            _ => None,
        };
        let copies = self.instances.iter().map(|(_, function)| function.as_ref());
        methods.chain(open).chain(copies).collect()
    }
}

/// The copies of generic functions a check made, each with its slot.
pub type Instances = Vec<(Slot, Rc<FnNode>)>;

/// What a checked top-level form does when it runs.
#[derive(Debug)]
pub enum Plan {
    Contract(String, ContractInfo, Option<NewType>),
    /// A trait, its displayable contract, and its default bodies.
    Trait(Rc<TraitDef>, String, Vec<(String, Rc<FnExpr>, Span)>),
    Impl(ImplPlan),
    GenericImpl(GenericImpl),
    Define {
        name: String,
        /// Where the name is written.
        at: Span,
        info: GlobalInfo,
        node: Node,
        frame: u32,
        /// The names the form binds besides the one it defines.
        locals: Vec<Bound>,
    },
    /// A generic function: each set of types it is called with gets its own copy.
    Generic {
        name: String,
        function: Rc<FnExpr>,
        span: Span,
        /// Its body as checked once, with its parameters left open.
        checked: Rc<FnNode>,
    },
    Value {
        ty: Type,
        node: Node,
        frame: u32,
        locals: Vec<Bound>,
        /// How batch evaluation displays the result.
        repr: Rc<Hook>,
        /// The top-level names it uses, which a dread it makes may still
        /// use after it ends.
        uses: BTreeSet<String>,
    },
}

/// A checked form: its plan, and the copies of generic functions it needs.
#[derive(Debug)]
pub struct Checked {
    pub plan: Plan,
    pub instances: Instances,
    /// The type contracts from later in the file that this form named,
    /// by name: each was checked with it, and is to run before it.
    pub early: Vec<(String, Plan)>,
}
