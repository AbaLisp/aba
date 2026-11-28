# Stop the host if a C callback cannot return after a panic

An Aba panic must never unwind through C. If an Aba callback panics and has no safe way to return under the C API's contract, Aba reports the panic when possible and terminates the host process.
