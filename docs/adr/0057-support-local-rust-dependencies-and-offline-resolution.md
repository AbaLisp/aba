# Support local Rust dependencies and offline resolution

`depends-on` supports registry crates and local Rust crates. Local crate paths are relative to the declaring source file. Aba can request offline resolution so Cargo uses cached dependencies and reports when the cache cannot satisfy a requirement.
