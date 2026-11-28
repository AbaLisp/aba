# Grouped annotations

Aba already reads multiple annotations inside one `@[...]` group. The useful comparison is between that existing syntax, a less punctuated annotation block, and declarations that put information such as foreign linkage and buffer types inside the contract. Use the same C binding and an ordinary exported type to see whether a design reads well in both places. [Aba reader](../../crates/aba-core/src/reader.rs#L401), [C imports](../adr/0070-import-named-c-types-and-functions.md)

## Language precedents

- **Kotlin** uses `@[A B(...)]` with whitespace between entries and one `@` for the group. It can also target a specific part of a declaration with `@get:[A B]`. Aba’s existing group uses the same outer punctuation and puts each parameterized entry in a Lisp list. [Kotlin grammar](https://kotlinlang.org/spec/syntax-and-grammar.html#grammar-rule-multiAnnotation), [Kotlin use-site targets](https://kotlinlang.org/docs/annotations.html#annotation-use-site-targets)
- **C# and PHP** both let one bracketed group hold independent, comma-separated entries with their own arguments. C# uses `[A, B(1)]` and explicitly gives grouped, stacked, and reordered entries the same meaning. PHP uses `#[A, B(1)]` and interprets each entry as an attribute class with optional constructor arguments. C# gives Aba a precedent for specifying grouping as a presentation choice. [C# attribute specification](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/language-specification/attributes#233-attribute-specification), [PHP attribute syntax](https://www.php.net/manual/en/language.attributes.syntax.php)
- **Clojure** attaches a metadata map to the next form, as in `^{:a 1 :b 2} [1 2 3]`. It also has a flag shorthand, `^:dynamic x`, for a key with the value `true`. Named entries make fields easy to identify. Merging chains introduces an override rule, which is an independent decision for Aba. [Clojure reader metadata](https://clojure.org/reference/reader#_metadata)
- **Rust** uses one attribute per ordinary `#[...]`, with a special `cfg_attr` list for conditionally attaching several attributes. Rust separately expresses ABI and safety with `extern` blocks and item qualifiers. For Aba, this distinguishes conditional inclusion of a declaration via `cfg` from conditional attachment of an annotation and gives a precedent for keeping foreign ABI and safety in declaration syntax. [Rust attribute grammar](https://doc.rust-lang.org/reference/attributes.html), [Rust conditional attributes](https://doc.rust-lang.org/reference/conditional-compilation.html#the-cfg_attr-attribute), [Rust external blocks](https://doc.rust-lang.org/reference/items/external-blocks.html)
- **Python** stacks one `@` line per decorator. The lines compose as nested function calls, so their order changes the composition. Aba’s existing unsafe-contract decision allows either order for `unsafe` and `extern`. [Python function definitions](https://docs.python.org/3/reference/compound_stmts.html#function-definitions), [Aba unsafe contracts](../adr/0048-mark-unsafe-contracts-with-a-decorator.md)

## What Aba already reads

```lisp
@[export
  (derive Equal Hash)]
(contract Key (struct [id:i64]))
```

Aba attaches the group to the next form. The reader skips whitespace between entries, so the group can span lines or sit inline. Lowering handles `derive` on a struct or variant contract, `export` for Aba module visibility, and `(export "C")` for the C ABI. The repository also exercises `@[static lazy]` on a definition. [Aba reader](../../crates/aba-core/src/reader.rs#L401), [Annotation lowering](../../crates/aba-core/src/lower.rs#L140), [Static and lazy test](../../crates/aba-driver/tests/unit/top_level.rs#L333)

Aba accepts one annotation prefix per form. Use a group for multiple entries. The reader rejects stacked prefixes, and lowering rejects a second `extern` entry in a group. [Aba reader](../../crates/aba-core/src/reader.rs#L352), [Annotation lowering](../../crates/aba-core/src/lower.rs#L139)

## The binding to compare

```c
void fill(unsigned char *data, size_t count);
```

The working sketch attaches `@unsafe` and `@(extern "C" native "fill" :buffer {:pointer 0 :length 1 :units :elements})` to `(contract raw-fill! (c-function))`. A public `(fill! bytes)` can supply the count from the mutable byte buffer and discharge the C call’s preconditions. All sketches below describe the same raw call and identify argument 0 as a buffer of `u8` elements whose count comes from argument 1. Here `u8` agrees with the C declaration. A typed buffer relationship describes the range and element type. Any remaining preconditions still belong to the caller of the raw function, and the public wrapper must enforce them. A returned borrowed buffer additionally needs a lifetime source. [Unsafe contracts](../adr/0048-mark-unsafe-contracts-with-a-decorator.md), [C call preconditions](../adr/0078-make-c-call-preconditions-the-binding-authors-responsibility.md), [Borrowed C buffer bounds and lifetimes](../adr/0075-require-bounds-and-lifetimes-for-borrowed-c-buffers.md)

## Syntax to compare

The first sketch uses an existing group with a proposed `buffer` entry. The other spellings are proposals. In the sketches, `buffer` connects two existing arguments by index and the last field chooses the count unit.

### Existing brackets with independent entries

```lisp
@[unsafe
  (extern "C" native "fill")
  (buffer 0 1 u8 :elements)]
(contract raw-fill! (c-function))
```

Each line has a single purpose, and the compiler can report an error at the individual entry. Extern linkage and the relationship between arguments stay distinct while sharing a target. This uses the same structure as the existing `export` and `derive` example. The square brackets and parentheses still frame the annotations, and the name `raw-fill!` only appears after the group. [Aba reader](../../crates/aba-core/src/reader.rs#L401)

### Indented annotation rows

```lisp
@:
  unsafe
  extern "C" native "fill"
  buffer 0 1 u8 :elements
(contract raw-fill! (c-function))

@:
  export
  derive Equal Hash
(contract Key (struct [id:i64]))
```

One header introduces the group, with each equally indented row forming one annotation and a dedent ending the group. The layout removes both repeated prefix marks and most delimiter pairs for short entries. The cost is indentation-sensitive scope inside a reader that currently skips whitespace for prefix forms. The formatter would need to preserve row boundaries and nesting, the grammar would need a continuation rule for multiline arguments, and macro templates would need a stable way to construct the same annotation structure. Python considered and rejected an indented decorator suite in part because it looked like a statement block while its contents were collected as decorators. [Aba reader](../../crates/aba-core/src/reader.rs#L352), [Template macros](../adr/0013-use-template-macros-in-version-one.md), [PEP 318 syntax alternatives](https://peps.python.org/pep-0318/#syntax-forms)

### Keyed metadata prefix

```lisp
@{:unsafe true
  :extern ["C" native "fill"]
  :buffer {:pointer 0 :count 1 :element u8 :units :elements}}
(contract raw-fill! (c-function))

@{:export true :derive [Equal Hash]}
(contract Key (struct [id:i64]))
```

Field names make a buffer relationship easier to read as it grows. A keyed form must specify how repeatable annotations combine, including whether repeated entries share one field and whether simple flags require an explicit value. It also introduces more punctuation than the bracket group. Borrowing Clojure’s flag shorthand would shorten singleton cases and add a second spelling. [Clojure reader metadata](https://clojure.org/reference/reader#_metadata)

### Clauses inside declarations

```lisp
(contract raw-fill! (c-function)
  unsafe
  (extern "C" native "fill")
  (buffer 0 1 u8 :elements))

(contract Key (struct [id:i64])
  export
  (derive Equal Hash))
```

The reader sees the name and the signature before the details, and the surrounding form supplies explicit scope. Foreign linkage, caller obligations, and the buffer relation can now use the contract’s declaration grammar and diagnostics. Flags and clauses need a grammar that also accommodates the existing optional doc string. [Contract spelling](../adr/0070-import-named-c-types-and-functions.md)

## Decisions shared by the spellings

- **Attachment.** Decide whether a group decorates one following form, or is made of clauses owned by the enclosing declaration. `extern` and `derive` apply to particular declaration kinds. [Annotation lowering](../../crates/aba-core/src/lower.rs#L140)
- **Order and duplicates.** For built-in annotations on one declaration, a rule like C#’s is worth testing. Formatting a group vertically or moving independent entries should preserve their meaning. Retain each annotation’s source span and diagnose duplicate singleton entries such as `extern` at the repeated entry. [C# attribute specification](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/language-specification/attributes#233-attribute-specification)
- **Contract meaning.** Give the buffer relationship a spelling wherever its pointer, count, element type, count unit, and any lifetime can be checked together. Keep the unsafe marker visible at the raw contract and keep the module export distinct from a C export. [Unsafe contracts](../adr/0048-mark-unsafe-contracts-with-a-decorator.md), [Borrowed C buffers](../adr/0075-require-bounds-and-lifetimes-for-borrowed-c-buffers.md), [Aba export lowering](../../crates/aba-core/src/lower.rs#L156)

Compare brackets with indented rows if the pain is punctuation. Compare brackets with declaration clauses if the details feel detached from the name and signature. The exported `Key` example tests everyday readability, and `fill` tests whether the foreign signature and caller obligations stay legible as binding details accumulate.
