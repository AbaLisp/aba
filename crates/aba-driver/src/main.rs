//! The Aba command-line driver for scripts, libraries and batch evaluation.

use std::ffi::OsString;
use std::process::ExitCode;

use aba_driver::driver::{Operation, Output};
use aba_driver::output;
use aba_driver::session::with_big_stack;

const USAGE: &str = "usage: aba --eval FORMS\n       aba FILE [ARGS...]\n       \
                     aba check [--offline] FILE\n       aba run [--offline] FILE [ARGS...]\n       \
                     aba build [--offline] [--lib] FILE\n       aba deps update [--offline] FILE\n       aba test FILE\n       \
                     aba emit [--lib] FILE";

const BAD_USAGE: u8 = 2;

fn main() -> ExitCode {
    // output kept for a file or a pipe is written however the program ends
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        output::flush();
        report(panic);
    }));
    let code = run();
    output::flush();
    code
}

fn run() -> ExitCode {
    // args_os, as std::env::args panics on an argument that is not UTF-8
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some((first, rest)) = raw.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(BAD_USAGE);
    };
    // a file may have any name; what Aba reads as text must be UTF-8
    let rest: Vec<String> = match rest.iter().cloned().map(OsString::into_string).collect() {
        Ok(rest) => rest,
        Err(bad) => {
            eprintln!(
                "error: an argument is not UTF-8: {}\n{USAGE}",
                bad.to_string_lossy()
            );
            return ExitCode::from(BAD_USAGE);
        }
    };
    let offline = matches!(first.to_str(), Some("check" | "build" | "run"))
        && rest.first().is_some_and(|arg| arg == "--offline");
    let command_arguments = if offline { &rest[1..] } else { &rest };
    match (first.to_str(), command_arguments) {
        (Some("emit"), [file]) => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Emit {
                file,
                library: false,
            })
        }
        (Some("emit"), [library, file]) if library == "--lib" => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Emit {
                file,
                library: true,
            })
        }
        (Some("check"), [file]) => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Check { file, offline })
        }
        (Some("build"), [library, file]) if library == "--lib" => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Build {
                file,
                library: true,
                offline,
            })
        }
        (Some("build"), [library, option, file]) if library == "--lib" && option == "--offline" => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Build {
                file,
                library: true,
                offline: true,
            })
        }
        (Some("build"), [file]) => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Build {
                file,
                library: false,
                offline,
            })
        }
        (Some("test"), [file]) => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::Test { file })
        }
        (Some("run"), [file, arguments @ ..]) => {
            let file = std::path::PathBuf::from(file);
            let arguments = arguments.to_vec();
            execute(Operation::Run {
                file,
                arguments,
                offline,
            })
        }
        (Some("--eval"), [source]) => execute(Operation::Evaluate(source.clone())),
        (Some("deps"), [update, file]) if update == "update" => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::UpdateDependencies {
                file,
                offline: false,
            })
        }
        (Some("deps"), [update, option, file]) if update == "update" && option == "--offline" => {
            let file = std::path::PathBuf::from(file);
            execute(Operation::UpdateDependencies {
                file,
                offline: true,
            })
        }
        (Some("check" | "build" | "run" | "emit" | "test" | "deps"), _) => {
            eprintln!("{USAGE}");
            ExitCode::from(BAD_USAGE)
        }
        // `aba FILE` is `aba run FILE`.
        _ if !first.as_encoded_bytes().starts_with(b"-") => {
            let file = std::path::PathBuf::from(first);
            execute(Operation::Run {
                file,
                arguments: rest,
                offline: false,
            })
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(BAD_USAGE)
        }
    }
}

fn execute(operation: Operation) -> ExitCode {
    with_big_stack(move || {
        let status = operation.run(output::colour(), &mut |event| match event {
            Output::Line(text) => println!("{text}"),
            Output::ErrorLine(text) => eprintln!("{text}"),
            Output::Buffered(text) => output::write_out(text),
            Output::BufferedError(text) => output::write_err(text),
            Output::ErrorBytes(bytes) => {
                use std::io::Write;
                let _ = std::io::stderr().write_all(bytes);
            }
        });
        ExitCode::from(status)
    })
}
