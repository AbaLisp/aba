# Make separate contract files optional

Aba supports standalone scripts and modules with contracts in the same source file as their definitions. A module can opt into a separate contract file to give callers a dedicated place to read its public API. Private named functions keep their compiler-checked contracts in the source file where they are defined.

When a contract file exists, it declares every public contract for that module. The compiler rejects an export on a contract in the implementation file and points to the contract file where that declaration belongs.
