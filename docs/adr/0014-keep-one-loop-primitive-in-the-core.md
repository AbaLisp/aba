# Keep one loop primitive in the core

The Aba core provides one form that repeats a block and a `break` that exits it. The standard library defines `while` and `for` using that primitive and the core conditional. This keeps the compiler's loop semantics small while giving scripts familiar ways to loop.
