# Require explicit module initialization and reject cycles

Work such as reading a module's configuration belongs in a function the program calls explicitly. Imports make definitions available without running that setup. Aba rejects import cycles and reports the chain of imports that forms the cycle.
