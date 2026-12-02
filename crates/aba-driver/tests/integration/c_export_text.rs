//! A C caller uses text returned by an Aba library.

use std::process::Command;

#[test]
fn c_consumer_reads_drops_and_checks_exported_text() {
    let dir = std::env::temp_dir().join(format!("aba-c-export-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("text_demo.aba"),
        r#"(use aba/def)
(use aba/compare)
(use aba/flow)
(use aba/io)
(use aba/utf8)
@(extern "C")
(contract Text (struct [case:i32 default:i32 float:i32]))
@(export [c])
(contract echo-tag [own Text] Text)
(def echo-tag (fn [text] text))
@(export [c])
(contract decorate [str] Result<String str>)
(def decorate (fn [text]
  (if (== text "panic") (panic "text fixture panic")
  (if (== text "reject") (Err "text fixture error")
    (do
      (var output (own-text text))
      (append! output "!")
      (Ok output))))))
"#,
    )
    .unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_aba"))
        .current_dir(&dir)
        .args(["build", "--lib", "--offline", "text_demo.aba"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    std::fs::write(
        dir.join("consumer.c"),
        r#"#include "text_demo.h"
#include <assert.h>
#include <string.h>

int main(void) {
    AbaRecord_Text value = aba_echo_tag((AbaRecord_Text){ .case_ = 7, .default_ = 8, .float_ = 9 });
    assert(value.case_ == 7 && value.default_ == 8 && value.float_ == 9);
    const unsigned char input[] = { 'h', 0xc3, 0xa9, 0 };
    const unsigned char expected[] = { 'h', 0xc3, 0xa9, 0, '!' };
    AbaText *text = NULL;
    assert(aba_decorate((AbaTextView){ input, sizeof input }, &text) == ABA_OK);
    assert(text != NULL);
    AbaTextView view = aba_text_view(text);
    assert(view.len == sizeof expected);
    assert(memcmp(view.data, expected, view.len) == 0);

    const unsigned char invalid[] = { 0xff };
    AbaText *unchanged = text;
    assert(aba_decorate((AbaTextView){ invalid, sizeof invalid }, &unchanged) == ABA_INVALID_UTF8);
    assert(unchanged == text);
    assert(aba_decorate((AbaTextView){ (const unsigned char *)"reject", 6 }, &unchanged) == ABA_ERROR);
    assert(unchanged == text);
    assert(aba_decorate((AbaTextView){ (const unsigned char *)"panic", 5 }, &unchanged) == ABA_PANIC);
    assert(unchanged == text);
    aba_text_drop(text);

    assert(aba_decorate((AbaTextView){ NULL, 0 }, &text) == ABA_OK);
    view = aba_text_view(text);
    assert(view.len == 1 && view.data[0] == '!');
    aba_text_drop(text);
    return 0;
}

"#,
    )
    .unwrap();
    let compiled = Command::new("cc")
        .current_dir(&dir)
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "consumer.c"])
        .arg(format!(
            "./{}text_demo{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        ))
        .arg(format!("-Wl,-rpath,{}", dir.display()))
        .args(["-o", "consumer"])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let ran = Command::new(dir.join("consumer"))
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{:?}: {}",
        ran.status,
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[test]
fn owned_text_helper_collisions_are_reported_at_the_export_contract() {
    let dir = std::env::temp_dir().join(format!("aba-c-export-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("names.aba"),
        r#"(use aba/def)
(use aba/utf8)
@(export [c])
(contract text_drop [i32] i32)
(def text_drop (fn [value] value))
@(export [c])
(contract text_view [str] String)
(def text_view (fn [value] (own-text value)))
"#,
    )
    .unwrap();
    for args in [vec!["check"], vec!["build", "--lib"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_aba"))
            .current_dir(&dir)
            .args(args)
            .args(["--offline", "names.aba"])
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{errors}");
        for symbol in ["aba_text_drop", "aba_text_view"] {
            assert!(
                errors.contains(&format!(
                    "C export `{symbol}` conflicts with an owned-text helper"
                )),
                "{errors}"
            );
        }
    }
}

#[test]
fn a_rejected_export_does_not_reserve_its_c_symbol_or_record_name() {
    let dir = std::env::temp_dir().join(format!("aba-c-export-rejected-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("names.aba"),
        r#"(use aba/def)
@(extern "C") (contract Point-X (struct [x:i32]))
@(extern "C") (contract Point_X (struct [y:i32]))
@(export [c])
(contract same-name [Point-X] Array<i32 2>)
(def same-name (fn [point] [1 2]))
@(export [c])
(contract same_name [] i32)
(def same_name (fn [] 42))
@(export [c])
(contract valid [Point_X] i32)
(def valid (fn [point] (get point :y)))
"#,
    )
    .unwrap();

    for args in [vec!["check"], vec!["build", "--lib"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_aba"))
            .current_dir(&dir)
            .args(args)
            .args(["--offline", "names.aba"])
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{errors}");
        assert!(
            errors.contains("C exports cannot return `Array<i32 2>`"),
            "{errors}"
        );
        assert!(!errors.contains("more than one C export"), "{errors}");
        assert!(!errors.contains("C exports cannot take"), "{errors}");
    }
}
