# Require bounds and lifetimes for borrowed C buffers

A safe binding that lends a view into a C buffer supplies its length and identifies what keeps the storage alive. Aba checks indexes against that length and ties the borrow to the storage's lifetime. For example, a Raylib pixel view has a length supplied by the image binding and cannot be used after the image is unloaded.
