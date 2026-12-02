//! Compile C fixtures and take their callbacks through the Aba CLI.

use std::path::PathBuf;
use std::process::{Command, Output};

const HEADER: &str = r#"
int apply(int (*callback)(int), int value);
int apply_twice(void *context, int (*callback)(int, void *), int value);
void remember(int (*callback)(int));
int invoke_saved(int value);
typedef struct { unsigned mode : 2; unsigned armed : 1; } Flags;
unsigned apply_flags(unsigned (*callback)(Flags));
"#;
const IMPLEMENTATION: &str = r#"
#include "callbacks.h"
int apply(int (*callback)(int), int value) {
    return callback(value);
}
int apply_twice(void *context, int (*callback)(int, void *), int value) {
    int next = callback(value, context);
    return callback(next, context);
}
static int (*saved_callback)(int);
void remember(int (*callback)(int)) { saved_callback = callback; }
int invoke_saved(int value) { return saved_callback(value); }
unsigned apply_flags(unsigned (*callback)(Flags)) {
    return callback((Flags){ .mode = 2, .armed = 1 });
}
"#;
const DEPENDENCY: &str = r#"(use aba/def) (use aba/io)
(depends-on callbacks {:c-library "libcallbacks.so" :header "callbacks.h"})"#;
const APPLY: &str = r#"@[unsafe (extern "C" callbacks "apply")]
(contract apply (c-function))"#;
const APPLY_TWICE: &str = r#"@[unsafe (extern "C" callbacks "apply_twice" :callback-context {:callback 1 :argument 0 :parameter 1})]
(contract apply-twice (c-function))"#;

fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-c-callback-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("callbacks.h"), HEADER).unwrap();
    std::fs::write(dir.join("callbacks.c"), IMPLEMENTATION).unwrap();
    let build = Command::new("cc")
        .current_dir(&dir)
        .args(["-shared", "-fPIC", "callbacks.c", "-o", "libcallbacks.so"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    dir
}

fn aba(name: &str, command: &str, source: &str) -> Output {
    let dir = fixture(name);
    std::fs::write(dir.join("main.aba"), format!("{DEPENDENCY}\n{source}")).unwrap();
    Command::new(env!("CARGO_BIN_EXE_aba"))
        .current_dir(dir)
        .args([command, "--offline", "main.aba"])
        .output()
        .unwrap()
}

fn prints(output: Output, expected: &[u8]) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, expected);
}

#[test]
fn c_callback_rejects_bit_field_records_by_value() {
    let output = aba(
        "bitfields",
        "check",
        r#"@(extern "C" callbacks "Flags")
(contract Flags (c-type))
@[unsafe (extern "C" callbacks "apply_flags")]
(contract apply-flags (c-function))"#,
    );
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        errors.contains("callbacks with bit-field records by value"),
        "{errors}"
    );
}

#[test]
fn c_calls_a_plain_aba_function_that_handles_its_own_errors() {
    prints(
        aba(
            "plain",
            "run",
            &format!(
                r#"{APPLY}
(contract checked [i32] i32)
(def checked (fn [value]
  (match (u8 value)
    (Ok _) (+ value 1)
    (Err _) 0)))
(println (show (unsafe (apply checked 41))))
(println (show (unsafe (apply checked 256))))"#
            ),
        ),
        b"42\n0\n",
    );
}

#[test]
fn c_passes_the_context_back_and_the_callback_keeps_its_state() {
    prints(
        aba(
            "context",
            "run",
            &format!(
                r#"{APPLY_TWICE}
(contract sample [i32] i32)
(def sample (fn [start]
  (var count:i32 start)
  (unsafe (apply-twice
    (fn own [value] (set! count (+ count 1)) (+ count value))
    3))))
(println (show (sample 10)))
(println (show (sample 0)))"#
            ),
        ),
        b"26\n6\n",
    );
}

#[test]
fn c_callback_cannot_capture_without_context() {
    let output = aba(
        "capture",
        "check",
        &format!(
            r#"{APPLY}
(contract failed [i32] i32)
(def failed (fn [offset]
  (unsafe (apply (fn [value] (+ offset value)) 41))))"#
        ),
    );
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("must be a noncapturing Aba function"),
        "{error}"
    );
}

#[test]
fn c_callback_context_must_point_to_the_matching_pointer_slots() {
    let import = APPLY_TWICE.replace(":argument 0", ":argument 1");
    let output = aba("wrong-context", "check", &import);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("identify a callback and a void * slot in each C signature"),
        "{error}"
    );
}

#[test]
fn c_callback_panic_stops_the_host_without_returning_to_c() {
    let output = aba(
        "panic",
        "run",
        &format!(
            r#"{APPLY}
(contract fail [i32] i32)
(def fail (fn [value] (panic "callback failed")))
(unsafe (apply fail 41))
(println "continued after the callback")"#
        ),
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("callback failed"), "{error}");
}

#[test]
fn c_cannot_invoke_a_synchronous_callback_after_the_call() {
    let output = aba(
        "late",
        "run",
        r#"@[unsafe (extern "C" callbacks "remember")]
(contract remember (c-function))
@[unsafe (extern "C" callbacks "invoke_saved")]
(contract invoke-saved (c-function))
(contract add-one [i32] i32)
(def add-one (fn [value] (+ value 1)))
(unsafe (remember add-one))
(println (show (unsafe (invoke-saved 41))))"#,
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("outside its same-thread call"), "{error}");
}
