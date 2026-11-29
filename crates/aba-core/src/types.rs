//! Aba's types, how they are written in source, and how they print.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
    F32,
    F64,
    Char,
    Bool,
    Nil,
    /// Read-only UTF-8 text.
    Str,
    /// An owned, growable UTF-8 string.
    String,
    /// Raw bytes that grow in place, changed through a `var`.
    Bytes,
    /// An address a C function gave, which Aba only passes on and compares.
    Ptr,
    /// What `panic`, `return`, `break` and `continue` give: they never
    /// finish, so they fit anywhere.
    Never,
    Array(Box<Type>, usize),
    Tuple(Vec<Type>),
    Vector(Box<Type>),
    Dict(Box<Type>, Box<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    /// A dread that gives this type when it finishes.
    Dread(Box<Type>),
    Chan(Box<Type>),
    /// The items of a `Vector`, `str` or `Bytes`, one at a time: what
    /// `(iter xs)` gives. It is `Iter<T>`.
    Items(Box<Type>),
    Struct(Rc<StructDef>),
    Enum(Rc<EnumDef>),
    /// An opaque type whose values a native module makes and keeps.
    Handle(Rc<HandleDef>),
    Variant(Rc<VariantDef>),
    Function(Rc<FnType>),
    /// A type parameter, `T` in `first<T>`, or `Self` in a trait.
    Param(Rc<TypeParam>),
    /// A borrow: `Ref<T>`, `Ref<mut T>`, or with a source name, `Ref<^a T>`.
    Ref {
        mutable: bool,
        source: Option<String>,
        inner: Box<Type>,
    },
}

/// The zero-based positions of the callback and context in the C signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CCallbackContext {
    pub callback: usize,
    pub argument: usize,
    pub parameter: usize,
}

/// How a value crosses to C: the C type an extern contract's parameter or
/// result has, or a C struct's field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CType {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
    F32,
    F64,
    Bool,
    Char,
    Str,
    Ptr,
    Void,
    Callback {
        params: Vec<CType>,
        ret: Box<CType>,
        context: Option<CCallbackContext>,
    },
    Struct(Arc<CStruct>),
    /// `Array<T n>`, only as a C struct's field: `n` of `T` in a row.
    Array(Arc<CType>, usize),
}

impl CType {
    /// The C type a type name in an extern contract stands for, and the Aba
    /// type the value has on this side.
    pub fn named(name: &str) -> Option<(CType, Type)> {
        Some(match name {
            "i8" => (CType::I8, Type::I8),
            "i16" => (CType::I16, Type::I16),
            "i32" => (CType::I32, Type::I32),
            "i64" => (CType::I64, Type::I64),
            "i128" => (CType::I128, Type::I128),
            "isize" => (CType::Isize, Type::Isize),
            "u8" => (CType::U8, Type::U8),
            "u16" => (CType::U16, Type::U16),
            "u32" => (CType::U32, Type::U32),
            "u64" => (CType::U64, Type::U64),
            "u128" => (CType::U128, Type::U128),
            "usize" => (CType::Usize, Type::Usize),
            "f32" => (CType::F32, Type::F32),
            "f64" => (CType::F64, Type::F64),
            "bool" => (CType::Bool, Type::Bool),
            "char" => (CType::Char, Type::Char),
            "str" => (CType::Str, Type::Str),
            "Ptr" => (CType::Ptr, Type::Ptr),
            "nil" => (CType::Void, Type::Nil),
            _ => return None,
        })
    }

    /// How many bytes it takes in C. `Str` and `Ptr` are pointers.
    pub fn size(&self) -> usize {
        match self {
            CType::I8 | CType::U8 | CType::Bool => 1,
            CType::I16 | CType::U16 => 2,
            CType::I32 | CType::U32 | CType::F32 | CType::Char => 4,
            CType::I64 | CType::U64 | CType::F64 => 8,
            CType::I128 | CType::U128 => 16,
            CType::Isize | CType::Usize => size_of::<usize>(),
            CType::Str | CType::Ptr | CType::Callback { .. } => size_of::<*const u8>(),
            CType::Void => 0,
            CType::Struct(layout) => layout.size,
            CType::Array(item, n) => item.size() * n,
        }
    }

    /// The boundary C starts it on. A number is aligned to its own size on
    /// every system Aba runs on, as Rust's are.
    pub fn align(&self) -> usize {
        match self {
            CType::I8 | CType::U8 | CType::Bool => align_of::<u8>(),
            CType::I16 | CType::U16 => align_of::<u16>(),
            CType::I32 | CType::U32 | CType::Char => align_of::<u32>(),
            CType::F32 => align_of::<f32>(),
            CType::I64 | CType::U64 => align_of::<u64>(),
            CType::I128 | CType::U128 => align_of::<u128>(),
            CType::F64 => align_of::<f64>(),
            CType::Isize | CType::Usize => align_of::<usize>(),
            CType::Str | CType::Ptr | CType::Callback { .. } => align_of::<*const u8>(),
            CType::Void => 1,
            CType::Struct(layout) => layout.align,
            CType::Array(item, _) => item.align(),
        }
    }
}

/// A struct as C lays it out, as Rust's `#[repr(C)]` does: each field at the
/// next multiple of its alignment, the whole rounded up to its largest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CStruct {
    pub name: String,
    /// Each field's C type and where it starts, in bytes.
    pub fields: Vec<(CType, usize)>,
    pub size: usize,
    pub align: usize,
    pub bit_fields: Vec<Option<CBitField>>,
}

/// A C field backed by a limited number of integer bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CBitField {
    pub width: u8,
    pub signed: bool,
}

impl CBitField {
    pub fn bounds(self) -> (i128, i128) {
        let maximum = (1_i128 << (self.width - u8::from(self.signed))) - 1;
        let minimum = if self.signed { -maximum - 1 } else { 0 };
        (minimum, maximum)
    }
}

/// The most bytes a C type may take: as in Rust, a size must fit an
/// `isize`, so a pointer can reach every byte of it.
pub const MAX_C_BYTES: usize = isize::MAX as usize;

/// The bytes an array of `n` items of `item` takes, when no more than
/// `MAX_C_BYTES`.
pub fn c_array_size(item: &CType, n: usize) -> Option<usize> {
    item.size()
        .checked_mul(n)
        .filter(|size| *size <= MAX_C_BYTES)
}

impl CStruct {
    /// Lays out `fields` in order, by C's rules. `None` when the whole
    /// would take more than `MAX_C_BYTES`.
    pub fn new(name: &str, fields: Vec<CType>) -> Option<CStruct> {
        let mut at: usize = 0;
        let mut align: usize = 1;
        let mut placed = Vec::with_capacity(fields.len());
        for field in fields {
            let field_align = field.align();
            at = at.checked_next_multiple_of(field_align)?;
            align = align.max(field_align);
            let size = field.size();
            placed.push((field, at));
            at = at.checked_add(size)?;
        }
        let size = at.checked_next_multiple_of(align)?;
        (size <= MAX_C_BYTES).then(|| CStruct {
            name: name.to_string(),
            fields: placed,
            size,
            align,
            bit_fields: Vec::new(),
        })
    }
}

/// What an extern contract binds its name to.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// A C function derived from a header, with its linked library and signature.
    C {
        library: String,
        native_shim: Option<String>,
        symbol: String,
        params: Vec<CType>,
        ret: CType,
    },
    /// A function supplied by Aba's runtime.
    Runtime { name: String },
    /// A Rust function from a named dependency or the standard library.
    Rust { path: String },
}

/// A type parameter and the traits it is bound to: `T:Equal+Show`.
#[derive(Debug)]
pub struct TypeParam {
    pub name: String,
    pub bounds: Vec<Bound>,
}

/// A trait a type parameter is bound to: `Equal`, or a generic trait with
/// the types it is given, `Iter<T>`.
#[derive(Debug, Clone)]
pub struct Bound {
    /// The trait, by the name it is stored under.
    pub name: String,
    pub args: Vec<Type>,
}

impl Bound {
    /// A bound to a trait that takes no types.
    pub fn plain(name: impl Into<String>) -> Bound {
        Bound {
            name: name.into(),
            args: Vec::new(),
        }
    }
}

impl fmt::Display for Bound {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&trait_key(&self.name, &self.args))
    }
}

/// What one instance of a trait is called, and stored under: `Show`, or
/// `Iter<i64>` for a generic trait given `i64`.
pub fn trait_key(name: &str, args: &[Type]) -> String {
    if args.is_empty() {
        return name.to_string();
    }
    let args: Vec<String> = args.iter().map(Type::to_string).collect();
    format!("{name}<{}>", args.join(" "))
}

/// The trait an instance's key names: `Iter` for `Iter<i64>`.
pub fn trait_of_key(key: &str) -> &str {
    key.split_once('<').map_or(key, |(name, _)| name)
}

// Within one contract a name is one parameter.
impl PartialEq for TypeParam {
    fn eq(&self, other: &TypeParam) -> bool {
        self.name == other.name
    }
}

/// What `Self` is called as a type parameter.
pub const SELF: &str = "Self";

impl TypeParam {
    /// Whether it is bound to the trait instance stored under `key`.
    pub fn has(&self, key: &str) -> bool {
        self.bounds.iter().any(|b| b.to_string() == key)
    }

    /// Its bound to the generic trait `name`, if it has one.
    pub fn bound_to(&self, name: &str) -> Option<&Bound> {
        self.bounds.iter().find(|b| b.name == name)
    }
}

impl fmt::Display for TypeParam {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.bounds.as_slice() {
            [] => write!(f, "{}", self.name),
            bounds => {
                let bounds: Vec<String> = bounds.iter().map(Bound::to_string).collect();
                write!(f, "{}:{}", self.name, bounds.join("+"))
            }
        }
    }
}

/// A generic type's parameters, and an instance's type arguments.
#[derive(Debug, Clone, Default)]
pub struct Generic {
    /// On a generic type such as `Stack<T>`: its parameters.
    pub params: Vec<Rc<TypeParam>>,
    /// On an instance such as `Stack<i64>`: the generic type and the types
    /// given for its parameters.
    pub of: Option<(String, Vec<Type>)>,
    /// Which parameters also name the pointee of a shared reference.
    /// Instantiations share this information with their type declaration.
    pub param_uses: Rc<RefCell<Vec<ParamUse>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParamUse {
    Unused,
    #[default]
    Value,
    Shared,
    Both,
}

impl ParamUse {
    fn presence(self) -> (bool, bool) {
        match self {
            Self::Unused => (false, false),
            Self::Value => (true, false),
            Self::Shared => (false, true),
            Self::Both => (true, true),
        }
    }
}

impl Generic {
    pub fn note_param_uses<'a>(&self, fields: impl Iterator<Item = &'a Type> + Clone) {
        if self.params.is_empty() {
            return;
        }
        // Recursive fields use the same metadata. Start with no uses and
        // propagate until a recursive type argument adds no new use.
        *self.param_uses.borrow_mut() = vec![ParamUse::Unused; self.params.len()];
        loop {
            let uses: Vec<_> = self
                .params
                .iter()
                .map(|param| {
                    match fields
                        .clone()
                        .fold((false, false), |(owned, shared), field| {
                            let (a, b) = field.param_presence(&param.name);
                            (owned || a, shared || b)
                        }) {
                        (false, false) => ParamUse::Unused,
                        (true, false) => ParamUse::Value,
                        (false, true) => ParamUse::Shared,
                        (true, true) => ParamUse::Both,
                    }
                })
                .collect();
            let mut current = self.param_uses.borrow_mut();
            if *current == uses {
                for usage in current.iter_mut() {
                    if *usage == ParamUse::Unused {
                        *usage = ParamUse::Value;
                    }
                }
                break;
            }
            *current = uses;
        }
    }

    pub fn param_use(&self, index: usize) -> ParamUse {
        self.param_uses
            .borrow()
            .get(index)
            .copied()
            .unwrap_or_default()
    }

    /// The types an instance was given for its parameters; none for a
    /// type that is not an instance.
    pub fn given(&self) -> impl Iterator<Item = &Type> {
        self.of.iter().flat_map(|(_, types)| types)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructKind {
    Named,
    Anonymous,
    FieldRequirement,
}

#[derive(Debug)]
pub struct StructDef {
    pub name: String,
    pub kind: StructKind,
    /// Its number in a [`Types`] table, which holds its fields' types.
    pub id: TypeId,
    /// Its fields' names, in order.
    pub fields: Vec<String>,
    pub copy: bool,
    pub equal: bool,
    pub hash: bool,
    /// Derives Comp, field by field as Rust's derived `PartialOrd` does.
    pub comp: bool,
    /// The source names of the borrows it holds: `src` in `Token<^src>`.
    pub sources: Vec<String>,
    pub generic: Generic,
    /// Whether a field is or holds something that can hold a borrow: a
    /// `Ref`, a fn, a dread or an iterator. Set once its fields are known.
    pub holds: Cell<bool>,
}

/// The number a struct or a variant has in a [`Types`] table.
pub type TypeId = u32;

/// What each struct and variant holds, by the type's number. Kept here, not
/// in the type, so a type may hold itself without pointing back at itself.
#[derive(Debug, Default)]
pub struct Types {
    /// For a struct, one list: its fields' types. For a variant, one list
    /// for each case. `None` while the type's contract is being checked.
    held: Vec<Option<Vec<Vec<Type>>>>,
    c_layouts: HashMap<TypeId, Arc<CStruct>>,
    anonymous_structs: Vec<Rc<StructDef>>,
}

impl Types {
    /// Each ordered field list shares a generic family of literals or requirements.
    pub fn structural_family(&mut self, fields: Vec<String>, kind: StructKind) -> Rc<StructDef> {
        if let Some(def) = self
            .anonymous_structs
            .iter()
            .find(|def| def.fields == fields && def.kind == kind)
        {
            return def.clone();
        }
        let index = self.anonymous_structs.len();
        let params = fields
            .iter()
            .enumerate()
            .map(|(index, _)| {
                Rc::new(TypeParam {
                    name: format!("Field{index}"),
                    bounds: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        let id = self.fresh();
        self.hold_fields(id, params.iter().cloned().map(Type::Param).collect());
        let def = Rc::new(StructDef {
            name: format!("{{anonymous {index}}}"),
            kind,
            id,
            fields,
            copy: false,
            equal: false,
            hash: false,
            comp: false,
            sources: Vec::new(),
            generic: Generic {
                params,
                ..Generic::default()
            },
            holds: Cell::new(false),
        });
        self.anonymous_structs.push(def.clone());
        def
    }

    pub fn anonymous_structs(&self) -> &[Rc<StructDef>] {
        &self.anonymous_structs
    }

    /// A number for a new type, which holds nothing yet.
    pub fn fresh(&mut self) -> TypeId {
        self.held.push(None);
        (self.held.len() - 1) as TypeId
    }

    /// Says the struct numbered `id` is laid out as C lays it out.
    pub fn hold_c_layout(&mut self, id: TypeId, layout: Arc<CStruct>) {
        self.c_layouts.insert(id, layout);
    }

    /// A struct's C layout, when its contract is marked `(extern "C")`.
    pub fn c_layout(&self, def: &StructDef) -> Option<&Arc<CStruct>> {
        self.c_layouts.get(&def.id)
    }

    /// Says what the struct numbered `id` holds: its fields' types.
    pub fn hold_fields(&mut self, id: TypeId, fields: Vec<Type>) {
        self.hold(id, vec![fields]);
    }

    /// Says what the variant numbered `id` holds: each case's types.
    pub fn hold_cases(&mut self, id: TypeId, cases: Vec<Vec<Type>>) {
        self.hold(id, cases);
    }

    fn hold(&mut self, id: TypeId, held: Vec<Vec<Type>>) {
        let entry = &mut self.held[id as usize];
        assert!(entry.is_none(), "a type is said to hold something once");
        *entry = Some(held);
    }

    /// The types of a struct's fields, in order; `None` while its contract
    /// is still being checked.
    pub fn fields(&self, def: &StructDef) -> Option<&[Type]> {
        let held = self.held[def.id as usize].as_ref()?;
        Some(&held[0])
    }

    /// The types each case of a variant holds; `None` while its contract
    /// is still being checked.
    pub fn cases(&self, def: &VariantDef) -> Option<&[Vec<Type>]> {
        self.held[def.id as usize].as_deref()
    }
}

/// An opaque type, `(contract Counter (handle) "doc")`.
#[derive(Debug)]
pub struct HandleDef {
    pub name: String,
    pub rust_path: Option<String>,
    pub c_pointer: bool,
}

impl PartialEq for HandleDef {
    fn eq(&self, other: &HandleDef) -> bool {
        match (&self.rust_path, &other.rust_path) {
            (Some(left), Some(right)) => left == right,
            (None, None) => self.name == other.name,
            _ => false,
        }
    }
}

impl HandleDef {
    /// The name its module gave it, without the module's path.
    pub fn bare(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}

/// A C-style enum: plain names, each with a fixed number.
#[derive(Debug)]
pub struct EnumDef {
    pub name: String,
    pub cases: Vec<(String, i64)>,
}

/// A Rust-style enum: cases that can carry values.
#[derive(Debug)]
pub struct VariantDef {
    pub name: String,
    /// Its number in a [`Types`] table, which holds its cases' types.
    pub id: TypeId,
    /// Its cases' names, in order.
    pub cases: Vec<String>,
    pub copy: bool,
    pub equal: bool,
    pub hash: bool,
    /// Derives Comp, field by field as Rust's derived `PartialOrd` does.
    pub comp: bool,
    /// The source names of the borrows its cases hold: `s` in `Tok<^s>`.
    pub sources: Vec<String>,
    pub generic: Generic,
    /// Whether a case holds something that can hold a borrow: a `Ref`, a
    /// fn, a dread or an iterator. Set once its cases are known.
    pub holds: Cell<bool>,
}

// A session has at most one type per name, so the name is the identity.
impl PartialEq for EnumDef {
    fn eq(&self, other: &EnumDef) -> bool {
        self.name == other.name
    }
}

impl PartialEq for VariantDef {
    fn eq(&self, other: &VariantDef) -> bool {
        self.name == other.name
    }
}

impl EnumDef {
    pub fn case(&self, name: &str) -> Option<usize> {
        self.cases.iter().position(|(case, _)| case == name)
    }
}

impl VariantDef {
    /// The same variant written with other source names, as `Tok<^a>` in
    /// a contract whose own name for the source is `^a`.
    pub fn named(&self, sources: Vec<String>) -> VariantDef {
        VariantDef {
            name: self.name.clone(),
            id: self.id,
            cases: self.cases.clone(),
            copy: self.copy,
            equal: self.equal,
            hash: self.hash,
            comp: self.comp,
            sources,
            generic: self.generic.clone(),
            holds: Cell::new(self.holds.get()),
        }
    }

    /// The name its values are written with: `Tree` for `Tree<i64>`.
    pub fn family(&self) -> &str {
        self.generic
            .of
            .as_ref()
            .map_or(&self.name, |(name, _)| name)
    }

    pub fn case(&self, name: &str) -> Option<usize> {
        self.cases.iter().position(|case| case == name)
    }
}

/// One contract in a trait. Its type mentions `Self`.
#[derive(Debug)]
pub struct Method {
    pub name: String,
    pub ty: FnType,
    pub doc: Option<String>,
    pub head: String,
}

/// A trait: the contracts a type gives when it implements it.
#[derive(Debug)]
pub struct TraitDef {
    pub name: String,
    /// The types a generic trait takes: `T` in `Iter<T>`.
    pub params: Vec<Rc<TypeParam>>,
    pub doc: Option<String>,
    pub export: bool,
    pub methods: Vec<Method>,
}

impl TraitDef {
    /// The contract stored under `name`, such as `queue/area`.
    pub fn method(&self, name: &str) -> Option<&Method> {
        self.methods.iter().find(|m| m.name == name)
    }

    /// The contract an impl names as written, such as `area`.
    pub fn method_named(&self, bare: &str) -> Option<&Method> {
        self.methods.iter().find(|m| m.bare() == bare)
    }
}

impl Method {
    /// The name without its module: `area` for `queue/area`.
    pub fn bare(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}
// A session has at most one struct per name, so the name is the identity.
impl PartialEq for StructDef {
    fn eq(&self, other: &StructDef) -> bool {
        self.name == other.name
    }
}

impl StructDef {
    pub fn is_field_requirement(&self) -> bool {
        self.kind == StructKind::FieldRequirement
    }

    pub fn is_anonymous(&self) -> bool {
        self.kind != StructKind::Named
    }

    /// The name its values are built with: `Stack` for `Stack<i64>`.
    pub fn family(&self) -> &str {
        self.generic
            .of
            .as_ref()
            .map_or(&self.name, |(name, _)| name)
    }

    /// Where the field `name` sits among its fields.
    pub fn field(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field == name)
    }
}

/// What a function may do with an argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Read,
    Mut,
    Own,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub mode: Mode,
    pub ty: Type,
    /// A source name on the parameter, as in `[^a str str]`.
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnType {
    pub params: Vec<Param>,
    pub ret: Type,
    /// Whether a call changes what the fn owns, as Rust's `FnMut`: written
    /// `(fn mut [] i64)`. Such a fn is called through a place that may change.
    pub changes: bool,
    /// The source name of what the fn borrows: `a` in `(fn ^a [] i64)`,
    /// as Rust's `dyn Fn() -> i64 + 'a`. With none, the type does not say.
    pub source: Option<String>,
    /// Whether the fn owns a value that has a `drop!`, written `(fn own [] i64)`:
    /// it has one holder, and what it owns is dropped where that holder ends.
    pub owns: bool,
    /// Whether a call may give away what the fn holds, so it is called
    /// at most once, as Rust's `FnOnce`: written `(fn once [] i64)`.
    pub once: bool,
}

impl FnType {
    /// The source name of what the fn borrows, when its type names one:
    /// not `^static`, which says it borrows nothing.
    pub fn borrows_under(&self) -> Option<&String> {
        self.source.as_ref().filter(|source| *source != STATIC)
    }
}

/// What a source name the checker gave starts with: no written name has
/// a space in it.
pub const UNWRITTEN: char = ' ';

/// The source name of a fn that borrows nothing: `(fn ^static [] nil)`,
/// as Rust's `impl Fn() + 'static`. Such a fn may be woven, sent or kept.
pub const STATIC: &str = "static";

/// The base type names, for error messages.
pub const BASE_TYPES: &str = "i8-i128, u8-u128, isize, usize, f32, f64, char, bool, nil, str";

/// Rust's number types, each with the name Aba and Rust both write it by.
pub const NUMBERS: [(&str, Type); 14] = [
    ("i8", Type::I8),
    ("i16", Type::I16),
    ("i32", Type::I32),
    ("i64", Type::I64),
    ("i128", Type::I128),
    ("isize", Type::Isize),
    ("u8", Type::U8),
    ("u16", Type::U16),
    ("u32", Type::U32),
    ("u64", Type::U64),
    ("u128", Type::U128),
    ("usize", Type::Usize),
    ("f32", Type::F32),
    ("f64", Type::F64),
];

/// A type as written, before its names are looked up: `Result<i64 str>` is
/// the name `Result` with two arguments.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeText {
    Name(String, Vec<TypeText>),
    Number(usize),
    Fields(Vec<(String, TypeText)>),
    /// `(fn [i64] i64)`: parameters with their modes, the result, then whether
    /// `mut` follows `fn`, the `^a` source name, whether `own`, whether `once`.
    Function(
        Vec<(Mode, TypeText)>,
        Box<TypeText>,
        bool,
        Option<String>,
        bool,
        bool,
    ),
}

impl TypeText {
    /// How deep the `< >` in a written type nest, before it is parsed:
    /// parsing copies each inner part, so a very deep one is refused first.
    pub fn nesting(text: &str) -> usize {
        let mut depth = 0usize;
        let mut deepest = 0usize;
        for c in text.chars() {
            match c {
                '<' => {
                    depth += 1;
                    deepest = deepest.max(depth);
                }
                '>' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        deepest
    }

    pub fn parse(text: &str) -> Option<TypeText> {
        let text = text.trim();
        if let Ok(n) = text.parse() {
            return Some(TypeText::Number(n));
        }
        let Some(open) = text.find('<') else {
            return (!text.is_empty()).then(|| TypeText::Name(text.to_string(), Vec::new()));
        };
        let inner = text.strip_suffix('>')?;
        let name = &text[..open];
        let mut args = Vec::new();
        let mut depth = 0usize;
        let mut part = String::new();
        for c in inner[open + 1..].chars() {
            match c {
                '<' => depth += 1,
                '>' => depth = depth.checked_sub(1)?,
                ' ' if depth == 0 => {
                    if !part.is_empty() {
                        args.push(TypeText::parse(&part)?);
                        part.clear();
                    }
                    continue;
                }
                _ => {}
            }
            part.push(c);
        }
        if depth != 0 {
            return None;
        }
        if !part.is_empty() {
            args.push(TypeText::parse(&part)?);
        }
        Some(TypeText::Name(name.to_string(), args))
    }
}

fn given_sources(own: &[String], generic: &Generic) -> Vec<String> {
    let mut names = own.to_vec();
    if let Some((_, given)) = &generic.of {
        names.extend(given.iter().flat_map(Type::sources));
    }
    names
}

fn same_family(a: &Generic, b: &Generic) -> bool {
    match (&a.of, &b.of) {
        (Some((family, given)), Some((other, others))) => {
            let same = |(a, b): (&Type, &Type)| a.same_but_sources(b);
            family == other && given.len() == others.len() && given.iter().zip(others).all(same)
        }
        _ => false,
    }
}

impl Type {
    /// Whether a value of this type can go where `expected` is needed.
    pub fn fits(&self, expected: &Type) -> bool {
        match (self, expected) {
            // source names track what a borrow points into; they are not part
            // of whether one borrow fits where another goes
            (
                Type::Ref {
                    mutable: a,
                    inner: x,
                    ..
                },
                Type::Ref {
                    mutable: b,
                    inner: y,
                    ..
                },
            ) => a == b && x.fits(y),
            // and so inside what holds borrows: an `Option<Ref<T>>` goes
            // where an `Option<Ref<^a T>>` is asked for
            (Type::Option(a), Type::Option(b)) | (Type::Vector(a), Type::Vector(b)) => {
                a.held_fits(b)
            }
            (Type::Tuple(a), Type::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.held_fits(b))
            }
            (Type::Array(a, n), Type::Array(b, m)) => n == m && a.held_fits(b),
            (Type::Dict(a, c), Type::Dict(b, d)) | (Type::Result(a, c), Type::Result(b, d)) => {
                a.held_fits(b) && c.held_fits(d)
            }
            // a fn fits where one that takes the same is asked for. For a
            // `Copy` type, taking a value and reading it are one thing
            (Type::Function(found), Type::Function(wanted)) => {
                let same = |(a, b): (&Param, &Param)| {
                    let modes = a.mode == b.mode
                        || (a.ty.is_copy() && a.mode != Mode::Mut && b.mode != Mode::Mut);
                    a.ty.same_but_sources(&b.ty) && modes
                };
                // a fn that changes nothing of its own goes where one
                // that may is asked for, as Rust's `Fn` is an `FnMut`
                found.params.len() == wanted.params.len()
                    && found.params.iter().zip(&wanted.params).all(same)
                    && found.ret.same_but_sources(&wanted.ret)
                    && (wanted.changes || !found.changes)
                // what a fn owns does not change its type: in Rust each
                // holder of a fn drops it, and what it owns with it
            }
            (Type::Struct(_), Type::Struct(_)) | (Type::Variant(_), Type::Variant(_)) => {
                self.same_but_sources(expected)
            }
            _ => self == expected || *self == Type::Never,
        }
    }

    /// Whether this, held inside another type, fits where `expected` is held. A
    /// read-only borrow is kept as its value, so `i64` fits `Ref<i64>` there.
    fn held_fits(&self, expected: &Type) -> bool {
        match (self, expected) {
            (
                found,
                Type::Ref {
                    mutable: false,
                    inner,
                    ..
                },
            ) if found.is_copy() && !matches!(found, Type::Ref { .. }) => found == inner.as_ref(),
            (Type::Option(a), Type::Option(b)) | (Type::Vector(a), Type::Vector(b)) => {
                a.held_fits(b)
            }
            (Type::Tuple(a), Type::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.held_fits(b))
            }
            (Type::Array(a, n), Type::Array(b, m)) => n == m && a.held_fits(b),
            (Type::Dict(a, c), Type::Dict(b, d)) | (Type::Result(a, c), Type::Result(b, d)) => {
                a.held_fits(b) && c.held_fits(d)
            }
            _ => self.same_but_sources(expected),
        }
    }

    /// Whether this is `other` but for the source names its borrows have: a
    /// source name only says what a borrow points into.
    pub fn same_but_sources(&self, other: &Type) -> bool {
        match (self, other) {
            (
                Type::Ref {
                    mutable: a,
                    inner: x,
                    ..
                },
                Type::Ref {
                    mutable: b,
                    inner: y,
                    ..
                },
            ) => a == b && x.same_but_sources(y),
            (Type::Option(a), Type::Option(b)) | (Type::Vector(a), Type::Vector(b)) => {
                a.same_but_sources(b)
            }
            (Type::Tuple(a), Type::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same_but_sources(b))
            }
            (Type::Array(a, n), Type::Array(b, m)) => n == m && a.same_but_sources(b),
            (Type::Dict(a, c), Type::Dict(b, d)) | (Type::Result(a, c), Type::Result(b, d)) => {
                a.same_but_sources(b) && c.same_but_sources(d)
            }
            // a fn that names what it borrows is the same fn type
            (Type::Function(a), Type::Function(b)) => {
                let same =
                    |(a, b): (&Param, &Param)| a.mode == b.mode && a.ty.same_but_sources(&b.ty);
                a.params.len() == b.params.len()
                    && a.params.iter().zip(&b.params).all(same)
                    && a.ret.same_but_sources(&b.ret)
                    && a.changes == b.changes
                    && a.once == b.once
            }
            // a generic type made for a borrow: `Pair<Ref<str> i64>` is
            // `Pair<Ref<^a str> i64>` to a value
            (Type::Struct(a), Type::Struct(b)) => a == b || same_family(&a.generic, &b.generic),
            (Type::Variant(a), Type::Variant(b)) => a == b || same_family(&a.generic, &b.generic),
            _ => self == other,
        }
    }

    fn param_presence(&self, name: &str) -> (bool, bool) {
        let combine = |(a, b), (c, d)| (a || c, b || d);
        let in_generic = |generic: &Generic| {
            generic
                .given()
                .enumerate()
                .map(|(index, ty)| {
                    if matches!(ty, Type::Param(param) if param.name == name) {
                        generic.param_use(index).presence()
                    } else {
                        ty.param_presence(name)
                    }
                })
                .fold((false, false), combine)
        };
        match self {
            Type::Ref {
                mutable: false,
                inner,
                ..
            } if matches!(inner.as_ref(), Type::Param(param) if param.name == name) => {
                (false, true)
            }
            Type::Ref { inner, .. }
            | Type::Array(inner, _)
            | Type::Vector(inner)
            | Type::Option(inner)
            | Type::Chan(inner)
            | Type::Dread(inner)
            | Type::Items(inner) => inner.param_presence(name),
            Type::Dict(ok, err) | Type::Result(ok, err) => {
                combine(ok.param_presence(name), err.param_presence(name))
            }
            Type::Tuple(items) => items
                .iter()
                .map(|ty| ty.param_presence(name))
                .fold((false, false), combine),
            Type::Struct(def) => in_generic(&def.generic),
            Type::Variant(def) => in_generic(&def.generic),
            other => (other.any_param(&|param| param.name == name), false),
        }
    }

    /// The source names a type mentions, each once, in the order they
    /// are first written.
    pub fn sources_once(&self) -> Vec<String> {
        let mut once: Vec<String> = Vec::new();
        for name in self.sources() {
            if !once.contains(&name) {
                once.push(name);
            }
        }
        once
    }

    /// Whether a value of this type may hold a borrow: a `Ref`, a fn, a dread,
    /// an iterator, or anything built from one of them.
    pub fn may_hold_borrow(&self) -> bool {
        match self {
            Type::Ref { .. } | Type::Function(_) | Type::Dread(_) | Type::Items(_) => true,
            Type::Tuple(items) => items.iter().any(Type::may_hold_borrow),
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) | Type::Chan(item) => {
                item.may_hold_borrow()
            }
            Type::Dict(ok, err) | Type::Result(ok, err) => {
                ok.may_hold_borrow() || err.may_hold_borrow()
            }
            Type::Struct(def) => {
                def.holds.get()
                    || !def.sources.is_empty()
                    || def.generic.given().any(Type::may_hold_borrow)
            }
            Type::Variant(def) => {
                def.holds.get()
                    || !def.sources.is_empty()
                    || def.generic.given().any(Type::may_hold_borrow)
            }
            _ => false,
        }
    }

    /// Whether a value of this type is, or holds, a `Ref<mut T>`: a pointer
    /// into a place, which must not outlive it.
    pub fn holds_mut_borrow(&self) -> bool {
        match self {
            Type::Ref { mutable, .. } => *mutable,
            Type::Array(item, _)
            | Type::Vector(item)
            | Type::Option(item)
            | Type::Chan(item)
            | Type::Items(item)
            | Type::Dread(item) => item.holds_mut_borrow(),
            Type::Dict(ok, err) | Type::Result(ok, err) => {
                ok.holds_mut_borrow() || err.holds_mut_borrow()
            }
            Type::Tuple(items) => items.iter().any(Type::holds_mut_borrow),
            // `Box<Ref<mut T>>` holds one as surely as a vector of them
            Type::Struct(def) => def.generic.given().any(Type::holds_mut_borrow),
            Type::Variant(def) => def.generic.given().any(Type::holds_mut_borrow),
            _ => false,
        }
    }

    /// Whether a value of this type holds a borrow somewhere inside.
    pub fn holds_borrow(&self) -> bool {
        match self {
            Type::Ref { .. } => true,
            Type::Function(function) => function.borrows_under().is_some(),
            Type::Struct(def) => {
                !def.sources.is_empty() || def.generic.given().any(Type::holds_borrow)
            }
            Type::Variant(def) => {
                !def.sources.is_empty() || def.generic.given().any(Type::holds_borrow)
            }
            Type::Tuple(items) => items.iter().any(Type::holds_borrow),
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => item.holds_borrow(),
            Type::Dict(ok, err) | Type::Result(ok, err) => ok.holds_borrow() || err.holds_borrow(),
            _ => false,
        }
    }

    /// Whether the type has a borrow with no source name, as the items of
    /// `Vector<Ref<str>>`: one that may point into any argument.
    pub fn has_unnamed_borrow(&self) -> bool {
        match self {
            Type::Ref { source: None, .. } => true,
            Type::Ref { inner, .. } => inner.has_unnamed_borrow(),
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
                item.has_unnamed_borrow()
            }
            Type::Dict(ok, err) | Type::Result(ok, err) => {
                ok.has_unnamed_borrow() || err.has_unnamed_borrow()
            }
            Type::Tuple(items) => items.iter().any(Type::has_unnamed_borrow),
            _ => false,
        }
    }

    /// The source names a type mentions, as in `Ref<^a str>` or `Token<^src>`.
    pub fn sources(&self) -> Vec<String> {
        match self {
            Type::Ref { source, inner, .. } => {
                let mut names: Vec<String> = source.iter().cloned().collect();
                names.extend(inner.sources());
                names
            }
            // its own names, and those of the types a generic one was
            // given: a `Wrapper<Ref<^a str>>` holds a borrow under `^a`
            Type::Struct(def) => given_sources(&def.sources, &def.generic),
            Type::Variant(def) => given_sources(&def.sources, &def.generic),
            Type::Function(function) => function.borrows_under().into_iter().cloned().collect(),
            Type::Tuple(items) => items.iter().flat_map(Type::sources).collect(),
            Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => item.sources(),
            Type::Dict(ok, err) | Type::Result(ok, err) => {
                let mut names = ok.sources();
                names.extend(err.sources());
                names
            }
            _ => Vec::new(),
        }
    }

    /// The type with each source name in `from` written as the name at its
    /// place in `to`: a struct's own names as those written where it is used.
    pub fn with_sources(&self, from: &[String], to: &[String]) -> Type {
        let renamed = |name: &String| {
            let at = from.iter().position(|own| own == name);
            at.and_then(|at| to.get(at)).unwrap_or(name).clone()
        };
        let go = |inner: &Type| Box::new(inner.with_sources(from, to));
        match self {
            Type::Ref {
                mutable,
                source,
                inner,
            } => Type::Ref {
                mutable: *mutable,
                source: source.as_ref().map(renamed),
                inner: go(inner),
            },
            Type::Struct(def) if !def.sources.is_empty() => Type::Struct(Rc::new(StructDef {
                name: def.name.clone(),
                kind: def.kind,
                id: def.id,
                fields: def.fields.clone(),
                copy: def.copy,
                equal: def.equal,
                hash: def.hash,
                comp: def.comp,
                sources: def.sources.iter().map(renamed).collect(),
                generic: def.generic.clone(),
                holds: Cell::new(def.holds.get()),
            })),
            Type::Variant(def) if !def.sources.is_empty() => {
                let sources = def.sources.iter().map(renamed).collect();
                Type::Variant(Rc::new(def.named(sources)))
            }
            Type::Function(function) if function.borrows_under().is_some() => {
                Type::Function(Rc::new(FnType {
                    params: function.params.clone(),
                    ret: function.ret.clone(),
                    changes: function.changes,
                    source: function.source.as_ref().map(renamed),
                    owns: function.owns,
                    once: function.once,
                }))
            }
            Type::Tuple(items) => Type::Tuple(
                items
                    .iter()
                    .map(|item| item.with_sources(from, to))
                    .collect(),
            ),
            Type::Array(item, len) => Type::Array(go(item), *len),
            Type::Vector(item) => Type::Vector(go(item)),
            Type::Option(item) => Type::Option(go(item)),
            Type::Result(ok, err) => Type::Result(go(ok), go(err)),
            Type::Dict(key, value) => Type::Dict(go(key), go(value)),
            other => other.clone(),
        }
    }

    /// The type with `name` as the source name of each read-only borrow that
    /// has none, as the lifetime in Rust's `T = &'a str` is one lifetime.
    pub fn borrows_named(&self, name: &str) -> Type {
        let part = |item: &Type| Box::new(item.borrows_named(name));
        match self {
            Type::Ref {
                mutable: false,
                source: None,
                inner,
            } => Type::Ref {
                mutable: false,
                source: Some(name.to_string()),
                inner: inner.clone(),
            },
            Type::Option(item) => Type::Option(part(item)),
            Type::Vector(item) => Type::Vector(part(item)),
            Type::Tuple(items) => {
                Type::Tuple(items.iter().map(|item| item.borrows_named(name)).collect())
            }
            Type::Array(item, length) => Type::Array(part(item), *length),
            Type::Result(ok, err) => Type::Result(part(ok), part(err)),
            Type::Dict(key, value) => Type::Dict(part(key), part(value)),
            other => other.clone(),
        }
    }

    /// The type with a borrow's source name dropped: `^a` names a parameter
    /// inside one contract, so a value returned from it is plain `Ref<T>`.
    pub fn outside_contract(&self) -> Type {
        match self {
            Type::Ref { mutable, inner, .. } => Type::Ref {
                mutable: *mutable,
                source: None,
                inner: inner.clone(),
            },
            other => other.clone(),
        }
    }

    /// The type a borrow reads as: `Ref<T>` reads as `T`.
    pub fn read(&self) -> &Type {
        match self {
            Type::Ref { inner, .. } => inner.read(),
            other => other,
        }
    }

    /// The number type a name stands for: `u8`, `usize`, `f32`.
    pub fn number_named(name: &str) -> Option<Type> {
        NUMBERS
            .iter()
            .find(|(written, _)| *written == name)
            .map(|(_, ty)| ty.clone())
    }

    /// The name of a number type, as Rust writes it.
    pub fn number_name(&self) -> Option<&'static str> {
        NUMBERS
            .iter()
            .find(|(_, ty)| ty == self)
            .map(|(name, _)| *name)
    }

    pub fn is_number(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    pub fn is_integer(&self) -> bool {
        self.is_signed() || self.is_unsigned()
    }

    pub fn is_signed(&self) -> bool {
        matches!(
            self,
            Type::I8 | Type::I16 | Type::I32 | Type::I64 | Type::I128 | Type::Isize
        )
    }

    pub fn is_unsigned(&self) -> bool {
        matches!(
            self,
            Type::U8 | Type::U16 | Type::U32 | Type::U64 | Type::U128 | Type::Usize
        )
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Type::F32 | Type::F64)
    }

    /// The smallest and largest whole number an integer type holds.
    /// Pointer-sized types take the host's width, as Aba builds for the host.
    pub fn integer_range(&self) -> Option<(i128, u128)> {
        Some(match self {
            Type::I8 => (i8::MIN.into(), i8::MAX as u128),
            Type::I16 => (i16::MIN.into(), i16::MAX as u128),
            Type::I32 => (i32::MIN.into(), i32::MAX as u128),
            Type::I64 => (i64::MIN.into(), i64::MAX as u128),
            Type::I128 => (i128::MIN, i128::MAX as u128),
            Type::Isize => (isize::MIN as i128, isize::MAX as u128),
            Type::U8 => (0, u8::MAX.into()),
            Type::U16 => (0, u16::MAX.into()),
            Type::U32 => (0, u32::MAX.into()),
            Type::U64 => (0, u64::MAX.into()),
            Type::U128 => (0, u128::MAX),
            Type::Usize => (0, usize::MAX as u128),
            _ => return None,
        })
    }

    /// The `Copy` trait: binding or passing copies instead of moving.
    pub fn is_copy(&self) -> bool {
        match self {
            number if number.is_number() => true,
            Type::Char | Type::Bool | Type::Nil => true,
            Type::Never | Type::Ptr => true,
            Type::Array(item, _) => item.is_copy(),
            Type::Tuple(items) => items.iter().all(Type::is_copy),
            Type::Struct(def) => def.copy,
            Type::Param(param) => param.has("Copy"),
            Type::Enum(_) => true,
            Type::Variant(def) => def.copy,
            Type::Ref { mutable, .. } => !mutable,
            _ => false,
        }
    }

    /// The built-in `Comp`: `< > <= >=` with no impl.
    pub fn is_comp(&self) -> bool {
        // Text compares by its bytes, as Rust's `String` does; a struct or variant
        // that derives Comp, field by field.
        match self {
            number if number.is_number() => true,
            Type::Char | Type::Str | Type::String | Type::Enum(_) => true,
            Type::Struct(def) => def.comp,
            Type::Variant(def) => def.comp,
            _ => false,
        }
    }

    /// The parameter, when this is `Self` in a trait's contract.
    pub fn is_self(&self) -> bool {
        matches!(self, Type::Param(p) if p.name == SELF)
    }

    /// Whether a type parameter appears anywhere inside.
    pub fn has_params(&self) -> bool {
        self.any_param(&|_| true)
    }

    /// Whether a type parameter that `wanted` accepts appears anywhere inside.
    pub fn any_param(&self, wanted: &dyn Fn(&TypeParam) -> bool) -> bool {
        let any = |types: &[Type]| types.iter().any(|t| t.any_param(wanted));
        match self {
            Type::Param(param) => wanted(param),
            Type::Tuple(items) => any(items),
            Type::Array(item, _)
            | Type::Vector(item)
            | Type::Option(item)
            | Type::Items(item)
            | Type::Chan(item)
            | Type::Dread(item) => item.any_param(wanted),
            Type::Dict(ok, err) | Type::Result(ok, err) => {
                ok.any_param(wanted) || err.any_param(wanted)
            }
            Type::Ref { inner, .. } => inner.any_param(wanted),
            Type::Function(f) => {
                f.params.iter().any(|p| p.ty.any_param(wanted)) || f.ret.any_param(wanted)
            }
            Type::Struct(def) => def.generic.of.iter().any(|(_, given)| any(given)),
            Type::Variant(def) => def.generic.of.iter().any(|(_, given)| any(given)),
            _ => false,
        }
    }

    /// The type of the items `each` and `get` see.
    pub fn item(&self) -> Option<&Type> {
        match self {
            Type::Array(item, _) | Type::Vector(item) => Some(item),
            _ => None,
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Mode::Read => Ok(()),
            Mode::Mut => write!(f, "mut "),
            Mode::Own => write!(f, "own "),
        }
    }
}

impl fmt::Display for FnType {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|p| match &p.source {
                Some(source) => format!("^{source} {}{}", p.mode, p.ty),
                None => format!("{}{}", p.mode, p.ty),
            })
            .collect();
        // a source name the checker gave, for a fn taken for good with
        // none written, is not written back
        if let Some(source) = self.source.as_ref().filter(|s| !s.starts_with(UNWRITTEN)) {
            write!(f, "^{source} ")?;
        }
        write!(f, "[{}] {}", params.join(" "), self.ret)
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Type::I8
            | Type::I16
            | Type::I32
            | Type::I64
            | Type::I128
            | Type::Isize
            | Type::U8
            | Type::U16
            | Type::U32
            | Type::U64
            | Type::U128
            | Type::Usize
            | Type::F32
            | Type::F64 => write!(f, "{}", self.number_name().unwrap_or("number")),
            Type::Char => write!(f, "char"),
            Type::Bool => write!(f, "bool"),
            Type::Nil => write!(f, "nil"),
            Type::Str => write!(f, "str"),
            Type::String => write!(f, "String"),
            Type::Bytes => write!(f, "Bytes"),
            Type::Ptr => write!(f, "Ptr"),
            Type::Never => write!(f, "never"),
            Type::Array(item, len) => write!(f, "Array<{item} {len}>"),
            Type::Tuple(items) => {
                let items = items.iter().map(ToString::to_string).collect::<Vec<_>>();
                write!(f, "Tuple<{}>", items.join(" "))
            }
            Type::Vector(item) => write!(f, "Vector<{item}>"),
            Type::Dict(key, value) => write!(f, "Dict<{key} {value}>"),
            Type::Option(item) => write!(f, "Option<{item}>"),
            Type::Dread(result) => write!(f, "Dread<{result}>"),
            Type::Chan(item) => write!(f, "Chan<{item}>"),
            Type::Items(item) => write!(f, "Items<{item}>"),
            Type::Result(ok, err) => write!(f, "Result<{ok} {err}>"),
            Type::Struct(def) if def.is_field_requirement() => {
                write!(f, "(struct [")?;
                for (index, (field, ty)) in def.fields.iter().zip(def.generic.given()).enumerate() {
                    if index != 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{field}:{ty}")?;
                }
                write!(f, "])")
            }
            Type::Struct(def) if def.is_anonymous() => {
                write!(f, "{{")?;
                for (index, (field, ty)) in def.fields.iter().zip(def.generic.given()).enumerate() {
                    if index != 0 {
                        write!(f, " ")?;
                    }
                    write!(f, ":{field} {ty}")?;
                }
                write!(f, "}}")
            }
            Type::Struct(def) if def.sources.is_empty() => write!(f, "{}", def.name),
            Type::Struct(def) => {
                let sources: Vec<String> = def.sources.iter().map(|s| format!("^{s}")).collect();
                write!(f, "{}<{}>", def.name, sources.join(" "))
            }
            Type::Enum(def) => write!(f, "{}", def.name),
            Type::Handle(def) => write!(f, "{}", def.name),
            Type::Variant(def) if def.sources.is_empty() => write!(f, "{}", def.name),
            Type::Variant(def) => {
                let sources: Vec<String> = def.sources.iter().map(|s| format!("^{s}")).collect();
                write!(f, "{}<{}>", def.name, sources.join(" "))
            }
            Type::Param(param) => write!(f, "{}", param.name),
            Type::Function(function) => {
                let own = if function.owns { " own" } else { "" };
                let changes = if function.changes { " mut" } else { "" };
                write!(f, "(fn{own}{changes} {function})")
            }
            Type::Ref {
                mutable,
                source,
                inner,
            } => {
                write!(f, "Ref<")?;
                if let Some(source) = source {
                    write!(f, "^{source} ")?;
                }
                if *mutable {
                    write!(f, "mut ")?;
                }
                write!(f, "{inner}>")
            }
        }
    }
}
