//! Integration tests: the aba binary, run as a user or agent would.

mod accepted;
mod c_callbacks;
mod c_export_text;
mod cli;
mod interop;
mod native_c;
mod raylib;
mod v1;

#[path = "../common/native_fixture.rs"]
mod native_fixture;
