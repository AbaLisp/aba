//! Checks or builds generated Rust and reports failures in Aba source.

use std::path::{Path, PathBuf};

use aba_core::errors::{codes::Code, diagnostic::Diagnostic, span::Span};
use aba_rust_codegen::Emitted;

use crate::compiler::Compiler;
use crate::events::Event;
use crate::toolchain::{BuildOptions, Built, Make, Rustc};

/// A check succeeds without a path; a build succeeds with its artifact.
pub(crate) fn build<'a>(
    compiler: &Compiler,
    emitted: &Emitted,
    make: Make,
    prepare: impl FnOnce() -> Result<(&'a Path, BuildOptions<'a>), Diagnostic>,
    events: &mut dyn FnMut(Event),
) -> Result<Option<PathBuf>, ()> {
    let mut fail = |failure| events(Event::Failure(failure));
    if let Some(what) = emitted.unbuilt.first() {
        fail(
            Diagnostic::error(
                Code::BadForm,
                format!("aba cannot write {what} as Rust yet"),
            )
            .help("this part of the language is not built for rustc yet"),
        );
        return Err(());
    }
    let Some(rustc) = Rustc::find() else {
        fail(
            Diagnostic::error(Code::BadForm, "rustc was not found")
                .help("install Rust from https://rustup.rs, or name a rustc with ABA_RUSTC"),
        );
        return Err(());
    };
    let (folder, options) = prepare().map_err(&mut fail)?;
    match rustc.build_emitted(emitted, folder, make, options) {
        Ok(Built::Checked) => Ok(None),
        Ok(Built::Program(path)) => Ok(Some(path)),
        Ok(Built::Refused(refusals)) => {
            let snippet = |span: Span| -> Option<String> {
                let text = compiler
                    .sources
                    .text(span.source)
                    .get(span.start..span.end)?;
                Some(text.lines().next()?.trim().to_string())
            };
            for refusal in &refusals {
                let failure = aba_rust_codegen::diagnostic(refusal, emitted, &snippet);
                fail(compiler.with_macro_template(failure));
            }
            Err(())
        }
        Err(error) => {
            fail(
                Diagnostic::error(Code::BadForm, "rustc could not be run").help(error.to_string()),
            );
            Err(())
        }
    }
}
