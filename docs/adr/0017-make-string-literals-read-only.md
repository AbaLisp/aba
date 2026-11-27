# Make string literals read-only

The core provides read-only text views that always contain valid UTF-8. A quoted string literal produces one, following Rust's distinction between a string literal and an owned, growable string. The standard library provides owned, growable strings and operations such as append.
