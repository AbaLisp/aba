# Check forward calls and anonymous function signatures

Named functions can call functions defined later in the same file, including in mutually recursive definitions. The compiler checks these calls against their written contracts. An anonymous function can take its signature from the surrounding type context or use inline type annotations when needed.
