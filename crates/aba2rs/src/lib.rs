//! Aba to Rust: the type checker's resolved tree goes in, and one Rust
//! source file comes out, with where each piece came from in the Aba source.
//! rustc checks and builds it: Aba has no borrow checker of its own.

mod body;
mod builtins;
mod c_export_text;
mod c_exports;
mod calls;
mod code;
mod crates;
mod declarations;
mod emitter;
mod externs;
mod json;
mod kept;
mod names;
mod patterns;
mod printer;
mod program;
mod report;
mod runtime;
mod rustc;
mod shape;
mod tree;

pub use crates::Dependency;
pub use emitter::Renamed;
pub use program::{CLinked, CrateLinked, Emitted, Placed, Program, Run};
pub use report::{diagnostic, is_about_borrows};
pub use rustc::{BuildOptions, Built, Make, Refusal, Rustc};
