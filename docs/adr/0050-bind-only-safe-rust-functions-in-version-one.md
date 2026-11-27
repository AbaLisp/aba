# Bind only safe Rust functions in version one

Version one Aba scripts bind Rust functions with safe interfaces. A Rust library can use unsafe operations internally when it upholds their safety conditions behind that interface. Direct calls to unsafe Rust functions and Aba's proposed `@unsafe` decorator are deferred to a later release.
