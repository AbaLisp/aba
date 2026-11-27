//! The checker: every form is checked against the contracts and bindings so
//! far, before it runs, and turned into a resolved tree. A form that fails here
//! never runs.

// Diagnostics are large but only built when something is wrong, so returning
// them by value costs nothing on the normal path
#![allow(clippy::result_large_err)]

mod ahead;
mod builtins;
mod checker;
mod contracts;
mod drops;
mod expr;
mod externs;
mod generics;
mod modules;
mod names;
mod plan;
mod refs;
mod resolve;
mod scope;
mod traits;

pub use builtins::{BUILTINS, COMMANDS, FORMS};
pub use checker::{Checker, ContractInfo, GlobalInfo, SlotWidth};
pub use plan::{Checked, Instances, NewType, Plan};
pub use traits::{GenericImpl, ImplPlan};
