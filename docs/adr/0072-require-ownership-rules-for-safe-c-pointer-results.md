# Require ownership rules for safe C pointer results

A C function that returns a pointer to a resource needs an explicit ownership rule in its shared binding before Aba exposes it through the safe interface. For an owned result, the binding supplies the release function so Aba can drop the resource with its owner. For a borrowed result, the binding identifies what keeps the resource alive and how long the caller may use it.

The same rule applies when the function returns a struct by value that contains a pointer to a resource. A safe binding may lend a view of an individual field for a lifetime tied to the owner. For example, Aba rejects unloading an owned Raylib image if its pixel view is used afterward.

When Aba can verify the C signature but the pointer's ownership is unresolved, the importer may expose a raw binding marked [`@unsafe`](0048-mark-unsafe-contracts-with-a-decorator.md).
