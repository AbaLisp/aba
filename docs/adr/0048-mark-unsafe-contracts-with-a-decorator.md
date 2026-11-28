# Mark unsafe contracts with a decorator

Aba uses `@unsafe` on a contract to mark a function with extra safety conditions for its callers. The decorator makes those obligations visible at the function's interface.

A declaration can have one annotation, such as `@unsafe`, or one group, such as `@[unsafe (extern ...)]`. Either entry may come first in the group. An extern contract may have only one `extern` entry.

A call to an unsafe contract must appear inside an explicit `(unsafe the-call)` form. A safe wrapper puts this form in its body and takes responsibility for satisfying the raw call's safety conditions. Callers of the safe wrapper use an ordinary function call.

This records the spelling and placement for a future release. Version one uses safe Rust interfaces, as specified in [ADR 0050](0050-bind-only-safe-rust-functions-in-version-one.md).
