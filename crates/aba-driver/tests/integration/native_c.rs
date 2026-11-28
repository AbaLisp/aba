//! Native code and threads at the edges of a run, through the `aba`
//! binary: a program that ends while a C call or a native module's thread
//! is still running, results that cannot cross, and threads that cannot
//! start. The fixture is tests/fixtures/c-native/native.c, built with cc.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Long enough that a call is still running when the program ends.
const LONG_SPIN: i64 = 4_000_000_000;

/// How long a run may take before it counts as hung.
const HANG: Duration = Duration::from_secs(20);

/// The folder holding the built fixture, as both `libcfix.so` (a native
/// module for `(import cfix)`) and the C library `busy` is bound from.
fn fixture() -> &'static Path {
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

/// What a run printed, and how it ended: its exit code, or the signal
/// that ended it.
struct Ran {
    stdout: String,
    code: Option<i32>,
    signal: Option<i32>,
}

/// Runs `source` as a file beside the fixture, under `prefix` (such as
/// `prlimit --nproc=1 --`) when given. Kills it after `HANG`.
fn run(name: &str, source: &str, prefix: &[&str]) -> Ran {
    run_source(name, source, prefix)
}

fn run_source(name: &str, source: &str, prefix: &[&str]) -> Ran {
    let dir = fixture();
    let file = dir.join(name);
    // each script prints what it saw, as a program does: with aba/io, on
    // its first line so the lines an error names stay the same
    let source = format!("(use aba/io) {source}");
    std::fs::write(&file, source).expect("the script");
    let aba = env!("CARGO_BIN_EXE_aba");
    let mut command = match prefix.split_first() {
        Some((first, rest)) => {
            let mut c = Command::new(first);
            c.args(rest).arg(aba);
            c
        }
        None => Command::new(aba),
    };
    command.arg(&file).current_dir(dir);
    capture(command)
}

fn build_fixture_script(name: &str, source: &str) -> PathBuf {
    let dir = fixture();
    let file = dir.join(name);
    std::fs::write(&file, format!("(use aba/io) {source}")).expect("the script");
    let built = Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(["build", "--offline"])
        .arg(&file)
        .current_dir(dir)
        .output()
        .expect("aba runs");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    file.with_extension("")
}

fn run_built(program: &Path, thread_cap: &str) -> Ran {
    let mut command = Command::new(program);
    command
        .env("ABA_THREADS", thread_cap)
        .current_dir(fixture());
    capture(command)
}

fn capture(mut command: Command) -> Ran {
    use std::os::unix::process::ExitStatusExt;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("aba runs");
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is watched") {
            break status;
        }
        if started.elapsed() > HANG {
            let _ = child.kill();
            break child.wait().expect("the killed run ends");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stdout = String::new();
    use std::io::Read;
    child
        .stdout
        .take()
        .expect("piped")
        .read_to_string(&mut stdout)
        .expect("output is text");
    Ran {
        stdout,
        code: status.code(),
        signal: status.signal(),
    }
}

const BUSY: &str = r#"(depends-on native {:c-library "libcfix.so" :header "native.h"})
@(extern "C" native "int64_t") (contract NativeI64 (c-type))
@[unsafe (extern "C" native "busy" :blocking)] (contract raw-busy (c-function))
(use aba/def)
(contract busy [i64] i64)
(defn busy [count] (unsafe (raw-busy count)))
"#;

#[test]
fn a_program_that_ends_while_a_blocking_call_runs_exits_cleanly() {
    let source = format!("{BUSY}(weave (fn [] (busy {LONG_SPIN})))\n(println \"main done\")\n");
    let ran = run("blocking-end.aba", &source, &[]);
    assert_eq!(ran.signal, None, "{}", ran.stdout);
    assert_eq!(ran.code, Some(0), "{}", ran.stdout);
    assert_eq!(ran.stdout, "main done\n");
}

#[test]
fn a_form_that_fails_while_a_blocking_call_runs_exits_one() {
    let source = format!("{BUSY}(weave (fn [] (busy {LONG_SPIN})))\n(println (show (/ 1 0)))\n");
    let ran = run("blocking-fail.aba", &source, &[]);
    assert_eq!(ran.signal, None, "{}", ran.stdout);
    assert_eq!(ran.code, Some(1), "{}", ran.stdout);
}

/// With no thread to be had, as when peers hold every one, a blocking
/// call runs on Aba's own thread instead of stopping the program.
#[cfg(target_os = "linux")]
#[test]
fn a_blocking_call_with_no_thread_to_start_still_runs() {
    // rustc needs threads of its own, so the program is built first and
    // run on its own with none to start
    let source = r#"(use aba/io)
(depends-on native {:c-library "libcfix.so" :header "native.h"})
@[unsafe (extern "C" native "text_length" :blocking)] (contract text-length (c-function))
(println (show (unsafe (text-length "abc"))))
"#;
    let dir = fixture();
    let file = dir.join("blocking-nproc.aba");
    std::fs::write(&file, source).expect("the script");
    let built = Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(["build"])
        .arg(&file)
        .status()
        .expect("aba runs");
    assert!(built.success(), "the program builds");
    let ran = Command::new("prlimit")
        .args(["--nproc=1", "--"])
        .arg(dir.join("blocking-nproc"))
        .output()
        .expect("prlimit runs");
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "3\n");
}

/// `ABA_THREADS` caps the blocking pool: past it, calls wait their turn.
#[test]
fn blocking_calls_past_the_thread_cap_wait_their_turn() {
    let source = r#"(use aba/flow)
(depends-on native {:c-library "libcfix.so" :header "native.h"})
@[unsafe (extern "C" native "pause_us" :blocking)] (contract pause-us (c-function))
(def done:Chan<i32> (chan))
(for [i 0 4] (do (def tx (clone done)) (weave (fn [] (unsafe (pause-us 300000)) (send! tx i)))))
(for [i 0 4] (take! done))
(println "done")
"#;
    let program = build_fixture_script("pool-cap.aba", source);
    let started = Instant::now();
    let ran = run_built(&program, "2");
    let took = started.elapsed();
    assert_eq!(ran.code, Some(0), "{}", ran.stdout);
    // two at a time: two rounds of 300 ms, where four threads take one
    assert!(took >= Duration::from_millis(550), "{took:?}");
    assert!(took < Duration::from_millis(1500), "{took:?}");
}

/// A cap that is not a whole number from 1 up is the default.
#[test]
fn a_bad_thread_cap_is_the_default() {
    let source = r#"(use aba/flow)
(depends-on native {:c-library "libcfix.so" :header "native.h"})
@[unsafe (extern "C" native "pause_us" :blocking)] (contract pause-us (c-function))
(def done:Chan<i32> (chan))
(for [i 0 4] (do (def tx (clone done)) (weave (fn [] (unsafe (pause-us 300000)) (send! tx i)))))
(for [i 0 4] (take! done))
(println "done")
"#;
    let program = build_fixture_script("pool-bad-cap.aba", source);
    for cap in ["0", "lots", ""] {
        let started = Instant::now();
        let ran = run_built(&program, cap);
        assert_eq!(ran.code, Some(0), "{}", ran.stdout);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(550), "{cap:?}: {took:?}");
    }
}
