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
(depends-on distance {:crate "strsim" :version "0.11"})
@(extern "Rust" distance "levenshtein")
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
(depends-on distance {:crate "strsim" :version "0.11"})
@(extern "Rust" distance "levenshtein")
(contract edits [str str] u64 "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" "sitting")))
"#,
    );
    let mismatch = format!("error[{}]", Code::ContractMismatch.id());
    assert!(errors.contains(&mismatch), "{errors}");
    assert!(errors.contains("distance.aba:4:1"), "{errors}");
    assert!(errors.contains("[str str] u64"), "{errors}");
    assert!(errors.contains("levenshtein"), "{errors}");
    assert!(errors.contains("does not match"), "{errors}");
    assert!(!errors.contains("compare.aba"), "{errors}");
    assert!(!errors.contains("fault in Aba"), "{errors}");
}

#[test]
fn a_crate_function_contract_with_another_parameter_type_is_refused_at_the_contract() {
    let errors = refusal_of(
        "crate-takes",
        r#"(use aba/def) (use aba/io) (use aba/compare)
(depends-on distance {:crate "strsim" :version "0.11"})
@(extern "Rust" distance "levenshtein")
(contract edits [str i64] usize "How many one-letter edits turn one text into the other.")
(println (show (edits "kitten" 7)))
"#,
    );
    let mismatch = format!("error[{}]", Code::ContractMismatch.id());
    assert!(errors.contains(&mismatch), "{errors}");
    assert!(errors.contains("distance.aba:4:1"), "{errors}");
    assert!(errors.contains("[str i64] usize"), "{errors}");
    assert!(errors.contains("levenshtein"), "{errors}");
    assert!(errors.contains("does not match"), "{errors}");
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
(def shout (fn [s] (do (var out (own-text s)) (append! out "!") (clone (text-view out)))))
(contract far? [Point] bool "Whether a point is far from the start.")
(def far? (fn [p] (> (+ (get p :x) (get p :y)) 10)))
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
    let rustc = aba_driver::toolchain::Rustc::find().expect("rustc is installed: Aba needs it");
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
    let contract_line = script
        .lines()
        .position(|line| line.starts_with("(contract edits "))
        .unwrap()
        + 1;
    assert!(
        errors.contains(&format!("setup.aba:{contract_line}:1")),
        "{errors}"
    );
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
        symlink(aba_driver::toolchain::Rustc::find().unwrap().path(), &rustc).unwrap();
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
(def dangling (fn [anchor]
  (def text (own-text "local"))
  (rust-view text)))"#,
    );
    assert!(
        errors.contains("a borrow of a value that ends with the call"),
        "{errors}"
    );
    assert!(errors.contains(&Code::BorrowConflict.id()), "{errors}");
    assert!(!errors.contains(&Code::ContractMismatch.id()), "{errors}");
    assert!(errors.contains("distance.aba:8:"), "{errors}");
}

#[test]
fn a_c_program_calls_an_aba_export_with_a_record_by_value() {
    let dir = folder("c-export-record");
    std::fs::write(
        dir.join("points.aba"),
        r#"(use aba/def)
@(extern "C")
(contract Point (struct [x:f32 y:f32]))
@(export [c])
(contract shift [Point f32] Point)
(def shift (fn [point dx] (Point :x (+ (get point :x) dx) :y (get point :y))))
"#,
    )
    .unwrap();
    let built = aba(&["build", "--lib", "--offline", "points.aba"], &dir);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    std::fs::write(
        dir.join("consumer.c"),
        r#"#include "points.h"

int main(void) {
    AbaPoint output = aba_shift((AbaPoint){.x = 3.0f, .y = 7.0f}, 2.0f);
    return output.x == 5.0f && output.y == 7.0f ? 0 : 1;
}
"#,
    )
    .unwrap();
    let compiled = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "consumer.c"])
        .args(["-L.", "-lpoints", "-o", "consumer"])
        .current_dir(&dir)
        .output()
        .expect("cc runs");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let ran = Command::new(dir.join("consumer"))
        .env("LD_LIBRARY_PATH", &dir)
        .env("DYLD_LIBRARY_PATH", &dir)
        .output()
        .expect("the C consumer runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[test]
fn a_c_export_rejects_an_aba_only_type_at_its_contract() {
    let dir = folder("c-export-unsupported");
    std::fs::write(
        dir.join("unsupported.aba"),
        r#"(use aba/def)
@(export [c])
(contract global-values [] Array<i32 3>)
(def global-values (fn [] [1 2 3]))
"#,
    )
    .unwrap();
    let result = aba(&["check", "--offline", "unsupported.aba"], &dir);
    let errors = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{errors}");
    assert!(errors.contains("unsupported.aba:3:1"), "{errors}");
    assert!(
        errors.contains("C exports cannot return `Array<i32 3>`"),
        "{errors}"
    );
}

#[test]
fn foreign_exports_require_valid_explicit_destinations() {
    for (index, (annotation, expected)) in [
        ("@(export)", "list of foreign export destinations"),
        ("@(export [])", "at least one destination"),
        ("@(export [rust])", "unknown export destination `rust`"),
        ("@(export [c c])", "duplicate export destination `c`"),
        ("@(export \"C\")", "@(export [c])"),
        ("@export", "@public"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{annotation} (contract sample [] i32)");
        let errors = refusal_of(&format!("destination-{index}"), &source);
        assert!(errors.contains(expected), "{errors}");
    }
}

#[test]
fn a_c_export_alias_reports_its_use_and_template() {
    let errors = refusal_of(
        "c-export-alias-unsupported",
        r#"(use aba/def)
(defannotation exported :on [function-contract] [] `[(export [c])])
@exported
(contract unsupported [] Array<i32 3>)
(def unsupported (fn [] [1 2 3]))
"#,
    );
    assert!(
        errors.contains("C exports cannot return `Array<i32 3>`"),
        "{errors}"
    );
    assert!(errors.contains("distance.aba:3:2"), "{errors}");
    assert!(
        errors.contains("macro template at") && errors.contains("distance.aba:2:"),
        "{errors}"
    );

    let errors = refusal_of(
        "c-export-alias-bad-argument",
        r#"(defannotation selected :on [function-contract] [target] `[(export [,target])])
@(selected other)
(contract unsupported [] i32)
"#,
    );
    assert!(
        errors.contains("unknown export destination `other`")
            && errors.contains("macro template at"),
        "{errors}"
    );
}

#[test]
fn a_contract_file_separates_foreign_exports_and_aba_visibility() {
    let dir = folder("foreign-visibility");
    let contracts = dir.join("ports.contracts.aba");
    let body = dir.join("ports.aba");
    let main = dir.join("main.aba");
    let source = r#"@(export [c]) (contract foreign [] i32)
@[public (export [c])] (contract both [] i32)
@public (contract aba-only [] i32)
"#;
    std::fs::write(&contracts, source).unwrap();
    std::fs::write(
        &body,
        "(use aba/def) (def foreign (fn [] 1)) (def both (fn [] 2)) (def aba-only (fn [] 3))",
    )
    .unwrap();
    std::fs::write(&main, "(import ports) (ports/both) (ports/aba-only)").unwrap();
    let output = aba(&["check", "--offline", "main.aba"], &dir);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    std::fs::write(&main, "(import ports) (ports/foreign)").unwrap();
    let output = aba(&["check", "--offline", "main.aba"], &dir);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{errors}");
    assert!(
        errors.contains("`ports/foreign`") && errors.contains("` is private"),
        "{errors}"
    );

    std::fs::write(&contracts, "").unwrap();
    std::fs::write(&body, "@(export [c]) (contract foreign [] i32)").unwrap();
    let errors = aba(&["check", "--offline", "main.aba"], &dir).stderr;
    assert!(String::from_utf8_lossy(&errors).contains("belong in the module's contract file"));
}

#[test]
fn check_rejects_a_c_export_without_a_definition() {
    let dir = folder("missing-c-export");
    std::fs::write(
        dir.join("missing.aba"),
        "@(export [c])\n(contract missing [] i32)\n",
    )
    .unwrap();
    let checked = aba(&["check", "--offline", "missing.aba"], &dir);
    let errors = String::from_utf8_lossy(&checked.stderr);
    assert!(!checked.status.success());
    assert!(
        errors.contains("needs an Aba function definition"),
        "{errors}"
    );
    assert!(errors.contains("missing.aba:2:1"), "{errors}");
}

#[test]
fn a_failed_header_install_leaves_the_previous_library_in_place() {
    let dir = folder("c-export-install");
    std::fs::write(
        dir.join("answer.aba"),
        "(use aba/def)\n@(export [c])\n(contract answer [] i32)\n(def answer (fn [] 42))\n",
    )
    .unwrap();
    std::fs::create_dir(dir.join("answer.h")).unwrap();
    let library = dir.join(format!(
        "{}answer{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    std::fs::write(&library, b"previous library").unwrap();
    let built = aba(&["build", "--lib", "--offline", "answer.aba"], &dir);
    assert!(!built.status.success());
    let errors = String::from_utf8_lossy(&built.stderr);
    assert!(
        errors.contains("header output is not a regular file"),
        "{errors}"
    );
    assert_eq!(std::fs::read(library).unwrap(), b"previous library");
}

const C_POINT_DEPENDENCY: &str =
    r#"(depends-on point {:c-library "libpoint.so" :header "point.h" :c-flags ["-DPOINT_WIDE"]})"#;
const C_POINT_IMPORT: &str = r#"@(extern "C" point "Point")
(contract Point (c-type))"#;
const C_POINT_MOVE: &str = r#"@(extern "C" point "Delta")
(contract Delta (c-type))
@[(extern "C" point "move_point") unsafe]
(contract move-point (c-function))"#;

fn make_c_point_library(name: &str) -> PathBuf {
    let dir = folder(name);
    std::fs::write(
        dir.join("point.h"),
        r#"typedef struct { int x; int y; } Point;
typedef Point Position;
typedef struct { int x; int y; } Velocity;
typedef struct __attribute__((packed)) { int x; int y; } Packed;
#ifdef POINT_WIDE
typedef long Delta;
#else
typedef int Delta;
#endif
Point move_point(Position point, Delta delta);
int header_only(void);
int object_export(void);
Delta installed_delta(void);
"#,
    )
    .unwrap();
    std::fs::write(dir.join("object.c"), "int object_export = 42;").unwrap();
    std::fs::write(
        dir.join("point.c"),
        "#include \"point.h\"\nPoint move_point(Position point, Delta delta) { point.x += (int)delta; return point; }\nDelta installed_delta(void) { return 4294967296L; }",
    )
    .unwrap();
    let build = Command::new("cc")
        .current_dir(&dir)
        .args([
            "-shared",
            "-fPIC",
            "-g",
            "-DPOINT_WIDE",
            "point.c",
            "object.c",
            "-o",
            "libpoint.so",
        ])
        .output()
        .expect("compile the C fixture");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    dir
}

#[test]
fn c_header_supplies_an_imported_record_and_function_signature() {
    let dir = make_c_point_library("c-header");
    std::fs::write(
        dir.join("point.aba"),
        format!(
            r#"(use aba/def) (use aba/io)
{C_POINT_DEPENDENCY}
{C_POINT_IMPORT}
{}
@(extern "C" point-alias "Position")
(contract Position (c-type))
{C_POINT_MOVE}
(contract moved [Position i64] Point)
(def moved (fn [point delta] (unsafe (move-point point delta))))
(println (show (get (moved (Point :x 3 :y 9) 5) :x)))"#,
            C_POINT_DEPENDENCY.replacen("point {", "point-alias {", 1)
        ),
    )
    .unwrap();
    let ran = aba(&["run", "--offline", "point.aba"], &dir);
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, b"8\n");
}

#[test]
fn two_modules_import_the_same_c_type_through_different_typedefs() {
    let dir = make_c_point_library("c-typedef-modules");
    std::fs::write(
        dir.join("first.aba"),
        format!(
            r#"(use aba/def)
{C_POINT_DEPENDENCY}
@[public (extern "C" point "Point")]
(contract Point (c-type))
{C_POINT_MOVE}
@public
(contract moved [Point i64] i32)
(def moved (fn [point delta] (get (unsafe (move-point point delta)) :x)))"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("second.aba"),
        format!(
            r#"{C_POINT_DEPENDENCY}
@[public (extern "C" point "Position")]
(contract Position (c-type))"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("main.aba"),
        r#"(use aba/io)
(import first)
(import second)
(println (show (first/moved (second/Position :x 3 :y 9) 5)))"#,
    )
    .unwrap();
    let ran = aba(&["run", "--offline", "main.aba"], &dir);
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, b"8\n");
}

#[test]
fn header_contracts_reject_unsafe_or_incompatible_calls_before_running() {
    let dir = make_c_point_library("c-header-check");
    let cases = [
        (C_POINT_MOVE.to_owned(), "C type `Position` is not imported"),
        (
            format!(
                r#"{C_POINT_IMPORT}
@[unsafe (extern "C" point "move_point")]
(contract move-point (c-function))"#
            ),
            "C type `Delta` is not imported",
        ),
        (
            format!("{C_POINT_IMPORT}\n{C_POINT_MOVE}\n(move-point (Point :x 1 :y 2) 3)"),
            "`move-point` is unsafe",
        ),
        (
            format!("{C_POINT_IMPORT}\n{C_POINT_MOVE}\n(def escaped move-point)"),
            "`move-point` is unsafe",
        ),
        (
            format!(
                r#"{C_POINT_IMPORT}
@(extern "C" point "Velocity")
(contract Velocity (c-type))
{C_POINT_MOVE}
(unsafe (move-point (Velocity :x 1 :y 2) 3))
"#
            ),
            "expected `Point`, found `Velocity`",
        ),
        (
            r#"@(extern "C" point "Packed")
(contract Packed (c-type))
"#
            .to_owned(),
            "unsupported C field layout",
        ),
        (
            r#"@[unsafe (extern "C" point "header_only")]
(contract header-only (c-function))
"#
            .to_owned(),
            "point.aba:1:1",
        ),
        (
            r#"@[unsafe (extern "C" point "object_export")]
(contract object-export (c-function))
"#
            .to_owned(),
            "non-function symbol",
        ),
    ];
    for (source, expected) in cases {
        std::fs::write(
            dir.join("point.aba"),
            format!("{C_POINT_DEPENDENCY}\n{source}"),
        )
        .unwrap();
        let checked = aba(&["check", "--offline", "point.aba"], &dir);
        let errors = String::from_utf8_lossy(&checked.stderr);
        assert!(!checked.status.success(), "accepted {source}");
        assert!(errors.contains(expected), "{errors}");
    }
    std::fs::write(
        dir.join("point.aba"),
        r#"(depends-on point {:c-library "libpoint.so" :header "point.h"})
@[unsafe (extern "C" point "installed_delta")]
(contract installed-delta (c-function))
"#,
    )
    .unwrap();
    let checked = aba(&["check", "--offline", "point.aba"], &dir);
    let errors = String::from_utf8_lossy(&checked.stderr);
    assert!(!checked.status.success());
    assert!(
        errors.contains("disagrees with the compiled signature"),
        "{errors}"
    );
    assert!(errors.contains("point.aba:1:1"), "{errors}");
}

fn make_c_resource_library(name: &str) -> PathBuf {
    let dir = folder(name);
    std::fs::write(
        dir.join("resources.h"),
        r#"
typedef struct Counter Counter;
typedef struct Other Other;
Counter *counter_create(int value);
int counter_value(const Counter *counter);
_Bool counter_valid(const Counter *counter);
void counter_drop(Counter *counter);
int counter_drops(void);
Other *other_create(void);

typedef struct { unsigned mode:2; unsigned armed:1; } Flags;
Flags flags_make(void);
Flags flags_flip(Flags flags);
unsigned flags_code(Flags flags);
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("resources.c"),
        r#"
#include <stdlib.h>
#include "resources.h"
struct Counter { int value; };
struct Other { int other; };
static int drops;
Counter *counter_create(int value) {
    if (value < 0) return NULL;
    Counter *result = malloc(sizeof *result);
    if (result != NULL) result->value = value;
    return result;
}
int counter_value(const Counter *counter) { return counter->value; }
_Bool counter_valid(const Counter *counter) { return counter != NULL; }
void counter_drop(Counter *counter) { ++drops; free(counter); }
int counter_drops(void) { return drops; }
Other *other_create(void) { return NULL; }
Flags flags_make(void) { return (Flags){ .mode = 2, .armed = 1 }; }
Flags flags_flip(Flags flags) { flags.armed ^= 1; return flags; }
unsigned flags_code(Flags flags) { return flags.mode + 10 * flags.armed; }
"#,
    )
    .unwrap();
    let compile = Command::new("cc")
        .current_dir(&dir)
        .args(["-shared", "-fPIC", "resources.c", "-o", "libresources.so"])
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    dir
}

#[test]
fn compiled_source_keeps_c_shims_after_the_compiler_drops() {
    use aba_driver::compiler::Compiler;
    use aba_driver::toolchain::{BuildOptions, Built, Make, Rustc};

    let dir = make_c_resource_library("c-shim-lifetime");
    let source = r#"(use aba/io)
(depends-on resources {:c-library "libresources.so" :header "resources.h"})
@(extern "C" resources "Flags") (contract Flags (c-type))
@[unsafe (extern "C" resources "flags_make")] (contract flags-make (c-function))
(println (show (get (unsafe (flags-make)) :mode)))"#;
    let mut diagnostics = Vec::new();
    let compiled = Compiler::for_files()
        .emit_source(source, &dir.join("main.aba"), &mut |event| {
            diagnostics.push(event)
        })
        .unwrap_or_else(|| panic!("could not prepare the C binding: {diagnostics:#?}"));
    let rustc = Rustc::find().unwrap();
    let built = rustc
        .build_source(
            &compiled,
            &dir,
            Make::Program,
            BuildOptions {
                offline: true,
                lock: None,
            },
        )
        .unwrap();
    let Built::Program(program) = built else {
        panic!("expected a linked program containing the generated C shim");
    };
    drop(compiled);
    let ran = Command::new(program).current_dir(&dir).output().unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, b"2\n");
}

#[test]
fn imported_c_bit_fields_round_trip_without_truncating_writes() {
    let dir = make_c_resource_library("c-bit-fields");
    let imports = r#"(depends-on resources {:c-library "libresources.so" :header "resources.h"})
@(extern "C" resources "Flags") (contract Flags (c-type))
@[unsafe (extern "C" resources "flags_make")] (contract flags-make (c-function))
@[unsafe (extern "C" resources "flags_flip")] (contract flags-flip (c-function))
@[unsafe (extern "C" resources "flags_code")] (contract flags-code (c-function))"#;
    let script = dir.join("flags.aba");
    std::fs::write(
        &script,
        format!(
            r#"(use aba/io)
{imports}
(var original (unsafe (flags-make)))
(println (show (get original :mode)))
(put! original :mode 3)
(println (show (unsafe (flags-code original))))
(println (show (unsafe (flags-code (unsafe (flags-flip original))))))
"#
        ),
    )
    .unwrap();
    let result = aba(&["run", "--offline", "flags.aba"], &dir);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, b"2\n13\n3\n");

    for (expression, command) in [("4", "check"), ("(too-wide)", "run")] {
        std::fs::write(
            &script,
            format!(
                r#"(use aba/def)
{imports}
(contract too-wide [] u32)
(def too-wide (fn [] 4))
(var original (unsafe (flags-make)))
(put! original :mode {expression})"#
            ),
        )
        .unwrap();
        let result = aba(&[command, "--offline", "flags.aba"], &dir);
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "accepted {expression}");
        assert!(
            error.contains("C bit-field value is out of range"),
            "{error}"
        );
    }

    std::fs::write(
        &script,
        format!(
            r#"(use aba/def) (use aba/io)
{imports}
(contract Observed (struct [flags:Flags]))
(impl Drop Observed
  (def drop! (fn [value]
    (println (show (unsafe (flags-code (get value :flags)))))
    nil)))
@(export [c])
(contract checked-write [u32] Result<nil str>)
(def checked-write (fn [mode]
  (var value (Observed :flags (unsafe (flags-make))))
  (put! (get value :flags) :mode mode)
  (Ok nil)))"#
        ),
    )
    .unwrap();
    let library = aba(&["build", "--lib", "--offline", "flags.aba"], &dir);
    assert!(
        library.status.success(),
        "{}",
        String::from_utf8_lossy(&library.stderr)
    );
    std::fs::write(
        dir.join("caller.c"),
        r#"#include "flags.h"
int main(void) { return aba_checked_write(4) == ABA_PANIC ? 0 : 1; }"#,
    )
    .unwrap();
    let compiled = Command::new("cc")
        .current_dir(&dir)
        .args(["caller.c", "./libflags.so", "-o", "caller"])
        .arg(format!("-Wl,-rpath,{}", dir.display()))
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let ran = Command::new(dir.join("caller"))
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, b"12\n");
    assert_eq!(ran.stderr, b"panic: C bit-field value is out of range\n");
}

#[test]
fn opaque_c_pointer_identity_and_owned_cleanup_cross_the_cli() {
    let dir = make_c_resource_library("c-pointer-resource");
    let imports = r#"(depends-on resources {:c-library "libresources.so" :header "resources.h"})
@(extern "C" resources "Counter") (contract RawCounter (c-type))
@(extern "C" resources "Other") (contract Other (c-type))
@[unsafe (extern "C" resources "counter_create")] (contract raw-create (c-function))
@[unsafe (extern "C" resources "counter_value")] (contract raw-value (c-function))
@[unsafe (extern "C" resources "counter_valid")] (contract raw-valid (c-function))
@[unsafe (extern "C" resources "counter_drop")] (contract raw-drop (c-function))
@[unsafe (extern "C" resources "counter_drops")] (contract raw-drops (c-function))
@[unsafe (extern "C" resources "other_create")] (contract raw-other (c-function))"#;
    let script = dir.join("resources.aba");
    std::fs::write(
        &script,
        format!(
            r#"(use aba/def) (use aba/io)
{imports}
(contract Counter (struct [raw:RawCounter]))
(impl Drop Counter
  (def drop! (fn [counter]
    (unsafe (raw-drop (get counter :raw)))
    nil)))
(contract open-counter [i32] Result<Counter str>)
(def open-counter (fn [count]
  (def raw (unsafe (raw-create count)))
  (if (unsafe (raw-valid raw))
    (Ok (Counter :raw raw))
    (Err "no counter"))))
(contract value [i32] Result<i32 str>)
(def value (fn [count]
  (def counter (try (open-counter count)))
  (Ok (unsafe (raw-value (get counter :raw))))))
(println (show (value 41)))
(println (show (value -1)))
(println (show (unsafe (raw-drops))))
"#
        ),
    )
    .unwrap();
    let result = aba(&["run", "--offline", "resources.aba"], &dir);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, b"(Ok 41)\n(Err \"no counter\")\n1\n");

    std::fs::write(
        &script,
        format!("{imports}\n(unsafe (raw-value (unsafe (raw-other))))"),
    )
    .unwrap();
    let result = aba(&["check", "--offline", "resources.aba"], &dir);
    let errors = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success(),
        "a different C pointer was accepted"
    );
    assert!(
        errors.contains("expected `RawCounter`, found `Other`"),
        "{errors}"
    );
}
