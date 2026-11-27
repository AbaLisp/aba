# Describe side effects in documentation

For the first version of Aba, the compiler checks the parameter types, return type, and ownership rules in a contract. Developers describe side effects in prose. This follows Rust's approach and lets Aba call Rust functions whose signatures give no information about their side effects.
