//! Aba's core: the language alone. Source text goes in; an AST or errors
//! come out. It also defines the types and the resolved tree. Nothing here
//! runs a program or reads a file.

// Diagnostics are large but only built when something is wrong, so returning
// them by value costs nothing on the normal path
#![allow(clippy::result_large_err)]

pub mod cfg;
pub mod errors;
pub mod lower;
pub mod macros;
pub mod reader;
pub mod trees;
pub mod types;
