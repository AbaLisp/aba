//! `@(cfg ...)`: a top-level form for some systems only, as Rust's
//! `#[cfg]`. On any other system the form is skipped whole, before its
//! macros are expanded, so it may name what only its own system has.

use std::borrow::Cow;

use crate::errors::codes::Code;
use crate::errors::diagnostic::Diagnostic;
use crate::errors::span::Span;
use crate::trees::form::{Form, FormKind};

/// Each `cfg` key, its value on this system, and every name it can have.
const KEYS: [(&str, &str, &[&str]); 5] = [
    (
        "os",
        std::env::consts::OS,
        &[
            "linux",
            "macos",
            "ios",
            "android",
            "windows",
            "freebsd",
            "dragonfly",
            "netbsd",
            "openbsd",
            "solaris",
            "illumos",
        ],
    ),
    (
        "arch",
        std::env::consts::ARCH,
        &[
            "x86",
            "x86_64",
            "arm",
            "aarch64",
            "riscv64",
            "powerpc",
            "powerpc64",
            "s390x",
            "mips",
            "mips64",
            "loongarch64",
            "sparc64",
            "wasm32",
        ],
    ),
    ("family", std::env::consts::FAMILY, &["unix", "windows"]),
    (
        "env",
        TARGET_ENV,
        &["", "gnu", "musl", "msvc", "uclibc", "newlib", "sgx", "ohos"],
    ),
    (
        "pointer-width",
        if usize::BITS == 64 { "64" } else { "32" },
        &["32", "64"],
    ),
];

const TARGET_ENV: &str = if cfg!(target_env = "gnu") {
    "gnu"
} else if cfg!(target_env = "musl") {
    "musl"
} else if cfg!(target_env = "msvc") {
    "msvc"
} else if cfg!(target_env = "uclibc") {
    "uclibc"
} else if cfg!(target_env = "newlib") {
    "newlib"
} else if cfg!(target_env = "sgx") {
    "sgx"
} else if cfg!(target_env = "ohos") {
    "ohos"
} else {
    ""
};

const HELP: &str =
    "write @(cfg :os \"linux\"), with :os, :arch or :family, and a name or a vector of names";

fn bad(span: Span, headline: impl Into<String>, help: impl Into<String>) -> Diagnostic {
    Diagnostic::error(Code::BadForm, headline)
        .at(span)
        .help(help)
}

pub fn is_cfg(annotation: &Form) -> bool {
    matches!(&annotation.kind, FormKind::List(items)
        if matches!(items.first(), Some(Form { kind: FormKind::Symbol(word), .. }) if word == "cfg" || word == "requires"))
}

/// What is left of a top-level form on this system: `None` when a `cfg`
/// on it is for another, else the form without its `cfg`s.
pub fn configured(form: &Form) -> Result<Option<Cow<'_, Form>>, Diagnostic> {
    let FormKind::Annotated(names, inner) = &form.kind else {
        return Ok(Some(Cow::Borrowed(form)));
    };
    if !names.iter().any(is_cfg) {
        return Ok(Some(Cow::Borrowed(form)));
    }
    let mut rest = Vec::with_capacity(names.len());
    let mut here = true;
    for name in names {
        match is_cfg(name) {
            // every cfg is checked, so a misspelled one is found everywhere
            true => {
                let matched = matches(name)?;
                let required = matches!(&name.kind, FormKind::List(items)
                    if matches!(&items[0].kind, FormKind::Symbol(word) if word == "requires"));
                if required && !matched {
                    return Err(bad(
                        name.span,
                        "this module or form does not support the current target",
                        format!(
                            "target: os={}, arch={}, env={}, pointer-width={}; use a supported target",
                            std::env::consts::OS,
                            std::env::consts::ARCH,
                            TARGET_ENV,
                            usize::BITS
                        ),
                    ));
                }
                here &= matched;
            }
            false => rest.push(name.clone()),
        }
    }
    if !here {
        return Ok(None);
    }
    Ok(Some(Cow::Owned(match rest.is_empty() {
        true => inner.as_ref().clone(),
        false => Form {
            kind: FormKind::Annotated(rest, inner.clone()),
            span: form.span,
        },
    })))
}

fn matches(cfg: &Form) -> Result<bool, Diagnostic> {
    let FormKind::List(items) = &cfg.kind else {
        unreachable!("is_cfg found a list");
    };
    let pairs = &items[1..];
    if pairs.is_empty() {
        return Err(bad(cfg.span, "`cfg` names no system", HELP));
    }
    let mut here = true;
    for pair in pairs.chunks(2) {
        let FormKind::Keyword(key) = &pair[0].kind else {
            return Err(bad(pair[0].span, "expected a key like :os", HELP));
        };
        let Some((_, this, known)) = KEYS.iter().find(|(name, ..)| name == key) else {
            return Err(bad(
                pair[0].span,
                format!("`cfg` has no key `:{key}`"),
                "the keys are :os, :arch, :family, :env and :pointer-width",
            ));
        };
        let Some(given) = pair.get(1) else {
            return Err(bad(pair[0].span, format!("`:{key}` needs a name"), HELP));
        };
        let names = match &given.kind {
            FormKind::Str(name) => vec![(name, given.span)],
            FormKind::Vector(items) if !items.is_empty() => items
                .iter()
                .map(|item| match &item.kind {
                    FormKind::Str(name) => Ok((name, item.span)),
                    _ => Err(bad(item.span, "a system's name is text", HELP)),
                })
                .collect::<Result<_, _>>()?,
            _ => return Err(bad(given.span, "a system's name is text", HELP)),
        };
        for (name, span) in &names {
            if !known.contains(&name.as_str()) {
                return Err(bad(
                    *span,
                    format!("no system has the {key} `{name}`"),
                    format!("the names are {}", known.join(", ")),
                ));
            }
        }
        here &= names.iter().any(|(name, _)| name.as_str() == *this);
    }
    Ok(here)
}
