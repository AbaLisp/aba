# Aba

Aba is a small typed Lisp that compiles to Rust.

## Language

**Runtime record**

A message from a compiled Aba program that tells the driver about output,
a value, a form starting, or a panic.

**Legacy C interop**

Aba's original C interoperability feature, available in V1 for compatibility
with existing scripts.

**AbaResult**

The C result code returned by a fallible Aba export.

**Annotation**

A named entry attached to one written Aba declaration that specifies how
the declaration is processed.
_Avoid_ decorator.

**Annotation group**

The bracketed collection of **annotations** attached to the same declaration.

**Public declaration**

A declaration that other Aba modules can import.

**Foreign export**

An Aba declaration exposed to a supported foreign language.
