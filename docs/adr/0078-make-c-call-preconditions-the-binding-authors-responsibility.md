# Make C call preconditions the binding author's responsibility

A safe C binding satisfies the C function's safety preconditions for every call it permits. The binding author can enforce those conditions through Aba's types or through checks in the wrapper. If an obligation still falls on the caller, expose the operation through an [unsafe contract](0048-mark-unsafe-contracts-with-a-decorator.md).
