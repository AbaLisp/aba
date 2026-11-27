use std::path::{Path, PathBuf};

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::trees::form::{Form, FormKind};
use aba2rs::Dependency;

pub(crate) fn declaration(form: &Form) -> Option<Result<(&str, Dependency), Diagnostic>> {
    let FormKind::List(items) = &form.kind else {
        return None;
    };
    let Some(FormKind::Symbol(head)) = items.first().map(|item| &item.kind) else {
        return None;
    };
    if head != "depends-on" {
        return None;
    }
    Some(parse(form, &items[1..]))
}

fn parse<'a>(form: &Form, args: &'a [Form]) -> Result<(&'a str, Dependency), Diagnostic> {
    let bad = |message| {
        Diagnostic::error(Code::BadForm, message)
            .at(form.span)
            .help(r#"write (depends-on alias {:crate "package" :version "1"}) or use :path for a local crate"#)
    };
    let [
        Form {
            kind: FormKind::Symbol(alias),
            ..
        },
        Form {
            kind: FormKind::Table(settings),
            ..
        },
    ] = args
    else {
        return Err(bad("a dependency needs a local name and settings"));
    };
    let mut package = None;
    let mut version = None;
    let mut path = None;
    let (pairs, remainder) = settings.as_chunks::<2>();
    for pair in pairs {
        let [
            Form {
                kind: FormKind::Keyword(key),
                ..
            },
            Form {
                kind: FormKind::Str(value),
                ..
            },
        ] = pair
        else {
            return Err(bad("dependency settings need literal text values"));
        };
        let slot = match key.as_str() {
            "crate" => &mut package,
            "version" => &mut version,
            "path" => &mut path,
            _ => return Err(bad("unknown dependency setting")),
        };
        if value.is_empty() || slot.replace(value.clone()).is_some() {
            return Err(bad("dependency settings must be nonempty and given once"));
        }
    }
    if !remainder.is_empty() {
        return Err(bad("a dependency setting is missing its value"));
    }
    let package = package.ok_or_else(|| bad("a dependency needs a crate name"))?;
    if version.is_none() && path.is_none() {
        return Err(bad("a dependency needs a version or a path"));
    }
    Ok((
        alias,
        Dependency {
            package,
            version,
            path: path.map(PathBuf::from),
        },
    ))
}

pub(crate) fn is_rust_path(path: &str) -> bool {
    path.split("::").all(|part| {
        let mut bytes = part.strip_prefix("r#").unwrap_or(part).bytes();
        bytes
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

pub fn saved_lock(source: &Path) -> PathBuf {
    let mut name = source.as_os_str().to_os_string();
    name.push(".lock");
    name.into()
}

pub fn resolved_lock(work_folder: &Path) -> PathBuf {
    work_folder.join("dependencies").join("Cargo.lock")
}
