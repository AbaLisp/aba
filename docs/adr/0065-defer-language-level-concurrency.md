# Defer language-level concurrency

Version one keeps language-level threads, channels, and `select` out of the core. Scripts can use suitable Rust libraries through the ordinary Rust interop boundary.
