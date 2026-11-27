# Keep driver operations outside the compiler

The compiler takes Aba source and produces diagnostics or generated Rust. The driver handles files, Cargo, Rust compiler invocations, and program execution. This gives the CLI and any future REPL the same compiler interface.
