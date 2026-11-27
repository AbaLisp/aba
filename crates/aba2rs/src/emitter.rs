//! What is known of the whole program while its Rust is written.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use aba_core::errors::span::Span;
use aba_core::trees::resolved::Slot;
use aba_core::types::{Type, Types};

use crate::code::{Code, Kind, Var};
use crate::names;

/// The characters that fence a piece of code written for one place in the
/// Aba source: start, between the place's number and the code, and end.
/// `Program::emit` takes them out again and keeps where each piece is.
pub const MARK_START: char = '\u{1}';
pub const MARK_MIDDLE: char = '\u{2}';
pub const MARK_END: char = '\u{3}';

/// What a top-level slot holds.
#[derive(Clone, Debug)]
pub enum Global {
    /// A function written in Aba, as a Rust `fn`.
    Function { name: String },
    /// A function the runtime gives.
    Native { path: String },
    /// A C function, called through a Rust function that takes the place
    /// of the call last.
    CFunction { name: String },
    /// A name a contract gave a type, and nothing a value yet.
    Missing { declared: Type },
    Value {
        text: String,
        declared: Type,
        /// Whether it is a `@static`, kept where every function can reach
        /// it, and not a local of `main`.
        shared: bool,
        /// Whether it is made on its first read, as a `@lazy` is.
        lazy: bool,
    },
}

/// A pattern that takes one value out of a case, and the type that value
/// is declared with.
pub struct PayloadPattern {
    pub pattern: String,
    pub held: Type,
}

/// A pattern that takes several values out of a case, and the type each
/// is declared with, in the order they were asked for.
pub struct PayloadPatterns {
    pub pattern: String,
    pub held: Vec<Type>,
}

/// The tables every function body is written against.
pub struct Emitter<'program> {
    types: &'program Types,
    /// The structs and variants held through a `Box`, by Rust name: one that
    /// holds itself with nothing between that Rust keeps elsewhere, as a `Vector`.
    pub boxed: HashSet<String>,
    /// The types a user wrote a `drop!` for, by Rust name: as in Rust,
    /// a value of one is not `Clone`, and nor is what holds one.
    pub dropped: HashSet<String>,
    pub globals: HashMap<Slot, Global>,
    marks: RefCell<Vec<Span>>,
    /// Each Aba function a frame may name, by its number.
    pub frames: RefCell<Vec<String>>,
    pub needs_lockfile: Cell<bool>,
    unbuilt: RefCell<Vec<String>>,
    renamed: RefCell<Vec<Renamed>>,
    taken_globals: RefCell<HashSet<Slot>>,
}

/// A name this crate made in Rust, and the Aba name it stands for.
#[derive(Clone, Debug)]
pub struct Renamed {
    pub rust: String,
    pub aba: String,
}

fn family_of(value_type: &Type) -> Option<&str> {
    match value_type {
        Type::Struct(definition) => Some(definition.family()),
        Type::Variant(definition) => Some(definition.family()),
        _ => None,
    }
}

impl<'program> Emitter<'program> {
    pub fn new(types: &'program Types) -> Emitter<'program> {
        Emitter {
            types,
            boxed: HashSet::new(),
            dropped: HashSet::new(),
            globals: HashMap::new(),
            marks: RefCell::new(Vec::new()),
            frames: RefCell::new(Vec::new()),
            needs_lockfile: Cell::new(false),
            unbuilt: RefCell::new(Vec::new()),
            renamed: RefCell::new(Vec::new()),
            taken_globals: RefCell::new(HashSet::new()),
        }
    }

    /// Notes that a fn given to a dread took the top-level value in `slot`.
    pub fn note_taken_global(&self, slot: Slot) {
        self.taken_globals.borrow_mut().insert(slot);
    }

    /// Whether a fn given to a dread took the top-level value in `slot`.
    pub fn is_taken_global(&self, slot: Slot) -> bool {
        self.taken_globals.borrow().contains(&slot)
    }

    /// The Aba places marked so far, in the order of their numbers.
    pub fn marks(&self) -> Vec<Span> {
        self.marks.borrow().clone()
    }

    /// The names made so far.
    pub fn renamed(&self) -> Vec<Renamed> {
        self.renamed.borrow().clone()
    }

    /// Notes that the Rust name `rust` stands for the Aba name `aba`.
    pub fn note_name(&self, rust: &str, aba: &str) {
        let mut renamed = self.renamed.borrow_mut();
        if !renamed.iter().any(|known| known.rust == rust) {
            renamed.push(Renamed {
                rust: rust.to_string(),
                aba: aba.trim().to_string(),
            });
        }
    }

    /// What the program uses that this crate cannot write yet.
    pub fn unbuilt(&self) -> Vec<String> {
        self.unbuilt.borrow().clone()
    }

    pub fn unbuilt_count(&self) -> usize {
        self.unbuilt.borrow().len()
    }

    /// Forgets what was noted as not built after the first `count`.
    pub fn forget_unbuilt_after(&self, count: usize) {
        self.unbuilt.borrow_mut().truncate(count);
    }

    /// A number for the Aba source at `span`, which code that may panic
    /// carries to say where it is.
    pub fn place_number(&self, span: Span) -> usize {
        let mut marks = self.marks.borrow_mut();
        marks.push(span);
        marks.len() - 1
    }

    /// `text`, fenced as the code written for the Aba source at `span`.
    pub fn mark(&self, span: Span, text: &str) -> String {
        let mut marks = self.marks.borrow_mut();
        marks.push(span);
        let number = marks.len() - 1;
        format!("{MARK_START}{number}{MARK_MIDDLE}{text}{MARK_END}")
    }

    /// Notes that the program uses `what`, which is not built yet, and
    /// gives code that stands in for it.
    pub fn note_unbuilt(&self, what: &str) -> String {
        let mut unbuilt = self.unbuilt.borrow_mut();
        if !unbuilt.iter().any(|noted| noted == what) {
            unbuilt.push(what.to_string());
        }
        format!("rt::unbuilt({what:?})")
    }

    /// The declared types of a struct's fields, in order. Empty for any
    /// other type.
    pub fn fields(&self, value_type: &Type) -> Vec<Type> {
        match value_type {
            Type::Struct(definition) => self
                .types
                .fields(definition)
                .map(<[Type]>::to_vec)
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The declared types each case of a variant holds, in order. Empty
    /// for any other type.
    pub fn cases(&self, value_type: &Type) -> Vec<Vec<Type>> {
        match value_type {
            Type::Variant(definition) => self
                .types
                .cases(definition)
                .map(<[Vec<Type>]>::to_vec)
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Whether values of the type are held through a `Box`.
    pub fn is_boxed(&self, value_type: &Type) -> bool {
        family_of(value_type).is_some_and(|family| self.boxed.contains(&names::type_ident(family)))
    }

    /// The Rust type that holds a struct's fields or a variant's cases: its
    /// own name, or the name of what is in the box.
    pub fn body_name(&self, value_type: &Type) -> String {
        let family = family_of(value_type).unwrap_or("unknown");
        match self.is_boxed(value_type) {
            true => format!("{}Body", names::type_ident(family)),
            false => names::type_ident(family),
        }
    }

    /// The place the fields or cases of the value at `place` are at.
    pub fn to_inside(&self, value_type: &Type, place: &str) -> String {
        match self.is_boxed(value_type) {
            true => format!("(*{place}.0)"),
            false => place.to_string(),
        }
    }

    /// A value of the type, from the Rust that makes its fields or case.
    pub fn wrap_body(&self, value_type: &Type, body: &str) -> String {
        match (self.is_boxed(value_type), family_of(value_type)) {
            (true, Some(family)) => format!("{}(Box::new({body}))", names::type_ident(family)),
            _ => body.to_string(),
        }
    }

    /// The Rust path of a variant's case.
    pub fn case_path(&self, value_type: &Type, case: &str) -> String {
        format!("{}::{}", self.body_name(value_type), names::ident(case))
    }

    /// A value of a variant: case number `case` holding `parts`.
    pub fn variant_value(&self, value_type: &Type, case: u32, parts: &[String]) -> String {
        let Type::Variant(definition) = value_type else {
            return self.note_unbuilt("a case of this type");
        };
        let path = self.case_path(value_type, &definition.cases[case as usize]);
        let body = match parts.is_empty() {
            true => path,
            false => format!("{path}({})", parts.join(", ")),
        };
        self.wrap_body(value_type, &body)
    }

    /// The pattern that binds value `nth` of case `case` of an `of` to
    /// the name `part`. `Some` and `Ok` are case 0, and `Err` is case 1.
    pub fn payload_pattern(&self, of: &Type, case: u32, nth: u32) -> PayloadPattern {
        match of {
            Type::Option(item) => PayloadPattern {
                pattern: "Some(part)".to_string(),
                held: item.as_ref().clone(),
            },
            Type::Result(ok, _) if case == 0 => PayloadPattern {
                pattern: "Ok(part)".to_string(),
                held: ok.as_ref().clone(),
            },
            Type::Result(_, err) => PayloadPattern {
                pattern: "Err(part)".to_string(),
                held: err.as_ref().clone(),
            },
            Type::Variant(definition) => {
                let cases = self.cases(of);
                let held = cases.get(case as usize).cloned().unwrap_or_default();
                let binders: Vec<&str> = (0..held.len())
                    .map(|index| if index == nth as usize { "part" } else { "_" })
                    .collect();
                let path = self.case_path(of, &definition.cases[case as usize]);
                PayloadPattern {
                    pattern: format!("{path}({})", binders.join(", ")),
                    held: held.get(nth as usize).cloned().unwrap_or(Type::Nil),
                }
            }
            Type::Struct(definition) => {
                let fields = self.fields(of);
                let name = names::ident(&definition.fields[nth as usize]);
                PayloadPattern {
                    pattern: format!("{} {{ {name}: part, .. }}", self.body_name(of)),
                    held: fields.get(nth as usize).cloned().unwrap_or(Type::Nil),
                }
            }
            _ => PayloadPattern {
                pattern: "part".to_string(),
                held: of.clone(),
            },
        }
    }

    /// The pattern that binds each value in `wanted` of case `case` of an `of`
    /// to the name `part{nth}`, and the type each is declared with.
    pub fn payload_patterns(&self, of: &Type, case: u32, wanted: &[u32]) -> PayloadPatterns {
        let binder = |nth: usize| match wanted.contains(&(nth as u32)) {
            true => format!("part{nth}"),
            false => "_".to_string(),
        };
        match of {
            Type::Variant(definition) => {
                let cases = self.cases(of);
                let held = cases.get(case as usize).cloned().unwrap_or_default();
                let binders: Vec<String> = (0..held.len()).map(binder).collect();
                let path = self.case_path(of, &definition.cases[case as usize]);
                PayloadPatterns {
                    pattern: format!("{path}({})", binders.join(", ")),
                    held: wanted
                        .iter()
                        .map(|nth| held.get(*nth as usize).cloned().unwrap_or(Type::Nil))
                        .collect(),
                }
            }
            Type::Struct(definition) => {
                let fields = self.fields(of);
                let binders: Vec<String> = wanted
                    .iter()
                    .map(|nth| {
                        let name = names::ident(&definition.fields[*nth as usize]);
                        format!("{name}: part{nth}")
                    })
                    .collect();
                PayloadPatterns {
                    pattern: format!("{} {{ {}, .. }}", self.body_name(of), binders.join(", ")),
                    held: wanted
                        .iter()
                        .map(|nth| fields.get(*nth as usize).cloned().unwrap_or(Type::Nil))
                        .collect(),
                }
            }
            // An `Option` or a `Result` holds one value in a case.
            _ => {
                let one = self.payload_pattern(of, case, 0);
                PayloadPatterns {
                    pattern: one.pattern.replace("part", "part0"),
                    held: vec![one.held],
                }
            }
        }
    }

    /// Whether the top-level slot holds a value kept as a local of
    /// `main`, which a fn written at the top level captures.
    pub fn is_local_of_main(&self, slot: Slot) -> bool {
        matches!(
            self.globals.get(&slot),
            Some(Global::Value { shared: false, .. })
        )
    }

    /// Holds the top-level value in `slot` as `held`, the type of the Rust
    /// value that made it, in place of its Aba type.
    pub fn set_global_type(&mut self, slot: Slot, held: Type) {
        if let Some(Global::Value { declared, .. }) = self.globals.get_mut(&slot) {
            *declared = held;
        }
    }

    /// Whether the slot has a contract and nothing given to it yet.
    pub fn is_missing(&self, slot: Slot) -> bool {
        matches!(self.globals.get(&slot), Some(Global::Missing { .. }))
    }

    /// Whether the slot holds a C function, whose call takes its place.
    pub fn is_c_function(&self, slot: Slot) -> bool {
        matches!(self.globals.get(&slot), Some(Global::CFunction { .. }))
    }

    /// The C layout of a struct marked `(extern "C")`.
    pub fn c_layout(
        &self,
        definition: &aba_core::types::StructDef,
    ) -> Option<std::sync::Arc<aba_core::types::CStruct>> {
        self.types.c_layout(definition).cloned()
    }

    /// A number for the Aba function named `name`, which its frame carries.
    pub fn frame_number(&self, name: &str) -> usize {
        let mut frames = self.frames.borrow_mut();
        frames.push(name.to_string());
        frames.len() - 1
    }

    /// The Rust path of the function written in Aba in `slot`, when it is
    /// in the program.
    pub fn user_function(&self, slot: Slot) -> Option<String> {
        match self.globals.get(&slot) {
            Some(Global::Function { name }) => Some(name.clone()),
            _ => None,
        }
    }

    /// The Rust path a call to the function in `slot` is written with.
    pub fn function_path(&self, slot: Slot) -> String {
        match self.globals.get(&slot) {
            Some(Global::Function { name, .. }) => name.clone(),
            Some(Global::Native { path, .. }) => path.clone(),
            Some(Global::CFunction { name }) => name.clone(),
            Some(Global::Missing { declared }) => {
                format!(
                    "rt::no_value::<{}>()",
                    crate::printer::type_text(declared, crate::printer::Unnamed::Hole)
                )
            }
            Some(Global::Value { text, .. }) => format!("({text})"),
            None => self.note_unbuilt("a call to a function that is not in the program"),
        }
    }

    /// The function in `slot` as a value: the Rust `fn` itself, which is
    /// boxed where a fn type is asked for, as a closure is.
    pub fn function_value(&self, slot: Slot, value_type: &Type) -> Code {
        match self.globals.get(&slot) {
            Some(Global::Value { .. }) => self.global_var(slot, false).to_code(),
            _ => Code {
                is_closure: true,
                ..Code::value(self.function_path(slot), value_type)
            },
        }
    }

    /// The top-level value in `slot`: a local of `main`, or a `@static` every
    /// function can reach. rustc refuses a function that names a local of `main`.
    pub fn global_var(&self, slot: Slot, _at_top: bool) -> Var {
        match self.globals.get(&slot) {
            Some(Global::Value {
                text,
                declared,
                shared: false,
                ..
            }) => Var::declared(text.clone(), declared),
            Some(Global::Value {
                text,
                declared,
                shared: true,
                lazy,
            }) => {
                let read = match lazy {
                    true => format!("std::sync::LazyLock::force(&{text})"),
                    false => format!("{text}.get().expect(\"made before any function runs\")"),
                };
                // A value every function can reach is read, never changed.
                let var = Var::declared(read, declared);
                match var.kind {
                    Kind::Place => Var {
                        kind: Kind::Borrow,
                        ..var
                    },
                    _ => Var {
                        text: format!("(*{})", var.text),
                        ..var
                    },
                }
            }
            Some(Global::Missing { declared }) => Var::declared(
                format!(
                    "rt::no_value::<{}>()",
                    crate::printer::type_text(declared, crate::printer::Unnamed::Hole)
                ),
                declared,
            ),
            // A function named where a fn of its own is asked for is boxed
            // there, as a closure is.
            Some(Global::Function { .. } | Global::Native { .. } | Global::CFunction { .. }) => {
                let declared = Type::Nil;
                Var {
                    is_closure: true,
                    ..Var::declared(self.function_path(slot), &declared)
                }
            }
            _ => Var::declared(
                self.note_unbuilt("a top-level name used where it cannot be reached"),
                &Type::Nil,
            ),
        }
    }
}
