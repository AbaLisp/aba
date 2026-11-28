use std::process::{Command, Output};

fn aba(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aba"))
        .args(args)
        .output()
        .expect("the aba binary runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn eval_prints_each_result_with_no_prompt_and_exits_zero() {
    let output = aba(&["--eval", "(def a 1) (+ a 1)"]);
    assert_eq!(stdout(&output), "a:i64\n2:i64\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn eval_of_nothing_prints_nothing() {
    let output = aba(&["--eval", ""]);
    assert_eq!(stdout(&output), "");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn eval_stops_at_the_first_failure_and_exits_one() {
    let output = aba(&["--eval", "(+ 1 2) (/ 1 0) (+ 3 4)"]);
    let text = stdout(&output);
    assert!(text.starts_with("3:i64\n"), "{text}");
    assert!(text.contains("panic: division by zero"), "{text}");
    assert!(!text.contains("7:i64"), "{text}");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn eval_output_has_no_colour_when_not_a_terminal() {
    let output = aba(&["--eval", r#"(+ 1 "a")"#]);
    let text = stdout(&output);
    assert!(text.contains("error[E0001]: wrong argument type"), "{text}");
    assert!(!text.contains('\x1b'), "{text:?}");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn missing_or_unknown_arguments_print_usage_and_exit_two() {
    for args in [&[][..], &["--nope"][..]] {
        let output = aba(args);
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(text.contains("usage: aba --eval FORMS"), "{text}");
        assert!(output.stdout.is_empty());
        assert_eq!(output.status.code(), Some(2));
    }
}

#[test]
fn duplicate_extern_annotations_are_rejected() {
    let source = r#"@[(extern "C" "libm" "cos") (extern "C" "libm" "sin")]
(contract trig [f64] f64 "A trigonometric function.")"#;
    let output = aba(&["--eval", source]);
    let errors = stdout(&output);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("duplicate extern annotation"), "{errors}");
}

#[test]
fn platform_annotations_are_rejected() {
    for name in ["cfg", "requires"] {
        let output = aba(&["--eval", &format!("@({name} :os \"linux\") (def n 1)")]);
        let text = stdout(&output);
        assert_eq!(output.status.code(), Some(1), "{text}");
        assert!(
            text.contains(&format!("unknown annotation `{name}`")),
            "{text}"
        );
    }
}

#[test]
fn a_file_prints_only_what_it_prints_and_exits_one_on_failure() {
    let dir = std::env::temp_dir().join(format!("aba-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("good.aba");
    std::fs::write(
        &good,
        "#!/usr/bin/env aba\n(use aba/io) (def a 1)\n(println (show (+ a 1)))",
    )
    .unwrap();
    let output = aba(&[good.to_str().unwrap()]);
    assert_eq!(stdout(&output), "2\n");
    assert_eq!(output.status.code(), Some(0));

    let bad = dir.join("bad.aba");
    std::fs::write(
        &bad,
        "(use aba/io) (println \"1\")\n(/ 1 0)\n(println \"2\")",
    )
    .unwrap();
    let output = aba(&[bad.to_str().unwrap()]);
    // a panic is told on standard error, as Rust's is
    assert_eq!(stdout(&output), "1\n");
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.starts_with("panic: division by zero"), "{text}");
    assert!(text.contains("bad.aba:2:"), "{text}");
    assert_eq!(output.status.code(), Some(1));
}

/// The signal a write to a closed pipe raises, when it is not ignored.
#[cfg(unix)]
const SIGPIPE: i32 = 13;

#[cfg(unix)]
#[test]
fn a_reader_that_closes_the_pipe_early_ends_the_program_quietly() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    let mut child = Command::new(env!("CARGO_BIN_EXE_aba"))
        .args([
            "--eval",
            "(use aba/flow) (use aba/io) (for [i 0 200000] (println (show i)))",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the aba binary runs");
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert_eq!(first, "0\n");
    // the reader is gone now, as after `aba --eval ... | head -1`
    let output = child.wait_with_output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!errors.contains("panicked"), "{errors}");
    assert_eq!(errors, "", "nothing is said about the closed pipe");
    let ended_by_sigpipe = output.status.signal() == Some(SIGPIPE);
    assert!(
        output.status.code() == Some(0) || ended_by_sigpipe,
        "{:?}",
        output.status
    );
}

#[test]
fn a_memory_limit_too_small_for_the_big_stack_still_runs_a_form() {
    // less than the 1 GiB stack a program asks for first. rustc needs
    // more than that, so the program is built first and run on its own.
    const VIRTUAL_MEMORY_KIB: &str = "800000";
    let dir = std::env::temp_dir().join(format!("aba-cli-limit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("hello.aba");
    std::fs::write(&file, "(use aba/io) (println \"hello\")").unwrap();
    let built = aba(&["build", file.to_str().unwrap()]);
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new("sh")
        .arg("-c")
        .arg(format!("ulimit -v {VIRTUAL_MEMORY_KIB}; exec \"$0\""))
        .arg(dir.join("hello"))
        .output();
    let output = match ran {
        Ok(output) => output,
        Err(error) => {
            eprintln!("skipped: this test needs sh, which did not start: {error}");
            return;
        }
    };
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stdout(&output), "hello\n", "{errors}");
    assert_eq!(output.status.code(), Some(0), "{errors}");
}

#[cfg(unix)]
#[test]
fn an_argument_that_is_not_utf8_is_bad_usage_not_a_crash() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let bad = OsStr::from_bytes(b"f\xff");
    let dir = std::env::temp_dir().join(format!("aba-cli-args-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("args.aba");
    std::fs::write(&file, "(use aba/os)\n(args)").unwrap();
    let cases: [Vec<&OsStr>; 2] = [
        vec![file.as_os_str(), OsStr::new("ok"), bad],
        vec![OsStr::new("--eval"), bad],
    ];
    for args in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_aba"))
            .args(&args)
            .output()
            .expect("the aba binary runs");
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(text.contains("an argument is not UTF-8"), "{text}");
        assert_eq!(output.status.code(), Some(2), "{text}");
    }
}

#[test]
fn hash_is_keyed_anew_each_run_so_keys_cannot_be_picked_to_collide() {
    let hash = || stdout(&aba(&["--eval", r#"(hash "k0")"#]));
    let first = hash();
    assert!(first.ends_with(":u64\n"), "{first}");
    // equal by chance once in 2^64 runs
    assert_ne!(first, hash());
}

#[test]
fn with_no_library_aba_runs_the_core_and_an_import_says_where_it_looked() {
    let empty = std::env::temp_dir().join(format!("aba-cli-no-library-{}", std::process::id()));
    std::fs::create_dir_all(&empty).expect("a scratch folder");
    let run = |source: &str| {
        Command::new(env!("CARGO_BIN_EXE_aba"))
            .args(["--eval", source])
            .env("ABA_PATH", &empty)
            .output()
            .expect("the aba binary runs")
    };
    let core = run("(def a 1) (if true a 0)");
    assert_eq!(stdout(&core), "a:i64\n1:i64\n");
    assert_eq!(core.status.code(), Some(0));
    for module in ["aba/def", "aba/io", "aba/fs", "aba/utf8"] {
        let import = run(&format!("(use {module})"));
        let text = stdout(&import);
        assert!(text.contains(&format!("no module `{module}`")), "{text}");
        assert!(text.contains("ABA_PATH"), "{text}");
        assert_eq!(import.status.code(), Some(1));
    }

    let inline = run(r#"@(extern "Rust" "rt" "rt::println")
(contract println [str] nil)
(println "hello")"#);
    assert_eq!(stdout(&inline), "(contract println [str] nil)\nhello\n");
    assert_eq!(inline.status.code(), Some(0));
}

/// Runs the file `source` with `input` on standard input.
fn run_with_input(name: &str, source: &str, input: &str) -> Output {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("aba-cli-io-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.aba"));
    std::fs::write(&file, source).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_aba"))
        .arg(&file)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the aba binary runs");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn aba_io_writes_each_stream_as_written() {
    let source = r#"(use aba/io)
(print "a") (println "b") (print "c") (println "")
(eprint "x") (eprintln "y")"#;
    let output = run_with_input("streams", source, "");
    assert_eq!(stdout(&output), "ab\nc\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "xy\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn aba_io_reads_standard_input_a_line_or_all_at_a_time() {
    let source = r#"(use aba/io)
(def first (read-line))
(match first
  (Some line) (println line)
  None (println "none"))
(print (read-to-string))
(match (read-line)
  (Some _) (println "more")
  None (println "end"))"#;
    let output = run_with_input("stdin", source, "one\ntwo\nthree\n");
    assert_eq!(stdout(&output), "one\ntwo\nthree\nend\n");
    assert_eq!(output.status.code(), Some(0));
}

/// Starts `aba` on a file holding `source`, with all three streams piped.
fn start_with_pipes(name: &str, source: &str) -> std::process::Child {
    let dir = std::env::temp_dir().join(format!("aba-cli-pipes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.aba"));
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_aba"))
        .arg(&file)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the aba binary runs")
}

/// Reads `count` bytes of what a child wrote, on a thread, so a child that
/// never writes them fails the test instead of hanging it.
fn read_bytes(mut from: std::process::ChildStdout, count: usize) -> Vec<u8> {
    use std::io::Read;
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = vec![0; count];
        let read = from.read_exact(&mut bytes).map(|()| bytes);
        // the test may have given up waiting
        let _ = send.send(read);
    });
    receive
        .recv_timeout(PATIENCE)
        .expect("the program writes before it waits")
        .expect("the program's output can be read")
}

#[test]
fn a_prompt_with_no_newline_reaches_a_pipe_before_read_line_waits() {
    use std::io::Write;
    const PROMPT: &str = "name? ";
    let source = r#"(use aba/io)
(print "name? ")
(match (read-line)
  (Some name) (println name)
  None (println "none"))"#;
    let mut child = start_with_pipes("prompt", source);
    let shown = read_bytes(child.stdout.take().unwrap(), PROMPT.len());
    assert_eq!(String::from_utf8_lossy(&shown), PROMPT);
    child.stdin.take().unwrap().write_all(b"bob\n").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn output_to_a_pipe_keeps_its_order_around_a_c_function_that_writes() {
    let source = r#"(use aba/io)
(use aba/flow)
@(extern "C")
(contract write [i32 Bytes usize] i64 "Write bytes to a file descriptor.")
(println "first")
(write 1 (unwrap (Bytes "second\n")) 7)
(println "third")"#;
    let output = run_with_input("c-order", source, "");
    assert_eq!(stdout(&output), "first\nsecond\nthird\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn output_to_a_pipe_comes_before_what_is_written_to_standard_error_after_it() {
    let source = r#"(use aba/io)
(println "out")
(eprintln "err")
(match (read-line)
  (Some _) nil
  None nil)"#;
    use std::io::Write;
    let mut child = start_with_pipes("err-order", source);
    // "out" is there while the program still waits, so it was not kept
    // back until the end
    let shown = read_bytes(child.stdout.take().unwrap(), "out\n".len());
    assert_eq!(String::from_utf8_lossy(&shown), "out\n");
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

/// How many `write` calls the process `pid` has made, as Linux counts them.
#[cfg(target_os = "linux")]
fn writes_made_by(pid: u32) -> u64 {
    const FIELD: &str = "syscw: ";
    let io = std::fs::read_to_string(format!("/proc/{pid}/io")).expect("Linux counts a child's io");
    io.lines()
        .find_map(|line| line.strip_prefix(FIELD))
        .expect("the write count is listed")
        .parse()
        .expect("the write count is a number")
}

#[cfg(target_os = "linux")]
#[test]
fn printing_to_a_pipe_writes_many_lines_with_one_write() {
    use std::io::Write;
    const LINES: usize = 10_000;
    const LINE: &str = "line\n";
    // unbuffered, every line is a write of its own
    const MOST_WRITES: u64 = 100;
    let source = r#"(use aba/io)
(var i 0)
(loop
  (if (< i 10000) nil (break))
  (println "line")
  (set! i (+ i 1)))
(match (read-line)
  (Some _) nil
  None nil)"#;
    let mut child = start_with_pipes("many-lines", source);
    // every line is out once the program waits for input
    let shown = read_bytes(child.stdout.take().unwrap(), LINES * LINE.len());
    assert_eq!(shown, LINE.repeat(LINES).into_bytes());
    let writes = writes_made_by(child.id());
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    assert!(writes <= MOST_WRITES, "{writes} writes for {LINES} lines");
}

/// The memory, in kB, the process `pid` holds now, as Linux counts it.
#[cfg(target_os = "linux")]
fn memory_held_by(pid: u32) -> u64 {
    const FIELD: &str = "VmRSS:";
    let status =
        std::fs::read_to_string(format!("/proc/{pid}/status")).expect("Linux lists a child");
    status
        .lines()
        .find_map(|line| line.strip_prefix(FIELD))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("the memory held is listed")
        .parse()
        .expect("the memory held is a number")
}

/// The memory, in kB, `aba` holds after an abaism has waited `rounds`
/// times in a select on two channels, only one of which is ever used.
#[cfg(target_os = "linux")]
fn memory_after_select_rounds(rounds: usize) -> u64 {
    use std::io::Write;
    const SENT: &str = "sent\n";
    let source = format!(
        r#"(use aba/io)
(def work:Chan<i64> (chan))
(def quit:Chan<i64> (chan))
(def jobs (clone work))
(weave (fn []
  (loop (select [x (take! jobs)] nil
                [_ (take! quit)] (break)))))
(var i:i64 0)
(loop
  (if (< i {rounds}) nil (break))
  (send! work i)
  (set! i (+ i 1)))
(println "sent")
(match (read-line)
  (Some _) nil
  None nil)"#
    );
    let mut child = start_with_pipes(&format!("select-rounds-{rounds}"), &source);
    let shown = read_bytes(child.stdout.take().unwrap(), SENT.len());
    assert_eq!(String::from_utf8_lossy(&shown), SENT);
    let held = memory_held_by(child.id());
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    held
}

#[cfg(target_os = "linux")]
#[test]
fn waiting_in_a_select_many_times_holds_no_more_memory_than_a_few_times() {
    const FEW: usize = 20_000;
    const MANY: usize = 200_000;
    // a waiter left on the unused channel each round is 16 bytes: 3 MB more
    const MOST_GROWTH_KB: u64 = 1024;
    let few = memory_after_select_rounds(FEW);
    let many = memory_after_select_rounds(MANY);
    assert!(
        many <= few + MOST_GROWTH_KB,
        "{few} kB after {FEW} rounds, {many} kB after {MANY}"
    );
}

/// The memory, in kB, `aba` holds once three hundred abaisms have each
/// made calls `depth` deep, come back out, and stopped to wait on a channel.
#[cfg(target_os = "linux")]
fn memory_of_parked_abaisms(depth: usize) -> u64 {
    use std::io::Write;
    const PARKED: &str = "parked\n";
    let source = format!(
        r#"(use aba/io)
(contract deep [i64] i64 "Calls itself n deep.")
(def deep (fn [n] (if (< n 1) 0 (+ 1 (deep (- n 1))))))
(def gate:Chan<i64> (chan))
(var made 0)
(loop
  (if (< made 300) nil (break))
  (do (def waits (clone gate)) (weave (fn [] (deep {depth}) (take! waits) nil)))
  (set! made (+ made 1)))
(weave (fn [] (println "parked")))
(match (read-line)
  (Some _) nil
  None nil)"#
    );
    let mut child = start_with_pipes(&format!("parked-{depth}"), &source);
    let shown = read_bytes(child.stdout.take().unwrap(), PARKED.len());
    assert_eq!(String::from_utf8_lossy(&shown), PARKED);
    let held = memory_held_by(child.id());
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    child.wait().unwrap();
    held
}

#[cfg(target_os = "linux")]
#[test]
fn an_abaism_that_waits_gives_back_the_room_its_deep_calls_used() {
    const DEEP: usize = 1_000;
    // kept, the room of a thousand calls is 170 kB an abaism: 50 MB more
    const MOST_GROWTH_KB: u64 = 16 * 1024;
    let shallow = memory_of_parked_abaisms(0);
    let deep = memory_of_parked_abaisms(DEEP);
    assert!(
        deep <= shallow + MOST_GROWTH_KB,
        "{shallow} kB after no calls, {deep} kB after calls {DEEP} deep"
    );
}

#[test]
fn a_system_that_refuses_the_deep_stack_gets_an_error_not_a_stack_overflow() {
    // under this memory limit neither the 1 GiB nor the 256 MiB stack
    // starts, so Aba runs on the 8 MiB main thread, which 2,000 nested
    // forms overflowed
    let nested = format!("{}1{}", "(do ".repeat(2_000), ")".repeat(2_000));
    let output = Command::new("sh")
        .arg("-c")
        .arg("ulimit -v 250000; exec \"$0\" --eval \"$1\"")
        .arg(env!("CARGO_BIN_EXE_aba"))
        .arg(&nested)
        .output()
        .expect("sh runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("overflowed its stack"), "{stderr}");
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("forms nested too deep"), "{stdout}");
}

#[test]
fn a_drop_that_panics_as_the_program_ends_exits_one() {
    let source = r#"(use aba/def)
(contract R (struct [id:i64]) "A value whose drop fails.")
(impl Drop R (defn drop! [r] (panic "cleanup failed") nil))
(def a (R :id 1))"#;
    let output = aba(&["--eval", source]);
    let text = stdout(&output);
    assert!(text.contains("panic: cleanup failed"), "{text}");
    assert!(!text.contains("error["), "{text}");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_file_that_does_not_read_runs_none_of_its_forms() {
    // each form is read again as it runs, but only once the whole file reads
    let dir = std::env::temp_dir().join(format!("aba-unread-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.aba");
    std::fs::write(
        &file,
        "(use aba/io)\n(println \"first\")\n(println \"second\"\n",
    )
    .unwrap();
    let output = aba(&[file.to_str().unwrap()]);
    let text = stdout(&output);
    assert!(!text.contains("first"), "{text}");
    assert_eq!(output.status.code(), Some(1), "{text}");
}

/// `aba test` runs each function a file marks `@test`, as `cargo test`
/// does: one that returns passes, one that panics fails at its Aba line,
/// and the file's top-level forms do not run.
#[test]
fn aba_test_runs_each_test_and_says_which_failed() {
    let dir = std::env::temp_dir().join(format!("aba-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tests.aba");
    std::fs::write(
        &file,
        r#"(use aba/def) (use aba/io) (use aba/flow) (use aba/compare)
(contract double [i64] i64 "Twice n.")
(defn double [n] (* n 2))
@static
(def limit 10)
@test
(contract doubles [] nil "Two doubled is four.")
(defn doubles [] (when (!= (double 2) 4) (panic "not four")) nil)
@test
(contract reads-a-static [] nil "The limit is ten.")
(defn reads-a-static [] (when (!= limit 10) (panic "not ten")) nil)
@test
(contract fails [] nil "Fails on purpose.")
(defn fails [] (println "about to fail") (panic "on purpose") nil)
(println "top level")"#,
    )
    .unwrap();
    let output = aba(&["test", file.to_str().unwrap()]);
    let text = stdout(&output);
    assert!(text.starts_with("running 3 tests\n"), "{text}");
    for line in [
        "test doubles ... ok",
        "test reads-a-static ... ok",
        "test fails ... FAILED",
        "---- fails ----\nabout to fail\npanic: on purpose",
        "test result: FAILED. 2 passed; 1 failed",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert!(text.contains("tests.aba:14:"), "{text}");
    assert!(!text.contains("top level"), "{text}");
    assert_eq!(output.status.code(), Some(1));
    // a test takes nothing and gives nil
    std::fs::write(
        &file,
        "(use aba/def)\n@test\n(contract twice [i64] i64 \"No.\")\n(defn twice [n] (* n 2))",
    )
    .unwrap();
    let output = aba(&["test", file.to_str().unwrap()]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("`twice` cannot be a test"), "{errors}");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn aba_test_discovers_a_custom_test_annotation() {
    let dir = std::env::temp_dir().join(format!("aba-annotated-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tests.aba");
    std::fs::write(
        &file,
        r#"(use aba/def)
(defannotation smoke-test :on [function-contract] [] `[test])
@smoke-test (contract opens-config [] nil)
(defn opens-config [] nil)
"#,
    )
    .unwrap();
    let output = aba(&["test", file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout(&output).contains("test opens-config ... ok"));
}

#[test]
fn a_program_reads_its_file_then_its_arguments() {
    let dir = std::env::temp_dir().join(format!("aba-cli-argv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("argv.aba");
    std::fs::write(
        &file,
        "(use aba/io)\n\
         @(extern \"Rust\" \"rt\" \"rt::args\")\n\
         (contract args [] Vector<str> \"The arguments.\")\n\
         (println (show (args)))",
    )
    .unwrap();
    let file = file.to_str().unwrap();
    let cases: [(&[&str], &str); 3] = [
        (&[file, "one", "two words"], " \"one\" \"two words\""),
        (&["run", file, "one"], " \"one\""),
        (&[file], ""),
    ];
    for (arguments, rest) in cases {
        let output = aba(arguments);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stdout(&output), format!("[{file:?}{rest}]\n"), "{errors}");
        assert_eq!(output.status.code(), Some(0), "{errors}");
    }
}
