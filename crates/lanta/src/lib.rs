//! Lanta: the Aba driver. A session reads forms, has the type checker
//! check them, has aba2rs write them as Rust, has rustc build that, and
//! runs what rustc built.

// Diagnostics are large but only built when something is wrong, so returning
// them by value costs nothing on the normal path
#![allow(clippy::result_large_err)]

mod c_bindings;
mod c_headers;
pub mod dependencies;
pub mod output;
pub mod repl;
mod runtime_report;
pub mod session;
pub mod source;
pub mod stdlib;
