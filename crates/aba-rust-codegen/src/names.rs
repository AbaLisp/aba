//! Aba's names as Rust identifiers and lifetimes.

use aba_core::types::{STATIC, StructDef};

/// Words Rust keeps for itself, and the names of its own that the Rust
/// this crate writes relies on. An Aba name spelled the same gets a `_`.
const TAKEN: &[&str] = &[
    "as",
    "break",
    "const",
    "continue",
    "crate",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "async",
    "await",
    "dyn",
    "abstract",
    "become",
    "box",
    "do",
    "final",
    "macro",
    "override",
    "priv",
    "typeof",
    "unsized",
    "virtual",
    "yield",
    "try",
    "gen",
    "union",
    "Box",
    "String",
    "Vec",
    "Option",
    "Result",
    "Some",
    "None",
    "Ok",
    "Err",
    "Drop",
    "Clone",
    "Copy",
    "PartialEq",
    "main",
    "main_of_program",
    "rt",
    "std",
    "core",
    "drop",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "f32",
    "f64",
    "bool",
    "char",
    "str",
    "part",
];

/// An Aba name as a Rust identifier: `first-zero!` is `first_zero_x`. Two
/// Aba names may give one Rust name; the caller keeps them apart.
pub fn ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    for letter in name.trim().chars() {
        match letter {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => out.push(letter),
            '-' | ' ' => out.push('_'),
            '!' => out.push_str("_x"),
            '?' => out.push_str("_q"),
            '/' => out.push_str("__"),
            '<' => out.push_str("_lt"),
            '>' => out.push_str("_gt"),
            '=' => out.push_str("_eq"),
            '+' => out.push_str("_plus"),
            '*' => out.push_str("_star"),
            '^' | ',' | ':' | '(' | ')' | '[' | ']' | '\'' => out.push('_'),
            other => out.push_str(&format!("_u{:x}", u32::from(other))),
        }
    }
    if out.is_empty() || out.starts_with(|first: char| first.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if TAKEN.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

pub fn struct_path(definition: &StructDef) -> String {
    let name = ident(definition.family());
    if definition.is_anonymous() {
        format!("__aba_anonymous::{name}")
    } else {
        name
    }
}

pub fn struct_field(definition: &StructDef, index: usize) -> String {
    if definition.is_anonymous() {
        format!("field_{index}")
    } else {
        ident(&definition.fields[index])
    }
}

/// A source name as a Rust lifetime: `a` is `'a`. Rust warns on a capital,
/// so a type parameter's own source name, `^T`, is written `'t_`.
pub fn lifetime(source: &str) -> String {
    if source == STATIC {
        return "'static".to_string();
    }
    let name = ident(source);
    let mut letters = name.chars();
    match letters.next() {
        Some(first) if first.is_ascii_uppercase() => {
            format!("'{}{}_", first.to_ascii_lowercase(), letters.as_str())
        }
        _ => format!("'{name}"),
    }
}
