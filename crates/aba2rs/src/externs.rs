//! C functions and C structs as Rust: a contract bound to a C function
//! becomes a declaration and a Rust function that crosses each value; an
//! `(extern "C")` struct gets a `#[repr(C)]` twin.

use aba_core::types::{CCallbackContext, CStruct, CType, FnType, Link, Mode, Type};

use crate::names;
use crate::printer::{self, Unnamed};
use crate::shape;

/// What starts a line of the Rust that names a folder a library is in.
/// rustc is told to look there.
pub const LINK_FOLDER: &str = "// aba links from: ";
pub const LINK_LIBRARY: &str = "// aba links library: ";

fn twin_name(name: &str) -> String {
    format!("C_{}", names::type_ident(name))
}

/// The Rust type C's `c` is held in.
pub fn c_type_text(c: &CType) -> String {
    match c {
        CType::I8 => "i8".to_string(),
        CType::I16 => "i16".to_string(),
        CType::I32 => "i32".to_string(),
        CType::I64 => "i64".to_string(),
        CType::I128 => "i128".to_string(),
        CType::Isize => "isize".to_string(),
        CType::U8 | CType::Bool => "u8".to_string(),
        CType::U16 => "u16".to_string(),
        CType::U32 | CType::Char => "u32".to_string(),
        CType::U64 => "u64".to_string(),
        CType::U128 => "u128".to_string(),
        CType::Usize => "usize".to_string(),
        CType::F32 => "f32".to_string(),
        CType::F64 => "f64".to_string(),
        CType::Str => "*const std::ffi::c_char".to_string(),
        CType::Ptr => "*mut std::ffi::c_void".to_string(),
        CType::Bytes => "*mut u8".to_string(),
        CType::Void => "()".to_string(),
        CType::Callback { params, ret, .. } => format!(
            "unsafe extern \"C\" fn({}) -> {}",
            params
                .iter()
                .map(c_type_text)
                .collect::<Vec<_>>()
                .join(", "),
            c_type_text(ret)
        ),
        CType::Struct(layout) => twin_name(&layout.name),
        CType::Array(item, length) => format!("[{}; {length}]", c_type_text(item)),
    }
}

pub(crate) fn to_c(c: &CType, value: &str) -> String {
    match c {
        CType::Bool => format!("u8::from({value})"),
        CType::Char => format!("u32::from({value})"),
        CType::Ptr => {
            format!("std::ptr::with_exposed_provenance_mut::<std::ffi::c_void>({value}.0)")
        }
        CType::Struct(layout) => format!("{}_to_c(&{value})", twin_name(&layout.name)),
        CType::Array(item, length) => format!(
            "{{ let items = &{value}; std::array::from_fn::<_, {length}, _>(|index| {}) }}",
            to_c(item, "items[index]")
        ),
        // Numbers cross as they are, and text and bytes as pointers made
        // where a call is.
        _ => value.to_string(),
    }
}

pub(crate) fn from_c(c: &CType, value: &str) -> String {
    match c {
        CType::Bool => format!("({value} != 0)"),
        CType::Char => format!("rt::c_char_of({value})"),
        CType::Ptr => format!("rt::Ptr({value}.expose_provenance())"),
        CType::Str => format!("rt::c_text({value})"),
        CType::Struct(layout) => format!("{}_from_c({value})", twin_name(&layout.name)),
        CType::Array(item, length) => format!(
            "{{ let items = {value}; std::array::from_fn::<_, {length}, _>(|index| {}) }}",
            from_c(item, "items[index]")
        ),
        _ => value.to_string(),
    }
}

/// The name a library is linked by: `libm` is `m`. `None` for the C
/// library every Rust program is linked with already.
fn linked_name(library: Option<&str>) -> Option<String> {
    let library = library.filter(|name| !name.is_empty() && *name != "libc")?;
    let file = library.rsplit('/').next().unwrap_or(library);
    let bare = file.strip_prefix("lib").unwrap_or(file);
    let bare = bare.split(".so").next().unwrap_or(bare);
    let bare = bare.split(".dylib").next().unwrap_or(bare);
    Some(bare.to_string())
}

/// A C function a contract binds, as Rust: its declaration and `rust_name`,
/// a function Aba calls with its own values and the place of the call.
pub fn c_function_text(rust_name: &str, link: &Link, function: &FnType) -> String {
    let Link::C {
        library,
        header_library,
        native_shim,
        symbol,
        params,
        ret,
        blocking,
        variadic,
    } = link
    else {
        return String::new();
    };
    let declared = format!("c_{rust_name}");
    let shim_link = native_shim
        .as_ref()
        .map_or_else(String::new, |path| format!("{LINK_LIBRARY}{path}\n"));
    let fixed = variadic.unwrap_or(params.len()).min(params.len());
    let mut c_parameters: Vec<String> = Vec::with_capacity(params.len() + 1);
    let mut parameters: Vec<String> = Vec::with_capacity(params.len() + 1);
    let mut before: Vec<String> = Vec::new();
    let mut given: Vec<String> = Vec::with_capacity(params.len());
    let mut after: Vec<String> = Vec::new();
    let mut callbacks = Vec::new();
    let mut context_argument = None;
    for (index, (c, parameter)) in params.iter().zip(&function.params).enumerate() {
        let name = format!("a{index}");
        let written = printer::parameter_text(parameter, Unnamed::Elided);
        parameters.push(format!("{name}: {written}"));
        let crossing = format!("c{index}");
        let changes = parameter.mode == Mode::Mut;
        let c_text = c_type_text(c);
        let c_parameter = match (c, changes) {
            (CType::Bytes, true) => "*mut u8".to_string(),
            (CType::Bytes, false) => "*const u8".to_string(),
            (_, true) => format!("*mut {c_text}"),
            _ => c_text.clone(),
        };
        let is_lent =
            parameter.mode == Mode::Read && !shape::is_plain_copy(&shape::normal(&parameter.ty));
        let value = match is_lent {
            true => format!("(*{name})"),
            false => name.clone(),
        };
        match (c, changes) {
            (
                CType::Callback {
                    params,
                    ret,
                    context,
                },
                _,
            ) => {
                let Type::Function(callback) = &parameter.ty else {
                    unreachable!("callback ABI parameters have Aba function types");
                };
                before.push(callback_text(
                    index, params, ret, *context, callback, &written,
                ));
                callbacks.push(index);
                if let Some(context) = context {
                    context_argument = Some((context.argument, format!("state_pointer_{index}")));
                }
            }
            (CType::Str, _) => {
                before.push(format!("let {crossing}_text = rt::c_string(&{name});"));
                before.push(format!("let {crossing} = {crossing}_text.as_ptr();"));
            }
            (CType::Bytes, true) => {
                before.push(format!("let {crossing} = rt::c_bytes_mut({name});"));
            }
            (CType::Bytes, false) => {
                before.push(format!("let {crossing}_copy = rt::c_bytes_copy(&{name});"));
                before.push(format!(
                    "let {crossing} = rt::c_bytes_ptr(&{crossing}_copy);"
                ));
            }
            (_, true) => {
                let held = format!("{crossing}_held");
                before.push(format!(
                    "let mut {held}: {c_text} = {};",
                    to_c(c, &format!("(*{name})"))
                ));
                before.push(format!("let {crossing} = &mut {held} as *mut {c_text};"));
                after.push(format!("*{name} = {};", from_c(c, &held)));
            }
            _ => {
                before.push(format!("let {crossing}: {c_text} = {};", to_c(c, &value)));
            }
        }
        // C widens what it takes past its named parameters.
        let passed = match (index >= fixed, c, changes) {
            (true, CType::I8 | CType::I16 | CType::U8 | CType::U16 | CType::Bool, false) => {
                format!("i32::from({crossing})")
            }
            (true, CType::F32, false) => format!("f64::from({crossing})"),
            _ => crossing,
        };
        given.push(passed);
        if index < fixed {
            c_parameters.push(format!("p{index}: {c_parameter}"));
        }
    }
    if let Some((index, pointer)) = context_argument {
        given.insert(index, pointer);
        c_parameters.insert(index, format!("context: {}", c_type_text(&CType::Ptr)));
    }
    if variadic.is_some() {
        c_parameters.push("...".to_string());
    }
    let c_result = match ret {
        CType::Void => String::new(),
        other => format!(" -> {}", c_type_text(other)),
    };
    // A library named by its path is looked for in its folder, as the
    // program builds and as it runs.
    let folder_line = match library.as_deref().and_then(|name| name.rsplit_once('/')) {
        Some((folder, _)) if !folder.is_empty() => format!("{LINK_FOLDER}{folder}\n"),
        _ => String::new(),
    };
    let link_line = match (header_library, library.as_deref()) {
        (true, Some(path)) => format!("{folder_line}{shim_link}{LINK_LIBRARY}{path}\n"),
        _ => match linked_name(library.as_deref()) {
            Some(name) => format!("{folder_line}#[link(name = {name:?})]\n"),
            None => String::new(),
        },
    };
    let result = match shape::normal(&function.ret) {
        Type::Nil => String::new(),
        other => format!(" -> {}", printer::type_text(&other, Unnamed::Result)),
    };
    let call = format!("function({})", given.join(", "));
    let call = callbacks.into_iter().rev().fold(call, |call, index| {
        format!("rt::with_c_callback(&CALLBACK_{index}, state_pointer_{index}, || {{ {call} }})")
    });
    let called = match blocking {
        true => format!(
            "let called = rt::Unshared(move || unsafe {{ {call} }});\n    let result = rt::blocking(called);"
        ),
        false => {
            format!("rt::flush();\n    let result = unsafe {{ {call} }};\n    rt::note_errno();")
        }
    };
    parameters.push("here: rt::Here".to_string());
    // The C function is reached by its address, not declared as a Rust
    // function: std declares some C functions itself, as `open`, with types of
    // its own, and a second declaration of the symbol would clash.
    let c_parameters: Vec<String> = c_parameters
        .into_iter()
        .map(|parameter| match parameter.split_once(": ") {
            Some((_, written)) => written.to_string(),
            None => parameter,
        })
        .collect();
    let function_type = format!(
        "unsafe extern \"C\" fn({}){c_result}",
        c_parameters.join(", ")
    );
    format!(
        "{link_line}unsafe extern \"C\" {{\n    #[link_name = {symbol:?}]\n    static {declared}: u8;\n}}\n\
         fn {rust_name}({}){result} {{\n    let function: {function_type} = unsafe {{ std::mem::transmute(std::ptr::addr_of!({declared}) as *const ()) }};\n    {}\n    {called}\n    {}\n    {}\n}}\n",
        parameters.join(", "),
        before.join("\n    "),
        after.join("\n    "),
        from_c(ret, "result")
    )
}

/// The trampoline pairs a C ABI function with the Aba value lent for this call.
/// Its slot is private to this trampoline and contains a pointer to the matching
/// RefCell only on the calling thread until the raw C call returns.
fn callback_text(
    index: usize,
    params: &[CType],
    ret: &CType,
    context: Option<CCallbackContext>,
    callback: &FnType,
    written: &str,
) -> String {
    let context_index = context.map(|context| context.parameter);
    let mut arguments = callback.params.iter();
    let mut given = Vec::new();
    let mut c_parameters = Vec::with_capacity(params.len());
    for (position, c) in params.iter().enumerate() {
        let name = format!("p{position}");
        c_parameters.push(format!("{name}: {}", c_type_text(c)));
        if Some(position) == context_index {
            continue;
        }
        let parameter = arguments.next().expect("the callback has the checked ABI");
        let value = from_c(c, &name);
        given.push(if !shape::is_plain_copy(&shape::normal(&parameter.ty)) {
            format!("&{value}")
        } else {
            value
        });
    }
    let c_parameters = c_parameters.join(", ");
    let c_result = c_type_text(ret);
    let invoke = format!("(body)({})", given.join(", "));
    let result = to_c(ret, &invoke);
    let provided = context_index.map_or_else(
        || "None".to_owned(),
        |position| format!("Some(p{position})"),
    );
    let get_body = if callback.changes {
        "&mut *state.try_borrow_mut().unwrap_or_else(|_| rt::panic(\"C reentered a mutable Aba callback\"))"
    } else {
        "&*state.borrow()"
    };
    format!(
        "std::thread_local! {{ static CALLBACK_{index}: std::cell::Cell<*mut std::ffi::c_void> = const {{ std::cell::Cell::new(std::ptr::null_mut()) }}; }}\n\
         unsafe extern \"C\" fn c{index}({c_parameters}) -> {c_result} {{\n\
         rt::run_c_callback(|| {{\n\
         let active = rt::c_callback_state(&CALLBACK_{index}, {provided});\n\
         let state = unsafe {{ &*active.cast::<std::cell::RefCell<{written}>>() }};\n\
         let body = {get_body};\n\
         {result}\n}})\n}}\n\
         let mut callback_state_{index} = std::cell::RefCell::new(a{index});\n\
         let state_pointer_{index} = std::ptr::from_mut(&mut callback_state_{index}).cast::<std::ffi::c_void>();"
    )
}

/// The `#[repr(C)]` twin of a struct marked `(extern "C")`, with how the
/// struct turns into it, into its bytes, and back.
pub fn c_struct_text(of: &Type, layout: &CStruct) -> String {
    let Type::Struct(definition) = of else {
        return String::new();
    };
    let name = names::type_ident(definition.family());
    let twin = twin_name(&layout.name);
    let mut twin_fields: Vec<String> = Vec::with_capacity(layout.fields.len());
    let mut to_twin: Vec<String> = Vec::with_capacity(layout.fields.len());
    let mut from_twin: Vec<String> = Vec::with_capacity(layout.fields.len());
    let mut written: Vec<String> = Vec::with_capacity(layout.fields.len());
    let mut read: Vec<String> = Vec::with_capacity(layout.fields.len());
    for (index, (c, at)) in layout.fields.iter().enumerate() {
        let field = names::ident(&definition.fields[index]);
        twin_fields.push(format!("    pub {field}: {},", c_type_text(c)));
        to_twin.push(format!("{field}: {}", to_c(c, &format!("value.{field}"))));
        from_twin.push(format!("{field}: {}", from_c(c, &format!("value.{field}"))));
        written.push(write_bytes(c, &format!("value.{field}"), &at.to_string()));
        read.push(format!("{field}: {}", read_bytes(c, &at.to_string())));
    }
    format!(
        "#[repr(C)]\n#[derive(Clone, Copy)]\npub struct {twin} {{\n{}\n}}\n\
         fn {twin}_to_c(value: &{name}) -> {twin} {{ {twin} {{ {} }} }}\n\
         fn {twin}_from_c(value: {twin}) -> {name} {{ {name} {{ {} }} }}\n\
         fn {twin}_bytes(value: &{name}) -> rt::Bytes {{\n    let mut out = vec![0u8; {}];\n    {}\n    rt::Bytes(out)\n}}\n\
         fn {twin}_from_bytes(bytes: &rt::Bytes) -> Result<{name}, String> {{\n    let bytes = &bytes.0;\n    if bytes.len() != {} {{\n        return Err(format!(\"{{}} bytes, not the {} a {} takes\", bytes.len()));\n    }}\n    Ok({name} {{ {} }})\n}}\n",
        twin_fields.join("\n"),
        to_twin.join(", "),
        from_twin.join(", "),
        layout.size,
        written.join("\n    "),
        layout.size,
        layout.size,
        layout.name,
        read.join(", ")
    )
}

fn write_bytes(c: &CType, value: &str, at: &str) -> String {
    match c {
        CType::Struct(layout) => {
            let mut lines: Vec<String> = Vec::with_capacity(layout.fields.len());
            for (field, (inner, offset)) in layout.fields.iter().enumerate() {
                let name = field_name_of(layout, field);
                lines.push(write_bytes(
                    inner,
                    &format!("{value}.{name}"),
                    &format!("({at} + {offset})"),
                ));
            }
            format!("{{ {} }}", lines.join(" "))
        }
        CType::Array(item, length) => format!(
            "for index in 0..{length} {{ {} }}",
            write_bytes(
                item,
                &format!("{value}[index]"),
                &format!("({at} + index * {})", item.size())
            )
        ),
        // an address is written as the number it is
        CType::Ptr => {
            let size = c.size();
            format!("out[{at}..{at} + {size}].copy_from_slice(&{value}.0.to_ne_bytes());")
        }
        _ => {
            let size = c.size();
            format!(
                "out[{at}..{at} + {size}].copy_from_slice(&{}.to_ne_bytes());",
                to_c(c, value)
            )
        }
    }
}

fn read_bytes(c: &CType, at: &str) -> String {
    match c {
        CType::Struct(layout) => {
            let mut fields: Vec<String> = Vec::with_capacity(layout.fields.len());
            for (field, (inner, offset)) in layout.fields.iter().enumerate() {
                let name = field_name_of(layout, field);
                fields.push(format!(
                    "{name}: {}",
                    read_bytes(inner, &format!("({at} + {offset})"))
                ));
            }
            format!(
                "{} {{ {} }}",
                names::type_ident(&layout.name),
                fields.join(", ")
            )
        }
        CType::Array(item, length) => format!(
            "std::array::from_fn::<_, {length}, _>(|index| {})",
            read_bytes(item, &format!("({at} + index * {})", item.size()))
        ),
        _ => {
            let held = c_type_text(c);
            let size = c.size();
            let raw = format!(
                "{held}::from_ne_bytes(bytes[{at}..{at} + {size}].try_into().expect(\"the size was checked\"))"
            );
            match c {
                CType::Ptr => format!(
                    "rt::Ptr(usize::from_ne_bytes(bytes[{at}..{at} + {size}].try_into().expect(\"the size was checked\")))"
                ),
                _ => from_c(c, &raw),
            }
        }
    }
}

thread_local! {
    /// The field names of each C struct met, by its name: a nested C
    /// struct's layout says only its fields' C types.
    static FIELD_NAMES: std::cell::RefCell<std::collections::HashMap<String, Vec<String>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Notes the field names of the C struct named `name`.
pub fn note_fields(name: &str, fields: &[String]) {
    FIELD_NAMES.with(|known| {
        known.borrow_mut().insert(
            name.to_string(),
            fields.iter().map(|f| names::ident(f)).collect(),
        );
    });
}

fn field_name_of(layout: &CStruct, index: usize) -> String {
    FIELD_NAMES.with(|known| {
        known
            .borrow()
            .get(&layout.name)
            .and_then(|fields| fields.get(index).cloned())
            .unwrap_or_else(|| format!("field_{index}"))
    })
}
