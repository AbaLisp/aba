# Rust style

Google's [Rust Style Guide][google], without its Chromium, Fuchsia and
Android rules. Where this page is silent, the
[Rust Style Guide][rust-style] and the [Rust API Guidelines][api] decide.

## What a tool checks

| Rule | Checked by |
|---|---|
| Formatting, 100 columns | `make fmt`, and `make lint` refuses a diff |
| Clippy's default lints, as errors | `make lint` |
| No unstable features | a stable toolchain |

## Layout

- A file is named after the main item in it: `mod printer` holds
  `Printer` and lives in `printer.rs`.
- `lib.rs` and `mod.rs` declare modules and re-export. Code that ties
  modules together may live there; an API does not.
- One abstraction per file where it reads well. Split a file before it
  holds two.

## Imports

- No glob imports. `use super::*` in a test module is the one exception.
- One `use` per module: no `::` inside the braces.

    ```rust
    use aba_core::types::{FnType, Type};
    use aba_core::trees::resolved::Node;
    ```

- Types are imported and written bare: `Regex`, not `regex::Regex`. A
  name that is common is qualified or renamed: `io::Error`.
- Functions are called through their module: `mem::replace(a, b)`,
  `names::ident(name)`. Functions of the same file are called bare.
- A trait is imported inside the function that uses it, unless the whole
  file uses its methods.

## Ownership

- Prefer one owner and borrows. `Rc` and `Arc` need a reason a reviewer
  would accept.
- `.clone()` is for when a copy is needed, not to quiet the borrow
  checker.

## Functions

- Take the loosest borrow: `&str` not `&String`, `&[T]` not `&Vec<T>`,
  `&T` not `&Box<T>`, `Option<&T>` not `&Option<T>`.
- A `bool` parameter whose meaning is not plain at the call is an enum.
- How a function fails:

    | Failure | Returns |
    |---|---|
    | One plain way to have nothing | `Option` |
    | The caller needs to know why | `Result` |
    | A bug: something that cannot happen did | a panic |

- A function that may panic on its input says so in its doc comment.

## Types and traits

- Named fields over tuples. A tuple is for a newtype, or for a pair used
  within a few lines of where it is made.
- A newtype where the meaning differs from what it wraps.
- `#[derive]` over a hand-written impl whenever derive can say it.
- A standard trait over a method of our own: `impl FromStr`, not a bare
  `from_str`.
- A trait is defined for generic code, for `dyn` or `impl Trait`, or as
  an extension trait, named `FooExt`. It is not a way to file code.
- A type with `new()` and no arguments also has `Default`. A type with
  `len()` also has `is_empty()`.
- `#[must_use]` on a function whose result must not be dropped.

## Names

- No abbreviations a newcomer would have to ask about, and none made by
  dropping letters: `context`, not `cx`.
- Conversions are `as_`, `to_` and `into_`, each with the `self` Rust's
  standard library gives it.
- Constructors are `new`, `new_with_foo`, `try_new` when it gives a
  `Result`, and `from_foo`.
- Getters are `foo()` and `foo_mut()`; `set_foo`, `take_foo` and
  `replace_foo` change it.
- A lifetime on a type has a name that says what it borrows:
  `'program`. One letter is fine on a function that ties an input to its
  output.

## Comments

- A module starts with `//!`. A public item has a `///` doc comment,
  unless its name and types already say it.
- Any other comment is for what the code cannot say: why, not what.
- Comments are sentences: a capital first, a full stop last.
- Do not explain Rust.

## In a function

- Write a type where a reader could not tell it: on `.into()`,
  `.parse()`, `.collect()` and long iterator chains.
- Match, do not check and unwrap: `if let Some(value) = found`.
- `expect("why this cannot fail")` over `unwrap()`.
- `assert!` carries a message when the condition alone would not tell a
  reader what went wrong.
- Short iterator chains. A long one becomes a loop or named steps. No
  `for_each` where a `for` reads the same.
- `format!` to join more than two texts.

## Unsafe

Not written unless safe Rust cannot do the job. When it is: behind a
safe function, apart from the code that uses it, with a comment that
starts `SAFETY:` and says why it is right.

## Macros

A function, a type or a trait first. `macro_rules!` when those cannot
say it. A procedural macro last.

## Rust that Aba writes

The Rust `aba2rs` emits is read only by rustc, so the rules for readers do
not apply to it. The runtime, written by hand, follows this page.

[google]: https://google.github.io/styleguide/rustguide.html
[rust-style]: https://doc.rust-lang.org/nightly/style-guide/
[api]: https://rust-lang.github.io/api-guidelines/
