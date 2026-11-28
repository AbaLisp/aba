# Scope the first release of C interop

The first release of the replacement C interop supports calling existing C functions and passing callbacks that C invokes on the calling thread before that C call returns. The C function may use the callback only for the duration of that call. This gives Aba a clear lifetime and thread for the callback and [its captured state](0081-use-context-pointers-for-synchronous-c-callback-state.md).

Callbacks [handle recoverable errors before returning](0082-handle-recoverable-errors-inside-c-callbacks.md) when C provides no way to report them.

The first release also lets a C program link against a compiled Aba library and call explicitly exported functions through an Aba-generated header. Exported functions can take and return C-compatible types, including Aba-defined structs with an explicitly declared C layout and C-compatible fields. The generated header declares those structs using the same layout as the library.

The first release also includes a [text bridge for C callers](0079-bridge-c-text-with-utf8-views-and-owned-handles.md) so an exported Aba function can accept text, manipulate it in Aba, and return text to C.

Callbacks retained for later events are a [separate research topic](../research/c-event-callbacks.md).
