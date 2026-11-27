# Allow returned functions to capture values

A function can return a function value that owns captured values from its lexical scope. A returned function can also capture borrows when the borrow checker establishes that they remain valid for the returned function.
