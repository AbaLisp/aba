# Distinguish collection literals with a prefix

Plain brackets construct a fixed-size array, an exclamation mark before brackets constructs a growable vector, and the `tuple` form constructs a tuple. The vector prefix follows Aba's association between the exclamation mark and change. Whether code may change the resulting value follows the ordinary binding and borrowing rules.

The opening token tells the reader which collection is being constructed before they read its elements. A plain `[` starts an array and `![` starts a vector.

```lisp
[10 20 30]
![10 20 30]
(tuple "gcc" 3)
```
