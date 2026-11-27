//! ABI declarations and entry points for fallible C exports and text.

use aba_core::types::{FnType, Mode, Param, Type};

use crate::c_exports::{ExportCode, Header, Parameters, c_name};
use crate::externs;

const RESULT_CODES: &[(&str, i32)] = &[
    ("OK", 0),
    ("ERROR", 1),
    ("INVALID_UTF8", 2),
    ("PANIC", 3),
    ("INVALID_ARGUMENT", 4),
];

const TEXT_HEADER: &str = "\
/* Borrowed UTF-8 bytes. The data must be readable for len bytes. */
typedef struct {
    const unsigned char *data;
    size_t len;
} AbaTextView;

";

const OWNED_HEADER: &str = "\
typedef struct AbaText AbaText;
/* This view is valid until its owning text is dropped. */
AbaTextView aba_text_view(const AbaText *text);
/* Drop an owned handle once, after its last use. */
void aba_text_drop(AbaText *text);

";

const OWNED_RUST: &str = r#"
fn aba_own_exported_text(text: String) -> *mut std::ffi::c_void {
    Box::into_raw(Box::new(text)).cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aba_text_view(text: *const std::ffi::c_void) -> aba_c_text::TextView {
    match unsafe { text.cast::<String>().as_ref() } {
        Some(text) => aba_c_text::TextView {
            data: text.as_ptr(),
            len: text.len(),
        },
        None => aba_c_text::TextView {
            data: std::ptr::null(),
            len: 0,
        },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aba_text_drop(text: *mut std::ffi::c_void) {
    if !text.is_null() {
        drop(unsafe { Box::from_raw(text.cast::<String>()) });
    }
}
"#;

pub(crate) fn reserves_symbol(header: &Header<'_>, symbol: &str) -> bool {
    header.has_support("owned-text") && matches!(symbol, "aba_text_view" | "aba_text_drop")
}

fn is_text(ty: &Type) -> bool {
    matches!(ty, Type::Str | Type::String)
}

fn add_status(header: &mut Header<'_>) {
    use std::fmt::Write as _;

    let mut c = "typedef int32_t AbaResult;\nenum {\n".to_string();
    let mut rust = "#[allow(dead_code)]\nmod aba_c_export {\n".to_string();
    for (name, value) in RESULT_CODES {
        writeln!(c, "    ABA_{name} = {value},").unwrap();
        writeln!(rust, "    pub const {name}: i32 = {value};").unwrap();
    }
    c.push_str("};\n\n");
    rust.push_str("}\n");
    header.support("result", &c, &rust);
}

fn add_text(header: &mut Header<'_>) {
    add_status(header);
    header.support(
        "text-view",
        TEXT_HEADER,
        include_str!("../runtime/c_export_text.rs"),
    );
}

fn add_owned_text(header: &mut Header<'_>) {
    add_text(header);
    header.support("owned-text", OWNED_HEADER, OWNED_RUST);
}

fn text_argument(
    parameter: &Param,
    parameter_name: &str,
    local: &str,
) -> Result<(String, String), String> {
    if parameter.mode == Mode::Mut {
        return Err("a C text view cannot be lent to change".to_string());
    }
    let read = format!("unsafe {{ {parameter_name}.read() }}?");
    let value = if parameter.mode == Mode::Own || parameter.ty == Type::String {
        format!("({read}).to_owned()")
    } else {
        read
    };
    let argument = if parameter.mode == Mode::Read && parameter.ty == Type::String {
        format!("&{local}")
    } else {
        local.to_string()
    };
    Ok((format!("let {local} = {value};"), argument))
}

/// Writes only after the Rust call and all conversions have succeeded.
fn body(converted: &[String], call: &str, output: bool) -> String {
    let check_output = if output {
        "    if output.is_null() { return aba_c_export::INVALID_ARGUMENT; }\n"
    } else {
        ""
    };
    let commit = if output {
        "unsafe { output.write(value); } "
    } else {
        ""
    };
    let success = if output { "value" } else { "_" };
    format!(
        "{check_output}\
         let result = rt::contain_c_export_panic(|| -> Result<_, i32> {{\n        \
         {}\n        __aba_initialize_c_library();\n        Ok({call})\n    }});\n    \
         rt::flush();\n    \
         match result {{\n        \
         Ok(Ok({success})) => {{ {commit}aba_c_export::OK }}\n        \
         Ok(Err(code)) => code,\n        \
         Err(()) => aba_c_export::PANIC,\n    }}",
        converted.join("\n        ")
    )
}

/// Fallible exports use a result code and, when needed, an output pointer.
/// Text parameters validate UTF-8, so they use this convention too.
pub(crate) fn export(
    header: &mut Header<'_>,
    index: usize,
    name: &str,
    path: &str,
    function: &FnType,
) -> Option<Result<ExportCode, String>> {
    let (success, returns_result) = match &function.ret {
        Type::Result(ok, _) => (ok.as_ref(), true),
        other => (other, false),
    };
    if !returns_result
        && !is_text(success)
        && !function
            .params
            .iter()
            .any(|parameter| is_text(&parameter.ty))
    {
        return None;
    }
    Some(build_export(
        header,
        index,
        name,
        path,
        function,
        success,
        returns_result,
    ))
}

fn build_export(
    header: &mut Header<'_>,
    index: usize,
    name: &str,
    path: &str,
    function: &FnType,
    success: &Type,
    returns_result: bool,
) -> Result<ExportCode, String> {
    add_status(header);
    let mut parameters = Parameters::default();
    for (position, parameter) in function.params.iter().enumerate() {
        let parameter_name = format!("arg{position}");
        let local = format!("value{position}");
        if is_text(&parameter.ty) {
            add_text(header);
            let (binding, argument) = text_argument(parameter, &parameter_name, &local)?;
            parameters.c.push(format!("AbaTextView {parameter_name}"));
            parameters
                .rust
                .push(format!("{parameter_name}: aba_c_text::TextView"));
            parameters.converted.push(binding);
            parameters.arguments.push(argument);
        } else {
            parameters.add_value(header, position, parameter)?;
        }
    }

    let call = format!("{path}({})", parameters.arguments.join(", "));
    let received = if returns_result {
        format!("{call}.map_err(|_| aba_c_export::ERROR)?")
    } else {
        call
    };
    let output = *success != Type::Nil;
    let c_value = if is_text(success) {
        add_owned_text(header);
        parameters.c.push("AbaText **output".to_string());
        parameters
            .rust
            .push("output: *mut *mut std::ffi::c_void".to_string());
        "aba_own_exported_text(value)".to_string()
    } else {
        let abi = header
            .value_type(success)
            .ok_or_else(|| format!("C exports cannot return `{success}`"))?;
        if output {
            parameters.c.push(format!("{} *output", c_name(&abi)));
            parameters
                .rust
                .push(format!("output: *mut {}", externs::c_type_text(&abi)));
        }
        externs::to_c(&abi, "value")
    };
    let prototype = format!("AbaResult {name}({});", parameters.c_signature());
    let call = format!("{{ let value = {received}; {c_value} }}");
    let body = body(&parameters.converted, &call, output);
    let rust = format!(
        "#[unsafe(export_name = {name:?})]\npub unsafe extern \"C\" fn __aba_c_export_{index}({}) -> i32 {{\n    {body}\n}}\n",
        parameters.rust.join(", ")
    );
    Ok(ExportCode { rust, prototype })
}
