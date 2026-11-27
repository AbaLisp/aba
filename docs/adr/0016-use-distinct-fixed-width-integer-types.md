# Use distinct fixed-width integer types

The core gives different integer widths distinct types. For example, `i32` and `i64` are different types, as they are in Rust. An extern contract can therefore declare the exact integer type a Rust function accepts or returns.

An unannotated integer literal takes its type from the surrounding code when that context determines a type. Otherwise it defaults to `i32`, matching Rust.
