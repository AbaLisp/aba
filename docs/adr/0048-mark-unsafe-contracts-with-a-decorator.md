# Mark unsafe contracts with a decorator

Aba uses `@unsafe` on a contract to mark a function with extra safety conditions for its callers. The decorator makes those obligations visible at the function's interface.

This records the spelling and placement for a future release. Version one uses safe Rust interfaces, as specified in [ADR 0050](0050-bind-only-safe-rust-functions-in-version-one.md).
