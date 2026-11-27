//! The trees code passes through, one file each: the reader's forms, the
//! AST lowering makes from them, and the resolved tree the checker makes
//! from that. Only definitions live here.

pub mod ast;
pub mod form;
pub mod resolved;
