# Check functions against their contracts

The compiler rejects a function whose definition conflicts with its declared parameter types, return type, or ownership rules. For example, if a contract says a function borrows a string, the function cannot take ownership of that string unless its contract changes. This applies to public functions and private helpers.
