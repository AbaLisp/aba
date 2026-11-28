//! Builds file-based programs with the compiler and host toolchain.

use std::path::{Path, PathBuf};

use aba_core::errors::{
    codes::Code,
    diagnostic::{Colour, Diagnostic},
    span::Span,
};

use crate::{
    compiler::{CompiledSource, Compiler},
    dependencies,
    events::{Event, Outcome},
    execution::Places,
};

pub struct FileBuild {
    compiler: Compiler,
    offline: bool,
}

impl FileBuild {
    pub fn new(offline: bool) -> Self {
        Self {
            compiler: Compiler::for_files(),
            offline,
        }
    }

    pub fn render(&self, event: &Event, colour: Colour) -> String {
        self.compiler.render(event, colour)
    }

    /// Has rustc check the program in the file at `path`, and build it when `make` asks.
    /// Gives the program built, when one was. Nothing of the program runs here.
    pub fn compile_file(
        &mut self,
        path: &Path,
        work_folder: &Path,
        make: crate::toolchain::Make,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        self.compile_file_as(
            path,
            work_folder,
            make,
            &aba_rust_codegen::Run::Whole,
            events,
        )
    }

    pub fn compile_source_run(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        self.compile_file_as(
            path,
            work_folder,
            crate::toolchain::Make::Program,
            &aba_rust_codegen::Run::Source,
            events,
        )
    }

    /// Has rustc check the program in the file at `path`, as `aba check` does; builds nothing.
    pub fn check_file(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        self.compile_file(path, work_folder, crate::toolchain::Make::Check, events)
            .0
    }

    /// The name a source was read under, a file's path, and its text.
    pub fn source(&self, id: aba_core::errors::span::SourceId) -> (&str, &str) {
        (
            self.compiler.sources.name(id),
            self.compiler.sources.text(id),
        )
    }

    /// Has rustc build the file at `path` as a test program: its top-level values are made,
    /// its forms are not run, and the test it is started with runs.
    pub fn compile_tests(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        let make = crate::toolchain::Make::Program;
        self.compile_file_as(
            path,
            work_folder,
            make,
            &aba_rust_codegen::Run::Tests,
            events,
        )
    }

    fn compile_file_as(
        &mut self,
        path: &Path,
        work_folder: &Path,
        make: crate::toolchain::Make,
        run: &aba_rust_codegen::Run,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        let Some(emitted) = self.compiler.emit_file_as(path, run, events) else {
            return (Outcome::Failed, None, Places::default());
        };
        self.compile_source(path, work_folder, make, &emitted, events)
    }

    /// Builds the native C library and returns its header on success.
    pub fn compile_c_library(
        &mut self,
        path: &Path,
        work_folder: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Option<(PathBuf, String)> {
        let mut emitted =
            self.compiler
                .emit_file_as(path, &aba_rust_codegen::Run::CLibrary, events)?;
        let Some(header) = emitted.take_c_header() else {
            events(Event::Failure(
                Diagnostic::error(Code::BadForm, "the file has no C exports")
                    .help("mark an Aba function contract @(export \"C\")"),
            ));
            return None;
        };
        let (_, library, _) = self.compile_source(
            path,
            work_folder,
            crate::toolchain::Make::CLibrary,
            &emitted,
            events,
        );
        library.map(|library| (library, header))
    }

    fn compile_source(
        &mut self,
        path: &Path,
        work_folder: &Path,
        make: crate::toolchain::Make,
        source: &CompiledSource,
        events: &mut dyn FnMut(Event),
    ) -> (Outcome, Option<PathBuf>, Places) {
        let emitted = source.generated();
        let mut fail = |headline: String, help: &str| {
            let failure = Diagnostic::error(Code::BadForm, headline).help(help);
            events(Event::Failure(failure));
            (Outcome::Failed, None, Places::default())
        };
        if let Some(what) = emitted.unbuilt.first() {
            return fail(
                format!("aba cannot write {what} as Rust yet"),
                "this part of the language is not built for rustc yet",
            );
        }
        let Some(rustc) = crate::toolchain::Rustc::find() else {
            return fail(
                "rustc was not found".to_string(),
                "install Rust from https://rustup.rs, or name a rustc with ABA_RUSTC",
            );
        };
        let saved_lock = dependencies::saved_lock(path);
        let lock = match saved_lock.try_exists() {
            Ok(true) => Some(saved_lock.as_path()),
            Ok(false) => None,
            Err(error) => {
                return fail(
                    format!("cannot inspect `{}`", saved_lock.display()),
                    &error.to_string(),
                );
            }
        };
        let options = crate::toolchain::BuildOptions {
            offline: self.offline,
            lock,
        };
        let built = match rustc.build_source(source, work_folder, make, options) {
            Ok(built) => built,
            Err(error) => return fail("rustc could not be run".to_string(), &error.to_string()),
        };
        let refusals = match built {
            crate::toolchain::Built::Checked => return (Outcome::Ran, None, Places::default()),
            crate::toolchain::Built::Program(program) => {
                let places = Places {
                    numbered: emitted.numbered.clone(),
                    frames: emitted.frames.clone(),
                };
                return (Outcome::Ran, Some(program), places);
            }
            crate::toolchain::Built::Refused(refusals) => refusals,
        };
        let sources = &self.compiler.sources;
        let snippet = |span: Span| -> Option<String> {
            let text = sources.text(span.source).get(span.start..span.end)?;
            // One line of it is enough to say where.
            let line = text.lines().next()?.trim();
            Some(line.to_string())
        };
        for refusal in &refusals {
            let failure = aba_rust_codegen::diagnostic(refusal, emitted, &snippet);
            events(Event::Failure(self.compiler.with_macro_template(failure)));
        }
        (Outcome::Failed, None, Places::default())
    }
}
