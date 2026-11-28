//! C declarations and entry points for selected Aba functions.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

use aba_core::errors::{codes::Code, diagnostic::Diagnostic, span::Span};
use aba_core::trees::resolved::Slot;

use aba_core::types::{CType, FnType, Mode, Param, StructDef, Type, TypeId, Types};

use crate::emitter::Emitter;
use crate::{externs, names, shape};

pub(crate) struct CExport {
    pub(crate) slot: Slot,
    pub(crate) name: String,
    pub(crate) function: Rc<FnType>,
    pub(crate) span: Span,
}

/// The C header declarations known to a library.
pub(crate) struct Header<'a> {
    types: &'a Types,
    records: HashMap<String, TypeId>,
    definitions: Vec<(Registration, String)>,
    supports: HashSet<&'static str>,
    extra_rust: String,
    prototypes: Vec<String>,
}

enum Registration {
    Record(String),
    Support(&'static str),
}

pub(crate) struct ExportCode {
    pub(crate) rust: String,
    pub(crate) prototype: String,
}

#[derive(Default)]
pub(crate) struct Parameters {
    pub(crate) c: Vec<String>,
    pub(crate) rust: Vec<String>,
    pub(crate) converted: Vec<String>,
    pub(crate) arguments: Vec<String>,
}

impl Parameters {
    pub(crate) fn add_value(
        &mut self,
        header: &mut Header<'_>,
        position: usize,
        parameter: &Param,
    ) -> Result<(), String> {
        let abi = header
            .value_type(&parameter.ty)
            .filter(|abi| *abi != CType::Void && parameter.mode != Mode::Mut)
            .ok_or_else(|| format!("C exports cannot take `{}` by value", parameter.ty))?;
        let name = format!("arg{position}");
        let local = format!("value{position}");
        self.c.push(format!("{} {name}", c_name(&abi)));
        self.rust
            .push(format!("{name}: {}", externs::c_type_text(&abi)));
        let value = externs::from_c(&abi, &name);
        self.converted.push(format!("let {local} = {value};"));
        if parameter.mode == Mode::Read && !shape::is_plain_copy(&parameter.ty) {
            self.arguments.push(format!("&{local}"));
        } else {
            self.arguments.push(local);
        }
        Ok(())
    }

    pub(crate) fn c_signature(&self) -> String {
        if self.c.is_empty() {
            "void".to_string()
        } else {
            self.c.join(", ")
        }
    }
}

impl<'a> Header<'a> {
    fn new(types: &'a Types) -> Self {
        Self {
            types,
            records: HashMap::new(),
            definitions: Vec::new(),
            supports: HashSet::new(),
            extra_rust: String::new(),
            prototypes: Vec::new(),
        }
    }

    /// Adds shared header declarations and Rust entry points once per library.
    pub(crate) fn support(&mut self, name: &'static str, header: &str, rust: &str) {
        if self.supports.insert(name) {
            self.definitions
                .push((Registration::Support(name), header.to_string()));
            self.extra_rust.push_str(rust);
        }
    }

    /// Commits only the registrations made by a valid foreign export.
    fn plan(
        &mut self,
        index: usize,
        symbol: &str,
        path: &str,
        function: &FnType,
    ) -> Result<String, String> {
        let definitions = self.definitions.len();
        let extra_rust = self.extra_rust.len();
        match export(self, index, symbol, path, function) {
            Ok(code) => {
                self.prototypes.push(code.prototype);
                Ok(code.rust)
            }
            Err(error) => {
                for (registration, _) in self.definitions.drain(definitions..) {
                    match registration {
                        Registration::Record(name) => {
                            self.records.remove(&name);
                        }
                        Registration::Support(name) => {
                            self.supports.remove(name);
                        }
                    }
                }
                self.extra_rust.truncate(extra_rust);
                Err(error)
            }
        }
    }

    pub(crate) fn has_support(&self, name: &str) -> bool {
        self.supports.contains(name)
    }

    fn finish(self) -> (String, String) {
        let header = format!(
            "#pragma once\n#include <stddef.h>\n#include <stdint.h>\n\n{}{}\n",
            self.definitions
                .into_iter()
                .map(|(_, text)| text)
                .collect::<String>(),
            self.prototypes.join("\n")
        );
        (header, self.extra_rust)
    }

    /// A by-value parameter or result. Struct declarations go before the
    /// prototypes that use them, with their own field types first.
    pub(crate) fn value_type(&mut self, ty: &Type) -> Option<CType> {
        match ty {
            Type::Struct(definition) => self.record(definition),
            other => scalar(other),
        }
    }

    fn field_type(&mut self, ty: &Type, stored: &CType, field: &str) -> Option<String> {
        match (ty, stored) {
            (Type::Array(item, count), CType::Array(stored, _)) if *count > 0 => {
                self.field_type(item, stored, &format!("{field}[{count}]"))
            }
            (Type::Array(..), _) => None,
            _ => {
                let abi = self.value_type(ty)?;
                let name = c_name(&abi);
                (abi != CType::Void && &abi == stored).then(|| format!("{name} {field}"))
            }
        }
    }

    fn record(&mut self, definition: &StructDef) -> Option<CType> {
        let layout = self.types.c_layout(definition)?.clone();
        let name = record_name(&layout.name);
        match self.records.get(&name) {
            Some(id) if *id == definition.id => return Some(CType::Struct(layout)),
            Some(_) => return None,
            None => {}
        }
        let fields = self.types.fields(definition)?;
        if fields.is_empty() {
            return None;
        }
        let mut declaration = "typedef struct {\n".to_string();
        let mut names = HashSet::new();
        for ((field, (stored, _)), ty) in definition.fields.iter().zip(&layout.fields).zip(fields) {
            let field = c_field_name(field);
            if !names.insert(field.clone()) {
                return None;
            }
            let member = self.field_type(ty, stored, &field)?;
            writeln!(declaration, "    {member};").unwrap();
        }
        writeln!(declaration, "}} {name};\n").unwrap();
        self.records.insert(name.clone(), definition.id);
        self.definitions
            .push((Registration::Record(name), declaration));
        Some(CType::Struct(layout))
    }
}

fn symbol(name: &str) -> String {
    format!("aba_{}", names::ident(name))
}

fn record_name(name: &str) -> String {
    let name = names::ident(name);
    match name.as_str() {
        "Result" | "Text" | "TextView" => format!("AbaRecord_{name}"),
        _ => format!("Aba{name}"),
    }
}

fn c_field_name(name: &str) -> String {
    let mut name = names::ident(name);
    // Some words reserved in C can still be Rust field names.
    if matches!(
        name.as_str(),
        "auto"
            | "break"
            | "case"
            | "char"
            | "const"
            | "continue"
            | "default"
            | "do"
            | "double"
            | "else"
            | "enum"
            | "extern"
            | "float"
            | "for"
            | "goto"
            | "if"
            | "inline"
            | "int"
            | "long"
            | "register"
            | "restrict"
            | "return"
            | "short"
            | "signed"
            | "sizeof"
            | "static"
            | "struct"
            | "switch"
            | "typedef"
            | "union"
            | "unsigned"
            | "void"
            | "volatile"
            | "while"
            | "_Alignas"
            | "_Alignof"
            | "_Atomic"
            | "_Bool"
            | "_Complex"
            | "_Generic"
            | "_Imaginary"
            | "_Noreturn"
            | "_Static_assert"
            | "_Thread_local"
    ) {
        name.push('_');
    }
    name
}

fn scalar(ty: &Type) -> Option<CType> {
    Some(match ty {
        Type::I8 => CType::I8,
        Type::I16 => CType::I16,
        Type::I32 => CType::I32,
        Type::I64 => CType::I64,
        Type::Isize => CType::Isize,
        Type::U8 => CType::U8,
        Type::U16 => CType::U16,
        Type::U32 => CType::U32,
        Type::U64 => CType::U64,
        Type::Usize => CType::Usize,
        Type::F32 => CType::F32,
        Type::F64 => CType::F64,
        Type::Bool => CType::Bool,
        Type::Ptr => CType::Ptr,
        Type::Nil => CType::Void,
        _ => return None,
    })
}

pub(crate) fn c_name(ty: &CType) -> String {
    match ty {
        CType::I8 => "int8_t",
        CType::I16 => "int16_t",
        CType::I32 => "int32_t",
        CType::I64 => "int64_t",
        CType::Isize => "intptr_t",
        CType::U8 | CType::Bool => "uint8_t",
        CType::U16 => "uint16_t",
        CType::U32 => "uint32_t",
        CType::U64 => "uint64_t",
        CType::Usize => "size_t",
        CType::F32 => "float",
        CType::F64 => "double",
        CType::Ptr => "void *",
        CType::Void => "void",
        CType::Struct(layout) => return record_name(&layout.name),
        _ => unreachable!("only C export types have header spellings"),
    }
    .to_string()
}

/// A C wrapper for an Aba function. Incoming record values become ordinary
/// Aba records and outgoing records are converted to their C layouts.
fn export(
    header: &mut Header<'_>,
    index: usize,
    name: &str,
    path: &str,
    function: &FnType,
) -> Result<ExportCode, String> {
    if let Some(export) = crate::c_export_text::export(header, index, name, path, function) {
        return export;
    }
    let mut parameters = Parameters::default();
    for (index, parameter) in function.params.iter().enumerate() {
        parameters.add_value(header, index, parameter)?;
    }
    let result = header
        .value_type(&function.ret)
        .ok_or_else(|| format!("C exports cannot return `{}`", function.ret))?;
    let prototype = format!("{} {name}({});", c_name(&result), parameters.c_signature());
    let rust_result = externs::c_type_text(&result);
    let returned = externs::to_c(
        &result,
        &format!("{path}({})", parameters.arguments.join(", ")),
    );
    let rust = format!(
        "#[unsafe(export_name = {name:?})]\n         pub extern \"C\" fn __aba_c_export_{index}({}) -> {rust_result} {{\n    \
         __aba_initialize_c_library();\n    {}\n    let result = {returned};\n    rt::flush();\n    result\n}}\n",
        parameters.rust.join(", "),
        parameters.converted.join("\n    ")
    );
    Ok(ExportCode { rust, prototype })
}

pub(crate) fn write(
    exports: &[CExport],
    emitter: &Emitter<'_>,
    types: &Types,
    building_library: bool,
    rust: &mut String,
) -> (Option<String>, Vec<Diagnostic>) {
    if exports.is_empty() {
        return (None, Vec::new());
    }
    let mut header = Header::new(types);
    let mut symbols = HashSet::new();
    let mut accepted = Vec::new();
    let mut errors = Vec::new();
    header.support("library-init", "", C_LIBRARY_INIT);
    for (index, export) in exports.iter().enumerate() {
        let symbol = symbol(&export.name);
        let report = |message| {
            Diagnostic::error(Code::BadForm, message)
                .at(export.span)
                .label("in this C export contract")
        };
        let Some(path) = emitter.user_function(export.slot) else {
            errors.push(report(format!(
                "C export `{}` needs an Aba function definition",
                export.name
            )));
            continue;
        };
        if symbols.contains(&symbol) {
            errors.push(report(format!(
                "more than one C export would be named `{symbol}`"
            )));
            continue;
        }
        match header.plan(index, &symbol, &path, &export.function) {
            Ok(code) => {
                symbols.insert(symbol.clone());
                accepted.push((symbol, export.span));
                if building_library {
                    rust.push_str(&emitter.mark(export.span, &code));
                }
            }
            Err(message) => errors.push(report(message)),
        }
    }
    for (symbol, span) in accepted {
        if crate::c_export_text::reserves_symbol(&header, &symbol) {
            errors.push(
                Diagnostic::error(
                    Code::BadForm,
                    format!("C export `{symbol}` conflicts with an owned-text helper"),
                )
                .at(span)
                .label("rename this C export"),
            );
        }
    }
    let (header, support) = header.finish();
    if building_library {
        rust.push_str(&support);
    }
    (Some(header), errors)
}

const C_LIBRARY_INIT: &str = "
fn __aba_initialize_c_library() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| { rt::start(); main_of_program(); });
}
";
