# Variable arguments

Explore variable arguments in a separate design discussion. Aba should have one clear way to express each calling pattern, so a reader can tell from the call what values are passed and how they are checked. Use that goal to evaluate whether each feature earns its place.

- **C variadic calls.** Determine which calls the binding can type-check, which argument types C promotes, and what a binding author must validate. Compare fixed-signature Aba wrappers with a general variadic import. Start with the legacy `snprintf` test, where the extern declares the fixed C prefix and the Aba contract lists the full argument types for that binding. [Legacy variadic tests](../../crates/aba-driver/tests/unit/externs.rs#L121)
- **Variable-length Aba calls.** Decide whether a typed collection argument covers the use cases or whether Aba needs a variadic parameter. Examine homogeneous arguments and cases, such as formatting, where individual arguments may have different types.
- **Optional and named arguments.** Gather examples where these improve clarity. Compare them with explicit options records and defaults before choosing a calling convention.
