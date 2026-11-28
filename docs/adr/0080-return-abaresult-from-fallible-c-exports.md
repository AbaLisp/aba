# Return AbaResult from fallible C exports

A fallible Aba function exported to C returns an `AbaResult`. Zero indicates success and nonzero codes identify failures. The generated header names the codes available to C callers.

When the function also produces a value, it writes that value through an output pointer only on success. For example, a text export can report invalid UTF-8 directly in its `AbaResult` and leave the output untouched.

If an exported function panics and Aba can contain the panic and safely return to C, it returns a distinct panic code and leaves the output untouched. The panic does not unwind through C.
