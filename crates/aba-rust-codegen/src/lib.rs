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
mod names;
mod patterns;
mod printer;
mod program;
mod report;
mod runtime;
mod shape;
mod tree;

pub use crates::{CRATE_LINE, Dependency, alias as dependency_alias};
pub use emitter::Renamed;
pub use externs::{LINK_FOLDER, LINK_LIBRARY};
pub use program::{CLinked, CrateLinked, Emitted, Placed, Program, Run};
pub use report::{Pointed, Refusal, diagnostic, is_about_borrows};
pub use runtime::{crate_source as runtime_source, version as runtime_version};
