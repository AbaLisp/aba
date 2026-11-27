# Borrow non-copy elements on lookup

Ordinary lookup borrows an element that cannot be copied. The collection retains ownership, and a caller uses an explicit operation to take ownership of an element.
