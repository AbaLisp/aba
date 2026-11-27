# Require contracts for Rust methods

Calling a Rust method from Aba requires an extern declaration that names the method and a contract that gives its parameter types, return type, and ownership rules. A declaration for a Rust type lets Aba use that type in contracts. Each callable method gets its own contract so its signature is clear to Aba readers and can be checked by the compiler.
