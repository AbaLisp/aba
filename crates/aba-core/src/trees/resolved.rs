//! The resolved tree: what a checked form becomes, and what a back end
//! takes. Every name is already a slot number, every built-in a variant and
//! every struct field an index, so running it never looks up a spelling.

use std::rc::Rc;
use std::sync::Arc;

use crate::errors::span::Span;
use crate::types::{CStruct, EnumDef, StructDef, Type, VariantDef};

/// A local slot in the running function's frame, or a global slot.
pub type Slot = u32;

/// Where a value lives, for the operations that change it in place.
#[derive(Debug, Clone, Copy)]
pub enum Place {
    Local(Slot),
    Global(Slot),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    WrappingAdd,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    ShiftLeft,
    ShiftRight,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Not,
    Len,
    Get,
    MakeDict,
    Panic,
    CBitFieldRange,
    GenLock,
    /// A number, an enum's number or a char's code point as the number
    /// type its `Result` holds: `(u8 300)`, `(i64 Direction/West)`.
    ToNumber,
    /// The char with a code point, as a `Result`: `(char 97)`.
    ToChar,
    ToStr,
    /// `(Bytes x)`: n zero bytes, or the UTF-8 of a text.
    ToBytes,
    /// A dread, from a function that takes nothing.
    Dread,
    Resume,
    DreadDone,
    /// Start an abaism: a dread the scheduler runs.
    Weave,
    Chan,
    Send,
    Take,
    /// `next!` on a channel: `Some` of a value taken, waiting for one, or
    /// `None` once the channel is closed and empty.
    TakeNext,
    Iter,
    Errno,
    Null,
    Close,
    Clone,
    /// The built-in `compare` on two values of a built-in `Comp` type. A
    /// third argument holds an `Order` value, so the result can be made.
    Compare,
}

/// How to compare or print a value whose type has a user's impl somewhere
/// inside it. Types with none take the built-in way, `Plain`.
#[derive(Debug, Clone, PartialEq)]
pub enum Hook {
    Plain,
    /// Call the impl function in this global slot.
    Call(Slot),
    /// Call the impl function in this global slot if one is there, else the
    /// inner hook: a `show` or `repr` impl may be written after its use.
    Late(Slot, Box<Hook>),
    /// Call the impl function in this global slot, then go on into the
    /// value with the inner hook: `drop!`, then what the value holds.
    Then(Slot, Box<Hook>),
    /// Each item of an `Array` or `Vector`, or the inside of a `Some`.
    Items(Box<Hook>),
    Result(Box<Hook>, Box<Hook>),
    /// Each key and each value of a dictionary.
    Dict(Box<Hook>, Box<Hook>),
    Fields(Vec<Hook>),
    /// Each value of each variant case.
    Cases(Vec<Vec<Hook>>),
    /// A type that holds itself, met again inside its own hook: the hook
    /// of the struct or variant this many levels out, 1 being the nearest.
    Outer(usize),
    /// A fn that owns what must be dropped, a `(fn own ..)`: each value
    /// it took is dropped with the hook the fn was made with.
    Owned,
}

impl Hook {
    /// Whether a struct's or variant's hook, made of these, is more than the
    /// built-in way: a user's impl or a way out to an outer type is inside.
    pub fn any_needed<'h>(inside: impl IntoIterator<Item = &'h Hook>) -> bool {
        inside.into_iter().any(|hook| hook.needed(1))
    }

    /// Whether every way out in this hook ends inside it: it then means
    /// the same wherever it is used, so it can be kept and used again.
    pub fn closed(&self) -> bool {
        !self.leaves(0)
    }

    /// Whether a way out in this hook, `levels` structs or variants inside
    /// the one asked about, goes past that one.
    fn leaves(&self, levels: usize) -> bool {
        match self {
            Hook::Plain | Hook::Call(_) | Hook::Owned => false,
            Hook::Outer(out) => *out > levels,
            Hook::Then(_, inner) | Hook::Items(inner) | Hook::Late(_, inner) => {
                inner.leaves(levels)
            }
            Hook::Dict(ok, err) | Hook::Result(ok, err) => ok.leaves(levels) || err.leaves(levels),
            Hook::Fields(hooks) => hooks.iter().any(|h| h.leaves(levels + 1)),
            Hook::Cases(cases) => cases.iter().flatten().any(|h| h.leaves(levels + 1)),
        }
    }

    fn needed(&self, levels: usize) -> bool {
        match self {
            Hook::Plain => false,
            Hook::Call(_) | Hook::Then(..) | Hook::Late(..) | Hook::Owned => true,
            Hook::Outer(out) => *out > levels,
            Hook::Items(item) => item.needed(levels),
            Hook::Dict(ok, err) | Hook::Result(ok, err) => ok.needed(levels) || err.needed(levels),
            Hook::Fields(hooks) => hooks.iter().any(|h| h.needed(levels + 1)),
            Hook::Cases(cases) => cases.iter().flatten().any(|h| h.needed(levels + 1)),
        }
    }
}

/// The built-ins that change a value where it lives.
#[derive(Debug, Clone, Copy)]
pub enum PlaceOp {
    Push,
    Pop,
    /// `next!` on `Items`: the next item, moving on past it.
    Next,
    PutIndex,
    PutField(u32),
    PutDict,
    RemoveDict,
}

#[derive(Debug, Clone, Copy)]
pub enum Wrap {
    Some,
    Ok,
    Err,
}

#[derive(Debug, Clone)]
pub enum Pat {
    Wild,
    Literal(Const),
    None,
    /// `(Some x)`, `(Ok x)`, `(Err x)`: the slot the inside goes in, if named.
    Wrapped(Wrap, Option<Slot>),
    /// An enum or variant case, and the slots its values go in.
    Case(u32, Vec<Option<Slot>>),
}

/// One `select` case's operation: a take, into a slot when it is named, or
/// a send of a value.
#[derive(Debug, Clone)]
pub struct SelectNode {
    pub chan: Node,
    pub value: Option<Node>,
    pub slot: Option<Slot>,
}

/// A name at one place in the code: as it is written there, and as it is
/// kept, which for a top-level name has its module's path in front.
#[derive(Debug, Clone)]
pub struct Named {
    pub written: Rc<str>,
    pub held: Rc<str>,
    pub span: Span,
}

/// One name a function or a top-level form binds.
#[derive(Debug, Clone)]
pub struct Bound {
    pub slot: Slot,
    pub ty: Type,
    pub name: Rc<str>,
    /// Whether the code may change it: a name made with var, or a
    /// parameter taken with mut or own.
    pub mutable: bool,
}

/// A top-level form's own node, as the checker hands it to whatever comes
/// next: a pass over the tree, or a back end.
#[derive(Debug, Clone, Copy)]
pub struct Root<'a> {
    pub node: &'a Node,
    pub locals: &'a [Bound],
    /// For a definition: the name it defines, as it is kept, and where
    /// that name is written.
    pub defines: Option<(&'a str, Span)>,
}

/// An argument to a call: a value, or for a `mut` parameter, the place it
/// is lent from and the name written there.
#[derive(Debug, Clone)]
pub enum Arg {
    Value(Node),
    Lend(Place, Named),
}

/// One step from a value into part of it, for a changeable borrow.
#[derive(Debug, Clone)]
pub enum RefStep {
    Field(u32),
    Index(Node),
    /// Value `nth` of case `case` of an `of`, which the value is known to be:
    /// a variant's case, or `Some` and `Ok` as case 0 and `Err` as case 1.
    Payload {
        of: Type,
        case: u32,
        nth: u32,
    },
}

#[derive(Debug)]
pub struct FnNode {
    pub name: Option<Rc<str>>,
    /// Every local slot the body uses, parameters first.
    pub slots: u32,
    /// How many parameters it takes: the first of its `locals`.
    pub params: u32,
    /// For each parameter, whether the function took it with `own`.
    pub owns: Vec<bool>,
    /// For each parameter, whether the function was lent it with `mut`.
    pub changes: Vec<bool>,
    /// For each parameter, the source name its contract gives it: `a` for
    /// `^a str`.
    pub sources: Vec<Option<String>>,
    /// Each name the function binds, parameters first, in the order made. A
    /// block's slots are not used again once it ends, so each has its own.
    pub locals: Vec<Bound>,
    pub ret: Type,
    /// What an `own` fn owns and changes: each captured value's index and the
    /// slot it moves into as a call starts, and back out of as it ends.
    pub state: Vec<(u32, Slot)>,
    /// The type of each name it captured, in the order of their indexes.
    pub captured: Vec<Type>,
    /// For an `own` fn: each captured value with a `drop!`, by its index, and
    /// how it is dropped when the fn is.
    pub drops: Vec<(u32, Hook)>,
    pub body: Node,
}

/// A value written out in the source, or one the checker knows in full.
/// A back end makes its own kind of value from it.
#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    Int(i128),
    UInt(u128),
    Float(f64),
    Char(char),
    Bool(bool),
    Nil,
    Str(Rc<String>),
    None,
    /// An enum case: its type and which case it is.
    Enum(Rc<EnumDef>, u32),
    /// A variant case that carries no values.
    Variant(Rc<VariantDef>, u32),
}

/// The locals a scope drops when it ends, last made first: each slot, and
/// how a value of its type is dropped.
pub type Drops = Vec<(Slot, Rc<Hook>)>;

/// One part of the resolved tree, and the type of the value it gives: `nil`
/// when run for what it does, `Never` when it does not come back.
#[derive(Debug, Clone)]
pub struct Node {
    pub kind: NodeKind,
    pub ty: Type,
}

impl NodeKind {
    /// The node of this kind whose value has type `ty`.
    pub fn of(self, ty: Type) -> Node {
        Node { kind: self, ty }
    }
}

#[derive(Debug, Clone)]
pub enum NodeKind {
    Const(Const),
    /// Reads a slot the checker made for itself, such as a loop's counter.
    Local(Slot),
    /// Reads a top-level slot the checker chose, such as an impl's function.
    Global(Slot),
    /// A name used as a value where it is written. `gives` when the value
    /// is given away, so the name cannot be used after.
    Use {
        place: Place,
        named: Named,
        gives: bool,
        /// Given away and needs dropping: taken out of its place, so it is
        /// dropped once, by its new owner.
        takes: bool,
    },
    /// Works out `body`, drops each of `drops` still holding a value, then
    /// gives the body's value: a block's end, or a `return` before it leaves.
    Scoped {
        body: Box<Node>,
        drops: Drops,
    },
    /// A value that needs dropping, thrown away: dropped at once.
    Discard(Box<Node>, Rc<Hook>),
    /// `set!` on a name whose value needs dropping: the new value is worked
    /// out, put in, and then the old one is dropped.
    Replace {
        place: Place,
        target: Named,
        value: Box<Node>,
        hook: Rc<Hook>,
    },
    /// Makes a local: `def`, `var`, and a `for` loop's counter. The span is
    /// where its name is written.
    Def(Slot, Box<Node>, Span),
    Set {
        place: Place,
        target: Named,
        value: Box<Node>,
    },
    /// Sets a slot the checker made for itself, such as a loop's counter.
    SetLocal(Slot, Box<Node>),
    SetGlobal(Slot, Box<Node>),
    If(Box<Node>, Box<Node>, Box<Node>),
    /// Runs each in order and gives the last value; `nil` when empty.
    Do(Vec<Node>),
    /// `loop`: `cond` is checked before each round. `step` would run after each
    /// round, even one ended by `continue`; unused since `for` became a macro.
    Loop {
        cond: Box<Node>,
        body: Box<Node>,
        step: Option<Box<Node>>,
    },
    Select {
        cases: Vec<(SelectNode, Node)>,
        default: Option<Box<Node>>,
        span: Span,
    },
    Break,
    Continue,
    /// Pause the dread running this; gives nil when it is resumed.
    Yield(Span),
    Return(Box<Node>),
    Call {
        callee: Box<Node>,
        args: Vec<Arg>,
        span: Span,
    },
    Builtin {
        op: Op,
        args: Vec<Node>,
        span: Span,
    },
    Change {
        op: PlaceOp,
        place: Place,
        target: Named,
        /// The type of the value at the place, read through a borrow.
        held: Type,
        args: Vec<Node>,
        span: Span,
    },
    MakeVector(Vec<Node>),
    MakeStruct(Rc<StructDef>, Vec<(usize, Node)>),
    MakeVariant(Rc<VariantDef>, u32, Vec<Node>),
    /// `==` or `!=` on a type with a user's `==` inside it.
    Equal {
        hook: Rc<Hook>,
        args: Box<[Node; 2]>,
        negate: bool,
        span: Span,
    },
    /// `(hash x)` on a built-in `Hash` type, with a user's `hash` inside it
    /// wherever there is one.
    Hash {
        hook: Rc<Hook>,
        value: Box<Node>,
        span: Span,
    },
    /// `(show x)` or `(repr x)` on a type with no impl of its own: the
    /// text `print` writes, or with `repr` the display representation.
    Text {
        hook: Rc<Hook>,
        value: Box<Node>,
        repr: bool,
        span: Span,
    },
    /// `(Bytes s)` of a C struct, in C's layout; or with `from_bytes`,
    /// `(Stat b)`: the struct `ty` from its bytes, an `Err` if the wrong size.
    CBytes {
        value: Box<Node>,
        layout: Arc<CStruct>,
        ty: Type,
        from_bytes: bool,
        span: Span,
    },
    Field(Box<Node>, u32),
    Wrap(Wrap, Box<Node>),
    Match {
        value: Box<Node>,
        arms: Vec<(Pat, Node)>,
        span: Span,
    },
    Function(Rc<FnNode>),
    /// A closure: the function, and where each name it captures is read
    /// from where it is made.
    MakeClosure(Rc<FnNode>, Vec<Node>),
    /// Inside a closure: the captured value at this index.
    Captured(u32),
    /// Reads through a changeable borrow; a read-only one is already its
    /// value.
    Deref(Box<Node>, Span),
    /// A borrow of a value made here, as Rust's `&make()`: it lasts to the end
    /// of the statement, or as long as a name a `def` gives what holds it.
    Borrow(Box<Node>, Span),
    /// Changes what a `Ref<mut T>` held at the place points into, through
    /// the name written there.
    SetRef(Place, Box<Node>, Named, Rc<Hook>),
    /// `replace!`: puts the value in the var at the place, or where the
    /// `Ref<mut>` there points when `through`, and gives the old value.
    Swap {
        place: Place,
        target: Named,
        value: Box<Node>,
        through: bool,
    },
    /// A `Ref<mut T>` into part of the parameter in local `root`.
    MakeRef {
        root: Slot,
        steps: Vec<RefStep>,
        span: Span,
    },
    /// Item `index` itself, panicking when out of range: what a returned
    /// borrow of `(get v i)` points at.
    Item(Box<Node>, Box<Node>, Span),
}
