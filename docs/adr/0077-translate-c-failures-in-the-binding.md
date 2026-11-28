# Translate C failures in the binding

The binding author defines what a C function's return values and status codes mean. The safe Aba interface translates recoverable failures into `Result` values so every script can handle the error without knowing the C library's convention. For example, a wrapper can map a zero status to success and preserve a nonzero status in the error.
