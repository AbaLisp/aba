//! Error codes. Each kind of error has one, so `(explain CODE)` can give the
//! long explanation while the error itself stays short.

/// One kind of error, shown as `error[E0001]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    WrongArgumentType,
    UnknownName,
    WrongArgumentCount,
    UnknownType,
    NotInV0,
    MissingContract,
    ContractMismatch,
    PredicateNotBool,
    MutWithoutBang,
    MutArgumentNotVar,
    SetNotVar,
    AlreadyDefined,
    TypeMismatch,
    UntypedParameter,
    UnknownItemType,
    UnexpectedClose,
    Unclosed,
    BadForm,
    BadLiteral,
    UnknownCode,
    UseAfterMove,
    MatchNotExhaustive,
    ReturnAtEnd,
    MissingTrait,
    CopyNotAllowed,
    OutsideLoop,
    UnknownField,
    LiteralOutOfRange,
    BorrowConflict,
    BadBorrow,
    TooDeep,
    AmbiguousName,
    VarInFunction,
}

/// E0013 is retired. Keep the numbers of the later diagnostics stable.
const RETIRED_ID: usize = 13;

/// Every code, in the order of its number.
const ALL: [Code; 33] = [
    Code::WrongArgumentType,
    Code::UnknownName,
    Code::WrongArgumentCount,
    Code::UnknownType,
    Code::NotInV0,
    Code::MissingContract,
    Code::ContractMismatch,
    Code::PredicateNotBool,
    Code::MutWithoutBang,
    Code::MutArgumentNotVar,
    Code::SetNotVar,
    Code::AlreadyDefined,
    Code::TypeMismatch,
    Code::UntypedParameter,
    Code::UnknownItemType,
    Code::UnexpectedClose,
    Code::Unclosed,
    Code::BadForm,
    Code::BadLiteral,
    Code::UnknownCode,
    Code::UseAfterMove,
    Code::MatchNotExhaustive,
    Code::ReturnAtEnd,
    Code::MissingTrait,
    Code::CopyNotAllowed,
    Code::OutsideLoop,
    Code::UnknownField,
    Code::LiteralOutOfRange,
    Code::BorrowConflict,
    Code::BadBorrow,
    Code::TooDeep,
    Code::AmbiguousName,
    Code::VarInFunction,
];

impl Code {
    pub fn all() -> &'static [Code] {
        &ALL
    }

    /// The code as shown: `E` and four digits, e.g. `E0001`.
    pub fn id(self) -> String {
        let index = ALL.iter().position(|code| *code == self).unwrap_or(0);
        let number = index + 1;
        format!("E{:04}", number + usize::from(number >= RETIRED_ID))
    }

    /// The code for `E0001`, or `None` when no code has that id.
    pub fn parse(id: &str) -> Option<Code> {
        let number: usize = id.strip_prefix('E')?.parse().ok()?;
        if number == RETIRED_ID {
            return None;
        }
        ALL.get(number.checked_sub(1 + usize::from(number > RETIRED_ID))?)
            .copied()
    }

    /// The long explanation `(explain CODE)` prints: what the error means, a
    /// wrong example and the fixed one.
    pub fn explanation(self) -> &'static str {
        match self {
            Code::WrongArgumentType => {
                "An argument has a different type from the one its function takes.

Wrong:
    (contract double [i64] i64 \"Double a number.\")
    (def double (fn [n] (* n 2)))
    (double \"two\")

Fixed:
    (contract double [i64] i64 \"Double a number.\")
    (def double (fn [n] (* n 2)))
    (double 2)"
            }
            Code::UnknownName => {
                "A name is used before anything defines it, or it belongs to a module
that does not export it, or that was never imported.

Wrong:
    (+ count 1)

Fixed:
    (def count 0)
    (+ count 1)"
            }
            Code::WrongArgumentCount => {
                "A function is called with more or fewer arguments than its contract
lists.

Wrong:
    (len [1] [2])

Fixed:
    (len [1])"
            }
            Code::UnknownType => {
                "Aba could not resolve a type name. Check its spelling, or check that
its declaration is in scope. Use (doc NAME) for a built-in type.

Wrong:
    (def n:int 1)

Fixed:
    (def n:i32 1)"
            }
            Code::NotInV0 => {
                "Aba recognizes this form but has no implementation for it.
Use (doc NAME) to look up a supported form.

Wrong:
    (quote 42)

Fixed:
    42"
            }
            Code::MissingContract => {
                "A top-level name holding a function needs a contract, which gives
its types and its docs.

Wrong:
    (def double (fn [n] (* n 2)))

Fixed:
    (contract double [i64] i64 \"Double a number.\")
    (def double (fn [n] (* n 2)))"
            }
            Code::ContractMismatch => {
                "A definition does not match its contract: a different number of
parameters, or a value where the contract says function. A crate's Rust
function bound with extern is the definition of its contract, so the
contract must name the types the Rust function takes and gives.

Wrong:
    (contract double [i64] i64 \"Double a number.\")
    (def double (fn [a b] (* a 2)))

Fixed:
    (contract double [i64] i64 \"Double a number.\")
    (def double (fn [n] (* n 2)))

Wrong, as strsim::levenshtein gives usize:
    (depends-on distance {:crate \"strsim\" :version \"0.11\"})
    @(extern \"Rust\" distance \"levenshtein\")
    (contract edits [str str] u64 \"One-letter edits.\")

Fixed:
    (depends-on distance {:crate \"strsim\" :version \"0.11\"})
    @(extern \"Rust\" distance \"levenshtein\")
    (contract edits [str str] usize \"One-letter edits.\")"
            }
            Code::PredicateNotBool => {
                "A name ending in ? is a question, so its contract must return bool.

Wrong:
    (contract empty? [Vector<i64>] i64 \"Is it empty?\")

Fixed:
    (contract empty? [Vector<i64>] bool \"Is it empty?\")"
            }
            Code::MutWithoutBang => {
                "Only a function whose name ends in ! may change an argument, so a
mut parameter needs the !. So does a Ref<mut> parameter, and a Ref<mut>
given back.

Wrong:
    (contract grow [mut Vector<i64>] nil \"Add an item.\")

Fixed:
    (contract grow! [mut Vector<i64>] nil \"Add an item.\")"
            }
            Code::MutArgumentNotVar => {
                "A mut parameter changes its argument, so the argument must be a
name made with var.

Wrong:
    (def items ![1])
    (push! items 2)

Fixed:
    (var items ![1])
    (push! items 2)"
            }
            Code::SetNotVar => {
                "set! changes a name, so the name must be made with var. A def
never changes.

Wrong:
    (def count 0)
    (set! count 1)

Fixed:
    (var count 0)
    (set! count 1)"
            }
            Code::AlreadyDefined => {
                "A name can be defined only once in the same scope.

Wrong:
    (def a 1)
    (def a 2)

Fixed:
    (def a 1)
    (def b 2)"
            }
            Code::TypeMismatch => {
                "A value has a different type from the one this place needs: an if
condition must be bool, both branches must match, and a body must
return what its contract says.

Wrong:
    (if 1 \"yes\" \"no\")

Fixed:
    (if (== 1 1) \"yes\" \"no\")"
            }
            Code::UntypedParameter => {
                "A fn with no contract must give each parameter a type.

Wrong:
    ((fn [x] (* x x)) 3)

Fixed:
    ((fn [x:i32] (* x x)) 3)"
            }
            Code::UnknownItemType => {
                "An empty vector gives no hint of what it will hold, so say it.

Wrong:
    (var items ![])

Fixed:
    (var items:Vector<i32> ![])"
            }
            Code::UnexpectedClose => {
                "A closing bracket has no matching opening bracket of its shape.

Wrong:
    (+ 1 2))

Fixed:
    (+ 1 2)"
            }
            Code::Unclosed => {
                "A bracket or a string is opened but never closed.

Wrong:
    (+ 1 2

Fixed:
    (+ 1 2)"
            }
            Code::BadForm => {
                "A form is missing a part, or has one in the wrong place.

Wrong:
    (def)

Fixed:
    (def name \"Ada\")"
            }
            Code::BadLiteral => {
                "A number exceeds the supported literal range, or a string has an
escape Aba does not know. Escapes are \\n, \\t, \\\" and \\\\.

Wrong:
    (def big:u128 340282366920938463463374607431768211456)

Fixed:
    (def big:u128 340282366920938463463374607431768211455)"
            }
            Code::UnknownCode => {
                "explain takes an error code that exists, like E0001.

Wrong:
    (explain E9999)

Fixed:
    (explain E0001)"
            }
            Code::UseAfterMove => {
                "A value that is not Copy moves when it is given away: bound to a new
name, or passed to an own parameter. After that the old name is empty.

Wrong:
    (var items ![1 2])
    (def kept items)
    (len items)

Fixed:
    (var items ![1 2])
    (def kept items)
    (len kept)

A value that is only lent, as a read or mut parameter is, cannot be given
away at all: its owner still has it. Take it with own, or ask for a copy.

Wrong:
    (contract keep [Vector<i64>] Vector<i64> \"Gives it back.\")
    (def keep (fn [v] v))

Fixed:
    (contract keep [Vector<i64>] Vector<i64> \"Gives back a copy.\")
    (def keep (fn [v] (clone v)))"
            }
            Code::MatchNotExhaustive => {
                "A match must say what happens for every case, so nothing slips
through. Add the missing case, or _ for everything else.

Wrong:
    (match (get [1 2] 0)
      (Some x) x)

Fixed:
    (match (get [1 2] 0)
      (Some x) x
      None     0)"
            }
            Code::ReturnAtEnd => {
                "A function gives the value of its last form, so return is only for
leaving early. As the last form it says nothing.

Wrong:
    (contract double [i32] i32)
    (def double (fn [n] (return (* n 2))))

Fixed:
    (contract double [i32] i32)
    (def double (fn [n] (* n 2)))"
            }
            Code::MissingTrait => {
                "An operator works only on types that implement its trait. For example,
== requires Equal and < requires Comp.

Wrong:
    (< [1] [2])

Fixed:
    (< (len [1]) (len [1 2]))"
            }
            Code::CopyNotAllowed => {
                "@(derive Copy) makes a struct copy like a number, so every field
must be Copy too. A Vector field moves, so the struct cannot copy.

Wrong:
    @(derive Copy)
    (contract Bag (struct [items:Vector<i64>]) \"A bag.\")

Fixed:
    (contract Bag (struct [items:Vector<i64>]) \"A bag.\")"
            }
            Code::OutsideLoop => {
                "break and continue steer a loop, so they only go inside one.

Wrong:
    (break)

Fixed:
    (loop (break))"
            }
            Code::UnknownField => {
                "A struct has only the fields its contract lists.

Wrong:
    (contract Point (struct [x:i32]))
    (def point (Point :x 1))
    (get point :z)

Fixed:
    (contract Point (struct [x:i32]))
    (def point (Point :x 1))
    (get point :x)"
            }
            Code::LiteralOutOfRange => {
                "A number is written where its type cannot hold it, such as a
negative number where a u64 goes.

Wrong:
    (def count:u64 -1)

Fixed:
    (def count:u64 1)"
            }
            Code::BorrowConflict => {
                "A value cannot change, move, end or be changed through another name
while something borrows it: the borrow would point at something
different, or at nothing. Finish with the borrow first; a borrow ends at
its last use. A borrow kept longer than its contract says is this too.

Wrong:
    (var items ![\"one\"])
    (def first (at items 0))
    (push! items \"two\")
    (len first)

Fixed:
    (var items ![\"one\"])
    (def first (at items 0))
    (len first)
    (push! items \"two\")"
            }
            Code::BadBorrow => {
                "When more than one parameter can lend a returned borrow, the
contract must name its source.

Wrong:
    (contract first [Vector<str> Vector<str>] Ref<str>)

Fixed:
    (contract first [^left Vector<str> Vector<str>] Ref<^left str>)
    (def first (fn [left right] (at left 0)))"
            }
            Code::TooDeep => {
                "Aba limits how deeply forms and types can nest and how large macro
expansions can grow. Check that each recursive expansion terminates.

Wrong:
    (defmacro m [x] `(m [,x ,x]))
    (m 1)

Fixed:
    (defmacro twice [x] `(do ,x ,x))
    (twice (+ 1 2))"
            }
            Code::AmbiguousName => {
                "Two modules brought in with use both export the name, so it could
mean either. Aba picks neither: import them with a prefix and say which.

Wrong:
    Calling join without a qualifier when two loaded modules supply it.

Fixed:
    Load the modules with import and qualify join with the intended
    module name or alias."
            }
            Code::VarInFunction => {
                "A function cannot name a top-level def or var. Each belongs to the
top-level code, as a `let` in Rust's main does, and a Rust fn cannot name
one either. Pass it in, or, for a def every function reads, make it with
@static: it then lasts as long as the program, as a Rust `static` does,
and is never given away. @[static lazy] makes it the first time it is
read.

Wrong:
    (var count 0)
    (contract bump! [] nil \"Counts one more.\")
    (def bump! (fn [] (set! count (+ count 1)) nil))
    (bump!)

Fixed:
    (var count 0)
    (contract bump! [mut i32] nil \"Counts one more.\")
    (def bump! (fn [n] (set! n (+ n 1)) nil))
    (bump! count)

Also fixed, for a value that does not change:
    @static
    (def rate:i64 3)
    (contract tax [i64] i64 \"Three times n.\")
    (def tax (fn [n] (* n rate)))"
            }
        }
    }
}
