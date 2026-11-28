use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The installation containing a test library and its public header.
pub(crate) fn fixture() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("aba-native-c-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/c-native/native.c");
        std::fs::write(
            dir.join("native.h"),
            include_str!("../fixtures/c-native/native.h"),
        )
        .expect("copy the fixture's public header");
        let built = Command::new("cc")
            .args(["-shared", "-fPIC", "-pthread", "-O0", "-o"])
            .arg(dir.join("libcfix.so"))
            .arg(&source)
            .status()
            .expect("cc runs: a C compiler is needed to build Aba");
        assert!(built.success(), "the fixture builds");
        dir
    })
}
