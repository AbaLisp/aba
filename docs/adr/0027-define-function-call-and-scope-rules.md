# Define function call and scope rules

An ordinary function call evaluates its arguments once, from left to right. Functions use lexical scope, so their references resolve to the bindings visible at the point of definition. These rules make the order of side effects and the meaning of function references predictable.
