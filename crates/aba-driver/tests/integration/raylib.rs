//! An Aba binding owns a Raylib image and lends a bounded view of its pixels.

use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
#[ignore = "set ABA_TEST_RAYLIB to a Raylib installation with include/ and lib/"]
fn raylib_pixels_keep_their_image_alive_and_check_the_index() {
    let installation = PathBuf::from(
        std::env::var_os("ABA_TEST_RAYLIB").expect("set ABA_TEST_RAYLIB to a Raylib installation"),
    )
    .canonicalize()
    .unwrap();
    let dir = std::env::temp_dir().join(format!("aba-raylib-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let binding = include_str!("../fixtures/c-native/raylib-image.aba").replace(
        "RAYLIB_INSTALLATION",
        &format!("{:?}", installation.to_str().unwrap()),
    );
    std::fs::write(dir.join("raylib-image.aba"), binding).unwrap();

    let ran = aba(
        &dir,
        "run",
        r#"(def image (try (images/open)))
(def view (images/pixels image))
(println (show (try (images/pixel-at view 3))))
(println (show (images/pixel-at view 4)))
(Ok nil)"#,
    );
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(
        ran.stdout,
        b"(Color :r 23 :g 47 :b 89 :a 255)\n(Err \"pixel is out of bounds\")\nreleased image\n(Ok nil)\n"
    );

    for body in [
        r#"(def image (try (images/open)))
(def view (images/pixels image))
(images/unload image)
(println (show (images/pixel-at view 0)))
(Ok nil)"#,
        r#"(def image (try (images/open)))
(images/unload image)
(images/unload image)
(Ok nil)"#,
    ] {
        let checked = aba(&dir, "check", body);
        let stderr = String::from_utf8_lossy(&checked.stderr);
        assert!(!checked.status.success(), "{body}");
        assert!(
            stderr.contains("borrowed") || stderr.contains("moved"),
            "{stderr}"
        );
    }
}

fn aba(dir: &Path, operation: &str, body: &str) -> std::process::Output {
    std::fs::write(
        dir.join("example.aba"),
        format!(
            "(use aba/def) (use aba/io)\n(import raylib-image :as images)\n\
             (contract run [] Result<nil str>)\n(def run (fn [] {body}))\n(println (show (run)))\n"
        ),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_aba"))
        .current_dir(dir)
        .args([operation, "--offline", "example.aba"])
        .output()
        .unwrap()
}
