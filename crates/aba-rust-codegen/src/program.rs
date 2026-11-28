//! A whole Aba program, gathered form by form as the checker accepts it,
//! and written as one Rust source file.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use aba_core::errors::{codes::Code, diagnostic::Diagnostic, span::Span};
use aba_core::trees::ast::Storage;
use aba_core::trees::resolved::{Bound, FnNode, Node, NodeKind, Slot};
use aba_core::types::{EnumDef, FnType, Link, Type, Types};
use type_checker::{Checked, Instances, NewType, Plan};

use crate::body::{self, Body};
use crate::c_exports;
use crate::calls;
use crate::code::{Var, Want};
use crate::crates;
use crate::declarations::{self, DropFunction, UserImpls};
use crate::emitter::{Emitter, Global, MARK_END, MARK_MIDDLE, MARK_START, Renamed};
use crate::externs;
use crate::names;
use crate::printer::{self, Unnamed};
use crate::runtime;
use crate::shape;
use crate::tree;

/// One thing a program holds, in the order the checker accepted them.
enum Item {
    Type(NewType),
    /// A function the runtime gives, by the name its contract links to.
    Native {
        slot: Slot,
        name: String,
    },
    CrateFunction {
        slot: Slot,
        name: String,
        path: String,
        from_crate: Option<String>,
        exact: bool,
        function: Rc<FnType>,
        span: Span,
    },
    /// A contract with nothing given to its name yet.
    Declared {
        slot: Slot,
        declared: Type,
    },
    /// A generic function's body as checked once: written as a Rust generic
    /// that nothing calls, so rustc checks the body as it checks a generic.
    Generic {
        name: String,
        checked: Rc<FnNode>,
    },
    CFunction {
        slot: Slot,
        name: String,
        link: Link,
        function: Rc<FnType>,
        span: Span,
    },
    Function {
        slot: Slot,
        name: String,
        function: Rc<FnNode>,
        /// Marked `@test`: run by a test program, by its name.
        test: bool,
    },
    /// A top-level `def` or `var` of a value that is not a function.
    Value {
        slot: Slot,
        name: String,
        declared: Type,
        node: Node,
        locals: Vec<Bound>,
        /// Made with var: the code may change it.
        mutable: bool,
        storage: Storage,
    },
    /// A top-level form run for what it does. A session shows what it
    /// gives, with the type written `shown_as`, when it gives a value.
    Run {
        node: Node,
        locals: Vec<Bound>,
        shown_as: Option<String>,
    },
    /// What a session's `(clear name)` took out: a function nothing
    /// names. It keeps its place, so the places after it stay.
    Gone,
    /// A session's `(clear name)` of a top-level value: the value is
    /// dropped here.
    Drop {
        slot: Slot,
        /// Where the clear is written, for rustc's word on the drop.
        span: Span,
    },
    /// A session's `(clear Name)` of a type: the name is free for another
    /// type from here on.
    Forget {
        name: String,
    },
    /// An impl: the trait, the type as Aba writes it, and each function.
    Impl {
        trait_name: String,
        type_name: String,
        methods: Vec<Method>,
    },
}

struct Method {
    name: String,
    slot: Slot,
    changes_first: bool,
}

/// The Rust a program means, with where each piece came from.
pub struct Emitted {
    pub rust: String,
    pub c_header: Option<String>,
    pub c_export_errors: Vec<Diagnostic>,
    pub dependencies: Vec<crates::Dependency>,
    pub needs_lockfile: bool,
    /// The pieces of `rust` written for one place in the Aba source,
    /// an inner piece after the one around it.
    pub places: Vec<Placed>,
    /// What the program uses that cannot be written as Rust yet. A
    /// program with any is not checked: it is refused.
    pub unbuilt: Vec<String>,
    /// Each name made in the Rust, and the Aba name it stands for.
    pub names: Vec<Renamed>,
    /// The Aba place of each number a panic may carry.
    pub numbered: Vec<Span>,
    /// The name of each Aba function a panic's calls may name, by number.
    pub frames: Vec<String>,
    /// The program with each generic function's body written once as a Rust
    /// generic, for rustc to check. `None` when the program has none.
    pub with_generics: Option<String>,
    /// Each C function the program binds, to say where one the linker
    /// could not find was named.
    pub c_functions: Vec<CLinked>,
    /// Each function of a crate the program binds, to say where its
    /// contract does not match it.
    pub crate_functions: Vec<CrateLinked>,
}

/// A C function a contract binds.
#[derive(Clone, Debug)]
pub struct CLinked {
    pub library: Option<String>,
    pub symbol: String,
    pub span: Span,
}

/// A function of a crate that a contract binds.
#[derive(Clone, Debug)]
pub struct CrateLinked {
    pub name: String,
    pub path: String,
    pub function: Rc<FnType>,
    pub span: Span,
}

/// A piece of the Rust source, by its bytes, and the Aba source it was
/// written for.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub start: usize,
    pub end: usize,
    pub span: Span,
}

struct CExport {
    slot: Slot,
    name: String,
    function: Rc<FnType>,
    span: Span,
}

/// A program being gathered.
#[derive(Default)]
pub struct Program {
    items: Vec<Item>,
    c_exports: Vec<CExport>,
    dependencies: Vec<crates::Dependency>,
}

/// The lints a program written by this crate is not held to: they are
/// about how code reads, and nobody reads this code.
const ALLOWED: &str = "#![allow(unused_mut, unused_variables, unused_parens, unused_braces, \
dead_code, unreachable_code, unused_assignments, non_snake_case, non_camel_case_types, \
non_upper_case_globals, unused_must_use, unreachable_patterns, unused_unsafe, clippy::all)]\n";

/// The enum `compare` gives, which the checker has without a contract.
fn order() -> EnumDef {
    let cases = ["Less", "Equal", "Greater"];
    EnumDef {
        name: "Order".to_string(),
        cases: cases
            .iter()
            .zip(0i64..)
            .map(|(case, number)| (case.to_string(), number))
            .collect(),
    }
}

/// What starts a program's `main`, which a library leaves out.
const MAIN_START: &str = "fn main() {\nrt::run(main_of_program);";

/// What every program brings into scope from the runtime: the traits
/// whose functions are written as method calls.
const USES: &str = "use rt::ItemMut as _;\n";

impl Emitted {
    /// The program as one file rustc can build by itself, with the
    /// runtime written into it.
    pub fn standalone(&self) -> String {
        let rest = self.rust.strip_prefix(ALLOWED).unwrap_or(&self.rust);
        format!("{ALLOWED}{}\n{rest}", runtime::SOURCE)
    }

    /// The program as a Rust module to take in with `#[path = "file.rs"] mod
    /// name;`: its types and functions, each `pub`, and the runtime, no `main`.
    /// Its functions read no top-level value, as nothing runs the top level.
    pub fn library(&self) -> String {
        let whole = self.standalone();
        let ends = whole.find(MAIN_START).unwrap_or(whole.len());
        whole[..ends].to_string()
    }
}

impl Program {
    pub fn new() -> Program {
        Program::default()
    }

    /// Adds a dependency and returns the Rust path by which generated code names it.
    pub fn add_dependency(&mut self, dependency: crates::Dependency) -> String {
        let index = self
            .dependencies
            .iter()
            .position(|have| *have == dependency)
            .unwrap_or_else(|| {
                let index = self.dependencies.len();
                self.dependencies.push(dependency);
                index
            });
        format!("aba_script_deps::{}", crates::alias(index))
    }

    /// Adds the copies of generic functions a form needs.
    pub fn add_copies(&mut self, copies: &Instances) {
        for (slot, function) in copies {
            let name = match &function.name {
                Some(name) => name.to_string(),
                None => format!("copy{slot}"),
            };
            self.items.push(Item::Function {
                slot: *slot,
                name,
                function: Rc::clone(function),
                test: false,
            });
        }
    }

    /// Adds a form the checker accepted, written at `span`.
    pub fn add(&mut self, checked: &Checked, span: Span) {
        for (_, plan) in &checked.early {
            self.add_plan(plan, span);
        }
        self.add_copies(&checked.instances);
        self.add_plan(&checked.plan, span);
    }

    fn add_plan(&mut self, plan: &Plan, span: Span) {
        match plan {
            Plan::Contract(name, info, new_type) => {
                if let (Some(annotation), Some(slot), Type::Function(function)) =
                    (info.c_export, info.slot, &info.ty)
                {
                    self.c_exports.push(CExport {
                        slot,
                        name: name.clone(),
                        function: Rc::clone(function),
                        span: span.with_annotation(Some(annotation)),
                    });
                }
                if let Some(new_type) = new_type {
                    self.items.push(Item::Type(new_type.clone()));
                }
                if let (None, Some(slot)) = (&info.link, info.slot) {
                    self.items.push(Item::Declared {
                        slot,
                        declared: info.ty.clone(),
                    });
                }
                if let (
                    Some(Link::Rust {
                        name: path,
                        from_crate,
                        exact,
                    }),
                    Some(slot),
                    Type::Function(function),
                ) = (&info.link, info.slot, &info.ty)
                    && (*exact || from_crate.is_some())
                {
                    self.items.push(Item::CrateFunction {
                        slot,
                        name: name.to_string(),
                        path: path.clone(),
                        from_crate: from_crate.clone(),
                        exact: *exact,
                        function: Rc::clone(function),
                        span,
                    });
                }
                if let (
                    Some(Link::Rust {
                        name,
                        from_crate: None,
                        exact: false,
                    }),
                    Some(slot),
                ) = (&info.link, info.slot)
                {
                    self.items.push(Item::Native {
                        slot,
                        name: name.clone(),
                    });
                }
                if let (Some(link @ Link::C { .. }), Some(slot), Type::Function(function)) =
                    (&info.link, info.slot, &info.ty)
                {
                    self.items.push(Item::CFunction {
                        slot,
                        name: name.to_string(),
                        link: link.clone(),
                        function: Rc::clone(function),
                        span,
                    });
                }
            }
            Plan::Impl(plan) => {
                let mut methods: Vec<Method> = Vec::with_capacity(plan.methods.len());
                for (name, slot, function) in &plan.methods {
                    self.items.push(Item::Function {
                        slot: *slot,
                        name: format!("{} {} {name}", plan.trait_name, plan.type_name),
                        function: Rc::clone(function),
                        test: false,
                    });
                    methods.push(Method {
                        name: name.clone(),
                        slot: *slot,
                        changes_first: function.changes.first().copied().unwrap_or(false),
                    });
                }
                // The type by its family: an impl for `Watcher<^s>` is the
                // impl of every `Watcher`.
                let family = match &plan.ty {
                    Type::Struct(definition) => definition.family().to_string(),
                    Type::Variant(definition) => definition.family().to_string(),
                    _ => plan.type_name.clone(),
                };
                self.items.push(Item::Impl {
                    trait_name: plan.trait_name.clone(),
                    type_name: family,
                    methods,
                });
            }
            Plan::Define {
                name,
                info,
                node,
                locals,
                ..
            } => match &node.kind {
                NodeKind::Function(function) => self.items.push(Item::Function {
                    slot: info.slot,
                    name: name.clone(),
                    function: Rc::clone(function),
                    test: info.test,
                }),
                _ => self.items.push(Item::Value {
                    slot: info.slot,
                    name: name.clone(),
                    declared: info.ty.clone(),
                    node: node.clone(),
                    locals: locals.clone(),
                    mutable: info.mutable,
                    storage: info.storage,
                }),
            },
            Plan::Value {
                ty, node, locals, ..
            } => self.items.push(Item::Run {
                node: node.clone(),
                locals: locals.clone(),
                shown_as: match ty {
                    Type::Nil | Type::Never => None,
                    shown => Some(shown.to_string()),
                },
            }),
            Plan::Generic { name, checked, .. } => self.items.push(Item::Generic {
                name: name.clone(),
                checked: Rc::clone(checked),
            }),
            Plan::Trait(..) | Plan::GenericImpl(_) => {}
        }
    }

    /// The structs and variants that hold themselves with nothing in
    /// between that Rust keeps elsewhere, by family name.
    fn boxed_families(&self, emitter: &Emitter) -> HashSet<String> {
        names::start_types();
        let mut holds: HashMap<String, Vec<String>> = HashMap::new();
        for item in &self.items {
            let (family, held) = match item {
                Item::Type(NewType::Struct(definition)) => {
                    let of = Type::Struct(Rc::clone(definition));
                    (names::type_ident(definition.family()), emitter.fields(&of))
                }
                Item::Type(NewType::Variant(definition)) => {
                    let of = Type::Variant(Rc::clone(definition));
                    let cases = emitter.cases(&of);
                    let held: Vec<Type> = cases.into_iter().flatten().collect();
                    (names::type_ident(definition.family()), held)
                }
                Item::Forget { name } => {
                    names::forget_type(name);
                    continue;
                }
                _ => continue,
            };
            let mut inside: Vec<String> = Vec::new();
            for part in &held {
                families_in_place(part, &mut inside);
            }
            holds.insert(family, inside);
        }
        let mut boxed: HashSet<String> = HashSet::new();
        for family in holds.keys() {
            if reaches(&holds, family, family, &mut HashSet::new()) {
                boxed.insert(family.clone());
            }
        }
        boxed
    }

    fn name_globals(&self, emitter: &mut Emitter) {
        let mut taken: HashSet<String> = HashSet::new();
        for item in &self.items {
            match item {
                Item::Function { slot, name, .. } => {
                    let mut rust_name = names::ident(name);
                    if !taken.insert(rust_name.clone()) {
                        rust_name = format!("{rust_name}_{slot}");
                        taken.insert(rust_name.clone());
                    }
                    emitter.note_name(&rust_name, name);
                    let global = Global::Function { name: rust_name };
                    emitter.globals.insert(*slot, global);
                }
                Item::Native { slot, name } => {
                    let own = name.rsplit('/').next().unwrap_or(name);
                    let global = Global::Native {
                        path: format!("rt::{}", names::ident(own)),
                    };
                    emitter.globals.insert(*slot, global);
                }
                Item::Declared { slot, declared } => {
                    let global = Global::Missing {
                        declared: declared.clone(),
                    };
                    emitter.globals.insert(*slot, global);
                }
                Item::CrateFunction { slot, name, .. } => {
                    let mut rust_name = names::ident(name);
                    if !taken.insert(rust_name.clone()) {
                        rust_name = format!("{rust_name}_{slot}");
                        taken.insert(rust_name.clone());
                    }
                    emitter.note_name(&rust_name, name);
                    emitter
                        .globals
                        .insert(*slot, Global::Function { name: rust_name });
                }
                Item::CFunction { slot, name, .. } => {
                    let mut rust_name = names::ident(name);
                    if !taken.insert(rust_name.clone()) {
                        rust_name = format!("{rust_name}_{slot}");
                        taken.insert(rust_name.clone());
                    }
                    emitter.note_name(&rust_name, name);
                    emitter
                        .globals
                        .insert(*slot, Global::CFunction { name: rust_name });
                }
                Item::Value {
                    slot,
                    name,
                    declared,
                    storage,
                    ..
                } => {
                    let is_shared = storage.static_at.is_some();
                    let text = match is_shared {
                        true => format!("{}_G{slot}", names::ident(name).to_uppercase()),
                        false => format!("{}_g{slot}", names::ident(name)),
                    };
                    emitter.note_name(&text, name);
                    let global = Global::Value {
                        text,
                        declared: declared.clone(),
                        shared: is_shared,
                        lazy: storage.lazy_at.is_some(),
                    };
                    emitter.globals.insert(*slot, global);
                }
                Item::Type(_)
                | Item::Run { .. }
                | Item::Impl { .. }
                | Item::Drop { .. }
                | Item::Gone
                | Item::Generic { .. }
                | Item::Forget { .. } => {}
            }
        }
    }

    /// The impls a user wrote that Rust has a trait for, by the type's
    /// name as Aba writes it.
    fn user_impls(&self, emitter: &Emitter) -> HashMap<String, UserImpls> {
        names::start_types();
        let mut found: HashMap<String, UserImpls> = HashMap::new();
        for item in &self.items {
            if let Item::Forget { name } = item {
                names::forget_type(name);
            }
            let Item::Impl {
                trait_name,
                type_name,
                methods,
            } = item
            else {
                continue;
            };
            let entry = found.entry(names::type_ident(type_name)).or_default();
            for method in methods {
                let path = emitter.function_path(method.slot);
                match (trait_name.as_str(), method.name.as_str()) {
                    ("Show", "show") => entry.show = Some(path),
                    ("Repr", "repr") => entry.repr = Some(path),
                    ("Equal", "==") => entry.equal = Some(path),
                    ("Hash", "hash") => entry.hash = Some(path),
                    ("Drop", "drop!") => {
                        entry.drop = Some(DropFunction {
                            path,
                            changes: method.changes_first,
                        });
                    }
                    _ => {}
                }
            }
        }
        found
    }

    /// Takes a session's `(clear name)`, written at `span`: the top-level values
    /// in `slots` are dropped here, and a type of that name is forgotten.
    pub fn clear(&mut self, name: &str, slots: &[Slot], span: Span) {
        self.c_exports
            .retain(|export| !slots.contains(&export.slot));
        let dropped: Vec<Slot> = slots
            .iter()
            .copied()
            .filter(|slot| {
                self.items
                    .iter()
                    .any(|item| matches!(item, Item::Value { slot: held, .. } if held == slot))
            })
            .collect();
        for slot in dropped {
            self.items.push(Item::Drop { slot, span });
        }
        // A function nothing calls is not written any more: what it
        // names is then free of it.
        for index in 0..self.items.len() {
            let Item::Function { slot, .. } = &self.items[index] else {
                continue;
            };
            let slot = *slot;
            if slots.contains(&slot) && !self.is_named_elsewhere(slot, index) {
                self.items[index] = Item::Gone;
            }
        }
        let is_type = self.items.iter().any(|item| match item {
            Item::Type(NewType::Struct(definition)) => definition.family() == name,
            Item::Type(NewType::Variant(definition)) => definition.family() == name,
            Item::Type(NewType::Enum(definition)) => definition.name == name,
            Item::Type(NewType::Handle(definition)) => definition.name == name,
            _ => false,
        });
        if is_type {
            self.items.push(Item::Forget {
                name: name.to_string(),
            });
        }
    }

    /// Whether anything but the item at index `own` names the top-level slot.
    fn is_named_elsewhere(&self, slot: Slot, own: usize) -> bool {
        let names = |node: &Node| {
            let mut named: HashSet<Slot> = HashSet::new();
            tree::globals_named(node, &mut named);
            named.contains(&slot)
        };
        self.items.iter().enumerate().any(|(index, item)| {
            index != own
                && match item {
                    Item::Function { function, .. } => names(&function.body),
                    Item::Value { node, .. } | Item::Run { node, .. } => names(node),
                    Item::Impl { methods, .. } => methods.iter().any(|method| method.slot == slot),
                    _ => false,
                }
        })
    }

    /// How many things the program holds. A session notes it before an
    /// entry, to say where the entry starts.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether anything from `starts_at` on runs code when the program starts:
    /// a top-level value made, or a form run for what it does.
    pub fn runs_code_from(&self, starts_at: usize) -> bool {
        let added = self.items.iter().skip(starts_at);
        // A C function is linked, to find out whether its library has it.
        added.into_iter().any(|item| {
            matches!(
                item,
                Item::Value { .. } | Item::Run { .. } | Item::Drop { .. } | Item::CFunction { .. }
            )
        })
    }

    /// The Rust this program means, run as a program of its own.
    pub fn emit(&self, types: &Types) -> Emitted {
        self.emit_for(types, &Run::Whole)
    }

    /// The line of a test program's main that runs the test it is started
    /// with: each `@test` function by its Aba name.
    fn tests_line(&self, emitter: &Emitter) -> String {
        let tests: Vec<String> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function {
                    slot,
                    name,
                    test: true,
                    ..
                } => Some(format!(
                    "({name:?}, {} as fn())",
                    emitter.function_path(*slot)
                )),
                _ => None,
            })
            .collect();
        format!("rt::run_tests(&[{}]);", tests.join(", "))
    }

    /// The Rust this program means, for the way it is to be run.
    pub fn emit_for(&self, types: &Types, run: &Run) -> Emitted {
        let mut emitter = Emitter::new(types);
        emitter.boxed = self.boxed_families(&emitter);
        self.name_globals(&mut emitter);
        let user = self.user_impls(&emitter);
        emitter.dropped = user
            .iter()
            .filter(|(_, impls)| impls.drop.is_some())
            .map(|(name, _)| name.clone())
            .collect();
        let none = UserImpls::default();
        let mut text = String::new();
        text.push_str(ALLOWED);
        text.push_str(USES);
        text.push_str(&declarations::enum_text(&order()));
        let mut main_lines: Vec<String> = Vec::new();
        // Generic functions' bodies, checked apart from the program.
        let mut generics = String::new();
        names::start_types();
        // Each C function is linked whether or not it is called, so one
        // its library does not have is found before anything runs.
        let c_functions: Vec<String> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::CFunction { slot, .. } => Some(format!(
                    "std::ptr::addr_of!(c_{}) as usize",
                    emitter.function_path(*slot)
                )),
                _ => None,
            })
            .collect();
        if !c_functions.is_empty() {
            main_lines.push(format!(
                "std::hint::black_box([{}]);",
                c_functions.join(", ")
            ));
        }
        // A session runs the entries before the newest one again, with
        // what they print going nowhere.
        if !matches!(run, Run::Whole | Run::Source | Run::Tests | Run::CLibrary) {
            main_lines.push("rt::mute(true);".to_string());
        }
        if matches!(run, Run::Source) {
            main_lines.push("rt::enable_source_lock();".to_string());
        }
        for (index, item) in self.items.iter().enumerate() {
            let is_live = run.starts_at().is_some_and(|starts_at| index >= starts_at);
            let runs_code = matches!(
                item,
                Item::Value { .. } | Item::Run { .. } | Item::Drop { .. }
            );
            if run.starts_at() == Some(index) {
                main_lines.push("rt::mute(false);".to_string());
            }
            if is_live && runs_code {
                main_lines.push(format!("rt::form({index});"));
            }
            match item {
                Item::Type(NewType::Struct(definition)) => {
                    let name = names::type_ident(definition.family());
                    let user = user.get(&name).unwrap_or(&none);
                    text.push_str(&declarations::struct_text(&emitter, definition, user));
                    if let Some(layout) = emitter.c_layout(definition) {
                        externs::note_fields(&layout.name, &definition.fields);
                        let of = Type::Struct(Rc::clone(definition));
                        text.push_str(&externs::c_struct_text(&of, &layout));
                    }
                }
                Item::Type(NewType::Variant(definition)) => {
                    let name = names::type_ident(definition.family());
                    let user = user.get(&name).unwrap_or(&none);
                    text.push_str(&declarations::variant_text(&emitter, definition, user));
                }
                Item::Type(NewType::Enum(definition)) => {
                    text.push_str(&declarations::enum_text(definition));
                }
                Item::Type(NewType::Handle(definition)) => {
                    let path = definition
                        .rust_path
                        .as_deref()
                        .or(definition.c_pointer.then_some("rt::Ptr"));
                    if let Some(path) = path {
                        let name = names::type_ident(&definition.name);
                        text.push_str(&format!("type {name} = {path};\n"));
                    }
                }
                Item::Type(NewType::Alias(..)) => {}
                Item::Function { slot, function, .. } => {
                    let name = emitter.function_path(*slot);
                    text.push_str(&function_text(&emitter, &name, function));
                }
                Item::Value {
                    slot,
                    node,
                    locals,
                    mutable,
                    ..
                } => {
                    let line = value_line(&mut emitter, *slot, node, locals, *mutable, &mut text);
                    main_lines.push(line);
                }
                // A C library initializes its values but runs no top-level
                // actions. A test binary only runs the tests it was asked for.
                Item::Run { .. } if matches!(run, Run::Tests | Run::CLibrary) => {}
                Item::Run {
                    node,
                    locals,
                    shown_as,
                } => {
                    let mut body = top_body(&emitter, locals);
                    body.note_assigned(node);
                    let line = match (is_live, shown_as) {
                        (true, Some(shown_as)) => shown_line(&mut body, node, shown_as),
                        _ => format!("{};", body.write_block(node, &Want::Statement)),
                    };
                    main_lines.push(line);
                    // Woven abaisms run once the form has done its part.
                    main_lines.push("rt::run_ready();".to_string());
                }
                Item::Drop { slot, span } => {
                    // A value every function can reach is kept to the end,
                    // and one a dread took is the dread's to drop.
                    if emitter.is_local_of_main(*slot) && !emitter.is_taken_global(*slot) {
                        let name = emitter.global_var(*slot, true).text;
                        main_lines.push(emitter.mark(*span, &format!("drop({name});")));
                    }
                }
                Item::Forget { name } => names::forget_type(name),
                Item::CFunction {
                    slot,
                    link,
                    function,
                    ..
                } => {
                    let name = emitter.function_path(*slot);
                    text.push_str(&externs::c_function_text(&name, link, function));
                }
                Item::Generic { name, checked } => {
                    generics.push_str(&generic_text(&emitter, name, checked));
                }
                Item::CrateFunction {
                    slot,
                    path,
                    from_crate,
                    exact,
                    function,
                    span,
                    ..
                } => {
                    if let Some(from_crate) = from_crate {
                        text.push_str(&format!("{}{from_crate}\n", crates::CRATE_LINE));
                    }
                    let name = emitter.function_path(*slot);
                    // What rustc finds in it is where the contract does
                    // not say what the crate's function takes or gives.
                    let function_text = crates::crate_function_text(&name, path, function, *exact);
                    text.push_str(&emitter.mark(*span, &function_text));
                }
                Item::Native { .. } | Item::Impl { .. } | Item::Gone | Item::Declared { .. } => {}
            }
        }
        // An entry that starts after everything adds nothing to run.
        if run
            .starts_at()
            .is_some_and(|starts_at| starts_at >= self.items.len())
        {
            main_lines.push("rt::mute(false);".to_string());
        }
        // What the top-level names hold is dropped as `main` ends. A
        // session says so only when it is done.
        match run {
            Run::Whole | Run::Source | Run::Last { .. } | Run::CLibrary => {}
            Run::Tests => main_lines.push(self.tests_line(&emitter)),
            Run::Entry { .. } => main_lines.push("rt::mute(true);".to_string()),
            Run::End => main_lines.push("rt::mute(false);".to_string()),
        }
        text.push_str(&format!(
            "fn main() {{\nrt::run(main_of_program);\n}}\nfn main_of_program() {{\n{}\n}}\n",
            main_lines.join("\n")
        ));
        let (c_header, c_export_errors) = self.write_c_exports(&emitter, types, run, &mut text);
        if !generics.is_empty() {
            text.push_str(GENERIC_CHECKS);
            text.push_str(&generics);
        }
        let (whole, places) = take_marks(&text, &emitter.marks());
        // The program runs without its generic functions' checks, which
        // nothing calls.
        let (rust, with_generics) = match whole.find(GENERIC_CHECKS) {
            Some(at) => (whole[..at].to_string(), Some(whole.clone())),
            None => (whole, None),
        };
        let c_functions: Vec<CLinked> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::CFunction {
                    link:
                        Link::C {
                            library, symbol, ..
                        },
                    span,
                    ..
                } => Some(CLinked {
                    library: library.clone(),
                    symbol: symbol.clone(),
                    span: *span,
                }),
                _ => None,
            })
            .collect();
        let crate_functions: Vec<CrateLinked> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::CrateFunction {
                    name,
                    path,
                    function,
                    span,
                    ..
                } => Some(CrateLinked {
                    name: name.clone(),
                    path: path.clone(),
                    function: Rc::clone(function),
                    span: *span,
                }),
                _ => None,
            })
            .collect();
        Emitted {
            dependencies: self.dependencies.clone(),
            needs_lockfile: emitter.needs_lockfile.get(),
            with_generics,
            frames: emitter.frames.borrow().clone(),
            c_functions,
            crate_functions,
            rust,
            c_header,
            c_export_errors,
            places,
            unbuilt: emitter.unbuilt(),
            names: emitter.renamed(),
            numbered: emitter.marks(),
        }
    }

    fn write_c_exports(
        &self,
        emitter: &Emitter<'_>,
        types: &Types,
        run: &Run,
        rust: &mut String,
    ) -> (Option<String>, Vec<Diagnostic>) {
        if self.c_exports.is_empty() {
            return (None, Vec::new());
        }
        let building_library = matches!(run, Run::CLibrary);
        let mut header = c_exports::Header::new(types);
        let mut symbols = HashSet::new();
        let mut errors = Vec::new();
        header.support("library-init", "", C_LIBRARY_INIT);
        for (index, export) in self.c_exports.iter().enumerate() {
            let symbol = c_exports::symbol(&export.name);
            let report = |message| {
                Diagnostic::error(Code::BadForm, message)
                    .at(export.span)
                    .label("in this C export contract")
            };
            if !matches!(
                emitter.globals.get(&export.slot),
                Some(Global::Function { .. })
            ) {
                errors.push(report(format!(
                    "C export `{}` needs an Aba function definition",
                    export.name
                )));
                continue;
            }
            if !symbols.insert(symbol.clone()) {
                errors.push(report(format!(
                    "more than one C export would be named `{symbol}`"
                )));
                continue;
            }
            let path = emitter.function_path(export.slot);
            match c_exports::export(&mut header, index, &symbol, &path, &export.function) {
                Ok(code) => {
                    header.add(code.prototype);
                    if building_library {
                        rust.push_str(&emitter.mark(export.span, &code.rust));
                    }
                }
                Err(message) => errors.push(report(message)),
            }
        }
        for export in &self.c_exports {
            let symbol = c_exports::symbol(&export.name);
            if crate::c_export_text::reserves_symbol(&header, &symbol) {
                errors.push(
                    Diagnostic::error(
                        Code::BadForm,
                        format!("C export `{symbol}` conflicts with an owned-text helper"),
                    )
                    .at(export.span)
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
}

const C_LIBRARY_INIT: &str = "
fn __aba_initialize_c_library() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| { rt::start(); main_of_program(); });
}
";

fn shown_line(body: &mut Body, node: &Node, shown_as: &str) -> String {
    let declared = shape::normal(&node.ty);
    match &declared {
        Type::Function(_) => {
            let value = body.code(node);
            format!(
                "{{ let _ = {}; rt::echo_text(\"<fn>\", {shown_as:?}); }}",
                value.to_borrow()
            )
        }
        Type::Ref { .. } => {
            let value = body.write(node, &Want::of_declared(&declared));
            format!("rt::echo({value}, {shown_as:?});")
        }
        // An iterator shows as what it is, not what is left, as one a
        // value holds does.
        Type::Items(_) => {
            let value = body.write(node, &Want::Value(declared.clone()));
            format!("{{ let _ = {value}; rt::echo_text(\"<items>\", {shown_as:?}); }}")
        }
        // Shown as its type, which says what a `None` or a form that chooses is,
        // in the statement that makes it, so a value it borrows there lasts as long.
        _ => {
            let value = body.write(node, &Want::Value(declared.clone()));
            let written = printer::type_text(&declared, Unnamed::Hole);
            format!("rt::echo::<{written}>(&{value}, {shown_as:?});")
        }
    }
}

/// How a program is to be run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run {
    /// By itself: everything it prints is printed.
    Whole,
    /// Run a source file through the driver with access to its resolved lockfile.
    Source,
    /// As a session's newest entry: what comes before `starts_at` runs again and
    /// prints nothing, and what the top-level names hold is dropped without a word.
    Entry { starts_at: usize },
    /// As the end of a session: everything runs again and prints
    /// nothing, and then what the top-level names hold is dropped.
    End,
    /// As a session's newest entry and its last, as a file or `--eval`
    /// is: what the top-level names hold is dropped as the program ends.
    Last { starts_at: usize },
    /// As a test program, as `aba test` builds one: the top-level values
    /// are made, its forms are not run, and the test named as the program
    /// starts runs. With no test named, it says the names of its tests.
    Tests,
    /// As a native library with C entry points, as `aba build --lib` builds.
    CLibrary,
}

impl Run {
    /// Where the entry that runs live starts, for a session's entry.
    pub fn starts_at(&self) -> Option<usize> {
        match self {
            Run::Entry { starts_at } | Run::Last { starts_at } => Some(*starts_at),
            Run::Whole | Run::Source | Run::End | Run::Tests | Run::CLibrary => None,
        }
    }
}

fn top_body<'emitter, 'program>(
    emitter: &'emitter Emitter<'program>,
    locals: &[Bound],
) -> Body<'emitter, 'program> {
    let mut body = Body::new(emitter, Type::Nil, true);
    for bound in locals {
        body.note_local(bound);
        let text = body::local_name(bound);
        emitter.note_name(&text, &bound.name);
        body.vars.insert(bound.slot, Var::declared(text, &bound.ty));
    }
    body
}

/// The line of `main` that makes a top-level value. A value a function
/// names is kept in a `static`, whose declaration is added to `items`.
fn value_line(
    emitter: &mut Emitter,
    slot: Slot,
    node: &Node,
    locals: &[Bound],
    mutable: bool,
    items: &mut String,
) -> String {
    let Some(Global::Value {
        text,
        declared,
        shared,
        lazy,
    }) = emitter.globals.get(&slot).cloned()
    else {
        return String::new();
    };
    let mut body = top_body(emitter, locals);
    body.note_assigned(node);
    // An iterator is the Rust iterator that was made, as a local one is: for
    // a vector's items it gives a borrow of each.
    let made_iterator = match (&declared, shared) {
        (Type::Items(_), false) => Some(body.code(node)),
        _ => None,
    };
    let value = match &made_iterator {
        Some(made) => made.text.clone(),
        None => body.write(node, &Want::of_declared(&declared)),
    };
    // What the value is made from is held just before it, as long as
    // `main` runs.
    let held = body.take_held().join("\n");
    if let Some(made) = made_iterator {
        emitter.set_global_type(slot, made.value_type);
    }
    if !shared {
        // What Rust cannot tell by itself is written: a `None`'s type, or
        // a channel's.
        let written = match body::says_nothing(node) && !matches!(declared, Type::Ref { .. }) {
            true => format!(": {}", printer::type_text(&declared, Unnamed::Erased)),
            false => String::new(),
        };
        // made with def, it is written without `mut`, so rustc refuses
        // a change to it
        let word = match mutable {
            true => "let mut ",
            false => "let ",
        };
        return format!("{held}\n{word}{text}{written} = {value};");
    }
    let kept = printer::type_text(&declared, Unnamed::Static);
    // A `@lazy` is made on its first read, by what it is written as; as in
    // Rust, that can name only what every function can.
    if lazy {
        items.push_str(&format!(
            "static {text}: std::sync::LazyLock<{kept}> = std::sync::LazyLock::new(|| {{ {held}\n{value} }});\n"
        ));
        return String::new();
    }
    items.push_str(&format!(
        "static {text}: std::sync::OnceLock<{kept}> = std::sync::OnceLock::new();\n"
    ));
    format!("{held}\nlet _ = {text}.set({value});")
}

/// What starts the generic functions' checks in the Rust of a program.
const GENERIC_CHECKS: &str =
    "\n// Each generic function's body, checked as Rust checks a generic.\n";

/// The traits a type parameter of a generic function's check is bound to:
/// every one the runtime may ask of a value, as only its body is checked.
const OPEN_BOUNDS: &str = "Clone + PartialEq + PartialOrd + std::hash::Hash + rt::Show";

fn type_parameters(function: &FnNode, found: &mut Vec<std::rc::Rc<aba_core::types::TypeParam>>) {
    fn walk(value_type: &Type, found: &mut Vec<std::rc::Rc<aba_core::types::TypeParam>>) {
        match value_type {
            Type::Param(parameter) => {
                if !found.iter().any(|known| known.name == parameter.name) {
                    found.push(std::rc::Rc::clone(parameter));
                }
            }
            Type::Ref { inner, .. } => walk(inner, found),
            Type::Array(item, _)
            | Type::Vector(item)
            | Type::Option(item)
            | Type::Items(item)
            | Type::Dread(item)
            | Type::Chan(item) => walk(item, found),
            Type::Result(ok, err) => {
                walk(ok, found);
                walk(err, found);
            }
            Type::Struct(definition) => {
                for argument in definition.generic.of.iter().flat_map(|(_, args)| args) {
                    walk(argument, found);
                }
            }
            Type::Variant(definition) => {
                for argument in definition.generic.of.iter().flat_map(|(_, args)| args) {
                    walk(argument, found);
                }
            }
            _ => {}
        }
    }
    for bound in &function.locals {
        walk(&bound.ty, found);
    }
    walk(&function.ret, found);
}

/// A generic function's body as a Rust generic nothing calls, so rustc
/// checks it once for every type. Left out when it needs a user's trait or
/// something unbuilt: each copy a call makes is checked where it is made.
fn generic_text(emitter: &Emitter, name: &str, checked: &FnNode) -> String {
    let mut parameters = Vec::new();
    type_parameters(checked, &mut parameters);
    let built_in = ["Equal", "Comp", "Show", "Repr", "Hash"];
    let only_built_in = parameters.iter().all(|parameter| {
        parameter
            .bounds
            .iter()
            .all(|bound| built_in.contains(&bound.name.as_str()))
    });
    if parameters.is_empty() || !only_built_in {
        return String::new();
    }
    let before = emitter.unbuilt_count();
    let rust_name = format!("{}_generic", names::ident(name));
    let text = function_text(emitter, &rust_name, checked);
    if emitter.unbuilt_count() > before {
        emitter.forget_unbuilt_after(before);
        return String::new();
    }
    let open: Vec<String> = parameters
        .iter()
        .map(|parameter| format!("{}: {OPEN_BOUNDS}", names::ident(&parameter.name)))
        .collect();
    // The type parameters join the lifetimes the function names.
    let head = format!("pub fn {rust_name}");
    let Some(rest) = text.strip_prefix(&head) else {
        return String::new();
    };
    // Rust takes lifetimes before types.
    let joined = match (rest.strip_prefix('<'), rest.find('>')) {
        (Some(_), Some(end)) => format!("{}, {}{}", &rest[..end], open.join(", "), &rest[end..]),
        _ => format!("<{}>{rest}", open.join(", ")),
    };
    format!("#[allow(dead_code)]\n{head}{joined}")
}

fn function_text(emitter: &Emitter, name: &str, function: &FnNode) -> String {
    let function_type = calls::function_type_of(function);
    let (generics, unnamed, unnamed_result) = printer::signature_lifetimes(&function_type);
    let mut body = Body::new(emitter, function.ret.clone(), false);
    body.bind_locals(function);
    body.note_assigned(&function.body);
    let mut parameters: Vec<String> = Vec::with_capacity(function_type.params.len());
    for (index, parameter) in function_type.params.iter().enumerate() {
        let written = printer::parameter_text(parameter, unnamed);
        let bound = &function.locals[index];
        let name = body::local_name(bound);
        let word = body.mut_word(bound.slot);
        parameters.push(format!("{word}{name}: {written}"));
    }
    let result = match shape::normal(&function.ret) {
        Type::Nil => String::new(),
        result => format!(" -> {}", printer::type_text(&result, unnamed_result)),
    };
    let block = body.write_block(&function.body, &Want::of_declared(&function.ret));
    // The function notes itself as it starts, so a panic can say which
    // calls led to it.
    let shown = function.name.as_deref().unwrap_or(name);
    let frame = emitter.frame_number(shown);
    format!(
        "pub fn {name}{generics}({}){result} {{ let _frame = rt::enter({frame}); {block} }}\n",
        parameters.join(", ")
    )
}

/// Adds to `found` each family a value of `value_type` holds in itself:
/// through an `Option`, `Result` or `Array`, not a `Vector`, which Rust keeps elsewhere.
fn families_in_place(value_type: &Type, found: &mut Vec<String>) {
    match value_type {
        Type::Struct(definition) => found.push(names::type_ident(definition.family())),
        Type::Variant(definition) => found.push(names::type_ident(definition.family())),
        Type::Option(item) | Type::Array(item, _) => families_in_place(item, found),
        Type::Result(ok, err) => {
            families_in_place(ok, found);
            families_in_place(err, found);
        }
        _ => {}
    }
}

/// Whether the family `from` holds `target` in itself, through any number of families.
fn reaches(
    holds: &HashMap<String, Vec<String>>,
    from: &str,
    target: &str,
    seen: &mut HashSet<String>,
) -> bool {
    let Some(inside) = holds.get(from) else {
        return false;
    };
    for family in inside {
        if family == target {
            return true;
        }
        if seen.insert(family.clone()) && reaches(holds, family, target, seen) {
            return true;
        }
    }
    false
}

/// Gives `text` without its marks, and where each marked piece is in it.
fn take_marks(text: &str, spans: &[Span]) -> (String, Vec<Placed>) {
    let mut rust = String::with_capacity(text.len());
    let mut places: Vec<Placed> = Vec::new();
    // The marked pieces not yet ended: each one's place in `places`.
    let mut open: Vec<usize> = Vec::new();
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match letter {
            MARK_START => {
                let mut number = 0usize;
                for digit in letters.by_ref() {
                    match digit.to_digit(10) {
                        Some(digit) => number = number * 10 + digit as usize,
                        None => break,
                    }
                }
                debug_assert!(number < spans.len(), "a mark names a place that was noted");
                if let Some(span) = spans.get(number) {
                    open.push(places.len());
                    places.push(Placed {
                        start: rust.len(),
                        end: rust.len(),
                        span: *span,
                    });
                }
            }
            MARK_END => {
                if let Some(at) = open.pop() {
                    places[at].end = rust.len();
                }
            }
            MARK_MIDDLE => {}
            other => rust.push(other),
        }
    }
    (rust, places)
}
