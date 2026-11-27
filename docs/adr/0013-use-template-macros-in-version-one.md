# Use template macros in version one

Aba macros in version one expand source forms using templates before the compiler checks the expanded code. This lets the standard library and other libraries define forms such as `when` using the small core language. A later version can revisit whether macros should execute code to generate expansions during compilation.

Names that a template introduces and binds belong to that expansion. This lets a macro use a temporary name without changing what a caller's code refers to.
