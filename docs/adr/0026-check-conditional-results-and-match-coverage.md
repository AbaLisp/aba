# Check conditional results and match coverage

An `if` used to produce a value requires an `else` and a common result type for both branches. An `if` without an `else` produces unit. The compiler checks that a `match` covers every variant case, whether branches name the cases or include a catch-all.
