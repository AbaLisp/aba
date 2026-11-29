---
status: accepted
---

# Support exact types and field-based contracts

Aba should let a contract require a specific named struct or accept structs
based on the fields the contract needs. Code that depends on the identity
of a named type can enforce that requirement, while code that only needs
particular fields can work across unrelated types.

A contract parameter written as a named struct type requires that exact
type, even if another struct declares the same fields. A field-based
parameter explicitly lists the required fields and their types. Aba
checks those requirements at compile time and accepts additional fields.

A field-based parameter follows Aba's existing mutation rules. A `mut`
parameter accepts a matching struct bound with `var` and permits mutation
of the required fields. The function can only access fields declared in
the parameter's requirement.

```lisp
(contract move-x! [mut (struct [x:i32]) i32] nil)
(def move-x! (fn [item dx]
  (put! item :x (+ (get item :x) dx))))
```

A brace literal constructs a named struct when its context supplies the
named type. Otherwise, Aba infers an anonymous struct from the literal's
fields and their types. An anonymous struct can satisfy a field-based
contract. A named-type contract still requires the named type.
Named struct literals can list fields in any order, as with the existing
named constructors.
Both named and anonymous struct literals reject duplicate fields.

The existing named constructor stays available alongside brace literals:

```lisp
(def p (Point :x 10 :y 20))
(def q:Point {:x 10 :y 20})
(def r {:x 10 :y 20})
```

Field order is part of an anonymous struct's type. Two anonymous
structs with the same field names and types in different orders have
different types.
