# Use Rust's borrow checker

For the first version, Aba generates Rust that preserves Aba's ownership rules and relies on the Rust compiler to check borrows. Aba reports borrow errors at the relevant locations in the Aba source. This reuses the borrow checker in the existing build pipeline and avoids maintaining a second one.
