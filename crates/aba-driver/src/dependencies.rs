use std::path::{Path, PathBuf};

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::trees::form::{Form, FormKind};
use aba_rust_codegen::Dependency;

use crate::toolchain::c::Header;

pub(crate) enum Declared {
    Rust(Dependency),
    C(CDependency),
}

pub(crate) struct CDependency {
    library: String,
    header: String,
    installation: Option<PathBuf>,
    flags: Vec<String>,
}

impl CDependency {
    pub(crate) fn resolve(self, directory: &Path) -> Result<Header, String> {
        let root = directory.join(self.installation.unwrap_or_default());
        let root = root.canonicalize().map_err(|error| {
            format!(
                "cannot locate C dependency at `{}`: {error}",
                root.display()
            )
        })?;
        let resolve = |kind, candidates: Vec<PathBuf>| {
            let path = candidates
                .into_iter()
                .find_map(|candidate| candidate.canonicalize().ok());
            let file =
                path.ok_or_else(|| format!("cannot find C {kind} in `{}`", root.display()))?;
            if !file.starts_with(&root) || !file.is_file() {
                return Err(format!("C {kind} is outside its dependency installation"));
            }
            if file.to_str().is_none_or(|name| name.contains(['\n', '\r'])) {
                return Err(format!("C {kind} path contains an unsupported character"));
            }
            Ok(file)
        };
        let path = resolve(
            "header",
            vec![
                root.join(&self.header),
                root.join("include").join(&self.header),
            ],
        )?;
        let library = PathBuf::from(&self.library);
        let named = format!("lib{}.so", self.library);
        let library = resolve(
            "library",
            vec![
                root.join(&library),
                root.join("lib").join(&library),
                root.join("lib64").join(&library),
                root.join(&named),
                root.join("lib").join(&named),
                root.join("lib64").join(&named),
            ],
        )?;
        let mut flags = vec![format!("-I{}", root.join("include").display())];
        flags.extend(self.flags);
        Ok(Header {
            path,
            library,
            flags,
        })
    }
}

pub(crate) fn declaration(form: &Form) -> Option<Result<(&str, Declared), Diagnostic>> {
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

fn parse<'a>(form: &Form, args: &'a [Form]) -> Result<(&'a str, Declared), Diagnostic> {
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
    if settings.iter().any(|form| matches!(&form.kind, FormKind::Keyword(key) if key == "c-library" || key == "header")) {
        return parse_c(alias, settings, form.span);
    }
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
        Declared::Rust(Dependency {
            package,
            version,
            path: path.map(PathBuf::from),
        }),
    ))
}

fn parse_c<'a>(
    alias: &'a str,
    settings: &[Form],
    span: aba_core::errors::span::Span,
) -> Result<(&'a str, Declared), Diagnostic> {
    let bad = |why| {
        Diagnostic::error(Code::BadForm, why).at(span).help(
        r#"write (depends-on alias {:c-library "libexample.so" :header "example.h"}) and add :path for an installation directory"#,
    )
    };
    let mut library = None;
    let mut header = None;
    let mut installation = None;
    let mut flags = None;
    let (pairs, remainder) = settings.as_chunks::<2>();
    for [key, value] in pairs {
        let FormKind::Keyword(key) = &key.kind else {
            return Err(bad("C dependency settings need keyword names"));
        };
        if key == "c-flags" {
            let FormKind::Vector(values) = &value.kind else {
                return Err(bad("C flags must be a vector of text arguments"));
            };
            let given = values
                .iter()
                .map(|value| match &value.kind {
                    FormKind::Str(flag)
                        if ["-D", "-U", "-I"].iter().any(|prefix| {
                            flag.starts_with(prefix) && flag.len() > prefix.len()
                        }) || matches!(
                            flag.as_str(),
                            "-fsigned-char" | "-funsigned-char" | "-fshort-enums"
                        ) =>
                    {
                        Ok(flag.clone())
                    }
                    _ => Err(bad(
                        "C flags support attached -D, -U, -I and supported C layout options",
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if flags.replace(given).is_some() {
                return Err(bad("C flags were given twice"));
            }
            continue;
        }
        let FormKind::Str(value) = &value.kind else {
            return Err(bad("C dependency settings need literal text values"));
        };
        let setting = match key.as_str() {
            "c-library" => &mut library,
            "header" => &mut header,
            "path" => &mut installation,
            _ => return Err(bad("unknown C dependency setting")),
        };
        if value.is_empty() || setting.replace(value.clone()).is_some() {
            return Err(bad("C dependency settings must be nonempty and given once"));
        }
    }
    if !remainder.is_empty() {
        return Err(bad("a C dependency setting is missing its value"));
    }
    Ok((
        alias,
        Declared::C(CDependency {
            library: library.ok_or_else(|| bad("a C dependency needs a library"))?,
            header: header.ok_or_else(|| bad("a C dependency needs a public header"))?,
            installation: installation.map(PathBuf::from),
            flags: flags.unwrap_or_default(),
        }),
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
