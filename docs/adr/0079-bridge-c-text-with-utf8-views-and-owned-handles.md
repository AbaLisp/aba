# Bridge C text with UTF-8 views and owned handles

A C caller supplies text to an Aba export as a pointer to readable bytes and a byte length. The input is borrowed for the call. Aba validates UTF-8 before passing the input to the exported function and reports invalid text through [`AbaResult`](0080-return-abaresult-from-fallible-c-exports.md).

Aba returns owned text to C through an opaque handle. The generated C interface provides a function to read its bytes and byte length and a matching drop function shared by the library's owned-text exports. The byte view lasts until the handle is dropped. This lets Aba manage its text storage while a C caller handles each result with the same interface.
