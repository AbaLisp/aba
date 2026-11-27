//! Aba and Rust call each other with no glue written by hand: an Aba
//! program calls a function of a crate from crates.io, and a Rust program
//! calls the functions of an Aba file.

use std::path::{Path, PathBuf};
use std::process::Command;

use aba_core::errors::codes::Code;

/// A folder of this test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-interop-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

fn aba(args: &[&str], dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("aba runs")
}

#[test]
fn an_aba_program_calls_a_function_of_a_crate_from_crates_io() {
    let dir = folder("crate");
    let file = dir.join("distance.aba");
    std::fs::write(
        &file,
        r#"(use aba/def) (use aba/io)
@(extern "Rust" "strsim 0.11" "strsim::levenshtein")
(contract edits [str str] usize "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" "sitting")))
"#,
    )
    .expect("the program");
    let ran = aba(&[file.to_str().expect("a UTF-8 path")], &dir);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "3\n", "{errors}");
    assert_eq!(ran.status.code(), Some(0), "{errors}");
}

/// What `aba` says of the program `source`, saved as `distance.aba` in a
/// folder of its own, which it refuses.
fn refusal_of(name: &str, source: &str) -> String {
    let dir = folder(name);
    let file = dir.join("distance.aba");
    std::fs::write(&file, source).expect("the program");
    let ran = aba(&[file.to_str().expect("a UTF-8 path")], &dir);
    let errors = String::from_utf8_lossy(&ran.stderr).to_string();
    assert_eq!(ran.status.code(), Some(1), "{errors}");
    errors
}

// rustc finds that a contract does not say what the crate's function
// takes or gives. That is the program's error, at its contract, and not
// at whatever was written before it, as a function of a library.
#[test]
fn a_crate_function_contract_with_another_number_type_is_refused_at_the_contract() {
    let errors = refusal_of(
        "crate-gives",
        r#"(use aba/def) (use aba/io) (use aba/compare)
@(extern "Rust" "strsim 0.11" "strsim::levenshtein")
(contract edits [str str] u64 "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" "sitting")))
"#,
    );
    let mismatch = format!("error[{}]", Code::ContractMismatch.id());
    assert!(errors.contains(&mismatch), "{errors}");
    assert!(errors.contains("distance.aba:3:1"), "{errors}");
    assert!(errors.contains("`u64`"), "{errors}");
    assert!(
        errors.contains("`strsim::levenshtein` gives `usize`"),
        "{errors}"
    );
    assert!(errors.contains("help: write `usize`"), "{errors}");
    assert!(!errors.contains("compare.aba"), "{errors}");
    assert!(!errors.contains("fault in Aba"), "{errors}");
}

#[test]
fn a_crate_function_contract_with_another_parameter_type_is_refused_at_the_contract() {
    let errors = refusal_of(
        "crate-takes",
        r#"(use aba/def) (use aba/io) (use aba/compare)
@(extern "Rust" "strsim 0.11" "strsim::levenshtein")
(contract edits [str i64] usize "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" 7)))
"#,
    );
    let mismatch = format!("error[{}]", Code::ContractMismatch.id());
    assert!(errors.contains(&mismatch), "{errors}");
    assert!(errors.contains("distance.aba:3:1"), "{errors}");
    assert!(errors.contains("`i64`"), "{errors}");
    assert!(
        errors.contains("`strsim::levenshtein` takes `&str`"),
        "{errors}"
    );
    assert!(!errors.contains("fault in Aba"), "{errors}");
}

#[test]
fn a_rust_program_calls_the_functions_of_an_aba_file() {
    let dir = folder("library");
    std::fs::write(
        dir.join("greet.aba"),
        r#"(use aba/def) (use aba/io) (use aba/compare) (use aba/utf8)
(contract Point (struct [x:i64 y:i64]) "A point.")
(contract shout [str] str "The text, louder.")
(defn shout [s] (do (var out (own-text s)) (append! out "!") (clone (text-view out))))
(contract far? [Point] bool "Whether a point is far from the start.")
(defn far? [p] (> (+ (get p :x) (get p :y)) 10))
"#,
    )
    .expect("the Aba file");
    // the Aba file as a Rust module, which the Rust program takes in
    let emitted = aba(&["emit", "--lib", "greet.aba"], &dir);
    assert_eq!(
        emitted.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    std::fs::write(dir.join("greet.rs"), &emitted.stdout).expect("the module");
    std::fs::write(
        dir.join("main.rs"),
        r#"#[path = "greet.rs"]
mod greet;

fn main() {
    println!("{}", greet::shout(&String::from("hi")));
    println!("{}", greet::far_q(&greet::Point { x: 7, y: 9 }));
}
"#,
    )
    .expect("the Rust program");
    let rustc = aba2rs::Rustc::find().expect("rustc is installed: Aba needs it");
    let built = Command::new(rustc.path())
        .args(["--edition", "2021", "-o", "main", "main.rs"])
        .current_dir(&dir)
        .output()
        .expect("rustc runs");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(dir.join("main"))
        .output()
        .expect("the program runs");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "hi!\ntrue\n");
}

#[test]
fn check_run_and_build_one_setup_script() {
    let dir = folder("setup");
    let script = include_str!("../../../../examples/setup.aba");
    let source = dir.join("setup.aba");
    let config = dir.join("config.txt");
    std::fs::write(&source, script).unwrap();
    std::fs::write(&config, "enable").unwrap();

    let clean_aba = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_aba"))
            .args(args)
            .current_dir(&dir)
            .env_remove("ABA_PATH")
            .output()
            .unwrap()
    };
    let checked = clean_aba(&["check", "setup.aba"]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(checked.stdout.is_empty());
    assert!(!dir.join("setup").exists());

    let ran = clean_aba(&["run", "--offline", "setup.aba"]);
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let expected = "Reading configuration\n1\nSetup complete\n";
    assert_eq!(String::from_utf8_lossy(&ran.stdout), expected);

    let built = clean_aba(&["build", "--offline", "setup.aba"]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(built.stdout.is_empty());
    let executable = dir.join(format!("setup{}", std::env::consts::EXE_SUFFIX));
    let run_directly = || {
        Command::new(&executable)
            .env_remove("PATH")
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let ran = run_directly();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ran.stdout), expected);

    std::fs::remove_file(&config).unwrap();
    let ran = run_directly();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "Reading configuration\nConfiguration unavailable; using defaults\nSetup complete\n"
    );

    std::fs::write(&source, script.replace("str] usize", "str] bool")).unwrap();
    let refused = clean_aba(&["check", "--offline", "setup.aba"]);
    let errors = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{errors}");
    assert!(refused.stdout.is_empty());
    assert!(errors.contains(&Code::ContractMismatch.id()), "{errors}");
    assert!(errors.contains("setup.aba:16:1"), "{errors}");
}

#[test]
fn named_dependency_keeps_rust_values_and_typed_errors() {
    let dir = folder("typed-dependency");
    let crate_dir = dir.join("scripts/fixture");
    std::fs::create_dir_all(crate_dir.join("src")).unwrap();
    std::fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"setup-fixture\"\nversion = \"1.0.0\"\nedition = \"2021\"\n[lib]\nname = \"fixture_library\"\n",
    ).unwrap();
    std::fs::write(
        crate_dir.join("src/lib.rs"),
        r#"
pub struct Config(i32);
pub struct Invalid;
impl Config {
    pub fn parse(text: &str) -> Result<Self, Invalid> {
        text.parse().map(Self).map_err(|_| Invalid)
    }
    pub fn number(&self) -> Option<i32> {
        Some(self.0)
    }
}
impl Invalid {
    pub fn code(&self) -> i32 { 42 }
}
"#,
    )
    .unwrap();
    let script = dir.join("scripts/read.aba");
    let source = r#"(use aba/io)
(depends-on settings {:crate "setup-fixture" :path "fixture"})
@(extern "Rust" settings "Config")
(contract Config (rust-type))
@(extern "Rust" settings "Invalid")
(contract Invalid (rust-type))
@(extern "Rust" settings "Config::parse")
(contract parse-config [str] Result<Config Invalid>)
@(extern "Rust" settings "Config::number")
(contract config-number [Config] Option<i32>)
@(extern "Rust" settings "Invalid::code")
(contract error-code [Invalid] i32)
(match (parse-config "17")
  (Ok config) (match (config-number config)
                (Some n) (println (show n))
                None (println "missing"))
  (Err error) (println (show (error-code error))))
(match (parse-config "invalid")
  (Ok _) (println "unexpected")
  (Err error) (println (show (error-code error))))"#;
    std::fs::write(&script, source).unwrap();
    let ran = aba(&["run", "--offline", "scripts/read.aba"], &dir);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(0), "{errors}");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "17\n42\n");

    std::fs::write(&script, source.replace("Option<i32>", "Option<i64>")).unwrap();
    let refused = aba(&["check", "--offline", "scripts/read.aba"], &dir);
    let errors = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{errors}");
    assert!(errors.contains(&Code::ContractMismatch.id()), "{errors}");
    assert!(errors.contains("read.aba:10:1"), "{errors}");
}

#[test]
fn a_script_saves_and_refreshes_a_lockfile_only_when_requested() {
    let dir = folder("lockfile");
    let config = dir.join("save");
    let script = dir.join("setup.aba");
    let other = dir.join("other.aba");
    let lock = dir.join("setup.aba.lock");
    let other_lock = dir.join("other.aba.lock");
    let _ = std::fs::remove_file(&lock);
    let _ = std::fs::remove_file(&other_lock);
    let _ = std::fs::remove_file(&config);
    let crate_dir = dir.join("fixture");
    std::fs::create_dir_all(crate_dir.join("src")).unwrap();
    let manifest = crate_dir.join("Cargo.toml");
    let write_manifest = |version| {
        std::fs::write(
            &manifest,
            format!(
                "[package]\nname = \"lock-fixture\"\nversion = \"{version}\"\nedition = \"2021\"\n"
            ),
        )
        .unwrap();
    };
    write_manifest("1.0.0");
    std::fs::write(crate_dir.join("src/lib.rs"), "").unwrap();
    let source = r#"(use aba/fs)
(use aba/io)
(depends-on local {:crate "lock-fixture" :path "fixture"})
(gen-lock? false)
(match (read-text "save")
  (Ok _) (do (gen-lock? true) nil)
  (Err _) nil)
(println "ran")"#;
    std::fs::write(&script, source).unwrap();
    std::fs::write(&other, source).unwrap();

    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_aba"))
            .args(args)
            .env("ABA_BUILT", dir.join("cache"))
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    assert_eq!(run(&["setup.aba"]).stdout, b"ran\n");
    assert!(!lock.exists());

    std::fs::write(&config, "").unwrap();
    assert!(run(&["check", "--offline", "setup.aba"]).stdout.is_empty());
    assert!(run(&["build", "--offline", "setup.aba"]).stdout.is_empty());
    assert!(!lock.exists());
    let executable = dir.join(format!("setup{}", std::env::consts::EXE_SUFFIX));
    let standalone = Command::new(executable).current_dir(&dir).output().unwrap();
    assert!(
        String::from_utf8_lossy(&standalone.stderr)
            .contains("source build's lockfile is unavailable")
    );
    assert!(!lock.exists());

    assert_eq!(run(&["run", "--offline", "setup.aba"]).stdout, b"ran\n");
    let pinned = std::fs::read_to_string(&lock).unwrap();
    assert!(pinned.contains("version = \"1.0.0\""));
    assert_eq!(run(&["run", "--offline", "setup.aba"]).stdout, b"ran\n");
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), pinned);
    assert!(!other_lock.exists());
    run(&["run", "--offline", "other.aba"]);
    assert!(other_lock.is_file());

    write_manifest("2.0.0");
    let stale = aba(&["run", "--offline", "setup.aba"], &dir);
    assert_eq!(stale.status.code(), Some(1));
    assert!(stale.stdout.is_empty());
    let errors = String::from_utf8_lossy(&stale.stderr);
    assert!(errors.contains("saved lockfile is stale"), "{errors}");
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), pinned);
    assert!(
        run(&["deps", "update", "--offline", "setup.aba"])
            .stdout
            .is_empty()
    );
    let updated = std::fs::read_to_string(&lock).unwrap();
    assert!(updated.contains("version = \"2.0.0\""));
    assert_eq!(std::fs::read_to_string(&other_lock).unwrap(), pinned);
    assert_eq!(run(&["run", "--offline", "setup.aba"]).stdout, b"ran\n");
}

#[test]
fn offline_dependency_resolution_reports_an_uncached_registry_package() {
    let dir = folder("offline-missing");
    std::fs::write(
        dir.join("main.aba"),
        r#"
(depends-on fixture {:crate "aba-offline-uncached-fixture" :version "1"})
"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(["check", "--offline", "main.aba"])
        .env("CARGO_HOME", dir.join("cargo-home"))
        .env("ABA_BUILT", dir.join("build-cache"))
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("aba-offline-uncached-fixture"), "{errors}");
    assert!(errors.contains("offline"), "{errors}");
}

#[test]
fn unsafe_rust_functions_are_refused_at_the_extern_contract() {
    let errors = refusal_of(
        "unsafe-rust",
        r#"@(extern "Rust" std "mem::zeroed")
(contract make-value [] i32)
(make-value)"#,
    );
    assert!(errors.contains(&Code::ContractMismatch.id()), "{errors}");
    assert!(errors.contains("unsafe"), "{errors}");
    assert!(errors.contains("distance.aba:2:1"), "{errors}");
}

#[test]
fn named_rust_externs_preserve_the_lifetime_of_borrowed_results() {
    let dir = folder("rust-lifetime");
    std::fs::write(
        dir.join("main.aba"),
        r#"
(use aba/io)
(use aba/utf8)
@(extern "Rust" std "convert::identity")
(contract identity [Ref<^a String>] Ref<^a String>)
(def text (own-text "borrowed"))
(println (text-view (identity text)))
"#,
    )
    .unwrap();
    let output = aba(&["main.aba"], &dir);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"borrowed\n");
}

#[test]
fn named_rust_externs_cannot_coerce_owned_string_arguments() {
    let errors = refusal_of(
        "rust-string-coercion",
        r#"@(extern "Rust" std "primitive::str::len")
(contract text-length [String] usize)"#,
    );
    assert!(errors.contains(&Code::ContractMismatch.id()), "{errors}");
    assert!(errors.contains("distance.aba:2:1"), "{errors}");
}

#[cfg(unix)]
#[test]
fn lockfile_function_text_does_not_trigger_cargo() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = folder("lockfile-literal");
    std::fs::write(dir.join("main.aba"), "(def text \"rt::gen_lock\")").unwrap();
    let toolchain = dir.join("toolchain");
    std::fs::create_dir_all(&toolchain).unwrap();
    let rustc = toolchain.join("rustc");
    if !rustc.exists() {
        symlink(aba2rs::Rustc::find().unwrap().path(), &rustc).unwrap();
    }
    let cargo = toolchain.join("cargo");
    std::fs::write(
        &cargo,
        "#!/bin/sh\necho unexpected Cargo invocation >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(["check", "main.aba"])
        .env("ABA_RUSTC", rustc)
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn overlapping_registry_requirements_can_use_different_source_names() {
    let dir = folder("registry-aliases");
    std::fs::write(
        dir.join("main.aba"),
        r#"
(use aba/io)
(depends-on first {:crate "strsim" :version "0.11"})
(depends-on second {:crate "strsim" :version "0.11.1"})
@(extern "Rust" first "levenshtein")
(contract edits [str str] usize)
@(extern "Rust" second "levenshtein")
(contract other-edits [str str] usize)
(println (show (+ (edits "a" "b") (other-edits "c" "d"))))
"#,
    )
    .unwrap();
    let output = aba(&["main.aba"], &dir);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"2\n");
}

#[test]
fn rust_text_views_can_be_read_without_taking_their_owner() {
    let dir = folder("rust-text-view");
    std::fs::write(
        dir.join("main.aba"),
        r#"(use aba/def)
(use aba/io)
(use aba/utf8)
@(extern "Rust" std "string::String::as_str")
(contract rust-view [String] Ref<str>)
@(extern "Rust" std "clone::Clone::clone")
(contract rust-copy [Ref<String>] String)
(contract Record<^a T> (struct [label:T view:Ref<^a T>]) "A label and a borrowed view.")
(contract Views<^a T> (variant End (Next Ref<^a T> Views<^a T>)) "Borrowed views.")
(def text (own-text "résumé"))
(def view (rust-view text))
(println view)
(def record:Record<str> (Record :label "label" :view view))
(def copied (clone record))
(println (get copied :label))
(println (get copied :view))
(def views:Views<str> (Views/Next view Views/End))
(println (show (clone views)))
(println (text-view (rust-copy text)))"#,
    )
    .unwrap();

    let output = aba(&["main.aba"], &dir);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        "résumé\nlabel\nrésumé\n(Views/Next \"résumé\" Views/End)\nrésumé\n".as_bytes()
    );
}

#[test]
fn rust_text_views_cannot_outlive_their_owner() {
    let errors = refusal_of(
        "rust-dangling-text-view",
        r#"(use aba/def)
(use aba/utf8)
@(extern "Rust" std "string::String::as_str")
(contract rust-view [String] Ref<str>)
(contract dangling [String] Ref<str>)
(defn dangling [anchor]
  (def text (own-text "local"))
  (rust-view text))"#,
    );
    assert!(
        errors.contains("a borrow of a value that ends with the call"),
        "{errors}"
    );
    assert!(errors.contains(&Code::BorrowConflict.id()), "{errors}");
    assert!(!errors.contains(&Code::ContractMismatch.id()), "{errors}");
    assert!(errors.contains("distance.aba:8:"), "{errors}");
}
