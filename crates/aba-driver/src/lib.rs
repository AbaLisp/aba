//! The Aba driver for source gathering, host builds, and program execution.

// Diagnostics are large but only built when something is wrong, so returning
// them by value costs nothing on the normal path
#![allow(clippy::result_large_err)]

mod annotations;
mod c_bindings;
pub mod compiler;
pub mod dependencies;
pub mod driver;
mod events;
pub mod execution;
pub mod file_build;
mod generated_build;
pub mod output;
pub mod session;
pub mod source;
pub mod stdlib;
pub mod toolchain;
mod work_folder;
