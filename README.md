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

## Your first program

Put this in `hello.aba`:

```aba
(use aba/stdlib)
(use aba/io)

(contract greet [str] str "A greeting for a name.")
(defn greet [name]
  (var out "Hello, ")
  (push! out name)
  out)

(for [i 0 3]
  (println (greet "Aba")))
```

Run it:

```bash
aba hello.aba
```

It prints `Hello, Aba` three times. The first run takes a few seconds,
while rustc builds Aba's runtime; later runs reuse it.

## Commands

| Command | Does |
|---|---|
| `aba` | starts the REPL: type a form and see its value and type |
| `aba FILE` | builds and runs a program |
| `aba check FILE` | checks a program without running it |
| `aba build FILE` | writes the program beside its file, to run without Aba |
| `aba test FILE` | runs each function the file marks `@test` |

At the REPL, `(doc NAME)` explains any built-in, form or type, with
examples and the Rust it stands for. `(explain E0001)` explains an error
code.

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
`lib/aba` beside its own `bin` folder, where `make deploy` puts them.

## Trust

An Aba program is as trusted as a shell script: `@(extern "C")` reaches any
C function `aba` links, and there is no sandbox. Do not run a file you have
not read.

A program that does not use `extern` cannot corrupt memory. Overflow
panics, recursion stops at a limit, and an import path stays below the
importing file's folder. A crash of `aba` itself is a bug: report it.

## Calling C and Rust

- A C library: put `@(extern "C" "libname")` on a contract, and its name
  calls the C function. Each number type crosses as itself: an `i32` in
  the contract is C's `int32_t`.
- A crate from crates.io: put `@(extern "Rust" "strsim 0.11"
  "strsim::levenshtein")` on a contract, and its name calls the crate's
  function. cargo fetches and builds the crate once.
- From Rust: `aba emit --lib file.aba > file.rs` writes an Aba file as a
  Rust module; `#[path = "file.rs"] mod file;` takes it in, and its
  functions are called as any Rust function is.

## Working on Aba

```bash
make dev start      # the REPL, built from this checkout
make test           # every test
make lint           # formatting and clippy
make help           # every command
```

See [CONTRIBUTING.md](CONTRIBUTING.md) and
[architecture.md](docs/contributing/architecture.md).
