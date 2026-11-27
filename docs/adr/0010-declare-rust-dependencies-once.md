# Declare Rust dependencies once

Declare each Rust dependency once in the Aba source file with a local name and named settings for the crate and version. Extern declarations refer to that local name, so a standalone script can keep its dependency settings in one place within the same file.

```lisp
(depends-on rx {:crate "regex" :version "1"})

@(extern "Rust" rx "Regex")
(contract Regex (rust-type))
```

The dependency declaration shows the chosen form. The Rust type declaration illustrates how an extern can refer to the dependency.
