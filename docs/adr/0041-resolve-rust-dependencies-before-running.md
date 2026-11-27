# Resolve Rust dependencies before running

Aba resolves `depends-on` declarations before running the script. The settings must be known at build time so the compiler and `aba deps` can resolve Rust dependencies without executing script code.
