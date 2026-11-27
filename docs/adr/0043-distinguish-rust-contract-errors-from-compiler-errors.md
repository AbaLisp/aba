# Distinguish Rust contract errors from compiler errors

A mismatch with a Rust signature points to the Aba contract that declares it. A failure caused by incorrect Rust generation is reported as an Aba compiler error. The diagnostic gives the reader a clear place to make the correction.
