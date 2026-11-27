# Dependent types

Explore built-in support for dependent types after the version one core design. Fixed-size arrays already carry an exact length in their type. The research question is which additional relationships the language should let contracts express. Whether Aba can infer any of those values at the call site is a separate design choice.

- Start with lengths known at compile time. Can a contract say that its output has the same length as its input, with Aba inferring the length at each call?
- Consider values learned during execution separately. If a script reads a count from a file, could it check that count and then use the checked value in a type?
