# Expand custom annotations with templates

An annotation attaches to one declaration. Library authors can use `defannotation` to define a template that expands to built-in annotation entries on that same declaration. Use ordinary `defmacro` calls for declaration rewrites so the operation is visible at the call site. [Research and trade-offs](../research/annotation-design-review.md)

`defannotation` uses the same template syntax as `defmacro`. Its parameters match the supplied annotation arguments as forms, and its template produces a vector of built-in entries. Aba reserves built-in names. Custom names follow Aba's macro lookup rules for local and imported names, with qualification resolving ambiguous imports.

Custom annotations are private to their defining module by default. Mark a `defannotation` with [`@public`](0087-require-explicit-exports-in-contract-files.md) to make it importable from other Aba modules.

Each definition declares its allowed target kinds with `:on`. Aba checks the target at the use site, expands the template, then checks the combined built-in entries as one group. A duplicate introduced through a custom annotation is diagnosed at that use, with the template location when available.

```lisp
(defannotation smoke-test "Marks a smoke test."
  :on [function-contract]
  []
  `[test])

@smoke-test
(contract opens-config [] nil "Checks that the config opens.")
```

## Annotations on macro calls

When an annotation prefixes an ordinary macro call, expand the call first. Check the resulting declaration against the annotation's allowed target kinds, then apply the annotation.

```lisp
(defmacro check-contract [name]
  `(contract ,name [] nil "Runs a check."))

@test
(check-contract opens-config)

;; Expands to:
@test
(contract opens-config [] nil "Runs a check.")
```
