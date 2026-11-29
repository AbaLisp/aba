---
status: accepted
---

# Add typed dictionaries

A dictionary is generic over one key type and one value type, written
`Dict<K V>`. Use a variant as the value type when entries need to represent
several declared cases. Pattern matching checks and extracts those cases.
Dictionary literals and writes check each entry against the dictionary's
key and value types. A general `Any` type is deferred.

```lisp
(contract Setting (variant (Count i32) (Text str)))
(var settings !{"retries" (Setting/Count 3) "theme" (Setting/Text "dark")})
```

Struct literals use `{}` and dictionary literals use `!{}`, following
the distinction between arrays `[]` and vectors `![]`. Dictionary
literals use alternating key and value expressions.
A nonempty literal can infer its key and value types from its entries.
An empty literal gets both types from its context, like an empty vector.
A dictionary literal rejects repeated keys to prevent silent overwrites.
Aba reports duplicates at compile time when it can prove the keys are
equal. Duplicate keys that can only be detected during evaluation raise
a runtime error.

Dictionary lookup returns an `Option`. It returns `Some` when the key
exists and `None` when it is absent, as with array and vector lookup.
Lookup copies a copyable value and borrows a non-copy value, following
[Aba's existing lookup rule](0062-borrow-non-copy-elements-on-lookup.md).

Dictionary iteration yields key–value pairs in insertion order. Updating an
existing entry keeps its position. Removing a key and inserting it again
puts it at the end.
Iteration copies or borrows each key and value according to Aba's lookup
rule. Mutating the dictionary is a type error while its iterator or a
borrow from an entry is still in use.

Dictionary equality compares keys and their associated values independently
of insertion order. The value type must support `Equal`.

The key type must support both `Equal` and `Hash`. A lookup supplies a key
of that type.

`put!` adds an entry when the key is absent and updates the value when
the key already exists.

`remove!` transfers ownership of the removed value to the caller inside
`Some`, or returns `None` if the key was absent.
