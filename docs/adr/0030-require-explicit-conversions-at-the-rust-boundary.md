# Require explicit conversions at the Rust boundary

Rust calls follow the types and ownership rules given in their Aba contracts. A caller makes conversions explicit when the call needs a different type or an ownership conversion, such as narrowing an integer or creating an owned string from a text view. Ordinary borrowing follows the rules in the contract.
