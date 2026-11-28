//! Every program in `fixtures/accepted` prints, compiled, what its
//! `.stdout` file holds. For a program the evaluator ran, that is what the
//! evaluator printed. For the few it refused, or ran wrong, it is what the
//! program prints compiled, and the program's header says why: rustc takes
//! the Rust it means, and the label was right.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How many programs run at once.
const AT_ONCE: usize = 8;

fn printed(file: &Path) -> (bool, String) {
    let library = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/lib");
    let ran = Command::new(env!("CARGO_BIN_EXE_aba"))
        .arg(file)
        .env("ABA_PATH", library)
        .stdin(Stdio::null())
        .output()
        .expect("the aba binary runs");
    let success = ran.status.success();
    let stream = if success { &ran.stdout } else { &ran.stderr };
    (success, String::from_utf8_lossy(stream).into_owned())
}

#[test]
fn every_accepted_program_prints_what_it_is_recorded_to_print() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/accepted");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("the programs are kept with the tests")
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "aba"))
        .collect();
    files.sort();
    assert!(files.len() >= 300, "found {} of the programs", files.len());
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(files.len().div_ceil(AT_ONCE))
            .map(|chunk| {
                scope.spawn(move || {
                    let mut wrong = Vec::new();
                    for file in chunk {
                        let recorded = std::fs::read_to_string(file.with_extension("stdout"))
                            .expect("each program has what it prints recorded");
                        let (ran, text) = printed(file);
                        if !ran || text != recorded {
                            let name = file.file_name().unwrap().to_string_lossy();
                            wrong.push(format!("{name}: ran={ran}\n{text}"));
                        }
                    }
                    wrong
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker ends"))
            .collect()
    });
    assert!(
        wrong.is_empty(),
        "{} print otherwise:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
