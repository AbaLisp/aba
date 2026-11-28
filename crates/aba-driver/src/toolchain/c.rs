//! Types resolved by the C compiler for a dependency's public header.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RecordId {
    Declaration {
        file: usize,
        line: usize,
        column: usize,
    },
    Opaque(String),
}

#[derive(Debug, Clone)]
pub(crate) enum HeaderType {
    Scalar {
        aba: &'static str,
        c: String,
        typedef: Option<String>,
    },
    Record {
        id: RecordId,
        name: String,
    },
    Pointer {
        target: Box<HeaderType>,
        constant: bool,
    },
    Callback(Box<Signature>),
    Array(Box<HeaderType>, usize),
}

#[derive(Debug, Clone)]
pub(crate) struct Signature {
    pub(crate) params: Vec<HeaderType>,
    pub(crate) result: HeaderType,
}

#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) ty: HeaderType,
    pub(crate) offset: usize,
    pub(crate) bits: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub(crate) id: RecordId,
    pub(crate) fields: Vec<Field>,
    pub(crate) size: usize,
    pub(crate) align: usize,
}

#[derive(Debug, Clone)]
pub(crate) enum Declaration {
    Record(Record),
    Scalar(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Header {
    pub(crate) path: PathBuf,
    pub(crate) library: PathBuf,
    pub(crate) flags: Vec<String>,
}

static PROBES: AtomicU64 = AtomicU64::new(0);

struct ProbeFile(PathBuf);

/// Keeps generated objects available until the build that references them is done.
#[derive(Default)]
pub(crate) struct NativeArtifacts(std::cell::RefCell<Vec<Shim>>);

impl NativeArtifacts {
    pub(crate) fn keep(&self, shim: Shim) {
        self.0.borrow_mut().push(shim);
    }
}

pub(crate) struct Shim {
    object: ProbeFile,
    pub(crate) symbol: String,
}

impl Shim {
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.object.0
    }
}

impl Drop for ProbeFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(crate) fn identifier(name: &str) -> bool {
    name.as_bytes().split_first().is_some_and(|(first, rest)| {
        (*first == b'_' || first.is_ascii_alphabetic())
            && rest
                .iter()
                .all(|byte| *byte == b'_' || byte.is_ascii_alphanumeric())
    })
}

pub(crate) fn type_name(name: &str) -> bool {
    identifier(name) || name.strip_prefix("struct ").is_some_and(identifier)
}

impl Header {
    fn compile(&self, source: &str, output: &ProbeFile) -> Result<(), String> {
        let path = self.path.to_str().ok_or("C header path is not UTF-8")?;
        if path
            .chars()
            .any(|ch| matches!(ch, '\n' | '\r' | '\\' | '"'))
        {
            return Err("C header path contains a character unsupported in an include".into());
        }
        let mut compiler = Command::new("cc")
            .args(&self.flags)
            .args([
                "-g",
                "-gdwarf-5",
                "-fno-eliminate-unused-debug-types",
                "-x",
                "c",
                "-c",
                "-",
            ])
            .arg("-o")
            .arg(&output.0)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot run the C compiler: {error}"))?;
        let write = write!(
            compiler.stdin.take().expect("piped compiler input"),
            "#include \"{path}\"\n{source}\n"
        );
        let ran = compiler
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        if !ran.status.success() {
            return Err(String::from_utf8_lossy(&ran.stderr).trim().to_owned());
        }
        write.map_err(|error| error.to_string())
    }

    fn probe(&self, source: &str) -> Result<DebugInfo, String> {
        let number = PROBES.fetch_add(1, Ordering::Relaxed);
        let output = ProbeFile(
            std::env::temp_dir().join(format!("aba-c-header-{}-{number}.o", std::process::id())),
        );
        self.compile(source, &output)?;
        DebugInfo::parse(&Self::read_debug(&output.0)?)
    }

    fn read_debug(path: &std::path::Path) -> Result<String, String> {
        let ran = Command::new("readelf")
            .args(["--debug-dump=info", "--wide"])
            .arg(path)
            .env("LC_ALL", "C")
            .output()
            .map_err(|error| format!("cannot inspect C header information: {error}"))?;
        if !ran.status.success() {
            return Err(String::from_utf8_lossy(&ran.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&ran.stdout).into_owned())
    }

    pub(crate) fn declaration(&self, name: &str) -> Result<Declaration, String> {
        if !type_name(name) {
            return Err("expected a C typedef or struct tag".into());
        }
        let initial = self.probe(&format!(
            "typedef {name} aba_probe_record; aba_probe_record *aba_probe_seen;"
        ))?;
        let written = initial.named("typedef", "aba_probe_record")?;
        let initial_entry = initial.canonical(written)?;
        if initial_entry.kind == "base_type"
            && let HeaderType::Scalar { aba, .. } = initial.decode(written, 0)?
        {
            return Ok(Declaration::Scalar(aba));
        }
        if initial_entry.kind != "structure_type" {
            return Err("expected a C struct or scalar typedef".into());
        }
        if initial_entry.attr("declaration").is_some() {
            return Ok(Declaration::Record(Record {
                id: initial_entry.record_id()?,
                fields: Vec::new(),
                size: 0,
                align: 0,
            }));
        }
        let info = self.probe(&format!(
            "typedef {name} aba_probe_record;\nunsigned char aba_probe_alignment[_Alignof(aba_probe_record) + 1];"
        ))?;
        let entry = info.canonical(info.named("typedef", "aba_probe_record")?)?;
        let align_entry = info.type_of(info.named("variable", "aba_probe_alignment")?)?;
        let align = info
            .children(align_entry)
            .find(|child| child.kind == "subrange_type")
            .and_then(|child| child.number("upper_bound"))
            .ok_or("the C compiler did not report a struct alignment")?;
        let fields = info
            .children(entry)
            .map(|field| {
                if field.kind != "member" {
                    return Err("unsupported declaration inside a C record".into());
                }
                let bits = field
                    .number("bit_size")
                    .zip(field.number("data_bit_offset"));
                let offset = match bits {
                    Some((_, offset)) => offset / 8,
                    None => field
                        .number("data_member_location")
                        .ok_or("the C compiler did not report a field offset")?,
                };
                Ok(Field {
                    name: field
                        .attr("name")
                        .ok_or("anonymous C fields are unsupported")?
                        .to_owned(),
                    ty: info.decode(info.type_of(field)?, 0)?,
                    offset,
                    bits,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Declaration::Record(Record {
            id: entry.record_id()?,
            fields,
            size: entry.number("byte_size").ok_or("the C record is opaque")?,
            align,
        }))
    }

    pub(crate) fn function(&self, name: &str) -> Result<Signature, String> {
        if !identifier(name) {
            return Err("expected a C function identifier".into());
        }
        let info = self.probe(&format!("__typeof__(&{name}) aba_probe_function;"))?;
        let pointer = info.type_of(info.named("variable", "aba_probe_function")?)?;
        info.signature(info.type_of(pointer)?, 0)
    }

    pub(crate) fn compile_shim(&self, render: impl FnOnce(&str) -> String) -> Result<Shim, String> {
        let number = PROBES.fetch_add(1, Ordering::Relaxed);
        let identity = format!("{}_{}", std::process::id(), number);
        let symbol = format!("aba_header_shim_{identity}");
        let object = ProbeFile(std::env::temp_dir().join(format!("aba-c-shim-{identity}.o")));
        self.compile(&render(&symbol), &object)?;
        Ok(Shim { object, symbol })
    }

    pub(crate) fn check_export(
        &self,
        name: &str,
        signature: &Signature,
        library_debug: &LibraryDebug,
    ) -> Result<(), String> {
        let mut inspector = Command::new("nm");
        if self
            .library
            .extension()
            .is_none_or(|extension| extension != "a")
        {
            inspector.arg("-D");
        }
        let ran = inspector
            .args(["-P", "-g", "--defined-only"])
            .arg(&self.library)
            .env("LC_ALL", "C")
            .output()
            .map_err(|error| format!("cannot inspect C library: {error}"))?;
        if !ran.status.success() {
            return Err(String::from_utf8_lossy(&ran.stderr).trim().to_owned());
        }
        let symbols = String::from_utf8_lossy(&ran.stdout);
        let mut found = false;
        for line in symbols.lines() {
            let mut fields = line.split_whitespace();
            let Some(export) = fields.next() else {
                continue;
            };
            if export == name
                || export
                    .split_once("@@")
                    .is_some_and(|(base, _)| base == name)
            {
                found = true;
                if matches!(fields.next(), Some("T" | "W" | "i" | "I")) {
                    return self.check_library_signature(name, signature, library_debug);
                }
            }
        }
        let problem = if found {
            "exports it as a non-function symbol"
        } else {
            "does not export it"
        };
        Err(format!(
            "the C header declares function `{name}` but `{}` {problem}",
            self.library.display()
        ))
    }

    fn check_library_signature(
        &self,
        name: &str,
        signature: &Signature,
        library_debug: &LibraryDebug,
    ) -> Result<(), String> {
        let sections = library_debug.0.get_or_init(|| {
            let Ok(output) = Self::read_debug(&self.library) else {
                return Vec::new();
            };
            // Each archive member has its own DWARF offsets.
            output
                .split("\nFile: ")
                .filter_map(|section| DebugInfo::parse(section).ok())
                .collect()
        });
        let definitions = sections.iter().flat_map(|debug| {
            debug.entries.iter().filter_map(move |entry| {
                (entry.kind == "subprogram"
                    && entry.attr("external").is_some()
                    && entry.attr("declaration").is_none()
                    && entry.attr("linkage_name").or_else(|| entry.attr("name")) == Some(name))
                .then_some((debug, entry))
            })
        });
        let mut known = false;
        for (debug, definition) in definitions {
            if let Ok(compiled) = debug.signature(definition, 0) {
                known = true;
                if !signature.conflicts_with(&compiled) {
                    return Ok(());
                }
            }
        }
        if known {
            return Err(format!(
                "the C declaration of `{name}` disagrees with the compiled signature in `{}`",
                self.library.display()
            ));
        }
        Ok(())
    }

    /// DWARF does not always encode a non-default calling convention. A
    /// compiler-level prototype comparison verifies the ABI before lowering
    /// a call to Rust's platform C convention.
    pub(crate) fn check_signature(
        &self,
        name: &str,
        result: &str,
        params: &[String],
    ) -> Result<(), String> {
        let params = if params.is_empty() {
            "void".to_owned()
        } else {
            params.join(", ")
        };
        let number = PROBES.fetch_add(1, Ordering::Relaxed);
        let output = ProbeFile(
            std::env::temp_dir().join(format!("aba-c-header-{}-{number}.o", std::process::id())),
        );
        self.compile(&format!(
            "typedef {result} (*aba_expected_call)({params});\n_Static_assert(__builtin_types_compatible_p(__typeof__(&{name}), aba_expected_call), \"unsupported C signature or calling convention\");"
        ), &output)
    }
}

#[derive(Default)]
pub(crate) struct LibraryDebug(OnceCell<Vec<DebugInfo>>);

impl Signature {
    fn conflicts_with(&self, compiled: &Self) -> bool {
        fn type_conflict(declared: &HeaderType, compiled: &HeaderType) -> bool {
            match (declared, compiled) {
                (
                    HeaderType::Scalar { aba: declared, .. },
                    HeaderType::Scalar { aba: compiled, .. },
                ) => declared != compiled,
                (HeaderType::Callback(declared), HeaderType::Callback(compiled)) => {
                    declared.conflicts_with(compiled)
                }
                _ => std::mem::discriminant(declared) != std::mem::discriminant(compiled),
            }
        }

        self.params.len() != compiled.params.len()
            || type_conflict(&self.result, &compiled.result)
            || self
                .params
                .iter()
                .zip(&compiled.params)
                .any(|(declared, actual)| type_conflict(declared, actual))
    }
}

struct Entry {
    depth: usize,
    kind: String,
    attrs: BTreeMap<String, String>,
}

impl Entry {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }

    fn number(&self, name: &str) -> Option<usize> {
        let value = self.attr(name)?.split_whitespace().next()?;
        match value.strip_prefix("0x") {
            Some(hex) => usize::from_str_radix(hex, 16).ok(),
            None => value.parse().ok(),
        }
    }

    fn record_id(&self) -> Result<RecordId, String> {
        if self.attr("declaration").is_some() {
            return Ok(RecordId::Opaque(
                self.attr("name").ok_or("unnamed opaque C type")?.to_owned(),
            ));
        }
        Ok(RecordId::Declaration {
            file: self
                .number("decl_file")
                .ok_or("missing C declaration file")?,
            line: self
                .number("decl_line")
                .ok_or("missing C declaration line")?,
            column: self
                .number("decl_column")
                .ok_or("missing C declaration column")?,
        })
    }
}

struct DebugInfo {
    entries: Vec<Entry>,
    indexes: BTreeMap<usize, usize>,
}

impl DebugInfo {
    fn parse(output: &str) -> Result<Self, String> {
        let mut entries: Vec<Entry> = Vec::new();
        let mut indexes = BTreeMap::new();
        for line in output.lines() {
            let Some(line) = line.trim_start().strip_prefix('<') else {
                continue;
            };
            let Some((prefix, rest)) = line.split_once('>') else {
                continue;
            };
            if let Some(after_offset) = rest.strip_prefix('<') {
                let Some((offset, rest)) = after_offset.split_once('>') else {
                    continue;
                };
                let Some((_, kind)) = rest.split_once("(DW_TAG_") else {
                    continue;
                };
                let offset =
                    usize::from_str_radix(offset, 16).map_err(|error| error.to_string())?;
                let depth = prefix
                    .parse()
                    .map_err(|error: std::num::ParseIntError| error.to_string())?;
                indexes.insert(offset, entries.len());
                entries.push(Entry {
                    depth,
                    kind: kind.trim_end_matches(')').to_owned(),
                    attrs: BTreeMap::new(),
                });
                continue;
            }
            let Some(entry) = entries.last_mut() else {
                continue;
            };
            let Some((name, raw)) = rest
                .trim()
                .strip_prefix("DW_AT_")
                .and_then(|rest| rest.split_once(':'))
            else {
                continue;
            };
            let mut raw = raw.trim_start();
            while let Some((_, rest)) = raw.strip_prefix('(').and_then(|raw| raw.split_once(')')) {
                raw = rest.trim_start().trim_start_matches(':').trim_start();
            }
            entry.attrs.insert(name.trim().to_owned(), raw.to_owned());
        }
        if entries.is_empty() {
            return Err("the C compiler produced no readable declarations".into());
        }
        Ok(Self { entries, indexes })
    }

    fn named(&self, kind: &str, name: &str) -> Result<&Entry, String> {
        self.entries
            .iter()
            .find(|entry| entry.kind == kind && entry.attr("name") == Some(name))
            .ok_or_else(|| format!("the C compiler did not report `{name}`"))
    }

    fn children<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = &'a Entry> {
        self.entries
            .iter()
            .skip_while(move |other| !std::ptr::eq(*other, entry))
            .skip(1)
            .take_while(move |other| other.depth > entry.depth)
            .filter(move |other| other.depth == entry.depth + 1)
    }

    fn type_of(&self, entry: &Entry) -> Result<&Entry, String> {
        let offset = entry
            .attr("type")
            .and_then(|value| value.strip_prefix("<0x"))
            .and_then(|value| value.split_once('>'))
            .and_then(|(value, _)| usize::from_str_radix(value, 16).ok())
            .ok_or("the C compiler did not report a type")?;
        self.indexes
            .get(&offset)
            .map(|index| &self.entries[*index])
            .ok_or("missing C type information".into())
    }

    fn canonical<'a>(&'a self, mut entry: &'a Entry) -> Result<&'a Entry, String> {
        for _ in 0..64 {
            if !matches!(
                entry.kind.as_str(),
                "typedef" | "const_type" | "restrict_type"
            ) {
                return Ok(entry);
            }
            entry = self.type_of(entry)?;
        }
        Err("C type aliases nest too deeply".into())
    }

    fn signature(&self, entry: &Entry, depth: usize) -> Result<Signature, String> {
        let entry = self.canonical(entry)?;
        if depth >= 32
            || !matches!(entry.kind.as_str(), "subroutine_type" | "subprogram")
            || entry.attr("prototyped").is_none()
        {
            return Err("expected a C function with a prototype".into());
        }
        let params = self
            .children(entry)
            .map(|parameter| {
                if parameter.kind != "formal_parameter" {
                    return Err("variadic C signatures are unsupported".into());
                }
                self.decode(self.type_of(parameter)?, depth + 1)
            })
            .collect::<Result<Vec<_>, String>>()?;
        let result = if entry.attr("type").is_some() {
            self.decode(self.type_of(entry)?, depth + 1)?
        } else {
            void_type()
        };
        Ok(Signature { params, result })
    }

    fn record_name<'a>(&'a self, mut entry: &'a Entry) -> Result<String, String> {
        for _ in 0..64 {
            match entry.kind.as_str() {
                "typedef" => {
                    return Ok(entry.attr("name").unwrap_or("<unnamed typedef>").to_owned());
                }
                "structure_type" => {
                    return Ok(entry.attr("name").map_or_else(
                        || "<anonymous struct>".to_owned(),
                        |name| format!("struct {name}"),
                    ));
                }
                "const_type" | "restrict_type" => entry = self.type_of(entry)?,
                _ => break,
            }
        }
        Err("cannot name a C record".into())
    }

    fn decode(&self, entry: &Entry, depth: usize) -> Result<HeaderType, String> {
        if depth >= 32 {
            return Err("C types nest too deeply".into());
        }
        let written = entry;
        let entry = self.canonical(entry)?;
        match entry.kind.as_str() {
            "base_type" => {
                if entry.attr("endianity").is_some() {
                    return Err("C scalar has a non-default storage order".into());
                }
                let c = entry.attr("name").ok_or("unnamed C scalar")?;
                let encoding = entry
                    .number("encoding")
                    .ok_or("unknown C scalar encoding")?;
                let width = entry.number("byte_size").ok_or("unknown C scalar width")?;
                let aba = match (encoding, width, c) {
                    (2, 1, "_Bool") => "bool",
                    (4, 4, "float") => "f32",
                    (4, 8, "double") => "f64",
                    (5 | 6, 1, _) => "i8",
                    (5, 2, _) => "i16",
                    (5, 4, _) => "i32",
                    (5, 8, _) => "i64",
                    (7 | 8, 1, _) => "u8",
                    (7, 2, _) => "u16",
                    (7, 4, _) => "u32",
                    (7, 8, _) => "u64",
                    _ => return Err(format!("unsupported C scalar `{c}`")),
                };
                if !c.split_whitespace().all(identifier) {
                    return Err("C scalar cannot be named in a prototype".into());
                }
                Ok(HeaderType::Scalar {
                    aba,
                    c: c.to_owned(),
                    typedef: self.typedef_name(written).map(str::to_owned),
                })
            }
            "structure_type" => {
                let name = self.record_name(written)?;
                Ok(HeaderType::Record {
                    id: entry.record_id()?,
                    name,
                })
            }
            "pointer_type" => {
                if entry.attr("type").is_none() {
                    return Ok(HeaderType::Pointer {
                        target: Box::new(void_type()),
                        constant: false,
                    });
                }
                let target = self.type_of(entry)?;
                if target.kind == "const_type" && target.attr("type").is_none() {
                    return Ok(HeaderType::Pointer {
                        target: Box::new(void_type()),
                        constant: true,
                    });
                }
                let canonical = self.canonical(target)?;
                if canonical.kind == "subroutine_type" {
                    return Ok(HeaderType::Callback(Box::new(
                        self.signature(canonical, depth + 1)?,
                    )));
                }
                let constant = target.kind == "const_type";
                let target = self.decode(target, depth + 1)?;
                Ok(HeaderType::Pointer {
                    target: Box::new(target),
                    constant,
                })
            }
            "array_type" => {
                let element = self.decode(self.type_of(entry)?, depth + 1)?;
                let sizes = self
                    .children(entry)
                    .map(|child| {
                        child
                            .number("count")
                            .or_else(|| {
                                child
                                    .number("upper_bound")
                                    .and_then(|count| count.checked_add(1))
                            })
                            .filter(|count| *count > 0)
                            .ok_or("unsupported incomplete C array")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(sizes.into_iter().rev().fold(element, |inner, count| {
                    HeaderType::Array(Box::new(inner), count)
                }))
            }
            kind => Err(format!("unsupported C type `{kind}`")),
        }
    }

    fn typedef_name<'a>(&'a self, mut entry: &'a Entry) -> Option<&'a str> {
        for _ in 0..64 {
            match entry.kind.as_str() {
                "typedef" => return entry.attr("name"),
                "const_type" | "restrict_type" => entry = self.type_of(entry).ok()?,
                _ => return None,
            }
        }
        None
    }
}

fn void_type() -> HeaderType {
    HeaderType::Scalar {
        aba: "nil",
        c: "void".into(),
        typedef: None,
    }
}
