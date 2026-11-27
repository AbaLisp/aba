# Reject use after ownership transfer

Aba rejects a program at compile time if it tries to use a value after passing ownership of that value to a function. This follows Rust's ownership behavior and applies to scripts and libraries that use only Aba code as well as those that call Rust.
