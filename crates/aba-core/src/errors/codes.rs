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
    (double \"two\")

Fixed:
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
    (double 1 2)

Fixed:
    (double 1)"
            }
            Code::UnknownType => {
                "A type name is not one Aba knows. The base types are i64, u64, f64,
char, bool, nil and str; the others are Array, Vector, Option, Result and
the structs, enums and variants a contract defines.

Wrong:
    (def n:i32 1)

Fixed:
    (def n:i64 1)"
            }
            Code::NotInV0 => {
                "The form is part of the Aba design but not built yet, such as loop or
quote. (doc NAME) explains each form that is built.

Wrong:
    (loop (print 1))

Fixed:
    (while true (print 1))"
            }
            Code::MissingContract => {
                "A top-level name holding a function needs a contract, which gives
its types and its docs.

Wrong:
    (defn double [n] (* n 2))

Fixed:
    (contract double [i64] i64 \"Double a number.\")
    (defn double [n] (* n 2))"
            }
            Code::ContractMismatch => {
                "A definition does not match its contract: a different number of
parameters, or a value where the contract says function. A crate's Rust
function bound with extern is the definition of its contract, so the
contract must name the types the Rust function takes and gives.

Wrong:
    (contract double [i64] i64 \"Double a number.\")
    (defn double [a b] (* a 2))

Fixed:
    (defn double [n] (* n 2))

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
    (def items [1])
    (push! items 2)

Fixed:
    (var items [1])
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
    (if (= 1 1) \"yes\" \"no\")"
            }
            Code::UntypedParameter => {
                "A fn with no contract must give each parameter a type.

Wrong:
    (let [square (fn [x] (* x x))] (square 3))

Fixed:
    (let [square (fn [x:i64] (* x x))] (square 3))"
            }
            Code::UnknownItemType => {
                "An empty vector gives no hint of what it will hold, so say it.

Wrong:
    (var items [])

Fixed:
    (var items:Vector<i64> [])"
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
                "A number is too big for u64 or too small for i64, or a string has an
escape Aba does not know. Escapes are \\n, \\t, \\\" and \\\\.

Wrong:
    (def big 99999999999999999999)

Fixed:
    (def big 9223372036854775807)"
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
    (var items [1 2])
    (def kept items)
    (len items)

Fixed:
    (var items [1 2])
    (def kept items)
    (len kept)

A value that is only lent, as a read or mut parameter is, cannot be given
away at all: its owner still has it. Take it with own, or ask for a copy.

Wrong:
    (contract keep [Vector<i64>] Vector<i64> \"Gives it back.\")
    (defn keep [v] v)

Fixed:
    (contract keep [Vector<i64>] Vector<i64> \"Gives back a copy.\")
    (defn keep [v] (clone v))"
            }
            Code::MatchNotExhaustive => {
                "A match must say what happens for every case, so nothing slips
through. Add the missing case, or _ for everything else.

Wrong:
    (match (get items 0)
      (Some x) x)

Fixed:
    (match (get items 0)
      (Some x) x
      None     0)"
            }
            Code::ReturnAtEnd => {
                "A function gives the value of its last form, so return is only for
leaving early. As the last form it says nothing.

Wrong:
    (defn double [n] (return (* n 2)))

Fixed:
    (defn double [n] (* n 2))"
            }
            Code::MissingTrait => {
                "An operator works only on types that have its trait: == and != need
Equal, < > <= >= need Comp.

Wrong:
    (< \"apple\" \"pear\")

Fixed:
    (< (len \"apple\") (len \"pear\"))"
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
    (while true (break))"
            }
            Code::UnknownField => {
                "A struct has only the fields its contract lists.

Wrong:
    (get point :z)

Fixed:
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
    (var items [1 2])
    (do (def a (first items))
        (push! items 3)
        a)

Fixed:
    (var items [1 2])
    (do (def a (first items))
        (print a)
        (push! items 3))"
            }
            Code::BadBorrow => {
                "A function whose contract returns a Ref must give back part of one of
its parameters: the parameter itself, a field of it, or an item of it.
Anything else would point at nothing once the function returns.

Wrong:
    (contract five [i64] Ref<i64> \"A five.\")
    (defn five [n] 5)

Fixed:
    (contract same [i64] Ref<i64> \"The number itself, not copied.\")
    (defn same [n] n)"
            }
            Code::TooDeep => {
                "Aba stops at a size nothing written by hand reaches: forms nested more
than 10,000 deep, a type nested more than 64 deep, or a macro whose
expansion grows past 100,000 forms. Past these it would run out of stack or
memory instead of giving an error.

Wrong:
    (defmacro m [x] `(m [,x ,x]))
    (m 1)

Fixed:
    (defmacro twice [x] `(do ,x ,x))
    (twice (print 1))"
            }
            Code::AmbiguousName => {
                "Two modules brought in with use both export the name, so it could
mean either. Aba picks neither: import them with a prefix and say which.

Wrong:
    (use aba/strings)
    (use paths)
    (join \"a\" \"b\")

Fixed:
    (import aba/strings)
    (import paths)
    (strings/join [\"a\" \"b\"] \", \")
    (paths/join \"a\" \"b\")"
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
    (defn bump! [] (set! count (+ count 1)) nil)
    (bump!)

Fixed:
    (var count 0)
    (contract bump! [mut i64] nil \"Counts one more.\")
    (defn bump! [n] (set! n (+ n 1)) nil)
    (bump! count)

Also fixed, for a value that does not change:
    @static
    (def rate 3)
    (contract tax [i64] i64 \"Three times n.\")
    (defn tax [n] (* n rate))"
            }
        }
    }
}
