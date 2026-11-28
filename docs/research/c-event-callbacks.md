# C event callbacks

Explore how an Aba binding could register a function with a C library and have the library invoke it when an event occurs. Start with a window event handler that captures state and can be removed when the window closes. [First-release C callback scope](../adr/0074-start-with-calls-from-aba-to-c.md)

- **Registration and cleanup.** Determine what owns the registered callback and its captured state. Establish when unregistering guarantees the library is done calling it, including a callback already in progress.
- **Threading.** Compare events delivered on the registering thread, events delivered on a C worker thread, and dispatch onto a thread Aba controls. Determine what each option permits a callback to capture or mutate.
- **Failures.** Work out how a binding reports a callback failure and how it keeps the C event loop in a valid state. [Rust FFI guidance](https://doc.rust-lang.org/nomicon/ffi.html)
