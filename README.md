# Aba

A small typed Lisp that compiles to Rust. Every function has a contract
that says its types and what it does. Aba writes your program as Rust, and
rustc checks it, borrows and all, before it runs. An error rustc finds is
shown at the Aba line that caused it, in plain words.

## Install

You need three things first:

- a Rust toolchain, from [rustup](https://rustup.rs);
- `make` and `bash`;
- a C compiler (`cc`), which rustc uses to link programs.

Aba comes in two repos: `aba`, the language, and `alib`, its standard
library, which has printing, loops and comparisons. Clone both and run
`make deploy` in each:

```bash
git clone https://git.utdgame.dev/aba-lang/aba.git
cd aba && make deploy && cd ..

git clone https://git.utdgame.dev/aba-lang/alib.git
cd alib && make deploy && cd ..
```

This puts `aba` in `~/.local/bin` and the library in `~/.local/lib/aba`.
`make deploy system` installs under `/usr/local` instead, with sudo. To
update, pull each repo and run `make deploy` again.

## Run the setup example

From a checkout, build the driver with Cargo and run the example in a
temporary directory. The example declares its runtime functions inline, so
it can run before `alib` is installed.

```bash
cargo build -p aba-driver
aba_bin="$PWD/target/debug/aba"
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
running the setup actions. The script reads its UTF-8 configuration,
calls the safe Rust function `strsim::levenshtein`, and prints the edit
distance. If the file is missing, it handles the original Rust I/O error
and prints a fallback message. The executable runs directly on the host
without Aba or the Rust toolchain.

File scripts use `i32` for unconstrained integer literals and `f64` for
unconstrained floating-point literals. Use `[1 2]` for a fixed array,
`![1 2]` for a vector, and `(tuple 1 true)` for a mixed-type tuple.
Read an element with `(at xs index)` or use `(get xs index)` to handle
absence. Quoted UTF-8 text is read-only. Import `aba/utf8` for
`own-text`, `append!`, and `text-view`.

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

Libraries can define annotations that expand to built-in entries:

```lisp
@public
(defannotation smoke-test :on [function-contract] [] `[test])
```

Import the library and apply the annotation to a function contract. The
annotation has the same effect as `@test` when running `aba test`.
Define a convention in the contract file when declarations there need it.

When upgrading an existing library, change bare `@export` to `@public`
and mark any contracts that relied on implicit public visibility. Change
string-based C export annotations to `@(export [c])`. Use an `alib`
checkout with the visibility migration when upgrading the Aba binary.
Combine any stacked visibility and foreign-linkage annotations into one
group, such as `@[public (extern "Rust" "rt" "rt::println")]`, before
reinstalling `alib`.

## The library

`aba` alone is the core language. The modules a program loads with
`(use aba/io)` come from `alib`:

| Module | Has |
|---|---|
| `aba/stdlib` | `defn`, `let`, `while`, `for`, `each`, `when`, `unless`, `and`, `or`, `cond`, and `not`, `!=`, `>`, `<=`, `>=` |
| `aba/io` | `print`, `println`, `eprint`, `eprintln`, `read-line`, `read-to-string` |
| `aba/strings` | finding, splitting, trimming and changing text |
| `aba/shell` | `args`: the program's file, then its arguments |

`aba` looks for modules first in the folders listed in `ABA_PATH`, then in
`lib/aba` beside its own `bin` folder, where the `alib` install puts them.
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
C interop remains available for existing scripts. Use Rust interop for new
scripts. Concurrency forms are prototype features. Run Aba scripts, including any Rust dependencies they build,
with the same trust you would give shell scripts.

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
