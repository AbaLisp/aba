# Keep Rust values between calls

The first version of Aba lets scripts and libraries keep values returned by Rust and pass them to later Rust calls. For example, a script can compile a regular expression through a Rust crate and reuse the returned value for several matches. This supports stateful Rust libraries without adding a built-in Aba type for each Rust type.

An Aba contract can name an existing Rust type and use that name in parameter and return types. The name refers to the original Rust type, so values can pass back to the Rust functions that accept them.
