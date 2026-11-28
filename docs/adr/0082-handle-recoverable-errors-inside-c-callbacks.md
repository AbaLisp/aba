# Handle recoverable errors inside C callbacks

When the C callback signature has no way to report a recoverable error, the Aba callback handles the error before returning. The callback must return according to the C API's contract on every recoverable path.

Panics follow the [C callback panic rule](0083-stop-the-host-if-a-c-callback-cannot-return-after-a-panic.md).
