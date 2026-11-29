//! Aba's structs, variants and enums as Rust type declarations, with how
//! each is shown.

use std::collections::HashSet;
use std::rc::Rc;

use aba_core::types::{EnumDef, Generic, ParamUse, StructDef, Type, VariantDef};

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
    let mut parameters = Vec::new();
    for (index, parameter) in generic.params.iter().enumerate() {
        let usage = generic.param_use(index);
        parameters.push((names::ident(&parameter.name), usage == ParamUse::Shared));
        if usage == ParamUse::Both {
            parameters.push((printer::view_parameter(&parameter.name), true));
        }
    }
    let join = |bound: Option<&str>| {
        let mut parts = lifetimes.clone();
        for (parameter, may_be_unsized) in &parameters {
            parts.push(match (bound, may_be_unsized) {
                (None, _) | (Some(""), false) => parameter.clone(),
                (Some(""), true) => format!("{parameter}: ?Sized"),
                (Some(bound), true) => format!("{parameter}: {bound} + ?Sized"),
                (Some(bound), false) => format!("{parameter}: {bound}"),
            });
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("<{}>", parts.join(", "))
        }
    };
    Headers {
        declared: join(Some("")),
        bounded: join(Some(bound)),
        used: join(None),
    }
}

fn shared_params(generic: &Generic) -> Vec<&str> {
    generic
        .params
        .iter()
        .enumerate()
        .filter(|(index, _)| generic.param_use(*index) == ParamUse::Both)
        .map(|(_, param)| param.name.as_str())
        .collect()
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
        Type::Dict(ok, err) | Type::Result(ok, err) => {
            can_derive(emitter, &ok, seen) && can_derive(emitter, &err, seen)
        }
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
        Type::Dict(ok, err) | Type::Result(ok, err) => {
            holds_a_drop(emitter, &ok, seen) || holds_a_drop(emitter, &err, seen)
        }
        Type::Struct(definition) => {
            if emitter.dropped.contains(&names::ident(definition.family())) {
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
            if emitter.dropped.contains(&names::ident(definition.family())) {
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

struct Derives {
    attribute: String,
    clone_fields: bool,
    copy_fields: bool,
}

fn derives_for(
    emitter: &Emitter,
    held: &[Type],
    copy: bool,
    hashes: bool,
    comp: bool,
    user: &UserImpls,
    generic: &Generic,
) -> Derives {
    let mut seen: HashSet<String> = HashSet::new();
    let derivable = held.iter().all(|part| can_derive(emitter, part, &mut seen));
    let mut seen: HashSet<String> = HashSet::new();
    let dropped = user.drop.is_some()
        || held
            .iter()
            .any(|part| holds_a_drop(emitter, part, &mut seen));
    let has_shared_param =
        (0..generic.params.len()).any(|index| generic.param_use(index) != ParamUse::Value);
    let mut traits: Vec<&str> = Vec::new();
    let clone = derivable && !dropped;
    if clone && !has_shared_param {
        traits.push("Clone");
    }
    if derivable && user.equal.is_none() {
        traits.push("PartialEq");
    }
    // `Comp`: it compares field by field, as the checker saw it can.
    if derivable && comp {
        traits.push("PartialOrd");
    }
    let copy = copy && derivable;
    if copy && !has_shared_param {
        traits.push("Copy");
    }
    // Hash, derived: it hashes part by part, as the checker saw it can.
    if hashes && user.hash.is_none() {
        traits.push("Hash");
    }
    let attribute = match traits.is_empty() {
        true => String::new(),
        false => format!("#[derive({})]\n", traits.join(", ")),
    };
    Derives {
        attribute,
        clone_fields: clone && has_shared_param,
        copy_fields: copy && has_shared_param,
    }
}

/// Rust's derives require all type parameters to implement the trait, even
/// when a field only holds a reference and can copy it independently.
fn copy_impls(
    name: &str,
    parts: &Headers,
    generic: &Generic,
    derives: &Derives,
    clone_body: &str,
) -> String {
    let bounds = |trait_name| {
        let predicates: Vec<_> = generic
            .params
            .iter()
            .enumerate()
            .filter(|(index, _)| generic.param_use(*index) != ParamUse::Shared)
            .map(|(_, param)| format!("{}: {trait_name}", names::ident(&param.name)))
            .collect();
        if predicates.is_empty() {
            String::new()
        } else {
            format!(" where {}", predicates.join(", "))
        }
    };
    let target = format!("{name}{}", parts.used);
    let generics = &parts.declared;
    let mut text = String::new();
    if derives.clone_fields {
        text.push_str(&format!(
            "impl{generics} Clone for {target}{} {{\n    fn clone(&self) -> Self {{ {clone_body} }}\n}}\n",
            bounds("Clone")
        ));
    }
    if derives.copy_fields {
        text.push_str(&format!(
            "impl{generics} Copy for {target}{} {{}}\n",
            bounds("Copy")
        ));
    }
    text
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
    let name = names::ident(definition.family());
    let body_name = emitter.body_name(&of);
    let parts = headers(&definition.sources, &definition.generic, "rt::Show");
    let shared = shared_params(&definition.generic);
    let derives = derives_for(
        emitter,
        &fields,
        definition.copy,
        definition.hash,
        definition.comp,
        user,
        &definition.generic,
    );
    let derive = &derives.attribute;
    let mut declared: Vec<String> = Vec::with_capacity(fields.len());
    let mut shown: Vec<String> = Vec::with_capacity(fields.len());
    let mut cloned: Vec<String> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let field_name = names::struct_field(definition, index);
        let field_type = printer::type_text_in(field, Unnamed::Static, &shared);
        declared.push(format!("    pub {field_name}: {field_type},"));
        if derives.clone_fields {
            cloned.push(format!("{field_name}: Clone::clone(&self.{field_name})"));
        }
        let separator = if definition.is_anonymous() && index == 0 {
            ""
        } else {
            " "
        };
        let label = format!("{separator}:{} ", definition.fields[index]);
        shown.push(format!(
            "        out.push_str({label:?});\n        {}",
            show_part(&format!("this.{field_name}"), field)
        ));
    }
    let mut text = format!(
        "{derive}pub struct {body_name}{} {{\n{}\n}}\n",
        parts.declared,
        declared.join("\n")
    );
    text.push_str(&copy_impls(
        &body_name,
        &parts,
        &definition.generic,
        &derives,
        &format!("Self {{ {} }}", cloned.join(", ")),
    ));
    let this = match emitter.is_boxed(&of) {
        true => {
            text.push_str(&format!(
                "{derive}pub struct {name}{}(pub Box<{body_name}{}>);\n",
                parts.declared, parts.used
            ));
            text.push_str(&copy_impls(
                &name,
                &parts,
                &definition.generic,
                &derives,
                "Self(self.0.clone())",
            ));
            "&*self.0"
        }
        false => "self",
    };
    let (opening, closing) = if definition.is_anonymous() {
        ("{".to_string(), '}')
    } else {
        (format!("({}", shown_name(definition.family())), ')')
    };
    let repr_body = format!(
        "        let this = {this};\n        out.push_str({opening:?});\n{}\n        out.push({closing:?});",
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
    let name = names::ident(definition.family());
    let body_name = emitter.body_name(&of);
    let parts = headers(&definition.sources, &definition.generic, "rt::Show");
    let shared = shared_params(&definition.generic);
    let held: Vec<Type> = cases.iter().flatten().cloned().collect();
    let derives = derives_for(
        emitter,
        &held,
        definition.copy,
        definition.hash,
        definition.comp,
        user,
        &definition.generic,
    );
    let derive = &derives.attribute;
    let shown_as = shown_name(definition.family());
    let mut declared: Vec<String> = Vec::with_capacity(cases.len());
    let mut arms: Vec<String> = Vec::with_capacity(cases.len());
    let mut cloned: Vec<String> = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let case_name = names::ident(&definition.cases[index]);
        let written = &definition.cases[index];
        if case.is_empty() {
            declared.push(format!("    {case_name},"));
            if derives.clone_fields {
                cloned.push(format!("Self::{case_name} => Self::{case_name}"));
            }
            arms.push(format!(
                "            {body_name}::{case_name} => out.push_str(\"{shown_as}/{written}\"),"
            ));
            continue;
        }
        let types: Vec<String> = case
            .iter()
            .map(|part| printer::type_text_in(part, Unnamed::Static, &shared))
            .collect();
        declared.push(format!("    {case_name}({}),", types.join(", ")));
        let binders: Vec<String> = (0..case.len()).map(|at| format!("part{at}")).collect();
        if derives.clone_fields {
            let parts: Vec<_> = binders
                .iter()
                .map(|binder| format!("Clone::clone({binder})"))
                .collect();
            cloned.push(format!(
                "Self::{case_name}({}) => Self::{case_name}({})",
                binders.join(", "),
                parts.join(", ")
            ));
        }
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
    text.push_str(&copy_impls(
        &body_name,
        &parts,
        &definition.generic,
        &derives,
        &format!("match self {{ {} }}", cloned.join(", ")),
    ));
    let this = match emitter.is_boxed(&of) {
        true => {
            text.push_str(&format!(
                "{derive}pub struct {name}{}(pub Box<{body_name}{}>);\n",
                parts.declared, parts.used
            ));
            text.push_str(&copy_impls(
                &name,
                &parts,
                &definition.generic,
                &derives,
                "Self(self.0.clone())",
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
    let name = names::ident(&definition.name);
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
