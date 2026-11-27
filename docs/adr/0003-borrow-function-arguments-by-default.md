# Borrow function arguments by default

A function parameter borrows an owned value such as a string for reading by default. The function must declare when it takes ownership. This keeps the common read-only case concise in scripts while making ownership transfer explicit.
