# Aba

A small typed Lisp that compiles to Rust. A named top-level function has a
contract that declares its types and can document what it does. Aba writes
your program as Rust, and rustc checks it, borrows and all, before it runs.
An error rustc finds is shown at the Aba line that caused it, in plain words.

## Install

You need three things first:

- a Rust toolchain, from [rustup](https://rustup.rs);
- `make` and `bash`;
- a C compiler (`cc`), which rustc uses to link programs.

Clone Aba and run `make deploy`:

```bash
git clone https://github.com/AbaLisp/aba.git
cd aba
make deploy
```

This installs the compiler and its runtime, with `aba` in `~/.local/bin`.
Try it without any additional libraries:

```bash
~/.local/bin/aba --eval '(+ 2 3)'
# 5:i32
```

`make deploy system` installs under `/usr/local` instead, with sudo. To
update, pull the repository and run `make deploy` again.

## Run the setup example

From the checkout, use the installed compiler to run the example in a
temporary directory. The example declares its runtime functions inline.

```bash
aba_bin="$HOME/.local/bin/aba"
scratch="$(mktemp -d)"
cp examples/setup.aba "$scratch/"
cd "$scratch"
printf '%s' enable > config.txt
"$aba_bin" check setup.aba
"$aba_bin" run setup.aba
"$aba_bin" build setup.aba
./setup
rm config.txt
./setup
```

`check` validates the contracts, Rust signatures, and borrows without
running the setup actions. It can download and build the Rust dependencies
declared by the script. The script reads its UTF-8 configuration,
calls the safe Rust function `strsim::levenshtein`, and prints the edit
distance. If the file is missing, it handles the original Rust I/O error
and prints a fallback message. The executable runs directly on the host
without Aba or the Rust toolchain.

File scripts and `aba --eval` default to `i32` for unconstrained integers
and `f64` for unconstrained floating-point literals. Use `[1 2]` for a fixed array,
`![1 2]` for a vector, and `(tuple 1 true)` for a mixed-type tuple.
Read an element with `(at xs index)` or use `(get xs index)` to handle
absence. Quoted UTF-8 text is read-only.

Use `{:x 10 :y 20}` for an anonymous struct. A named type in a binding or
function parameter also lets the literal construct that named struct. Write
`(struct [x:i32])` as a parameter type to accept any struct with that field.

Use `!{"retries" 3}` for a dictionary of type `Dict<str i32>`. Look up keys
with `get`, write entries with `put!`, and take entries out with `remove!`.
Iteration yields key–value tuples in insertion order. Run
`aba examples/dictionaries-and-structs.aba` to try both features.

## Commands

| Command | Does |
|---|---|
| `aba --eval FORMS` | evaluates forms once and prints their values and types |
| `aba FILE` | builds and runs a program |
| `aba check FILE` | checks a program without running it |
| `aba build FILE` | writes the program beside its file, to run without Aba |
| `aba deps update FILE` | refreshes the saved resolution without executing the script |
| `aba test FILE` | runs each function the file marks `@test` |

Run `aba --eval '(doc NAME)'` for built-in, form, and type documentation.
Run `aba --eval '(explain E0001)'` for an error code explanation.

## Annotations and module interfaces

An annotation applies to the declaration that follows it. Write `@name`
for a flag, `@(name args…)` for an annotation with arguments, or
`@[name (other args…)]` to combine entries in a single group.

Use `@public` to make a declaration importable from another Aba module.
A separate contract file can also contain private declarations. When that
file exists, put public and foreign-exported contracts there. Use
`@(export [c])` to expose an eligible function through the C ABI and
`@[public (export [c])]` when callers need both interfaces.

Define an annotation that expands to built-in entries:

```lisp
(defannotation smoke-test :on [function-contract] [] `[test])
@smoke-test
(contract check-config [] nil)
(def check-config (fn [] nil))
```

The annotation has the same effect as `@test` when running `aba test`.
Define it in the contract file when declarations there need it.

## Module search and runtime functions

Module imports work with a fresh install. Aba ships without a standard
library. Use `import` to load your own Aba files with qualified names, or
`use` to bring their public names into scope. Local paths are relative to
the source file that imports them. For paths starting with `aba/`, the
compiler searches `ABA_PATH`, then `lib/aba` beside its own `bin` folder.
A script can call a runtime function without importing a library module by
declaring its contract inline.

```lisp
@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(println "hello")
```

## Rust dependencies

Declare a crate once per source file and reuse its local name across
extern contracts.

```lisp
(depends-on distance {:crate "strsim" :version "0.11"})
@(extern "Rust" distance "levenshtein")
(contract edits [str str] usize "Count the edits between two strings.")
```

A local crate can use `:path` in place of `:version`. The path is relative
to the source that declares it. Use `--offline` before the file name with
`check`, `run`, `build`, or `deps update` to limit Cargo to its cache.
`@(extern "Rust" std "io::Error")` can name a standard Rust type.
For a crate or standard Rust type, use a `(rust-type)` contract and
declare each callable function or method separately.

Cargo's default lockfile lives in the build cache. A source run saves
`setup.aba.lock` beside `setup.aba` when it reaches `(gen-lock? true)`.
Aba uses an existing sidecar on subsequent builds and runs. If the
declarations change, use `aba deps update setup.aba` to refresh the saved
resolution. Direct execution of a built executable has no source
lockfile to save.

V1 targets host-native system scripts and safe Rust interop.
Run Aba scripts, including any Rust
dependencies they build, with the same trust you would give shell scripts.

## Experimental concurrency

The checkout includes these experimental concurrency features.
Their syntax and behavior may change.

- Cooperative tasks started with `weave`.
- Typed channels created with `chan`, with `select` for waiting on multiple
  channels.
- Dreads that can pause with `yield` and continue with `resume`.

Language-level threads are planned for after V1. V1 scripts can use
concurrency through Rust interop.

## C imports

Declare the C library and its public header with `depends-on`. Aba reads
the signature from the header. Mark the raw function contract `unsafe`
and enforce the C function's preconditions in a wrapper before exposing
it as a safe Aba function.

```lisp
(depends-on example {:c-library "libexample.so" :header "example.h"})
@[unsafe (extern "C" example "sum")]
(contract raw-sum (c-function))
```

Use `:path` to point to the library installation when it is separate from
the source file. Import named types in the signature with `(c-type)`. For
the full import rules, see the [C import decision](docs/adr/0070-import-named-c-types-and-functions.md).

## Working on Aba

```bash
make test           # every test
make lint           # formatting and clippy
make help           # every command
```

The `aba-driver` crate builds the `aba` command. The CLI handles arguments
and terminal output. Driver modules gather source, invoke the host toolchain,
and run compiled programs. `aba-core` defines language forms and types,
`type-checker` checks them, and `aba-rust-codegen` writes Rust from checked Aba.

The V1 decisions and rationale are recorded under [docs/adr](docs/adr).
