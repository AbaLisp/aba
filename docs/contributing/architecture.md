# Architecture

The crates, each stage of turning text into a running program, and the
file it lives in. Aba has no borrow checker of its own: `aba2rs` writes
the program as Rust, and rustc checks and builds it.

## The pipeline

```text
text ──read──> forms ──expand──> forms ──lower──> AST ──check──> nodes ──write──> Rust ──rustc──> program ──run──> events
     reader.rs        macros.rs         lower.rs     type-checker     aba2rs            rustc.rs          session.rs
```

`session.rs` drives the pipeline. A form that fails a stage stops there.
An error rustc finds is mapped back to the Aba line that caused it, in
Aba's words, by `aba2rs/src/report.rs`.

## The crates

| Crate | What it is | Depends on |
|---|---|---|
| `crates/aba-core/` | The core: the language alone. Text goes in; an AST or errors come out. It also defines the types and every tree. It runs nothing and reads no file | nothing that runs |
| `crates/type-checker/` | The checker: an AST goes in; a resolved tree or errors come out. It checks types; rustc checks every borrow | `aba-core` |
| `crates/aba2rs/` | The resolved tree as one Rust source file, with where each piece came from; running rustc on it; rustc's errors in Aba's words; the runtime every program links | `aba-core`, `type-checker` |
| `crates/lanta/` | The driver: the session, the REPL and the `aba` command | `aba-core`, `type-checker`, `aba2rs` |

### aba-core

Paths are inside `crates/aba-core/`.

| File | Job |
|---|---|
| `src/errors/span.rs` | Where code came from: every source text a session has read, and byte ranges into them |
| `src/trees/form.rs` | Forms: what the reader makes and macros work on |
| `src/trees/ast.rs` | The AST: what lowering makes from a form, made of expressions |
| `src/trees/resolved.rs` | The resolved tree, made of nodes: what a checked form becomes and what `aba2rs` writes. Every name a slot number, every built-in a variant, every field an index. A node is its `kind` and the type of its value, `ty` |
| `src/reader.rs` | The reader: text to forms. Also `is_complete`, which tells the REPL when to stop reading lines |
| `src/macros.rs` | Macros: reading `defmacro`, and expanding each macro call into its template before lowering |
| `src/lower.rs` | Lowering: expanded forms to the AST. Also `command`, which reads a top-level form as a session command (`clear`, `doc`, `explain`) |
| `src/types.rs` | The types, how they are parsed from source, and how they print. Also `Types`: what each struct and variant holds, by the type's number |
| `src/errors/codes.rs` | Error codes and the explanations `(explain CODE)` prints |
| `src/errors/diagnostic.rs` | Errors and panics, rendered in Rust's layout, with or without colour |

### type-checker

Paths are inside `crates/type-checker/`.

| File | Job |
|---|---|
| `src/lib.rs` | The modules, and the names other crates use |
| `src/checker.rs` | `Checker`: what a session has defined, and checking each top-level form and definition. Also answers the session's questions: `doc`, and `clear` |
| `src/plan.rs` | `Plan` and `Checked`: what a checked top-level form does when it runs |
| `src/contracts.rs` | Checking a contract, and the struct, enum, variant or alias it defines |
| `src/resolve.rs` | The type a written type stands for |
| `src/scope.rs` | `Scope`: one function's names in reach while it is checked |
| `src/expr.rs` | Checking expressions and building their nodes: calls, `if`, `do`, loops, `match`, `fn`, structs, conversions |
| `src/builtins.rs` | The built-ins, forms and types, their docs, and how calls to built-ins are checked |
| `src/externs.rs` | Extern contracts: the C types a C function takes, and a crates.io function's path |
| `src/generics.rs` | Generics: type parameters and bounds, working them out at a call, and making the copy of a function or type for real types |
| `src/modules.rs` | Modules: a module's names are stored with its path in front, and `qualify` turns a written name into the stored one |
| `src/traits.rs` | `trait` and `impl`, the impl a trait call goes to, and the hooks `==`, `show` and the REPL use for a user's impl |
| `src/names.rs` | What a name refers to, which slot it lives in, and the help an unknown name gets |
| `src/refs.rs` | How a function returns a borrow: its `Ref<T>` result must be part of a parameter |

### aba2rs

Paths are inside `crates/aba2rs/`. The mapping of each Aba form to Rust is
written down in `aba-design.org`, under "Aba as Rust".

| File | Job |
|---|---|
| `src/program.rs` | A program: each checked form as an item, written out as Rust in order; a session's entry, replayed muted; generic bodies checked apart |
| `src/body.rs` | A function's body: each node as Rust, with the form a value is asked for (`Want`) pushed into each end of a form that chooses |
| `src/calls.rs` | Calls, closures and what a closure takes or borrows |
| `src/builtins.rs` | Each built-in as Rust or a runtime call |
| `src/patterns.rs` | `match` and `select` |
| `src/declarations.rs` | Structs, variants and enums, with how they show and the user's impls |
| `src/externs.rs` | C functions as `extern "C"` symbols, and C structs as `#[repr(C)]` twins |
| `src/crates.rs` | Functions of crates from crates.io, and cargo building them |
| `src/printer.rs` `src/shape.rs` `src/names.rs` `src/code.rs` | Types, borrows and names as Rust, and what a piece of code is |
| `src/rustc.rs` `src/kept.rs` | Running rustc, and keeping what it built, by its source, in `~/.cache/aba/built` |
| `src/report.rs` | rustc's errors at the Aba line, in Aba's words |
| `runtime/rt.rs` | The runtime every program links: showing values, numbers, collections, dreads and abaisms on threads, channels, C crossing, panics with their calls |

### lanta

Paths are inside `crates/lanta/`.

| File | Job |
|---|---|
| `src/session.rs` | The session: checks each form, gathers the program, has rustc build it and runs it, reading what it reports as events. A REPL entry is built with the entries before it |
| `src/stdlib/` | The library path, where `aba/` imports are found; no library is built in |
| `src/repl.rs` | The terminal: colouring, Tab completion, contract hints, history, and the read loop |
| `src/output.rs` | Standard output and standard error as `aba` writes them |
| `src/main.rs` | `aba` starts the REPL; `aba FILE`, `aba run`, `aba check`, `aba build`, `aba test`, `aba emit [--lib]` and `aba --eval` |

## Where a new feature goes

A feature goes in the highest row that can express it.

| A feature written as | Lives in | Rust to write |
|---|---|---|
| Macro | a library on the library path, or a module of its own | none |
| Aba function | a library on the library path | none |
| A crates.io crate's function | an `@(extern "Rust" "crate version" "path")` contract | none |
| Built-in | the checker, `Op`, `aba2rs/src/builtins.rs` and the runtime | check and write |
| Core form | lowering, the checker, the resolved tree, `aba2rs` | every stage |

## Choices worth knowing

- **rustc is the borrow checker.** A program is accepted if and only if
  rustc accepts the Rust written for it.
- **Every node says its type.** A `Node` is a `kind` and a `ty`.
- **What a type holds is in a table.** A struct's field types are in
  `Types`, under the struct's number.
- **A session is one program.** Each REPL entry is built with the entries
  before it, which run again muted.
- **What rustc built is kept**, by its Rust source, so a second run starts
  at once.
- **Generic functions are copied**, one copy for each set of types.
- **A panic names the calls** that led to it; recursion past 10,000 calls
  panics.
- **Dreads are threads**, and only one runs at a time.

## Tests

| Kind | Where |
|---|---|
| Unit | `crates/lanta/tests/unit/`; `crates/aba-core/tests/unit/` and `crates/type-checker/tests/unit/` for tests that need no session |
| Integration | `crates/lanta/tests/integration/`: the `aba` binary, C calls, crates.io and Rust interop |
