# Import named C types and functions

V1 keeps legacy C interop for existing scripts while the replacement is designed. The replacement must let an Aba script name types and call functions from an existing C library without requiring the script author to write a C or Rust adapter or duplicate the library's struct definitions. This keeps the import experience close to Aba's Rust interop and leaves library-specific binding work reusable across scripts.

A binding file declares each C dependency once with `depends-on`, naming the library and its public headers. Each extern contract must reference that dependency and name the C declaration it binds.

When an imported C function's types can be mapped from the header, Aba reads its parameter and result types from the declaration. The binding author supplies additional rules that the header cannot express, such as ownership.

Each named foreign type in that signature must have an explicit type import in scope. For example, Raylib's circle collision function requires an import of Raylib's `Vector2`. If the type import is missing, report the missing C type at the function contract.

## Example

This example sketches the syntax for importing a type and a function whose
signature uses that type.

```lisp
(depends-on raylib {:c-library "raylib" :header "raylib.h"})

@(extern "C" raylib "Vector2")
(contract Vector2 (c-type))

@(extern "C" raylib "CheckCollisionCircles")
(contract circles-overlap? (c-function))
```

If the `Vector2` import is omitted, Aba reports the error at the
`circles-overlap?` contract:

> `circles-overlap?` uses Raylib's `Vector2`, which isn't imported. Add an extern type contract for `Vector2`.
