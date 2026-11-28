# Use context pointers for synchronous C callback state

A synchronous C callback may capture Aba state when the C API accepts a context pointer and passes it back to the callback. The binding identifies that pointer, and Aba keeps the captured state alive for the duration of the C call. A C API that accepts only a function pointer can use a plain Aba function without captured state.
