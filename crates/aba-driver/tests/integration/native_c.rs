//! C calls through the Aba CLI and their interaction with output buffering.

use std::process::Command;

use crate::native_fixture::fixture;

#[test]
fn output_to_a_pipe_keeps_its_order_around_a_c_function_that_writes() {
    let source = r#"
(depends-on native {:c-library "libcfix.so" :header "native.h"})
@[unsafe (extern "C" native "write_text")]
(contract write-text (c-function))
(println "first")
(unsafe (write-text "second\n"))
(println "third")"#;
    let dir = fixture();
    let file = dir.join("c-output-order.aba");
    std::fs::write(&file, format!("(use aba/io) {source}")).expect("the script");
    let ran = Command::new(env!("CARGO_BIN_EXE_aba"))
        .arg(&file)
        .current_dir(dir)
        .output()
        .expect("aba runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, b"first\nsecond\nthird\n");
}
