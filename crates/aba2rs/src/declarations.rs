//! Aba's structs, variants and enums as Rust type declarations, with how
//! each is shown.

use std::collections::HashSet;
use std::rc::Rc;

use aba_core::types::{EnumDef, Generic, StructDef, Type, VariantDef};

use crate::emitter::Emitter;
use crate::names;
use crate::printer::{self, Unnamed};
use crate::shape;

/// The impls a user wrote for a type that Rust has a trait for, each by
/// its Rust path.
#[derive(Clone, Debug, Default)]
pub struct UserImpls {
    pub show: Option<String>,
    pub repr: Option<String>,
    pub equal: Option<String>,
    pub hash: Option<String>,
    pub drop: Option<DropFunction>,
}

/// A user's `drop!`.
#[derive(Clone, Debug)]
pub struct DropFunction {
    pub path: String,
    /// Whether it takes the value to change it, with `mut`.
    pub changes: bool,
}

fn shown_name(family: &str) -> &str {
    family.rsplit('/').next().unwrap_or(family)
}

/// What comes after `impl` and after the type's name, for a type with
/// these source names and type parameters: `<'a, T: Bound>` and `<'a, T>`.
struct Headers {
    declared: String,
    bounded: String,
    used: String,
}

fn headers(sources: &[String], generic: &Generic, bound: &str) -> Headers {
    let lifetimes: Vec<String> = sources
        .iter()
        .map(|source| names::lifetime(source))
        .collect();
    let parameters: Vec<String> = generic
        .params
        .iter()
        .map(|parameter| names::ident(&parameter.name))
        .collect();
    let join = |bound: &str| {
        let mut parts = lifetimes.clone();
        for parameter in &parameters {
            parts.push(match bound.is_empty() {
                true => parameter.clone(),
                false => format!("{parameter}: {bound}"),
            });
        }
        match parts.is_empty() {
            true => String::new(),
            false => format!("<{}>", parts.join(", ")),
        }
    };
    Headers {
        declared: join(""),
        bounded: join(bound),
        used: join(""),
    }
}

/// Whether Rust can derive `Clone` and `PartialEq` for a value of the
/// type: it holds no fn, dread or iterator, and no borrow to change.
fn can_derive(emitter: &Emitter, value_type: &Type, seen: &mut HashSet<String>) -> bool {
    match shape::normal(value_type) {
        Type::Function(_) | Type::Dread(_) | Type::Items(_) | Type::Chan(_) => false,
        Type::Ref { mutable: true, .. } => false,
        Type::Ref { inner, .. } => can_derive(emitter, &inner, seen),
        Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
            can_derive(emitter, &item, seen)
        }
        Type::Result(ok, err) => can_derive(emitter, &ok, seen) && can_derive(emitter, &err, seen),
        Type::Struct(definition) => {
            if !seen.insert(definition.name.clone()) {
                return true;
            }
            let of = Type::Struct(definition);
            let fields = emitter.fields(&of);
            fields.iter().all(|field| can_derive(emitter, field, seen))
        }
        Type::Variant(definition) => {
            if !seen.insert(definition.name.clone()) {
                return true;
            }
            let of = Type::Variant(definition);
            let cases = emitter.cases(&of);
            let mut held = cases.iter().flatten();
            held.all(|part| can_derive(emitter, part, seen))
        }
        _ => true,
    }
}

/// Whether a value of the type is, or holds, one with a user's `drop!`:
/// Rust gives such a value no `Clone`, as nothing says how to copy it.
fn holds_a_drop(emitter: &Emitter, value_type: &Type, seen: &mut HashSet<String>) -> bool {
    match shape::normal(value_type) {
        Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
            holds_a_drop(emitter, &item, seen)
        }
        Type::Result(ok, err) => {
            holds_a_drop(emitter, &ok, seen) || holds_a_drop(emitter, &err, seen)
        }
        Type::Struct(definition) => {
            if emitter
                .dropped
                .contains(&names::type_ident(definition.family()))
            {
                return true;
            }
            if !seen.insert(definition.name.clone()) {
                return false;
            }
            let of = Type::Struct(definition);
            let fields = emitter.fields(&of);
            fields
                .iter()
                .any(|field| holds_a_drop(emitter, field, seen))
        }
        Type::Variant(definition) => {
            if emitter
                .dropped
                .contains(&names::type_ident(definition.family()))
            {
                return true;
            }
            if !seen.insert(definition.name.clone()) {
                return false;
            }
            let of = Type::Variant(definition);
            let cases = emitter.cases(&of);
            let mut held = cases.iter().flatten();
            held.any(|part| holds_a_drop(emitter, part, seen))
        }
        _ => false,
    }
}

fn derive_line(
    emitter: &Emitter,
    held: &[Type],
    copy: bool,
    hashes: bool,
    comp: bool,
    user: &UserImpls,
) -> String {
    let mut seen: HashSet<String> = HashSet::new();
    let derivable = held.iter().all(|part| can_derive(emitter, part, &mut seen));
    let mut seen: HashSet<String> = HashSet::new();
    let dropped = user.drop.is_some()
        || held
            .iter()
            .any(|part| holds_a_drop(emitter, part, &mut seen));
    let mut traits: Vec<&str> = Vec::new();
    if derivable && !dropped {
        traits.push("Clone");
    }
    if derivable && user.equal.is_none() {
        traits.push("PartialEq");
    }
    // `Comp`: it compares field by field, as the checker saw it can.
    if derivable && comp {
        traits.push("PartialOrd");
    }
    if copy && derivable {
        traits.push("Copy");
    }
    // Hash, derived: it hashes part by part, as the checker saw it can.
    if hashes && user.hash.is_none() {
        traits.push("Hash");
    }
    match traits.is_empty() {
        true => String::new(),
        false => format!("#[derive({})]\n", traits.join(", ")),
    }
}

fn show_part(place: &str, declared: &Type) -> String {
    match shape::normal(declared) {
        Type::Function(_) => "out.push_str(\"<fn>\");".to_string(),
        Type::Items(_) => "out.push_str(\"<items>\");".to_string(),
        _ => format!("rt::part(&{place}, out);"),
    }
}

fn impls_text(
    name: &str,
    parts: &Headers,
    repr_body: &str,
    copy: bool,
    user: &UserImpls,
) -> String {
    // A user's function reads the value as its parameter is declared: a
    // `Copy` value as itself, any other through a borrow.
    let this = if copy { "*self" } else { "self" };
    let show = match &user.show {
        Some(path) => {
            format!("\n    fn show(&self, out: &mut String) {{ out.push_str(&{path}({this})); }}")
        }
        None => String::new(),
    };
    let repr_body = match &user.repr {
        Some(path) => format!("        out.push_str(&{path}({this}));"),
        None => repr_body.to_string(),
    };
    let mut text = format!(
        "impl{} rt::Show for {name}{} {{\n    fn repr(&self, out: &mut String) {{\n{repr_body}\n    }}{show}\n}}\n",
        parts.bounded, parts.used
    );
    if let Some(path) = &user.equal {
        text.push_str(&format!(
            "impl{} PartialEq for {name}{} {{\n    fn eq(&self, other: &Self) -> bool {{ {path}({this}, {}) }}\n}}\n",
            parts.declared,
            parts.used,
            if copy { "*other" } else { "other" }
        ));
    }
    if let Some(path) = &user.hash {
        text.push_str(&format!(
            "impl{} std::hash::Hash for {name}{} {{\n    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {{ state.write_u64({path}({this})); }}\n}}\n",
            parts.declared, parts.used
        ));
    }
    if let Some(drop) = &user.drop {
        let given = if drop.changes { "self" } else { "&*self" };
        text.push_str(&format!(
            "impl{} Drop for {name}{} {{\n    fn drop(&mut self) {{ {}({given}); }}\n}}\n",
            parts.declared, parts.used, drop.path
        ));
    }
    text
}

/// A struct as Rust, with how it is shown.
pub fn struct_text(emitter: &Emitter, definition: &Rc<StructDef>, user: &UserImpls) -> String {
    let of = Type::Struct(Rc::clone(definition));
    let fields = emitter.fields(&of);
    let name = names::type_ident(definition.family());
    let body_name = emitter.body_name(&of);
    let parts = headers(&definition.sources, &definition.generic, "rt::Show");
    let derive = derive_line(
        emitter,
        &fields,
        definition.copy,
        definition.hash,
        definition.comp,
        user,
    );
    let mut declared: Vec<String> = Vec::with_capacity(fields.len());
    let mut shown: Vec<String> = Vec::with_capacity(fields.len());
    for (index, field) in fields.iter().enumerate() {
        let field_name = names::ident(&definition.fields[index]);
        let field_type = printer::type_text(field, Unnamed::Static);
        declared.push(format!("    pub {field_name}: {field_type},"));
        shown.push(format!(
            "        out.push_str(\" :{} \");\n        {}",
            definition.fields[index],
            show_part(&format!("this.{field_name}"), field)
        ));
    }
    let mut text = format!(
        "{derive}pub struct {body_name}{} {{\n{}\n}}\n",
        parts.declared,
        declared.join("\n")
    );
    let this = match emitter.is_boxed(&of) {
        true => {
            text.push_str(&format!(
                "{derive}pub struct {name}{}(pub Box<{body_name}{}>);\n",
                parts.declared, parts.used
            ));
            "&*self.0"
        }
        false => "self",
    };
    let repr_body = format!(
        "        let this = {this};\n        out.push_str(\"({}\");\n{}\n        out.push(')');",
        shown_name(definition.family()),
        shown.join("\n")
    );
    text.push_str(&impls_text(
        &name,
        &parts,
        &repr_body,
        definition.copy,
        user,
    ));
    text
}

/// A variant as Rust, with how it is shown.
pub fn variant_text(emitter: &Emitter, definition: &Rc<VariantDef>, user: &UserImpls) -> String {
    let of = Type::Variant(Rc::clone(definition));
    let cases = emitter.cases(&of);
    let name = names::type_ident(definition.family());
    let body_name = emitter.body_name(&of);
    let parts = headers(&definition.sources, &definition.generic, "rt::Show");
    let held: Vec<Type> = cases.iter().flatten().cloned().collect();
    let derive = derive_line(
        emitter,
        &held,
        definition.copy,
        definition.hash,
        definition.comp,
        user,
    );
    let shown_as = shown_name(definition.family());
    let mut declared: Vec<String> = Vec::with_capacity(cases.len());
    let mut arms: Vec<String> = Vec::with_capacity(cases.len());
    for (index, case) in cases.iter().enumerate() {
        let case_name = names::ident(&definition.cases[index]);
        let written = &definition.cases[index];
        if case.is_empty() {
            declared.push(format!("    {case_name},"));
            arms.push(format!(
                "            {body_name}::{case_name} => out.push_str(\"{shown_as}/{written}\"),"
            ));
            continue;
        }
        let types: Vec<String> = case
            .iter()
            .map(|part| printer::type_text(part, Unnamed::Static))
            .collect();
        declared.push(format!("    {case_name}({}),", types.join(", ")));
        let binders: Vec<String> = (0..case.len()).map(|at| format!("part{at}")).collect();
        let mut steps: Vec<String> = Vec::with_capacity(case.len());
        for (at, part) in case.iter().enumerate() {
            steps.push(format!(
                "out.push(' '); {}",
                show_part(&format!("*part{at}"), part)
            ));
        }
        arms.push(format!(
            "            {body_name}::{case_name}({}) => {{ out.push_str(\"({shown_as}/{written}\"); {} out.push(')'); }}",
            binders.join(", "),
            steps.join(" ")
        ));
    }
    let mut text = format!(
        "{derive}pub enum {body_name}{} {{\n{}\n}}\n",
        parts.declared,
        declared.join("\n")
    );
    let this = match emitter.is_boxed(&of) {
        true => {
            text.push_str(&format!(
                "{derive}pub struct {name}{}(pub Box<{body_name}{}>);\n",
                parts.declared, parts.used
            ));
            "&*self.0"
        }
        false => "self",
    };
    let repr_body = format!("        match {this} {{\n{}\n        }}", arms.join("\n"));
    text.push_str(&impls_text(
        &name,
        &parts,
        &repr_body,
        definition.copy,
        user,
    ));
    text
}

/// An enum of plain names as Rust: each case has its number.
pub fn enum_text(definition: &EnumDef) -> String {
    let name = names::type_ident(&definition.name);
    let shown_as = shown_name(&definition.name);
    let mut declared: Vec<String> = Vec::with_capacity(definition.cases.len());
    let mut arms: Vec<String> = Vec::with_capacity(definition.cases.len());
    for (case, number) in &definition.cases {
        let case_name = names::ident(case);
        declared.push(format!("    {case_name} = {number},"));
        arms.push(format!(
            "            {name}::{case_name} => out.push_str(\"{shown_as}/{case}\"),"
        ));
    }
    format!(
        "#[derive(Clone, Copy, PartialEq, Hash)]\n#[repr(i64)]\npub enum {name} {{\n{}\n}}\n\
         impl PartialOrd for {name} {{\n    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {{\n        (*self as i64).partial_cmp(&(*other as i64))\n    }}\n}}\n\
         impl rt::Show for {name} {{\n    fn repr(&self, out: &mut String) {{\n        match self {{\n{}\n        }}\n    }}\n}}\n",
        declared.join("\n"),
        arms.join("\n")
    )
}
