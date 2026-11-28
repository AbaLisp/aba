# Use one prefix for annotations

Attach annotations to the following declaration with `@name`, `@(name args…)`, or a single `@[name (other args…)]` group. Built-in and custom annotations use the same syntax. A group gives each entry a clear boundary and lets the reader treat line breaks as whitespace.

Independent built-in entries can appear in either order. Diagnose repeated singleton annotations at the duplicate entry, including duplicates introduced by templates. A single `derive` entry can request `Copy`, `Equal`, `Hash`, and `Comp` on a struct or variant contract. Diagnose repeated trait names in that entry.

## Built-in annotations

| Annotation | Target and effect |
| --- | --- |
| `@public` | Makes a contract, trait, or custom annotation definition importable from another Aba module. |
| `@(export [c])` | Exposes an eligible declaration to the foreign destinations listed. |
| `@(extern …)` | Connects a contract to a foreign declaration. |
| `@unsafe` | Marks a function contract with caller safety obligations. Calls require an explicit `unsafe` form. |
| `@test` | Marks a no-argument, nongeneric function returning `nil` for discovery by `aba test`. |
| `@static` | Gives a top-level immutable definition storage that functions in the file can read. |
| `@lazy` | With `static`, defers initialization until the first read. Write `@[static lazy]`. |
| `@(derive Copy Equal)` | Requests supported traits on a struct or variant contract. `Copy` permits implicit copying, `Equal` compares for equality, `Hash` computes a hash, and `Comp` compares by order. |
