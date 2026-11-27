//! The part of every compiled program that Aba brings.

/// The Rust source of the runtime: one module, `rt`.
pub const SOURCE: &str = concat!(
    "mod aba_lockfile {\n",
    include_str!("../runtime/lock.rs"),
    "}\n",
    include_str!("../runtime/rt.rs"),
);

/// What follows the module when the runtime is a crate of its own, so a
/// program names `rt::show` as it does when the module is written into it.
const AS_A_CRATE: &str = "\npub use self::rt::*;\n";

/// The runtime as a crate of its own, which rustc builds once and every
/// program is linked with.
pub fn crate_source() -> String {
    format!("{SOURCE}{AS_A_CRATE}")
}

/// A name for this version of the runtime: a program built with another
/// is built again.
pub fn version() -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    SOURCE.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
