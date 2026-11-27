# Changelog

Every release of Aba, newest first. Each one says what changed and, when you
need to do more than update, what to do.

Versions follow [Semantic Versioning][semver]: **MAJOR.MINOR.PATCH**.

- **MAJOR**: you need to do something by hand, or something you used was
  renamed or removed. Read **Upgrade steps** first.
- **MINOR**: something new, like a command, an option or a feature.
- **PATCH**: fixes, dependency bumps, settings tweaks and docs.

While the version starts with `0.`, Aba is still settling, and a MINOR
release may also need steps. Its **Upgrade steps** say so whenever it does.

The format follows [Keep a Changelog][keep]. `make release` turns the
Unreleased section into the next version.

[semver]: https://semver.org/spec/v2.0.0.html
[keep]: https://keepachangelog.com/en/1.1.0/

## [Unreleased]

### Upgrade steps

- `(len x)` gives a `usize`, and every index of `get`, `put!` and `swap!`
  takes one, as in Rust. A contract that gives a length says `usize`, and
  an index name is a `usize`: `(var i 0)` becomes one by itself when a
  later use says so. Convert where an `i64` is wanted: `(i64 n)`.
- `Bytes` holds `u8`s, as Rust's `Vec<u8>`: `push!`, `pop!`, `get` and
  `put!` on `Bytes` take and give a `u8`, and `(get s i)` on a `str` gives
  an `Option<u8>`.
- A C extern contract's `i32`, `u8`, `usize` and the other widths are now
  those types in Aba too, with no conversion where they cross: pass an
  `i32` where the contract says `i32`. A crate extern's contract names the
  type the Rust function takes: `usize` for `strsim::levenshtein`.
- `(i64 c)` of a char and `(i64 e)` of an enum give a `Result`, as every
  conversion does. `(errno)` gives an `i32`, and `(chan n)` takes a `usize`.

### Changed

- `(doc NAME)` explains every built-in, form and type for someone new to
  Aba: what it does, examples with what they give, what to watch for,
  and the Rust it stands for.

### Added

- `aba/shell`'s `args` gives a program its file, then its arguments, as
  Rust's `env::args`: `aba hello.aba one` gives `["hello.aba" "one"]`.
- Rust's number types: `i8` `i16` `i32` `i64` `i128` `isize` `u8` `u16`
  `u32` `u64` `u128` `usize` `f32` `f64`, each Rust's own in the Rust Aba
  writes, so rustc checks them. Both sides of an operator are one type, a
  number written with no type takes the type where it goes, and one that
  does not fit is an error before the program runs: `(def b:u8 300)`.
- `(T x)` converts to every number type, as a `Result`: `(u8 300)` is
  `(Err "300 does not fit in u8")`.
- A name made to hold a number written with no type, `(var i 0)`, takes
  its type from a later use in its block, as Rust's `let mut i = 0;` does,
  and is an `i64` when nothing says.
- `%` on `f32` and `f64`, as Rust's.
- `(get s i)` on a `str` gives the byte at offset `i` as an `Option<u8>`,
  read in place, as Rust's `s.as_bytes().get(i)`.
- `\r`, a carriage return, in a `str` or `char` literal, as in Rust.
- `Diagnostic::by_rustc`: set on each error rustc found, so a tool can tell
  it from one of the checker's.
- `@test` on a function's contract, and `aba test FILE`, as Rust's `#[test]`
  and `cargo test`: each test runs in a program of its own, passes when it
  returns and fails when it panics, with the panic at its Aba line.
- `@(derive Copy Equal Hash Comp)` on a struct or variant contract, as
  Rust's `#[derive]`. `Comp` is new: `<` and `compare` go field by field and
  case by case, as derived `PartialOrd` does.
- `@static` and `@[static lazy]` on a top-level `def`: a value every
  function may read, lasting as long as the program, as Rust's `static` and
  `LazyLock`.
- A fn called at most once, as Rust's `FnOnce`: `(fn once [] (eat n))` may
  give away what it captured, its type is `(fn once [] nil)`, and a call
  takes it.
- `aba emit --lib FILE` writes an Aba file as a Rust module, its types and
  functions `pub`, for a Rust program to take in with `#[path = "file.rs"]
  mod name;` and call.
- An Aba program calls a function of a crate from crates.io: `@(extern
  "Rust" "strsim 0.11" "strsim::levenshtein")` on a contract. cargo fetches
  and builds the crate once, and the function's result comes back as the
  contract's type.
- `aba build FILE` builds a program beside its file, to run without Aba.
- A program rustc built before is kept in `~/.cache/aba/built` and not
  built again; Aba's runtime is built once and linked with each program.
- `aba check FILE` has rustc check a program, and `aba run FILE` has rustc
  build it and runs the result. An error rustc finds is shown at the Aba
  line that caused it, in Aba's words. A program needs rustc: the one on the
  path, the one rustup installed, or the one `ABA_RUSTC` names.
- `aba emit FILE` writes the Rust a program means. It is the first part of
  having rustc check Aba programs: the new `aba2rs` crate turns the type
  checker's tree into one Rust source file, with where each piece came from.
- `put!` and `replace!` on an item or a field whose value has a `drop!`.
  `put!` drops the old value as the new one goes in, as Rust's `v[0] =
  mk("c")` does; `replace!` gives the old value back, and whoever takes it
  drops it.
- A vector holds borrows to change, as Rust's `Vec<&mut T>` does: `(var kept
  []) (each! [row rows] (push! kept row))`. `pop!` takes one out, `each!`
  lends each on in its turn, and `(def r:Ref<mut T> (get kept 0))` lends one
  on by its index. A function takes such a vector and gives one back. What
  the borrows point into is borrowed to change while the vector is used.
  Nothing deeper holds them: a vector of vectors of them, and a struct, are
  still refused.
- A fn keeps what a call gives it, as Rust's `|s| words.push(s)` does: `(def
  keep! (fn [s:Ref<str>] (push! words s) nil))` and `(var keep! (fn own
  [s:Ref<str>] (push! words s) (len words)))`. After `(keep! a)`, the
  vector, or the fn that owns it, borrows `a`. Such a fn is called through
  the name it was made under: it is not given to another name, a function or
  a fn, where the checker could not follow what it keeps.
- A fn made with `own` takes a value that has a `drop!`, and the value is
  dropped when the fn is, as what a Rust `move` closure owns is dropped with
  it. The type of such a fn is `(fn own [] i64)`: it has one holder, it
  moves, `clone` refuses it, and it goes only where a `(fn own ..)` is asked
  for, so its holder drops it. A dread and a woven fn cannot take one yet.
- A fn made without `own` borrows a value that has a `drop!`, as Rust's `||
  res.name.len()` borrows `res`: the name still owns the value and drops it,
  once, and the fn is used while the name lives. It was the error `a fn
  capturing .. would copy`. A fn made with `own` cannot take such a value
  yet.
- A fn made with `own` may own and change a value that holds a borrow, or
  another fn that changes what it owns: `(var next! (fn own [] (pop!
  words)))` with a `words` of `Ref<str>`s, as Rust's `move || words.pop()`.
  The fn holds what the value borrows, so it is used where that lives. What
  it owns keeps no borrow of what a call was given, of a local of the call,
  or of another value the fn owns. It was the error `a fn cannot own .. and
  change it`, which is now only for a value that holds a borrow to change.
- A fn lends what it captured, as a name is lent: `(def pick (fn [n:i64] ..
  (return w) .. fallback))` gives back a borrow of `fallback`, and `(fn []
  (size fallback))` lends it to a call. What a call of the fn gives back
  borrows the fn and what the fn borrows. It was the error `a fn cannot lend
  what it captured`.
- A fn type names what the fn borrows: `(fn ^a [] i64)` is Rust's `dyn Fn()
  -> i64 + 'a`, and `(fn mut ^a [] i64)` its `FnMut`. A struct holds one
  under a source name, through an alias written with the name: `(contract
  Run<^a> (alias (fn ^a [] i64)))` and `(contract Job<^a> (struct
  [run:Run<^a>]))`. A function gives one back under the name of the argument
  it borrows. `(fn ^static [] i64)` is a fn that borrows nothing, Rust's `+
  'static`: one a function weaves, sends or keeps past the call.
- A variant may hold a borrow, as a struct may: `(contract Tok<^s> (variant
  (Word Ref<^s str>) End))` is Rust's `enum Tok<'s> { Word(&'s str), End }`.
  Each borrow a case holds names its source, and the variant is written with
  those names: `Tok<^s>`, and with its types after them when it is generic.
  A variant with more than one source name is followed side by side as a
  struct is, so the left of a `Two<^a ^b>` may outlive what its right
  borrows.
- `(iter! rows)` gives the items of a Vector held by a var one at a time,
  each lent to change, as Rust's `iter_mut` does. The items of one iterator
  are apart: one may be kept while the next is taken, so a borrow to change
  kept from `each!` in an `Option<Ref<mut T>>` lives past its round. The
  vector is borrowed to change for as long as the iterator or an item it
  gave is used. The library's `each!` is written over `iter!` now.
- A name made in a function with nothing saying what it holds is typed by a
  later use in its block, as Rust types `let mut out = Vec::new();` by the
  `out.push(1)` after it. `(var out [])` then `(push! out 1)` is a
  `Vector<i64>`, and `(var best None)` then `(set! best (Some x))` is an
  `Option` of what `x` is. The same goes for `(Ok a)`, `(Err e)`, `(chan)`
  and a generic call or struct whose type nothing says yet. The first use
  that says the type settles it. A name nothing after it types is still the
  error E0016, and so is a top-level name, which is typed where it is made.
- A fn made with `own` takes the names it uses from around it, as Rust's
  `move` closure does: `(fn own [] (set! n (+ n 1)) n)`. What it takes and
  changes lives in the fn between calls, so the fn can be given back: `(defn
  make-counter [] (var n 0) (fn own [] (set! n (+ n 1)) n))`. Its type says
  `mut`, as Rust's `FnMut`: `(fn mut [] i64)`. A call changes it, so it is
  called through a `var`, a `mut` parameter or a `Ref<mut>`, has one holder,
  and is not copied with `clone`. A fn that changes nothing of its own goes
  where a `(fn mut ..)` is asked for. A fn cannot own and change a value
  that holds a borrow or has a `drop!`.
- A `var` that holds a `Ref<mut T>` is a cursor: `(set! at rest)` with a
  value that is itself a borrow to change points `at` there, as Rust's `at =
  rest`, where a `T` value is written through it as before. So a list is
  walked to its end and added to with no recursion: `(var at:Ref<mut List>
  l) (loop (match at List/Nil (break) (List/Cons _ rest) (set! at rest)))
  (set! at (List/Cons x List/Nil))`. The cursor borrows what it points into;
  a borrow made through it before it moved still borrows what it pointed
  into then.
- Types may hold each other, as Rust's items may whatever their order: a
  type is named before its contract when that contract comes later in the
  same file, as `Stmt` holding `Expr` and `Expr` holding `Vector<Stmt>`. The
  later contract is checked with the form that first names it. A generic
  type holds itself with its parameters, in any order: `(Cons T List<T>)` in
  `List<T>`, `Option<Pair<B A>>` in `Pair<A B>`. One that grows each time,
  as `Grow<Vector<T>>` inside `Grow<T>`, is refused (E0004).
- An `Option` may hold a borrow that can change what it points at,
  `Option<Ref<mut T>>`, as Rust's `Option<&mut T>`: find a thing, then
  change it. `(contract find! [mut Vector<Item> str] Option<Ref<mut Item>>
  ...)`, `(Some (get items i))`, `(match (find! items "a") (Some it) (put!
  it :qty 5) None nil)`. While the option is in use, what it points into is
  locked; it moves and is never copied, and `clone` of one is refused. A
  vector, a struct field and any deeper type still hold no `Ref<mut>`.
- The names a pattern makes change the matched value where it is, when an
  arm needs that and the value may change, as the names of Rust's `match t {
  Tree::Node(l, v, r) => .. }` do with a `&mut` t: `(match t (Tree/Node l v
  r) (if (< n v) (insert! l n) (insert! r n)))`, `(match lines (Some ls)
  (push! ls line) None nil)`, `(match s (Shape/Circle r) (set! r (* r k))
  ...)`. It works for `Option`, `Result` and variants, on a `var`, a `mut`
  parameter or a `Ref<mut>` name, and for a value with a `drop!`, which is
  then not taken. While a name may change the value, the value itself is
  locked.
- A place is lent to change where a `Ref<mut>` is asked for, as `&mut count`
  and `&mut all[i]` are in Rust: `(def n:Ref<mut i64> count)`, `(def
  a:Ref<mut Account> (get all i))`. `each!` in `aba/flow` goes over a vector
  lending each item to change, as `for a in accounts.iter_mut()`: `(each! [a
  accounts] (put! a :balance 0))`, with `item!` under it. While an item is
  lent, the vector cannot be read, grown or moved.
- A value is lent where a borrow is asked for, as `&code` is in Rust. Aba
  has no `&`: the type asked for says it. A named value, a field, or a text
  written out, given where a `Ref<T>` is expected, is read where it is and
  borrowed: `(Token :text code :line 1)` with a `Ref<^src str>` field,
  `(Some (get node :value))` for an `Option<Ref<str>>`, `(def
  friends:Ref<Vector<str>> (get p :friends))`, and a cursor, `(var
  at:Ref<Option<Node>> head)`. What is lent cannot be changed, moved or
  outlived while the borrow is used. A value made in place has nothing to
  borrow from, and is refused (E0031).
- A part of a value is changed where it is, as `s.items.push(x)` and `f(&mut
  rows[0])` are in Rust. A chain of `get`s from a `var`, a `mut` parameter
  or a `Ref<mut>` is a place: `(push! (get s :items) x)`, `(pop! (get rows
  0))`, `(put! (get line :a) :x 5)`, `(swap! (get rows 1) 0 1)`, `(replace!
  (get rows 0) 0 5)`, and a `mut` argument, `(grow! (get (get all 0)
  :items))`. A call that gives a `Ref<mut>` is one too: `(deepen! (at! all
  0) 4)`. The value pushed is worked out first, so `(push! (get c :seen)
  (len (get c :seen)))` runs. An item that is not there panics, as an index
  does in Rust.
- A struct pattern takes apart a struct that holds values with a `drop!`:
  each such part goes to a name, which then drops it. A struct with a
  `drop!` of its own is read through a pattern but not taken apart, as
  rustc's E0509 says: its `drop!` runs on the whole value.
- `(swap! v i j)` changes two items of a vector over, as Rust's
  `v.swap(i, j)`. Nothing is copied or dropped, and an index that is not
  there panics.
- `match` takes a struct apart: `(match e (Entry :key k :value v) ...)`
  gives each field it names to a name, as Rust's
  `let Entry { key, value } = e`. A field left out, or given `_`, is
  passed over. The names are lent their fields while the struct is only
  read; when the arm gives one away, the match takes the struct. It always
  matches, so it is the match's one arm.
- `replace!` takes a part of a value: `(replace! bag :items [])` puts a new
  value in a struct's field and gives the old one, and
  `(replace! rows 1 [])` does it for an item of a vector, as Rust's
  `mem::replace(&mut bag.items, vec![])`. It is how a part is taken out
  to be changed and put back.
- A fn type can say `own`, as a contract does: `(fn [own A T] A)` is a fn
  that takes its first argument for good. A fn that only reads a `Copy`
  value still fits where one that takes it is asked for.
- `(clone x)` gives a copy of a value, with an owner of its own, as Rust's
  `clone` does. It is how a copy is asked for; a value with a `drop!`
  cannot be cloned yet. A copy owns all of itself, so
  `(clone (vector/last words))` gives an `Option<str>` from the
  `Option<Ref<str>>` it was lent, as Rust's `.cloned()` does.
- A `Ref<mut T>` goes where a `Ref<T>` is asked for, as Rust's `&mut T`
  does where a `&T` is: `(peek (at! v 0))` with `peek` taking a
  `Ref<i64>`. It was E0001. A `Ref` still cannot go where a `Ref<mut>` is
  asked for.
- `aba/flow` has `unwrap` and `expect`, as Rust's `Result` does: the value
  an `Ok` holds, or a panic with the `Err`'s message.
- A decimal number may have `_` between its digits, as in Rust:
  `1_000_000` and `1_000.25`. It used to be read as a name.
- `(replace! place value)`, as Rust's `std::mem::replace`: puts `value`
  in a `var`, or where a `Ref<mut>` points, and gives back the old value,
  owned, so it is not dropped there. It moves a value with a `Drop` impl
  out of a struct field or a vector item, which `get` cannot.
- C extern contracts accept `:variadic N`, the number of named arguments
  before `...`; calls use C's variadic ABI and default promotions after
  checking the declared argument ranges. `:blocking` supports this too.
- `(null? pointer)` tests a C pointer without dereferencing it.
- `cfg` accepts `:env` and `:pointer-width`. Use `@(requires ...)` with the
  same keys to reject an unsupported target instead of skipping a form.

- Type contracts can name an existing type with `(contract Name (alias Type)
  "doc")`. C contracts and C struct fields retain the aliased C type.

- A name that two `use`d modules both export is now an error where it is
  used, `E0033`, instead of quietly meaning the first module's. The error
  names both modules and says to import them with a prefix instead:
  `(import aba/strings)`, then `strings/join`. The rest of both modules
  still comes in through `use`, as Rust's glob imports do.
- Whole numbers in hex, octal and binary, as Rust writes them: `0xff`,
  `0o644`, `0b1010`, with `_` between digits, as `0b1111_0000`. A digit
  the base does not have, such as `0b102`, is an error at the number.
- Bit operations on `i64` and `u64`: `bit-and`, `bit-or` and `bit-xor` on
  two or more numbers, `bit-not`, and `shift-left` and `shift-right`, as
  Rust's `& | ^ ! << >>`. C flags can now be combined with
  `(bit-or o-wronly o-creat)` and a mode split with `bit-and`. A shift by
  64 or more bits, or by a negative count, panics.
- `@(cfg :os "linux")` puts a top-level form on some systems only, as
  Rust's `#[cfg]`: by `:os`, `:arch` or `:family`, with a vector for any of
  several. A form for another system is skipped before it is read, so each
  system can have its own `Stat` contract. A misspelled name is an error.
- C structs: `@(extern "C")` on a struct's contract lays it out as C does,
  so a C function can take one by value, fill one through `mut`, or give
  one back. `:size 16` checks the layout against C's header; `(Bytes s)`
  and `(Stat b)` turn one into its bytes and back. A field holding Aba's
  memory, such as a `str`, is a compile error.
- Any value as text: `(show x)` gives the text `print` writes and `(repr x)`
  the text the REPL shows, for every type but a function, using a type's
  own `Show` or `Repr` where it has one. A bound `T:Show` now takes any
  type, so a library can build `format`, `print` or a logger in Aba.
- `Drop`, as Rust's: `(impl Drop File (defn drop! [f] ...))` runs once,
  when the value's owner lets it go: at the end of its block, on `return`,
  `try`, `break` or `continue`, on `set!`, or when the program ends. A value
  that moved is dropped by its new owner, and a type with no `Drop` in it
  pays nothing. Copying one is a compile error: `get` of one, `each` over
  them, a `fn` capturing one, or a channel carrying one.
- `(errno)`: C's `errno` as the last C call left it, so a library can say
  why a call failed, such as `2` for a file that is not there. A
  `:blocking` call brings back the errno of the thread it ran on.
- Generic traits: `(trait Iter<T> ...)` takes types, an impl gives them,
  `(impl Iter<i64> Counter ...)`, and a bound names the instance it needs,
  `I:Iter<i64>` or `<T I:Iter<T>>`. A type gives one instance of a
  generic trait, so a call always knows which.
- A macro parameter `(f & args)` takes apart a `( )` form, as `[a b]` takes
  apart a `[ ]` one, so `->` can be written as a macro:
  ``([x (f & args) & more] `(-> (,f ,x ,@args) ,@more))``.
- `Bytes`, raw bytes that grow in place: `(Bytes 16)`, `(Bytes "hi")`,
  `len`, `get`, `put!`, `push!`, `pop!`, and `(str b)` back to text when
  they are UTF-8. A `Bytes` crosses to C as a pointer to a copy of its
  bytes, and with `mut`, C may fill it, as `read` does.
- `:blocking` C functions take `mut` arguments: the value stays lent while
  the abaism waits, and is written back when the call returns.
- `aba/ffi`, as Janet's `ffi` module: `malloc` and `free`, bytes copied to
  and from a `Ptr`, and C numbers read and written at an offset in `Bytes`.
- `@(extern "C" :blocking)` runs a C function on a thread of its own: the
  abaism that called it pauses, and the others run meanwhile. Use it for C
  that waits, such as `usleep`, `read` or `accept`, which would otherwise
  stop every abaism. The threads are pooled: one starts only when every
  worker is busy, up to 64 or `ABA_THREADS`, and an idle one ends after
  5 seconds.
- `lanta::stdlib::source` gives the Aba source of a library module, such
  as `aba/text`, read from the library path, so a tool that checks Aba
  code can read the same modules.
- `make fmt` formats the Rust code the way `make lint` checks it, so a
  formatting complaint from lint is one command to fix.
- A **Trust** section in the README and the spec says what a program can
  reach: as much as a shell script, with no sandbox.
- `aba::native::pending_results` tells a program embedding Aba how many
  results its native modules have promised but not yet delivered, across
  sessions still alive, so it can see that a dropped session left nothing
  behind. Read it when the embedder is quiescent.

### Changed

- A Rust extern says where its function comes from. Aba's runtime is the
  crate `rt`: `@(extern "Rust" "rt" "rt::println")`. Upgrade: a bare
  `@(extern "Rust")` or `@(extern "Rust" "name")` is now an error; write
  the runtime path out.
- A channel moves as Rust's `Arc` does, instead of being copied each time
  it is named. A fn given to `weave` or `dread` takes the top-level values
  it names, as `thread::spawn(move || ..)` does, and `(clone ch)`, made
  before the fn, gives it a handle of its own. Going over a channel with
  `iter` or `each` lends it, as `rx.iter()` does. Upgrade: where a channel
  is used after a `weave` that names it, write `(def tx (clone ch))` first
  and name `tx` in the fn.
- A function whose contract gives a `Ref` may give back a value written out,
  as Rust gives `&5`, a constant.
- A value made where it is changed, as `(push! (make) 3)`, is changed where
  it is made, as Rust's `make().push(3)` changes a temporary.
- A channel may carry a borrow, as in Rust; rustc refuses one sent where it
  would outlive what it points into. A `replace!` of a borrow, a `fn own`
  that changes a borrow or a `def`, and a value one branch makes and another
  reads go to rustc too.
- A function can no longer name a plain top-level `def`: as in Rust, it is
  the top-level code's own. Mark it `@static` to read it from a function. A
  `fn` made at the top level captures what is around it, and rustc refuses
  one that would outlive it.
- A pattern that leaves a part with a `drop!` unnamed, as `(Some _)`, leaves
  it with the whole, which drops it, as Rust does. `set!`, `replace!` and
  changes to a `def` are refused by rustc, in the same words.
- `(clear name)` frees a name another definition uses: what uses it keeps
  it. A value only the top level holds is dropped where it is cleared, and
  rustc refuses that while a borrow of it is still used, at the clear.
- A value made where a borrow is asked for lasts as Rust's temporary does,
  to the end of its form or as long as the `def` that holds what borrows it;
  rustc refuses a borrow of one that must last longer.
- A `(fn own ..)` goes wherever a `(fn ..)` of the same parameters and
  result is asked for: as in Rust, whatever holds a fn drops it, and what it
  owns.
- A name made with `def`, and a parameter taken only to read, is written as
  Rust's `let` without `mut`: rustc refuses a change to one, as Aba always
  did, now in rustc's words.
- A borrow given back that points into a parameter the function owns, or
  into another parameter than its contract names, is refused by rustc, at
  the name given back.
- A form the checker would refuse for giving away what it only borrows is
  checked again and handed to rustc, which gives the verdict. A `fn` made
  without `once` is checked by rustc to be one that may run again. A type
  with a `drop!` has no `clone`, as in Rust. `dread` and `weave` may take a
  `fn own`: its thread drops what it owns when done.
- A field moves out of a name that owns its value, as Rust's `let a =
  p.first;` does; the rest of the struct is still read. A field matched is
  lent to the arms, as before.
- A struct, a variant, an `Option`, a `Result` and a vector may hold a
  borrow to change, as Rust's types may: rustc follows it. `push!` and
  `pop!` change what such a part points at.
- Text compares with `<` and `compare`, by its bytes, as Rust's `String`
  does: `str` is `Comp`.
- No Rust reaches the user: an error rustc finds that is not about a borrow,
  a Rust panic, and a stack that runs out are each told in Aba's words at
  the Aba line. `ABA_SHOW_RUST` shows rustc's own words beside them.
- An impl of Drop may come after code that uses its type, as in Rust.
- `len` of a `str` counts its bytes, as Rust's `len` does.
- Every program now runs compiled: `aba FILE`, `--eval`, the REPL and `aba
  run` have rustc build the program and run what it built, and rustc checks
  every borrow. A panic is told on standard error, as Rust's is, with the
  calls that led to it.
- `weave` and `dread` take the fn they are given, as Rust's `thread::spawn`
  does: a fn that was only lent cannot be woven, and a fn given by its name
  cannot be used after.
- The error `a vector cannot hold changeable borrows` is gone, and
  `Vector<Ref<mut T>>` is a type a contract may write.
- What a fn that only borrows the names it captured gives back borrows those
  names, and not the fn: `(def r (do (def pick (fn [] fallback)) (pick)))`
  runs while `fallback` lives, as Rust's `{ let pick = || &fallback; pick()
  }` does. A fn that took a name for its own still lends it only while the
  fn lives.
- A fn made without `own` borrows a name it cannot take: one that another
  name still borrows, or one the fn lends when it also changes a name that
  could keep the borrow. It took the name whenever nothing named it again,
  which refused `(def find (fn .. ws ..))` beside a `pick` that reads `ws`
  too.
- A struct or a variant written with no source name holds no borrow where it
  is lent to change, as Rust's `Task` with a `Box<dyn Fn()>` in it is
  `'static`. So a function may move one from a vector it was lent into
  another, or give it on with `own`. Lending one to change that holds a fn
  that borrows is the error `lent to change cannot hold a borrow`; lending
  it to read still works.
- A fn given to an `own` parameter may borrow for the length of the call, as
  Rust's `f: impl Fn()` may: `(for-each items (fn [x] (set! total (+ total
  x))))` runs. The function can call it and pass it on. A function that
  weaves the fn, or sends it, writes the parameter `own (fn ^static []
  nil)`; with no source name written that is now the error `a woven fn
  cannot hold a borrow`.
- A number written with no type does not settle the type of a name typed by
  a later use when a later use says more: `(var sizes []) (push! sizes 1)`
  is a `Vector<u64>` when `sizes` is then given where one is asked for, as
  in Rust, and a `Vector<i64>` when nothing else says.
- A value made for a call and only read there is dropped as its form ends,
  as Rust drops a statement's temporaries. It was kept until the block
  ended, so its `drop!` ran late: `(println (show (count (mk "a"))))` then
  `(println "next")` printed `next` before the drop. A borrow of such a
  value cannot be used after the form, as Rust refuses `let r =
  first(&mk());` then a use of `r`: give the value a name first. One made in
  a block's last form still goes with the block.
- A fn with no contract may `return` early: `(fn [x:i64] (when (> x 100)
  (return false)) (> x limit))`. Its result type is worked out from its last
  form, or from what it returns, as Rust works out a closure's. It was
  refused (E0019).
- A value with no `Ref` in its type keeps no borrow of another argument, as
  Rust's `Box<dyn Fn>` holds none unless its type says so. A struct with a
  fn field, a `Vector` of fns or a `(fn mut ..)`, lent to a function to
  change, was taken to keep a borrow of every other argument: `(rename!
  button name)` then locked `name`, and `(for-each! items add)` was refused.
  The function called is held to the same rule: it may not put a fn that
  borrows a parameter into such a holder, which was accepted before, and let
  a fn outlive what it borrowed.
- A fn type may say `mut` for a parameter the fn is lent to change, as
  Rust's `impl Fn(&mut T)`: `(fn [mut T] nil)`. It was refused (E0019). The
  call follows the rules of any `mut` parameter: the argument is a `var` or
  a `Ref<mut>`, and no other argument of the call. A type alias is not held
  to the rule that a name which changes its arguments ends in `!`.
- A value with a `drop!` is lent to read from inside another value, as any
  value is: `(each [r rs] ...)` over a vector of them, `(get rs 0)`, `(get p
  :free)` and `(get p :one)` on a struct that holds them, and a `match` on a
  lent `Option<Res>`. They were refused as copies (E0022). Nothing is
  copied: a borrow drops nothing, and each value is dropped once, by its
  owner.
- A value made in place and only read is kept until its block ends, and
  dropped once, as Rust keeps a temporary that is borrowed: `(look (Noisy
  :name "t"))`, `(show (Noisy :name "a"))` and `(peek (mk 1))` with a type
  that has a `drop!` were refused as "made here would have no owner"
  (E0022). A value made in place is lent to a parameter written `Ref<T>` the
  same way: `(px (Point :x 1 :y 2))`. A borrow of such a value cannot be
  given back or kept by a top-level name (E0030). A top-level form drops
  what it made when it ends.
- A `fn` can change a `var` from around it, as a Rust closure that captures
  by `&mut` does: `(for-each words (fn [w] (set! total (+ total (len w)))
  nil))`. The fn borrows the var to change it, so while the fn is in use the
  var is locked, and the fn cannot outlive it: given back, kept in a value
  that is given back, or run by a dread, it is refused (E0030). A captured
  `def` still cannot change. It used to be refused outright (E0010, E0011).
- One file is one module, and one module is one file. An import that would
  make two files the same module, as `dup` read from two folders, or one
  file two modules, as `mc/p` and `p`, is an error (E0012) that names both.
  It used to take whichever was loaded first, or run the file twice.
- `send!` gives its value to the channel, as an `own` parameter takes one:
  the name cannot be used after, and a field or a lent value cannot be sent
  where it is. Send `(clone v)` to keep `v`. A woven fn ends with `nil` when
  its result would need dropping, and a dread cannot be cloned.
- A channel carries no borrow: `Chan<Ref<T>>` is refused where it is
  written, and so is a `send!` of a fn that holds one (E0031). A fn or a
  dread given to an `own` parameter holds no borrow either, since the
  function may keep or weave it; a fn that is only lent cannot be woven.
  `each` and `iter` lend the vector or text they go over, whatever its items
  are, so it cannot change inside the loop: go over `(clone v)` to change
  `v` there.
- Reading a value no longer copies it. A value that is not `Copy` is
  lent where it used to be copied, and only `(clone x)` makes a copy:
  - `(get v i)` gives `Option<Ref<T>>`, and `each` gives a `Ref` to each
    item, as Rust's `v.get(i)` and `for x in &v` do. A `Copy` item is
    still copied out. `(each [x (make)] ...)` over a value made right
    there owns it, and its items.
  - A field given away is refused (E0022): `(def items (get bag :items))`.
    Read it where it is, clone it, or take it out with
    `(replace! bag :items [])`.
  - A `match` on a name reads it, and the names it makes are lent their
    parts. When an arm gives a part away, the match takes the value
    instead, and the name cannot be used after.
  - A `fn` borrows a name it captures, so the name cannot change while the
    fn is in use and the fn cannot outlive it. A name that is not used
    again moves into the fn, which can then be given back or woven. A
    captured value cannot be given away from inside the fn (E0022).
  - A function that gives back a fn made from a parameter takes that
    parameter with `own`: `(contract greeter [own str] (fn [str] i64) ...)`.
- Giving away a value you were only lent no longer copies it without a
  word. A read or `mut` parameter that is given back, bound to a name, put
  in another value or passed to an `own` parameter is refused (E0022), and
  so is a value given away through a `Ref`. It used to be refused only for
  a type with a `drop!`. Mark the parameter `own` when the function keeps
  it, as `(contract keep [own Vector<i64>] Vector<i64> ...)`, or write
  `(clone v)` where you want the copy. Numbers, `char`, `bool`, enums and
  `@copy` types still copy.
- A value cannot keep a read-only borrow longer than what the borrow
  points into, by any way. These are refused now, where each ran before:
  - a borrow of a value made in the call, as `(def r (first-word (read)))`:
    give the value a name first (E0030);
  - a top-level name given a borrow after its `def`, by `set!`, `push!` or
    `send!`: make a new `def` that holds it (E0031);
  - a woven `fn` that holds a borrow: give it the value itself (E0031);
  - a `fn` or a dread given back that holds a borrow of a parameter: its
    type has no `Ref` to say so (E0031).
- A function can no longer name a top-level `var`, as a Rust function
  cannot name a `let mut` in `main`. The same goes for a `fn`, a dread's
  `fn` and an impl's function, and for a top-level name that holds a
  `Ref<mut>`. Pass the var in: a `mut` parameter to change it, a plain one
  to read it. The error is E0034, and `(explain E0034)` shows the fix. A
  function still reads a top-level `def`.
- A top-level `def` that a function names cannot be given away, as a
  Rust `static` cannot: the error is E0022 where it would move. Clear the
  function first, or pass the value to it as a parameter.
- A function with a `Ref<mut>` parameter needs a name that ends in `!`,
  as one with a `mut` parameter does: it can change its argument through
  the borrow. Rename `poke` to `poke!`; the error is E0009.
- `==`, `hash`, `show` and `repr` read a struct where it is kept: a loop
  that compares and hashes two `Point` locals went from 4 heap
  allocations a round to 0. `==`, `show`, `repr` and `hash` through an impl inside a
  struct read it where it is too: 16 heap allocations a round went to 1.
- A C call writes a struct argument into C's layout straight from its
  values, and reads a struct result or `mut` argument straight back into
  them; a C struct of up to 32 bytes crosses with no heap allocation.
  Two C calls with structs went from 17 heap allocations to 10, none of
  them a struct's. `(Bytes s)` and `(S bytes)` do the same.
- A dread that gives a struct hands back its values, and a top-level
  `def` of a struct puts its values straight into its slots: neither
  makes a box for it.
- A channel carries a struct as its values, in its own buffer, as a Rust
  channel does: sending and taking a `Point` allocates nothing.
- A call that returns a struct moves its values back with nothing made
  for them: 1 heap allocation a call went to 0.
- An `Option`, `Result` or variant that holds itself, as a list cell's
  `Option<Cell>` or a tree's `Node`, is one block holding its case and
  that case's values, as Rust's `Box` is: a list of 1,000,000 cells
  peaks at 98 MB, not 114, in 0.29 seconds, not 0.34; a tree of
  1,000,000 nodes at 130 MB, not 161.
- `next!`, and so `each`, gives an item of a vector of structs as its
  values: going over a `Vector<Point>` with `each` went from 3 heap
  allocations an item to 0.
- A top-level struct is kept as its fields, one global slot each, as a
  function's frame keeps one: setting a top-level `Point` in a loop
  allocates nothing.
- A closure keeps a struct it captures as its values: making a closure
  that captures a `Point` went from 4 heap allocations to 2, the closure
  and its list of what it captured.
- `push!`, `pop!` and `put!` on a vector of structs take and give an item
  as its values, with no list made for them: `pop!` allocates nothing.


- A struct is dropped where it is kept, its `drop!` given its fields as a
  call to it is: a loop that makes and drops two structs with a `Drop`
  impl went from 4 heap allocations a round to 0.
- Every struct is kept in place now, also one holding a `str`, a
  `Vector`, a `fn`, a channel or a dread, and one with a `Drop` impl: a
  `Person` local with a name allocates nothing of its own, and its drops
  run once, in the same order. In a vector, a field that is not plain data
  is held beside the 8-byte ones. An `Option`, `Result` or variant that
  would hold itself, as a list cell's `Option<Cell>`, is one value, as
  Rust needs a `Box` there.
- An `Option`, `Result` or variant that holds a plain struct is kept in
  place too, as a tag and then what each case holds: `(get v i)` on a
  `Vector<Point>` and a `match` on what it gives allocate nothing, where
  each took a heap allocation.
- A vector of plain structs keeps its items in one block, each field in
  8 bytes, as Rust keeps a `Vec<Point>`: 1,000,000 two-field `Point`s
  peak at 20 MB, not 82, and are built in 0.16 seconds, not 0.26. Five
  fields take 43 MB, not 176.
- A struct of plain data (numbers, `bool`, `char`, enums, and such
  structs inside it) is kept in place in a function's frame, as in Rust: a
  local, parameter or result `Point` is its two fields' values, and making,
  reading and changing one allocates nothing. A loop that makes a `Point`
  local and changes a field went from 2 heap allocations a round to 0.
  Where a struct goes into a vector, an `Option` or another place that
  holds one value, it is still made into one value there, for now.
- A struct of one, two or three fields is one allocation, sized to it,
  where it took two: a vector of 1,000,000 two-field `Point`s peaks at
  82 MB, not 129, and is built in 0.26 seconds, not 0.31. Three fields
  take 98 MB, not 145. A struct of more fields is as it was.
- A `str` of up to 22 bytes keeps its text in itself, one allocation
  where it took two: a vector of 1,000,000 short `str`s peaks at 82 MB, not
  114.
- Every conversion gives a `Result`, as Rust's `try_from` does, even one
  that always fits: `(f64 3)` is `(Ok 3.0):Result<f64 str>`, and so are
  `(str x)`, `(i64 'a')`, `(i64 an-enum)`, `(Bytes "text")` and
  `(Bytes a-c-struct)`. `(Bytes 4)` still gives four zero bytes. Take the
  value out with `(unwrap (f64 3))`, or `match` it.
- A function lets its checked tree go once it is first called, as only
  its instructions run after that: 8,000 small functions, each called
  once, peak at 29 MB, not 61, and run in 0.45 seconds, not 0.55.
- A file's forms are read one at a time as they run, after a first read
  that only checks the whole file reads, so they are never all held at
  once: a file that defines, uses and clears a function 4,000 times peaks
  at 5 MB, not 25, and one of 8,000 functions at 57 MB, not 88.
- A value takes 16 bytes, not 24: a vector of 4,000,000 numbers peaks at
  66 MB, not 98.
- `<=` and `>=` are "less, or equal" and "greater, or equal", as Rust's
  `PartialOrd` has them, so `(<= nan 1.0)` and `(>= nan 1.0)` are `false`
  where they were `true`. They need `Equal` as well as `Comp` now: a type
  with only `(impl Comp ...)` adds `@equal` or an `Equal` impl.
- Loops run fewer instructions: two `i64`s are added, subtracted,
  multiplied and compared in place on the stack, an `if` run for what it
  does leaves nothing to throw away, and `loop` tests no condition. A
  4,000,000-round `while` takes 0.41 seconds, not 0.61. A call keeps
  less: `(fib 30)` takes 0.30 seconds, not 0.39.
- Macro expansion walks each expansion without making a list per form:
  40 `cond`s of 150 clauses each are read in 0.25 seconds, not 0.29.
- `show` writes a value into one text instead of a text for each part:
  showing a vector of 1,000,000 numbers peaks at 34 MB, not 96 MB, and
  takes 0.22 seconds, not 0.29.
- A `set!` may give away the name it sets inside a loop, as rustc takes
  `v = with(v, i)`: `(for [i 0 n] (set! v (with v i)))` is no longer
  `` `v` moves inside a loop ``, unless the value can `break`, `continue`,
  `return` or loop before it puts `v` back. Building 40,000 items this
  way takes 0.01 seconds, where the copy the old rule forced took 8.6.
- What a program prints to a file or a pipe is written in blocks, not one
  `write` for each `println`: 200,000 lines to a file take 0.07 seconds.
  A terminal still shows each piece at once. Kept output is written
  before `read-line` and `read-to-string`, before a C function runs,
  before anything goes to standard error, and when the program ends, so
  the order is as it was. A program read through a pipe while it still
  runs, as by `tail -f`, sees its lines later; there is nothing to do.
- A value given away leaves its name at once, whatever its type. A
  top-level name that a form gave away before it panicked is gone:
  using it again is ``error[E0022]: `a` was moved``, where a vector or a
  `str` used to be there still. Make it again with `set!`, or `(clear a)`
  and define it again.
- `(len s)` on a `str` no longer counts its chars each time: the count is
  kept with the text. Nothing to do.

- `print` has left the core: printing is `aba/io`, with Rust's names.
  `(use aba/io)`, then `print` and `eprint` write a `str` as it is, and
  `println` and `eprintln` add a newline; `read-line` and
  `read-to-string` read standard input. Each takes one `str`, so a value
  is shown first: `(println (show x))`, or several with `aba/fmt`'s
  `format`. A program that used `print` adds `(use aba/io)` and calls
  `println`. An embedding program sees the text as written, in
  `Event::Printed`, and standard error's in the new `Event::PrintedError`.
  `(doc show)` and `(doc Show)` no longer say they are what `print`
  writes.

- `each` is no longer a core form but a macro over `loop`, as Rust's `for`
  is: `(iter xs)` gives an iterator, and `next!` gives each item, then
  `None`. The core has the `Iter<T>` trait, `iter`, and `Items<T>`, the
  iterator over a `Vector`, `str` or `Bytes`; a channel is its own. Your
  own type goes in `each` by giving `(impl Iter<T> ...)`. Upgrade:
  `(use ...)` the module that has `each`.
- `String` is gone: `str` is the one text type. A `var`'s `str` grows in
  place, `(var s "") (push! s "more")`, and a `def`'s never changes, as
  with a `Vector`; a function changes its caller's text through a
  `mut str` parameter. Upgrade: `(String)` is `""`, `(String x)` is
  `(str x)`, and `:String` is `:str`.
- `doc`, `explain` and `clear` are listed as session commands, not forms
  of the language. They work as before, at the prompt and in files.
- `!=`, `>`, `<=`, `>=` and `not` are no longer built in: the core
  compares with `==` and `<`, and the rest are library functions, such as
  `(def > (fn [a b] (< b a)))`. A contract's name may now hold `<` and
  `>`: `(contract <=<T:Comp> [T T] bool "doc")`. Upgrade: `(use ...)` the
  module that defines them.
- `loop` is the core's one loop: it repeats its body until `break`.
  `while` and `for` are no longer core forms but macros over it, so a
  program brings them in from a library or defines its own:
  ``(defmacro while [test & body] `(loop (if ,test nil (break)) ,@body))``.
  Upgrade: `(use ...)` the module that has them.
- `aba` is built from this repository alone: the Rust natives behind
  `aba/fs`, `aba/os`, `aba/net` and `aba/time` are no longer linked in, and
  `make build` and `make deploy` install only the binary. A library is
  installed on its own, into `lib/aba` or a folder on `ABA_PATH`. Upgrade:
  a module that called those natives calls C instead, through
  `@(extern "C")`, as `aba/ffi` does.
- Macros are hygienic, as Rust's are: a name a template defines, with
  `def`, `var`, a `fn` parameter, a pattern, or `for`, `each` or `select`,
  belongs to that expansion, so it no longer hides a name of yours.
  `(swap! [tmp y])` works when you have a var called `tmp`. A top-level
  `def` a macro makes is still yours to use.
- Aba runs on its core alone: no module loads by itself. `when`,
  `unless`, `and` and `or` come from `(use aba/flow)`, and `let` and
  `defn` from `(use aba/def)`. You may also define your own under those
  names. A macro is now reached as a function is: `(use aba/def)` gives
  `defn`, `(import aba/def)` gives `def/defn`. Upgrade: add the `use`
  lines to each file that calls these macros; an unknown `defn` says which
  one it needs.
- For a program that embeds Aba: `Session::new` and
  `Session::with_library` always give a session, and
  `lanta::stdlib::LOADED_FIRST` is gone. `Macros::expand` takes the lookup
  that finds a macro's key from where a call is written.
- The library's Aba files are no longer built into `aba`. It finds them
  on the library path: each folder in `ABA_PATH`, then `lib/aba` beside
  the folder of the `aba` binary. `make build` makes `build/bin/aba` and
  `build/lib/aba`, and `make deploy` installs both. An import from a
  library that is not there says where it looked.
- For a program that embeds Aba: `repl::run` takes the session to run.
  `aba_rs::Package` holds only `natives`; `Package::of_sources` is gone.
- Moves and borrows are checked in a pass of their own, after the types.
  A form with a type error and a move or borrow error now reports the
  type error, wherever each is written; fix it and the other is next.
- For a program that embeds the checker: `type_checker::Checker` no
  longer checks moves and borrows. Keep a `borrow_checker::Borrows`
  beside it, call `check` with each checked form's `root()` and
  `functions()`, and `apply` once the form has run.
- For a program that reads the resolved tree: a name used as a value is
  a `Use` node, which gives the name, where it is written and whether the
  value is given away. `def` is a `Def` node and `set!` a `Set` node;
  `Arg::Lend`, `Change` and `SetRef` also give the name written for the
  place. `Local`, `Global`, `SetLocal` and `SetGlobal` remain for slots
  the checker makes for itself. A function node gives its parameter
  count and the name of each local.
- For a program that reads Aba's types: a `StructDef`'s `fields` and a
  `VariantDef`'s `cases` are now names only. The types they hold are in
  `Checker::types`, a table by the type's number: read them with
  `types.fields(&def)` and `types.cases(&def)`. A function node also
  lists what it binds, in `locals`, and the type it gives, in `ret`.
- A node of the resolved tree now says the type of its value. For a
  program that reads the tree, `aba_core::trees::resolved::Node` is a
  struct with `kind`, the old enum under the name `NodeKind`, and `ty`:
  match on `node.kind` where you matched on `node`.
- `lanta::native::Native` no longer implements `Debug`: nothing printed
  one. A program that embeds Aba and did prints its `name` instead.
- The `aba` Rust crate is now four. `aba-core` is the language alone: the
  reader, macros, lowering, the types and the trees code passes through.
  `type-checker` is the checker, which turns an AST into the tree a checked
  program becomes. `borrow-checker` holds the rules for moves and borrows,
  which the type checker runs as it goes. `lanta` is the interpreter and still builds the `aba`
  command. A program that embeds Aba changes its imports: `aba::session`,
  `aba::native` and `aba::repl` are under `lanta::`; `aba::check` is
  `type_checker`; `aba::syntax` is `aba_core::reader`, with `Form` in
  `aba_core::trees::form`; `aba::ast` is `aba_core::lower`, with `Expr` in
  `aba_core::trees::ast`; `aba::ir` is `aba_core::trees::resolved`;
  `aba::codes`, `aba::diagnostic` and `aba::span` are under
  `aba_core::errors::`. Aba programs do not change.
- `clear`, `doc` and `explain` are session commands now, not part of the
  language. They work as before at the prompt, with `--eval` and in a
  file. One written inside another form, or under an annotation, is
  always told it goes only at the top level, even when it is also
  written wrongly: `(do (doc))` used to say `doc` takes one name.
- Every stdlib module now lives in the alib repository, one crate each:
  `aba/fs`, `aba/os`, `aba/net`, `aba/time`, `aba/text`, `aba/vector`,
  `aba/collections` and `aba/value`. They are still built into `aba`, so
  programs and `import` lines do not change. `aba/prelude` is now two
  modules there, `aba/flow` (`when`, `unless`, `and`, `or`) and `aba/def`
  (`let`, `defn`); every session still loads them, so those macros need
  no import.
  Building Aba fetches them as Cargo git dependencies: `make install`
  fetches ahead, and nothing is cloned by hand. The machine needs git
  access to the alib repository.
- `net/write` waits for the other side on its own thread, so other abaisms
  run meanwhile, as `read-line` already did.
- `os/read-line` takes at most 1 MiB for one line. A longer one is the
  panic `a line of standard input is longer than 1 MiB`, instead of filling
  memory.
- A value crosses to or from a native module nested at most 1,000 deep
  (`aba_rs::MAX_VALUE_DEPTH`). A deeper one is a panic that says so,
  instead of running out of stack.

### Removed

- `@copy`, `@equal` and `@hash`: write `@(derive Copy)`, `@(derive Equal)`
  and `@(derive Hash)`. The old words say so.
- Natives a host gives with `Session::add_native`, native modules and
  callbacks into Aba, and the evaluator they ran in: a Rust crate a program
  links takes their place.
- Aba's own borrow checker: rustc checks every borrow of the Rust a program
  is written as, and its verdict is Aba's.

### Fixed

- The script runner reports a stack overflow in Aba's words even when
  its message spans multiple reads.
- An unknown name with a `/` in it, as `io/x`, is told that `aba/io`
  exports no `x`, or that nothing is imported as `io`, instead of to define
  it with `def`, which refuses a name with a `/`.
- Another module's exported name written by its full path, as
  `aba/io/println`, is told how to write it, as `println` after a `use`,
  instead of being called private.
- A local you name `made` is checked like any other name. Rust took it for a
  name Aba makes itself, so a program could move a value into it and use
  the value again, or give it a str that was only lent, and still run.
- A `select` that panics, because every channel in it is closed, because it
  waits for good, or because a send case's channel is closed, points at the
  `select`, not at a form written before it or at no place at all.
- `next!` on a top-level iterator over a top-level vector gives each item, as
  it does in a function: `(def xs [1 2]) (var it (iter xs)) (next! it)` shows
  `(Some 1):Option<i64>`, where it said Aba wrote Rust rustc does not take.
- A misspelt name is told of a close name a `use` or `import` brings in:
  `(prinln "x")` after `(use aba/io)` suggests `println`, `(whn true 1)`
  after `(use aba/stdlib)` suggests `when`, and `(io/prinln "x")` after
  `(import aba/io)` suggests `io/println`. A name a module keeps private
  is not suggested.
- A contract for a crate's function that names another type than the Rust
  function takes or gives, as `u64` where it gives `usize`, is an error at
  the contract that says both types and which to write. It was reported as a
  fault in Aba, at an unrelated place in a library or at no place at all.
- A `match`, a block or a `select` whose end gives a name it made itself
  may be lent, as in `(println (match (str 5) (Ok s) s (Err e) e))`: it
  prints, where it was refused with "`s` does not live long enough".
- The help for a function that names a top-level `var` says to pass it in,
  not to make it `@static`, which a `var` cannot be.
- An error's notes name only places of their own: none says a value was
  given away where it was only made, nor names the form before.
- An error rustc finds in what a macro such as `vec!` writes is shown at the
  Aba form that wrote it, not at an unrelated place in a library.
- A program built while many others are no longer fails now and then: the
  kept runtime, a kept program and kept crates are marked used each time
  they are, so the oldest let go are those used least lately.
- A name given to an `own Ref<^a str>` parameter is lent, not moved, and a
  function may give such a parameter back. A generic type written with and
  without a source name, `Pair<Ref<str> i64>` and `Pair<Ref<^a str> i64>`,
  is one type to a value, and so is a fn type. The type asked for where a
  generic call is written is a hint: the arguments say the types when they
  do not go with it.
- A generic function or type used with a borrow for its type parameter, as
  `(or-else (get v 0) d)` with `T` a `Ref<str>`: the copy made for it holds
  what it gives back as a `T` to what it was given as a `T`, as the lifetime
  inside Rust's `T = &str` does. `(clone x)` of such a `T` is the borrow, a
  `Ref<T>` of it is the borrow, a borrow given where `own T` is asked is the
  value given, and a fn typed `(fn [i64] T)` gives a `T` that outlives the
  fn.
- A borrow passed on to a function that keeps it, `(keep! refs sr)` with
  `sr` a `Ref<str>`, was not counted as kept, so what it points at could be
  changed while `refs` still held it. This was opened earlier in this
  unreleased work, and is closed.
- Two items read by their index and compared, `(> (get v j) (get v (+ j
  1)))`, are the items: the comparison asks for a `Comp`, which an
  `Option<i64>` is not. The same holds for any generic function whose type
  is bound to a trait the item has and the `Option` does not.
- A fn that names only some fields of a struct borrows those fields, as a
  closure does in Rust 2021: `(def add-a! (fn [] (push! (get p :a) 1)))`
  leaves `p`'s other fields free to read and change, and two fns may change
  two fields of one struct.
- A branch of an `if` and an arm of a `match` start from what was borrowed
  before the first of them, as only one runs: a cursor pointed into a value
  by one arm no longer stops another arm changing that value. A tree insert
  that moves a cursor down in one arm and fills the empty slot in the other
  is taken.
- A borrow ends at its last use on each path: a name last read by the test
  of an `if` is done before the branch, whatever read it earlier in the
  block, and a name only one branch or one arm reads is done on the others.
  `(when (> n 2) (set! s State/Done))` and `(if (> n 2) (set! s State/Done)
  (set! n (+ n 1)))` are taken, with `n` a pattern name of `s`.
- A borrow a name is given in a branch or an arm that then leaves, by
  `break`, `continue` or `return`, is not held by the code after that
  branch: `(when hit (set! slot (Some (get v i))) (break))` no longer stops
  the next round reading `v`. A `break` carries it to the end of its loop,
  and a `continue` to the next round.
- A part of an `each!` item, as a cell of a row, is kept in a vector of
  borrows to change: the item's name owns nothing, so its end ends no
  borrow. A borrow with a source name read out of an item of a vector,
  through `each`, `(get v i)` or a function whose contract names it, points
  where the stored borrow does, so the vector may be given away or changed
  while it is kept.
- A name typed by a later use is typed by a function it is lent to, to
  change, and by the result its block gives before any push. An empty `[]`
  or a `None` given to a generic call is typed by the other arguments,
  wherever they are written: `(count [] v)`.
- What a `Ref<mut T>` behind a read borrow points at can be read: `(len r)`
  with `r` an item of a `Vector<Ref<mut T>>` lent to read, and a `match`
  that only reads an `Option<Ref<mut T>>` no longer takes it.
- `(set! b n)` through an arm's name, with `b` out of an `Option<Ref<mut
  i64>>` and `n` a var, pointed the borrow at `n` and wrote nothing, so the
  value it should have changed kept its old one. A value that is not itself
  a borrow to change is now written through, as Rust's `*b = n`.
- An item read by its index and given to a function that reads it, `(size
  (get v 0))`, was dropped as the call ended when its type has a `drop!`,
  and again when the vector was. It is the vector's, and is dropped once.
- Seven causes an audit against rustc found, each a program Rust refuses
  that ran. A borrow of a value made in a call, given to a parameter written
  `Ref<T>`, or made by `clone`, `pop!` or `replace!`, was kept after the
  form. `set!` of a vector of borrows to change let a borrow lent on from it
  live on. A name a fn keeps its argument in counted as unused while the fn
  was still called. A fn whose type names a borrow went where a `(fn ^static
  ..)` is asked for, and could be woven. What a parameter taken for good
  that holds a `Ref<mut>` points at was not followed by the caller, nor held
  to its source names. A `match` in a fn took what a captured name holds on
  every call, copying it or running its `drop!` again.
- A fn read out of a struct by a pattern is woven: `(match j (Job :go g)
  (weave g))`. It was the error `a woven fn cannot hold a borrow`, of the
  struct it was read from. The abaism has a share of the fn, which holds
  what the fn holds.
- A fn with a `mut` parameter could put a borrow it captured into the value
  it was lent, and the caller did not count it: `(def f! (fn [o] (push! o
  r)))` then `(f! out)` left `out` holding `r` after what `r` borrows was
  dropped. A value lent to a fn to change now keeps what the fn holds.
- A whole value with more than one source name written through a borrow to
  change, as `(set! p (Pairing :left l :right r))` on an item of `each!`, is
  checked side by side. It was refused with `the checker cannot tell which
  source name`. A borrow with a source name matched out through a borrow to
  change points where the stored borrow does, not into the place.
- An item by its index is the item in three more places where Rust's
  `nums[0]` is: as an argument of a generic function when another argument
  says the type, `(> (get nums 0) 0)`; as the first branch of an `if` whose
  other branch is of the items' type; and matched against values, `(match
  (get nums 0) 1 .. _ ..)`.
- A fn with no contract that returns `(Err e)` early and ends with `(Ok a)`
  has the result type the two make between them, as Rust works `Result<i64,
  &str>` out. It was refused with "a fn with no contract cannot return
  early".
- A generic struct may hold a borrow: `(contract View<^a T> (struct
  [items:Ref<^a Vector<T>> at:i64]) ..)`, Rust's `View<'a, T>`. Writing its
  type with a source name and a type, `View<^a T>`, said "`View` takes 1
  type", and making one, `(Wrap :item x)`, did not lend `x` to the field.
- A field that is a borrow, copied out through a borrow to change, points
  where the stored borrow does: `(put! p :it (get p :other))`, Rust's `p.it
  = p.other`, was refused with "would hold a borrow of itself", for a
  `Ref<mut>` name, an `each!` item and a `match` arm name. A call that reads
  one side of a vector of two-source structs, or of one given with `own`,
  borrows only that side.
- A name that a fn changes may come back holding what the fn's other
  captured names hold: `(var f (fn [] (push! seen r)))` left `seen` holding
  the borrow `r` after what `r` points at was dropped, and the program ran
  and read it. `seen` is taken to hold it from where the fn is made.
- A function is held to the source names of what it is lent to change, as
  Rust holds it. `(defn mix! [p] (put! p :left (get p :right)))`, with `p` a
  `mut Pairing<^a ^b>`, ran: it moves a `^b` borrow under `^a`, and Rust
  refuses `p.left = p.right`. It is refused where it is written now, through
  `put!`, `push!`, `set!`, a field of a field, an `each!` item, a `match`
  arm and a call. In return the caller keeps the sides of what it lent
  apart, so `(add! v a b)` then a read of the left side no longer counts as
  a borrow of `b`.
- A struct with two source names is followed side by side through more
  shapes, so a contract that names both, as `Pairing<^a ^b>`, takes a result
  worked out by `if`, `match` or `do`, one inside `Some`, `Ok` or a vector,
  one held in a `var` that is set again, put to or pushed to, one changed
  through a field, as `(put! (get u :p) :left s)`, and one that holds
  another such struct. Each was refused with "the checker cannot tell which
  source name each borrow in this result is under". A result with the sides
  swapped in any of these shapes is still refused.
- A fn kept under a fn type written on its name is of that type: `(var
  five:Counter (fn [] 5))`, with `Counter` a `(fn mut [] i64)`, could not be
  lent where a `mut Counter` is asked for. A fn with no contract may return
  an `Option` or a vector of borrows early. A cursor to a Copy item is
  pointed elsewhere by a call that gives a borrow to change, `(set! cur
  (slot! nums 2))`, where it was read as a write through the cursor. And a
  cursor's old borrow ends at its last use before a form of the same block
  points it elsewhere, so `(def nxt:Ref<mut V> (get rows 2)) (set! cur nxt)`
  is taken.
- A borrow to change that a function put into another value lent to it,
  `(defn aim! [o v] (set! o (Some v)))`, kept pointing at the function's own
  slot after the call: a later write through it went to another value, or
  crashed. The checkers accepted the program, which is correct. It points at
  the caller's value now.
- Five holes from the second audit of 2026-11-17, each a program that ran
  and read a value after it was dropped, or held two borrows to change one
  value. A struct with two source names, lent to a function to change, was
  still taken to keep its sides apart afterwards. A fn could put a borrow of
  its own argument into a holder it captured: `(fn [x:Res] (push! seen x))`.
  A fn that changes a name from around it could give back a borrow of that
  name, then change it on the next call. A cursor was let go of what it
  pointed at while its new target was worked out, when that work could leave
  by `break`. And an `Option<Ref<mut T>>` pointed by a function at another
  argument borrowed it only to read. All are refused now, as Rust refuses
  them.
- `(get v i)` was the item only in some of the places where the item's own
  type is asked for. It is now also the item as an argument to a function
  that reads or copies one, `(size (get ws 1))`; as the condition of an
  `if`; as an operand of `+ - * / %`, `<` and `==`, on either side, `(+ (get
  nums 0) (get nums 1))`; in `len`; and out of a vector of borrows, `(def
  w:Ref<str> (get out 0))`, where it is a copy of the borrow held.
- Correct programs the second audit of 2026-11-17 found refused, four of
  them by rules tightened the day before. A value taken out of one field of
  a struct and put into another, `(match (pop! (get p :input)) (Some t)
  (push! (get p :stack) t) None nil)`, was refused as a borrow of the struct
  by itself. A fn taken out of a holder could not go into another holder, or
  back into its own. `replace!` refused any part whose type holds a borrow.
  A value made for the condition of an `if` lived through the branch, so
  `(if (empty? (view v)) (push! v 1) nil)` was refused, and its `drop!` ran
  after the branch: it is dropped once the condition is worked out, as in
  Rust. And a named borrow put into a parameter's field, then read back and
  given as the result, was refused.
- A borrow with a source name, read out of a vector or a struct that holds
  it, was tied to the vector: `[Vector<Token<^s>>] Option<Ref<^s str>>`
  giving `(text-of t)` for an item `t`, and `[Index<^a>] Option<Ref<^a
  str>>` giving an item of `words:Vector<Ref<^a str>>`, were refused as
  borrowing the parameter. A named borrow copied out points where the one
  held did, as Rust's `&'s str` out of a `&Vec<Token<'s>>` does. A borrow of
  what the vector itself owns still borrows the vector.
- A `var` that holds an `Option<Ref<mut T>>` could not be set from a name of
  a pattern: `(match s Shelf/Bare nil (Shelf/Holding it _) (set! found (Some
  it)))` was refused, as `found` would keep a borrow of the match's own name
  for the value. It is a pointer, as a `var` that holds a `Ref<mut T>` is:
  set to another, it borrows what that one points into.
- A borrow to change given back from a `match` inside a `match` was refused
  when another arm gave `None`: the `None` was judged as a borrow that
  points nowhere the checker could follow. A value written out gives no
  borrow.
- A cursor could not be pointed at another item of what it already points
  into: `(set! cur (get rows 1))` after `(var cur:Ref<mut Vector<i64>> (get
  rows 0))` was refused, as `rows` was still borrowed by `cur`. What a
  cursor pointed at is let go as its new target is worked out, when that
  does not go through the cursor, as in Rust's `cur = &mut rows[1]`.
- A struct with two source names kept its sides apart only when it was made
  in place and read through a function. It does so now when a call gives it,
  `(def p (make a b))`, and when a field is read straight out of it, `(def
  r:Ref<str> (get p :right))`: the borrow is of what is under that field's
  name alone.
- A value of a type that has a `drop!` and holds itself was not dropped all
  the way down: a `Tree` with `kids:Vector<Tree>` had its `drop!` run for
  two levels and no more, and a variant such as `(Cons i64 List)` for one. A
  variant with a `drop!` of its own, kept in one block, never dropped what
  its case held. Each value's `drop!` runs now, then what it holds is
  dropped, at every depth, in Rust's order.
- A hole from the audit of 2026-11-17: a value's type was trusted for which
  source name a borrow is under. A function could say its result holds `^a`
  and give back what is under `^b`: `(defn pick [x y] (Tok :text y))` for a
  `Tok<^a>`, a two-source struct made with its sides swapped, a vector
  written `Vector<Ref<^a T>>` holding both, and, when a contract wrote a
  struct with other names than the struct's own, simply the wrong field. The
  caller then read a value after it was dropped. A struct's fields are now
  read under the names its type is written with; only a part read out of a
  parameter nothing was put into is taken at its type's word; and a struct
  result with two source names is checked side by side. Where its sides
  cannot be told, the result is refused.
- Four holes from the audit of 2026-11-17, each a program that ran and read
  a value after it was dropped or changed. A value made for a call in a
  branch of an `if` is dropped as the branch ends: a borrow of it could
  leave the branch, or be kept by a name outside. A cursor pointed at a
  holder made after it put borrows into the holder that the holder did not
  keep. A value put into a place could borrow that place: `(set! n (Node
  :kids [n]))`, `(push! ns (Plain :kids [(get ns 0)]))`. And a fn made with
  `own` in a loop took the same name each round. All are refused now, as
  Rust refuses them.
- A borrow last used in what a `match` matches was held through the arms:
  `(match x "a" (push! v "c") _ nil)` with an `x` that borrows `v` was
  refused, and so was a parser that peeks at a token, matches on it and
  moves on. It is done before the arms run now, as in Rust. And a name of a
  pattern that its arm never uses borrows nothing in the arm.
- An item read by its index on the way to a part of it was refused: `(get
  (get people a) :age)`, `(len (get (get people 0) :tags))` and `(def
  n:Ref<str> (get (get people 1) :name))`. It is the item where it is, as
  Rust's `people[a].age`, and panics when there is none. And `(get v i)`
  where a Copy value of the items' own type is asked for is the item, as
  `let x: i64 = v[i]`: `(def x:i64 (get v 1))`.
- An item of a vector of structs, inside an item of another vector of
  structs, changed where it is, was written to the wrong place or crashed:
  `(put! (get (get (get rows 1) :cells) 1) :n 0)` put `0` where the `cells`
  vector was, `each!` inside `each!` over such vectors panicked, and a
  search of a tree with `kids:Vector<Node>` changed the wrong node. The
  checkers accepted these; the evaluator stopped one vector short. They are
  changed where they are now.
- A fn that changes a name from around it, with something else wrong in it,
  reported that the name cannot change in place of what was wrong.
- A fn that changes a number it captured could not give that number back:
  `(fn [] (set! n (+ n 1)) n)` was refused as unable to change `n`. The name
  stands for the number around the fn, as the `n` of Rust's `|| { n += 1; n
  }` does.
- A result with one of a struct's two source names borrowed everything the
  struct held: `(left-of p)` with `[Pairing<^a ^b>] Ref<^a str>` was refused
  when what `^b` names ended first. A struct made in place keeps apart what
  it borrows under each of its source names, until it is changed, so the
  result borrows only what is under the names it has, as Rust's `fn
  left_of<'a, 'b>(p: &Pairing<'a, 'b>) -> &'a str` does.
- A `Ref<mut>` name given to another name could still be written through
  with `set!`, so two names could change one value: `(def other:Ref<mut T>
  keep) (set! keep x)` ran. It is refused now, as a use after a move
  (E0022).
- A `Copy` item matched out of `(get v i)` and lent on, as `(match (get v 0)
  (Some x) x None other)` for a `Ref<i64>`, borrows the vector, where it was
  refused as a borrow of the arm's own `x`.
- A borrow of a `Copy` part given inside an `Option` was refused:
  `Option<Ref<i64>>` as the result of `(get v 0)`, of `(Some x)` in a
  `match` arm on a lent value, and of `(return (Some x))` inside an `each`.
  A read-only borrow is kept as its value, so a `Copy` value goes where a
  read-only borrow of one is held; and a `Copy` name a pattern copied out of
  a lent value, lent on, borrows that value, as Rust's `x` there is a `&i64`
  into it.
- A `match` on a lent value whose arm has an error of its own reported
  "giving away would copy" for the matched value in place of the arm's
  error.
- Correct programs from the third audit of 2026-11-16 that were refused. A
  `match` written straight on a field, `(match (get b :items) (Some v)
  (push! v x) None nil)`, lends that field and may change it, and leaves the
  struct's other fields free. A borrow last used in the value put into a
  place is done before the place changes, as in Rust's `v.push(x.clone())`:
  `(push! v (clone x))`, `(put! v 1 (clone x))` and `(set! v [(clone y)])`
  with an `x` that borrows `v`, and `(put! (get s :counts) 0 (+ (first (get
  s :counts)) 1))`. `(get v i)` given where a `Ref<T>` is asked for is the
  item where it is, as `&v[i]`: in a branch of an `if`, as a function's last
  form after others, and in `(def x:Ref<str> (get v 1))`. And a name used
  again for another value in a later block no longer keeps an earlier borrow
  alive.
- A `loop` with no `break` of its own gives no value, as Rust's does: a
  function whose last form is such a loop, left only by `return`, was
  refused as giving `nil`. And an item read out of a vector that a struct's
  field borrows, as `(get (get v :items) i)` with `items:Ref<^v
  Vector<str>>`, borrows what the field points at, not the struct: giving it
  back as `Option<Ref<^v str>>` was refused.
- Three more holes from the fourth audit of 2026-11-16. A `drop!` ran on a
  copy of its value, so a part it took out was dropped twice and a part it
  added was never dropped: it is lent the value itself now, as Rust's
  `Drop::drop(&mut self)`. A fn that changes a `var` from around it, run by
  a dread, wrote to the wrong place, as a dread runs on a stack of its own:
  a dread's fn that may change a name from around it is refused (E0031). And
  a top-level `var` that was put a borrow of a top-level name by a function,
  as `(push! rs (look))`, did not keep that function from being cleared, and
  then the name: it does now (E0013).
- A struct written with a source name of a contract's own, as `Watcher<^a>`,
  keeps its impls. Its `drop!` never ran and its `show` was the built-in
  one, because impls were found by the type as written; and the first
  spelling a function used decided the drop of every value of the type
  there.
- A name given away on some paths only may still hold its value, and so its
  borrows. `(if c (eat-w w) nil) (eat n)` let `n` go while a `w` with a
  `drop!` still watched it on the path that kept `w`; the same through a
  `match` arm, a round that leaves a loop, and top-level names. Only a name
  given away on every path has let its borrows go.
- Four borrow holes from the fourth audit of 2026-11-16. A borrow of a
  holder of borrows that was not read straight from a name borrowed nothing:
  one given through a `do` or a `match` did not lock the name, and one of a
  value made in the call could be given back. A function could give back, or
  keep in a holder, a borrow of a parameter under a source name the
  parameter only carries for what it holds, as `(defn word-of [t] (same (get
  t :word)))` with `[Tok<^a>] Ref<^a str>`. A holder with a `drop!` could
  take a borrow of a name made after it in the same block, which is dropped
  first. And a `Ref<mut>` result that was a field of what a call gives
  stopped the checker with an internal error; it is accepted now.
- A source name says what a borrow points into, not what type it is. A
  borrow fits where one with a source name is asked for inside an `Option`
  or a `Vector` too: `Option<Ref<^s str>>` as a result, and a
  `Vector<Ref<str>>` lent to a `mut Vector<Ref<^a str>>`, were refused as
  the wrong type. A function may give back a borrow its parameter holds, as
  `(defn source-of [s] (get s :src))` with the result `Ref<^s str>`.
- A value whose type one branch cannot say takes it from the other, as Rust
  works it out: `(if c (Some 1) None)`, `(if c [1] [])`, `(if c (Ok 1) (Err
  "bad"))` and `(match x None [] (Some n) [n])` needed a type written on the
  name. A `match` whose arms give back a part of an owned value, bound to a
  name with no type, takes the value, as Rust's `let n = match a { Dog(n) =>
  n, .. }` does: the name was a borrow, and could not be given away. A name
  that is to be a borrow says so: `(def n:Ref<str> (match ...))`.
- A place that goes into a field and then into an item, as `(push! (get (get
  g :edges) 0) 1)` and a function that gives `(get (get s :items) 0)` as a
  `Ref<mut>`, stopped the evaluator with an internal error when the struct
  was a var, a `mut` parameter or a top-level name. It runs now.
- A generic impl of Show or Repr, as `(impl Show Pair<T> [T] ...)`, written
  after code that already shows one of its types, is used by that code too,
  as an impl for one type is.
- A function that gives a `Ref<mut T>` may give the one another function
  gave it, or work out which to give with an `if` or a `match`, as Rust's
  `fn second(items: &mut Vec<Item>) -> &mut Item { first(items) }` may:
  `(defn second! [items] (first! items))` was refused. The borrow checker
  still refuses one that points into a name of the function's own.
- An impl of Show or Repr is used by code checked before it was written. A
  function that shows a `Res`, checked first, used to keep the built-in text
  after `(impl Show Res ...)`, while new code used the impl. Each struct,
  variant and enum now has one slot its `show` and its `repr` are called
  through, so every use sees the impl once it exists.
- `each!` borrows the vector to change for the whole loop, as Rust's `for
  row in rows.iter_mut()` does: the vector could be set or grown later in a
  round, and the loop went on over another vector. It also goes over a
  field, `(each! [row (get g :rows)] ...)`, which was refused. A borrow made
  through a `Ref<mut>` that a block made points into what that one points
  into, and outlives the block. A borrow of one field of a top-level struct
  leaves its other fields free, as for a local.
- A borrow points into a binding, not a spelling. A second name spelled the
  same as the one a `Ref<mut>` points into hid where a borrow pushed through
  it went, so a function could leave a borrow of its own local in the
  caller's vector: `(def r:Ref<mut ...> out) (def out 5) (push! r local)`.
  It is refused now (E0030).
- A borrow made late in one round of a loop is held as the next round
  begins, as in Rust. `(for [i 0 2] (eat b) (set! b ...) (println (get at
  :name)) (set! at b))` read a `b` that the second round had already given
  away. The loop's body is checked again with what a round ends holding,
  until a round starts with nothing new.
- Borrows through a type that carries a source name, as `Token<^src>`, are
  followed. A borrow with no source name of its own, as the result
  `Ref<Token<^src>>` and a borrow of an item of a `Vector<Token<^src>>`,
  borrows the argument itself: the vector could be set, emptied, or lent to
  change twice under it. And a holder the caller lent, as `mut W<^a>`, keeps
  only what a parameter with that source name gives: `(defn set-who! [w n]
  (put! w :who n))` with the contract `[mut W Noisy]` is refused (E0031), as
  Rust refuses `w.who = n` when the lifetimes differ.
- A borrow into a `@copy` value is followed. `(def a:Ref<i64> (get pt :x))`
  borrows `pt`, so `(put! pt :x 9)` under it is refused (E0030); it used to
  be a stale read. A Copy parameter is copied in, so a function cannot give
  back a borrow of one (E0031): take it as `Ref<Point>` in the contract, and
  a named value is lent to it, as Rust's `px(&pt)`. A `(panic ...)` arm in a
  function that gives a `Ref` is no longer refused.
- A value with a `drop!` of its own uses what it borrows when it is dropped,
  as in Rust: its borrows last until its scope ends or it is set again, not
  only to the last place its name is written. `(def w (Watcher :who n)) (eat
  n)` let `drop!` read an `n` that was gone; it is refused now (E0030).
- Two borrow holes from the second audit of 2026-11-16. A `set!`, a `put!`
  and a `push!` checked that the place was free before its new value was
  worked out, and not after, so the value could borrow the place: `(set! n
  (do (push! rs (peek n)) new))`. And only a call held what an earlier
  argument borrowed while a later one was worked out: a struct or vector
  written out, a built-in, `==`, and a fn called where it is made did not,
  so `(Both :look n :size (take n))` gave `n` away under a borrow of it.
  Each is refused now (E0030).
- A borrow of one field of a struct leaves its other fields free, as in
  Rust. `(each [n (get s :names)] (put! s :chars ...))` goes over one field
  and changes another; `(def x:Ref<mut ...> (get o :x))` and `(def y:Ref<mut
  ...> (get o :y))` live together; `(both! (get o :x) (get o :y))` lends two
  fields to change in one call. The same field twice, or a field and the
  whole struct, still conflict (E0030). It used to lock the whole struct.
- A `match` on a name takes the value arm by arm, as in Rust. An arm whose
  pattern names a part takes the value; an arm that names none leaves it
  whole, to use or give back: `(match e (Expr/Neg x) x _ (Expr/Neg e))` was
  refused as a use of a moved `e`. A value with a `drop!` that no arm takes
  is no longer dropped by the match: it stays with its name.
- A value made for a generic call, a generic struct or a variant case is
  dropped when a later argument leaves with `return`, `try` or `break`, as a
  plain call's is: `(keep (mk 1) (if c (return 0) 1))` used to leave the
  first value never dropped.
- An impl of Drop written after code that already lets the type go is
  refused (E0012): that code was checked to drop a value of the type with no
  `drop!`, so the impl would not run for it. Write the impl before the first
  function or value that uses the type, or `(clear Type)` and define it
  again. It used to be accepted, and the earlier code never called `drop!`.
- A function that gives a `Ref<T>` may work out which borrow to give, with
  an `if`, a `match`, a call or a `return`, as Rust's `fn longer<'a>(a: &'a
  str, b: &'a str) -> &'a str` may: `(defn longer [a b] (if (> (len a) (len
  b)) a b))`. It used to be a parameter or a `get` chain only. The borrow
  checker follows what the result points into: a name of the function's own,
  a parameter it took with `own`, and the wrong source name are refused.
- A `var` from outside a loop can be given away in the loop when it has a
  value again by the end of each round, as in Rust: `(push! out chunk) (set!
  chunk [])`, and a `match` that takes it with an arm that sets it. A round
  that ends, or starts again with `continue`, with the name still given away
  is refused (E0022) at the move. A round that leaves with `break` leaves
  the name given away after the loop. A `match` whose arms all give a name a
  value again no longer counts it as moved.
- Two names spelled the same are two names to the borrow checker. A second
  `(def item ...)`, or a name of a block's own, no longer keeps the first
  one's borrow alive: `(def item (get v 0))`, a use, `(push! v "c")`, then
  `(def item (len v))` was refused.
- Five error messages said the wrong thing. Changing a parameter that is
  only lent said "made with def, not var"; it says to mark it `mut` in the
  contract. A top-level name that holds a borrow said the borrow ends at its
  last use; it says to `clear` it. Changing a part, as `(push! (get s
  :items) x)`, said "put it in a var first", which copies; it names
  `replace!`. A var moved in a loop names `replace!` too. And another
  module's private name, written out in full, is called private.
- Five more checker holes: `clear` let go of a name a function of an impl
  still called; an impl for every type, `(impl Equal T [T] ...)`, replaced
  the built-in `==`, and `(impl Show i64 ...)` was accepted and never used;
  a private name of another module could be reached by its full path,
  `(mod/hidden)`; and in a function that gives a `Ref`, a parameter called
  `get` was taken for the built-in.
- A type written on a name was ignored wherever the checker already had one:
  `(defn twice [n:str] ...)` under a contract of `[i64] i64` was accepted. A
  parameter's written type must now agree with its contract (E0014); a
  pattern's name and a `set!` target take none (E0019). A pattern inside a
  pattern, as `(Some E/A)` or `(Expr/Num 0)`, is refused with a hint where
  it used to bind an odd name or fail without one. The `?` and `!` naming
  rules hold for every `def` now, not only for names with a contract.
- Values with two owners or none: a struct pattern or a struct built with
  one field named twice; a `send!` that left the sender holding what it
  sent; a `Ref` result that pointed into a parameter the function took with
  `own`; the last value of a loop round, a value made for a generic function
  that only reads it, and a `select` result read from a name, which were
  dropped twice or never.
- Three ways an accepted program crashed Aba itself. `Chan<T>` or `Dread<T>`
  in a generic contract kept its `T` unfilled, so a value taken from it was
  `nil` under another type. A type could be cleared and defined again while
  a trait or an impl still used the old one. And a struct could be named
  `Ref`, where its impls met those of a borrow. The first is filled in now;
  the other two are refused (E0013, E0012).
- A borrow ends right after the last part of the code that mentions its
  name. It used to last to the end of the form of its own block, so a borrow
  read only in the test of an `if` or a `when` still locked the branches,
  and a name made by `let` locked its whole body.
- More borrow holes: a borrow could cross a function on a channel, or in a
  fn the function wove; a `Ref<mut>` to a vector of borrows could be given
  one the caller did not see; a struct or a variant with a fn or a dread in
  a field hid what that borrowed; a read-only borrow made through a
  `Ref<mut>` did not lock it; and a `set!` in a branch that did not run
  freed what the name borrowed.
- Five borrow holes around calls and results. A var lent to a `mut`
  parameter could also be read, borrowed, captured or given away by another
  argument of the same call. An early `return` could give back a borrow of a
  local. A `fn` with no contract could give a borrow of its own local, or of
  a value it took. A function could push a borrow of its own local onto a
  vector it was lent. A struct result such as `Token<^a>` lost its source
  name, so the caller locked nothing, and the function could borrow a
  parameter the contract did not name. Each is refused now (E0030, E0031 or
  E0022).
- A function could be cleared while a fn it made, or the function itself,
  was still kept in a top-level vector or channel; calling the kept fn then
  panicked. A top-level name that can hold a fn now keeps in use what the
  form that changed it names, so `clear` refuses (E0013).
- A function whose contract gives back a `Ref` dropped none of its own
  values: not a local, not an `own` parameter, not at an early `return`. A
  value with a `drop!` made in one was never dropped. They are dropped as in
  any other function now.
- A `match`, or an `each`, on a borrow took the value apart as if it owned
  it: an arm could give a part away, so a value with a `drop!` was dropped
  twice, and through a `Ref<mut>` the wrong arm could run. It lends now, as
  it does for a name. A `match` on a block or an `if` takes what that gives,
  as Rust's `match { a }` does.
- A name made in a branch of an `if`, as `(if c (def x 1) nil)`, stayed in
  reach after it. When the branch had not run, the name read whatever was
  left in its place, and could crash Aba. It ends with its branch now, and
  what it holds is dropped there.
- A read-only borrow no longer outlives what it points into. Twelve ways
  let one, each harmless only while a borrow is read as a copy: a dread
  or a `fn` given back, a block's value used at once, an item taken from
  a vector of borrows, a name a `match` made, a channel, a `set!` or
  `push!` from an inner block, and a function that put one into a value
  it was lent. A borrow of a struct's field now borrows the struct, and
  one read from either branch of an `if` borrows both names.
- A call can no longer change a top-level `var` while a borrow of it is
  held. Eight ways did, each stopped only by a panic as it ran: a function
  called before its `defn`, one that calls itself, one passed as a value,
  a `fn` made beside the borrow, a `fn` parameter, the function the borrow
  was passed to, a `drop!`, and a resumed dread. All are refused before
  they run, by the two rules under Changed.
- A `push!` through a borrow of a `Vector` field of a struct in a vector,
  as `(get (get people i) :tags)`, crashed; it pushes onto that field.
- The borrow checker closes holes that let a program crash Aba or read a
  value that was gone, as rustc refuses the same shapes:
  - a `Ref<mut>` can no longer leave the block that owns what it points
    into through an inner block that drops something, or a `select`;
    `` `w` does not live long enough ``.
  - two borrows of one place in one call, such as
    `(swap-in! (at! v 0) (at! v 0))`, are
    `` `v` is borrowed by an earlier argument ``.
  - a borrow made from another borrow keeps what that one borrows.
  - a read-only borrow kept in a vector, a variant, a `fn` that captured
    it, or a channel it was sent on still borrows what it points into;
    `set!` of a name that holds a borrow borrows what the new value does.
  - a call of a function defined before a top-level borrow or move is
    checked against it: `(shrink)` that pops the top-level `v` while
    `(def r (at! v 2))` holds it is `` `v` is borrowed by `r` ``, and a
    function that reads a top-level name given away since is
    ``error[E0022]: `x` was moved`` at the call, not a panic.
  - a function cannot give back a borrow of its own local inside a value,
    as a `Vector<Ref<i64>>`, an `Option<Ref<i64>>` or a `fn`:
    `` `w` does not live long enough ``.
  - a borrow of a value with a `Drop` impl cannot be given away, which
    dropped it twice: ``giving away a borrow would copy a `Noisy` ``.
  - each `select` case is a branch: a `set!` in a case that may not run
    no longer makes a moved name usable, and each case may move the same
    name.
  - a `set!` in a loop body no longer makes a name moved before the loop
    usable after it, since the body may stop first.
  - a move in a branch that leaves, as `(if c (return (eat x)) nil)`, no
    longer counts after the branch.
- An empty `Bytes` reaches C as `NULL`, not the dangling pointer `0x1`
  Rust keeps for an empty buffer.
- A `:blocking` C call whose job panics no longer takes its worker thread
  with it. The count of workers stayed up, so after `ABA_THREADS` such
  panics no blocking call ran again.
- A dread dropped while paused drops the values its live locals hold, in
  each call it paused in, innermost first, as Rust drops a future it never
  polls again. They used to be lost, even after `(clear d)`. The drops run
  when the form that let the dread go ends.
- A value with a `Drop` impl made in a call's argument, a vector item or
  a struct field is dropped when a later one leaves by `return`, `try` or
  `break`, as Rust drops a call's temporaries. `(two (Noisy) (return nil))`
  never dropped its `Noisy`.
- `(clear name)` is ``error[E0013]: `f` is used by a dread that has not
  ended`` while a dread or abaism made by a form that used it still
  lives. Clearing it used to make the abaism panic with
  `this name has no value here` when it woke.
- In the REPL, a copy of a generic function made by a form that then
  fails the borrow check is made again at its next use. Every later call,
  such as `(first-of [3 4])`, used to panic with
  `this name has no value here`.
- `set!` through a `Ref<mut>` drops the value it replaces, as `set!` on a
  name does; a value with a `Drop` impl was never dropped.
- In the main file and the REPL, a name of your own hides one a `use`d
  module exports, whichever is written first, as spec 13.2 says. A
  `(def go ...)` after `(use m)` used to be accepted while `(go)` called
  `m/go`, and your own name over two modules' was `E0033`.
- A native module that calls a callback again while a callback from the
  same call still runs gets an `Err`. It used to make a second `&mut` to
  what runs the callbacks, which is undefined behaviour.
- `aba FILE` and `aba --eval` exit 1 when a `drop!` panics as the program
  ends and its top-level values are dropped; they exited 0.
- When the system refuses the deep stack Aba runs on, as under a tight
  memory limit, forms and shown values may nest 256 deep instead of
  10,000, so deep code is `error[E0032]: forms nested too deep` rather
  than a stack overflow that aborts Aba.
- One macro expansion that would make more than 100,000 forms, such as a
  template with 2,000 copies of a large argument, stops with
  `error[E0032]: a macro grows without end` while it is filled. It used
  to fill memory and abort Aba before the limit was checked.
- An alias whose type is over 4,096 characters written out, as each of a
  run of aliases like `(alias Result<A1 A1>)` doubles the last, is
  ``error[E0019]: `A12` stands for a type too big to use``. Forty such
  lines used to fill memory and abort Aba.
- A C struct whose size would pass `isize::MAX` bytes, such as one with an
  `Array<u64 2305843009213693953>`, is ``error[E0019]: `Huge` is too big for
  C``, as rustc refuses it. Its size used to wrap to a few bytes and crash
  Aba when used.
- Dropping a long chain of values that hold the next through an iterator,
  a channel or a dread no longer overflows the stack and aborts Aba.
- Giving away a `mut` parameter whose type has no `Drop` impl gives a copy
  again, and no longer empties the caller's `var`.
- A vector or `str` handed to an `own` parameter and changed there is no
  longer copied whole at each call. Building a vector of 4,000 items by
  passing it from call to call took 3 seconds and 376 MB; it takes 0.02
  seconds and 5 MB.
- Giving away a top-level name that has a contract and no value no longer
  crashes Aba with `index out of bounds`: it panics with
  `this name has no value here`.
- A form that gives a value with a `Drop` impl away and then panics no
  longer lets the next use crash the REPL with
  `the checker makes a field access read a struct`: the name is moved.
- A `select` that took from one channel no longer counts as waiting on
  its other channels, so a later `send!` on one with no room waits for a
  real taker. An abaism that waits in a `select` many times no longer
  holds more memory each time.
- An abaism that waits after deep calls gives back the room they used:
  2,000 of them that each went 1,000 calls deep hold 37 MB, not 362 MB.
- Checking a form no longer slows down as a session defines more names,
  and checking a use of a struct no longer walks every field inside it
  again: a file with deep nested structs that took 2.5 seconds to check
  takes under 0.01.
- `(clear name)` no longer makes every generic function be checked again
  at its next call, only the ones that use the name.

- `nil` inside another value shows as `nil`: `(Some nil)` and
  `[nil nil]`, not `(Some )` and `[ ]`.
- A program that ends, or a form that fails, while a `:blocking` C call
  or a native module's own thread is still running no longer crashes
  `aba` with a segmentation fault: libraries Aba opens stay loaded until
  the process ends.
- A `:blocking` C call that cannot get a thread, as when peers hold
  every one, runs on Aba's own thread instead of stopping the program
  with a panic. `aba/time` starts its timer thread with the session, so
  a first `sleep` after the threads run out still waits.
- A native module's later result that cannot be read is a panic in the
  code waiting for it, not a wait that never ends.
- A dread resumed by hand gets its `:blocking` call's result on the next
  resume, instead of never within one form.
- A module from the library path reads its contract file only from the
  folder its own file is in, so a later `ABA_PATH` folder cannot add
  code to it. A contract file that imports a module with its own
  contract file still holds only contracts.
- `os/cwd` gives an `Err` for a folder whose name is not UTF-8, instead
  of a look-alike folder's path.
- `aba/collections/deque` stays quick when items are taken at alternate
  ends.
- `make build` stops with an error when it cannot find the alib
  checkout, instead of copying from `/aba`.

- Calling a function that has a contract and no `defn` yet is the panic
  `this name has no value here` every time. When another name had been
  made after the contract, it crashed Aba with `internal error: entered
  unreachable code`.
- A borrow of a module's top-level name is enforced inside the module as
  it is in a file run on its own. Reading the name while a `Ref<mut>` into
  it was live, and changing it after the borrow was handed to another
  name, were both let through; they are now
  `error[E0030]: ... is borrowed by ...`. A borrow in one module also no
  longer locks a name spelled the same in another file.
- A top-level value is away as a whole while a call holds part of it as a
  `mut` argument. Another abaism that reads, changes or sets it meanwhile gets
  the panic `this value is lent to a call that has not finished`. Before,
  shrinking it crashed Aba, and replacing it let the call write into the new
  value.
- `aba main.aba`, with no folder in the path, loads a native module from the
  folder the script is in. Before, the system looked in its own library
  folders first.
- `(hash x)` is keyed at random once for each run of Aba, as Rust's `HashMap`
  is, so nobody can pick keys that all land in one bucket of an
  `aba/collections` `Map` and slow it to a crawl. A hash now differs from one
  run to the next: do not store one or print it as a stable value.
- A borrow a generic function or a trait's function gives back locks what it
  points into, as one from any other function does.
- A `Ref<mut>` cannot leave the block that made what it points into: `(def r
  (do (var v [1]) (def inner (at! v 0)) inner))` is error `E0030`, as the
  direct form already was. This holds through a name made in the block, a
  generic function, a name also used outside, an `if` or `match` branch, and a
  call argument. Before, the borrow could change another value.
- A generic struct or variant cannot be given a `Ref<mut>` for a type
  parameter, as in `Box<Ref<mut i64>>`: that is error `E0031`. Before, the
  borrow could outlive what it pointed into and change another value.
- Macro calls inside one another cannot nest forms past the 10,000 limit a
  little at a time: that is error `E0032`.
- Calls through dreads resumed inside one another count toward the 10,000-call
  limit, so they end in the recursion panic instead of running Aba out of
  stack.
- A generic function that calls itself with types twice as big each time, such
  as `Result<T T>`, is error `E0019`, instead of filling memory.
- A generic impl whose bound needs itself, such as `(impl Foo T [T:Foo] ...)`,
  does not fit a type, so using it is error `E0025`. Before, Aba ran out of
  stack or memory looking for it.
- A generic impl whose function cannot be made for a type is that form's
  error. Before, Aba used the built-in `show`, `==` or `hash` without saying
  so, and could crash when the program ran.
- When the system has no thread left to give, `net/accept`, `net/connect` and
  `net/write` give an `Err`, `net/read-line` gives `None` and closes the
  connection, and `time/after` is a panic that says so. Before, Aba crashed,
  so peers holding idle connections could end a server.
- A type that holds itself, such as a list or a tree, uses a user's `Hash`,
  `Equal`, `Repr` and `Show` impls at every level. Before, a nested value
  ignored them, and hashing one crashed Aba.
- Dropping, comparing with `==` or hashing a value nested millions deep, such
  as a long linked list, no longer runs Aba out of stack.
- `os/read-all` and `fs/read-file` take at most 64 MiB. More is an `Err`,
  instead of a crash when memory runs out.
- `os/run` stops a program that writes more than 64 MiB and gives an `Err`,
  instead of filling memory until Aba crashes.
- An argument that is not UTF-8 is a usage error with exit code 2, instead of
  crashing Aba. The file `aba FILE` runs may still have any name.
- `fs/list-dir` gives an `Err` for a folder with a name that is not UTF-8,
  instead of a changed name that could be another file's.
- Tab in the REPL after a space wider than one byte, such as a pasted no-break
  space, completes the word instead of crashing Aba.
- A callback a native module kept is refused with an `Err` after the function
  that kept it panicked, instead of running some other Aba function.
- A number below the smallest i64 is `number too small for i64`, with that
  smallest value, instead of `number too big for u64`.
- `time/after` and `time/sleep` refuse a wait that is infinite or longer
  than a year with a panic that says so, instead of crashing Aba.
- `aba --eval ... | head` ends quietly when the reader closes the pipe,
  instead of crashing with "Broken pipe".
- `os/read-line` gives a line that is not UTF-8 back with replacement
  characters, instead of crashing; `read-all` already gave an `Err`.
- `net/read-line` takes at most 1 MiB for one line: a peer that sends more
  without a line end gets `None` and the connection closes, instead of
  filling memory.
- The REPL makes `~/.aba_history` readable only by its owner, and on its
  next start tightens one that an older `aba` left readable by others.
- Under a memory limit too small for the 1 GiB stack Aba asks for, Aba runs
  on a smaller one instead of crashing at start.
- A `mut` argument is moved out of its place only when the call starts, so
  `(add! acc (try (parse s)))` and `(f! items (len items))` work, and a
  `return` or a failed `try` among the arguments leaves nothing empty.
- Touching a name while it is lent to a call, or while a paused dread holds
  it, is a panic that says so, instead of crashing Aba.
- `clear` refuses a type while a value or a contract still has it, and a
  generic redefined after `clear` no longer runs copies made for the old
  definition.
- A `Ref<mut>` stays alive through a `fn`, `try` or `select` that mentions
  it, so what it points into cannot be popped under it.
- A `Ref<mut>` returned early with `return`, or from a `fn` with no
  contract, is checked to point into a parameter, like one at the end of
  the body; a `Ref<mut Vector<T>>` parameter reads through its borrow.
- Nothing nested without end crashes Aba: forms nest at most 10,000 deep,
  a type 64 deep, a macro's expansions make at most 100,000 forms, and
  printing stops at 10,000 values deep with `...`. Each is error `E0032`.
- Checking `(+ 1 (+ 1 ...))` nested thousands deep takes linear time, not
  quadratic.
- A native result that does not fit its `Chan<T>` is a panic, instead of a
  `nil` of the wrong type arriving on the channel.
- A diagnostic on a very long line shows the part around the problem.
- `(contract E (enum []) "...")` is reported at the user's form, not in a
  built-in module.
- A read-only `Ref<T>` passes where a `T` argument is wanted, as it already
  did in `+` and `==`: `(twice (first words))` no longer needs a copy.
- `(+ 1 (break))` and `(+ 0 (return x))` check: an argument that never
  gives a value no longer decides the type of the others.
- Each branch of an `if` or a `match` may move the same name, as only one
  runs.
- A module can no longer define a name a built-in has, such as `push!`.
- A name ending in `!` or `?` can take type parameters: `insert!<K V>`.
- `each` lets its item move, as each round has its own: `(each [x items]
  (push! out x))` no longer says `x` moves inside a loop.

### Changed

- A `Ref<mut T>` can no longer be captured by a `fn`, kept in a struct
  field, a vector, an `Option`, a `Result`, a channel or a dread: it is a
  parameter, a result, or a local made from one, so the checker can always
  tell what it points into. Read-only `Ref<T>` is unchanged.
- Aba compiles each function to instructions and runs them in one loop, not
  by walking the tree: calls are about six times faster.
- A value of a module's struct, enum or variant prints with the type's own
  name: `(Value/Int 3)`, not `(aba/value/Value/Int 3)`.
- Building Aba needs a C compiler, for libffi.
- The repo is a Cargo workspace: `crates/aba-rs` is the small crate a
  native module depends on. `make test` and `make lint` cover every crate.

- The language follows the syntax notes. Contracts have no arrow:
  `(contract double [i64] i64 "doc")`. `==`, `!=` and `not` replace `=`;
  `nil` replaces `void`; text literals are `str`.
- Every name is resolved before it runs, so calls are about four times
  faster.

### Added

- `make deploy [local|system]` builds and installs Aba so it can run from
  any directory. Use `make deploy local` for your user or `make deploy
  system` for everyone; omitting the argument selects local.
- Abaisms wait on the world: `aba/time` gives `after` and `sleep`, and
  `aba/net` gives TCP (`listen`, `accept`, `connect`, `read-line`, `write`,
  `close`). A wait pauses only the abaism that waits.
- A native module's function can give back `aba_rs::Later<T>`, Aba's
  `Chan<T>`, and finish it later from any thread, such as a tokio task.
- `String`: text that grows in place, `(var s (String))` and
  `(push! s "more")`, read back with `(str s)`. `aba/text` builds its text
  on it, a quarter of the memory of a `Vector<char>`.
- `aba/os`: `args`, `read-line`, `read-all`, `env`, `cwd`, `print-error`,
  `exit`, `time` and `run`. `aba FILE ARGS` passes the arguments on.
- `aba/collections`: `Map` (a hash map), `Deque` and `Heap`, written in
  Aba, and the contract file for `Set`, whose bodies are left to write.
- The `Hash` trait, `(hash x)`, built in for whole numbers, `char`, `bool`,
  `str`, enums and collections of them, and field by field for a struct or
  variant marked `@hash`.
- Contract files: `queue.contracts.aba` beside `queue.aba` is the module's
  public interface, and importing the module fails, listing what is
  missing, until it defines every function the file promises.
- `(close! ch)` closes a channel, `(each [x ch] ...)` takes until it is
  closed and empty, and `select` waits on several channels and runs the
  first case that is ready, or a `_` case when none is.
- Abaisms, Aba's goroutines: `(weave (fn [] ...))` starts one, and they
  talk over channels: `(chan)` or `(chan 16)`, `(send! ch x)` and
  `(take! ch)`. Many run on one thread; waiting with nothing left to wake
  it is a deadlock, which panics.
- Dreads: `(dread (fn [] ...))` makes a function that can pause with
  `(yield)`, from any depth of calls, and `(resume f)` runs it until it
  pauses, giving `None`, or finishes, giving `Some` of its result.
  `(done? f)` says whether it has finished.
- Callbacks: a native module's function can take an Aba function, as
  `aba_rs::Callback`, and call it while its own call runs.
- Handles: a native module gives Aba Rust values of opaque types, listed
  in `types { ... }` and passed as `Handle<T>`, and drops each one when
  Aba no longer holds it. `(clear name)` now lets go of the value too.
- A struct or variant may hold itself: `(contract Tree (variant Leaf (Node
  i64 Vector<Tree>)) "doc")`.
- The stdlib module `aba/value`: `Value`, a value whose shape is known only
  when the program runs, with `kind`, `as-int`, `as-str`, `field` and the
  rest. It crosses to Rust as `aba_rs::Value`, and any enum or variant
  can now cross to a native function.
- Native modules: a Rust crate lists its functions in
  `aba_rs::module!`, builds as a `cdylib`, and `(import lib/hello)`
  loads `lib/libhello.so` when there is no `lib/hello.aba`. Each
  function's contract is made from its Rust types. A program embedding Aba
  gives a module the same way with `Session::add_module`.
- Extern: `@(extern "C" "libm")` on a contract binds it to a C function in
  a library, so Aba can wrap a C library with no glue code:
  `(contract cos [f64] f64 "doc")` is then `cos` from libm. C's narrow
  types such as `i32` and `usize`, `str` as `const char*`, the new `Ptr`
  type for `void*`, and `mut` parameters as out-pointers all cross.
  `@(extern "Rust")` binds a native function that a program embedding Aba
  gives with `Session::add_native`.
- The stdlib module `aba/fs`: `read-file`, `write-file`, `append-file`,
  `exists?`, `remove-file`, `list-dir` and `make-dir`, each failure an
  `Err`.
- A `defn` after a contract in a trait is its default, which an impl may
  leave out. An impl's functions can call each other, and themselves,
  through the trait.
- Generic impls: `(impl Show Stack<T> [T:Show] ...)` serves every
  instance of `Stack`, each getting its own copy as a generic function
  does.
- `(try x)` gives what an `Ok` or `Some` holds, or returns the `Err` or
  `None` from the function at once, like `?` in Rust.
- Macros: `(defmacro unless "doc" [cond & body] `(if ,cond nil (do ,@body
  nil)))`, with several `([params] template)` cases tried in order, `&
  rest` and `[a b]` in parameters, and `,x` and `,@xs` in templates.
  `when`, `unless`, `let`, `defn`, `and` and `or` are now macros written in
  Aba, in `aba/flow` and `aba/def`.
- The stdlib module `aba/vector`, written in Aba: `map`, `filter`, `fold`,
  `find`, `any?`, `all?`, `index-of`, `contains?`, `last` and `reverse`.
- Closures: a `fn` can use names from around it, which it keeps,
  read-only, as they are when it is made. A function type is written
  `(fn [i64] i64)`, and a `fn` passed to a generic function takes its
  parameter types from it: `(map v (fn [x] (* x 2)))`.
- Generics: `(contract first<T> [Vector<T>] Option<T> "doc")`, with
  bounds such as `T:Equal+Show`, and generic structs and variants such as
  `Stack<T>` and `Tree<T>`. A call works out its types from its arguments,
  or from where its result goes, and runs a copy made for those types, so
  it costs what a plain call costs.
- Text: `(str x)` turns a number, `char`, `bool` or `Vector<char>` into
  text, `(i64 c)` gives a char's code point, and `(char n)` gives a
  `Result`. The stdlib module `aba/text`, written in Aba, has `concat`,
  `repeat`, `join`, `split`, `starts-with?`, `upper`, `lower`, `chars`,
  `digit?`, `letter?` and `space?`.
- Modules: a file is a module, and only what its contract or trait marks
  `@export` is seen outside. `(import queue)` gives `queue/new`,
  `(import queue :as q)` gives `q/new`, and `(use queue)` gives `new`. A
  module runs once, and errors in it name its file.
- `aba FILE` runs a file, printing only what it prints, and exits with 1
  at the first failure.
- Traits: `(trait Area "doc" (contract area [Self] f64 "doc"))` and
  `(impl Area Point (defn area [p] ...))`. A call such as `(area p)` goes
  to the impl for its argument's type, found before it runs.
- Your own types can be `Equal`, `Comp`, `Show` and `Repr`: `@equal` on a
  contract, or an impl of `==`, `compare`, `show` or `repr`. `compare`
  gives the new `Order` enum, and `< > <= >=` are built from it.
- Enums, `(contract Direction (enum [North East]) "doc")`, and variants,
  `(contract Shape (variant (Circle f64) Empty) "doc")`, written
  `Direction/North` and `(Shape/Circle 1.0)`, and taken apart by `match`.
- The base types `u64` and `char` (`'a'`), the constants `true`, `false`
  and `nil`, and conversions `(i64 x)`, `(u64 x)` and `(f64 x)`, which give
  a `Result` when the value might not fit.
- `%`, and `and` and `or`, which stop early.
- `do`, `while`, `break`, `continue`, `return` and `match`, and the macros
  `when`, `unless`, `for` and `each`.
- `Array<T N>` from context, `Option`, `Result`, and the built-ins `put!`
  and `pop!`.
- Structs, defined in their contract: `(contract Point (struct [x:f64
  y:f64]) "doc")`, built with `(Point :x 1.0 :y 2.0)`, read with `(get p
  :x)`. `@copy` makes one copy instead of move.
- Moves: a value that is not `Copy` moves when bound to a new name or
  passed to an `own` parameter, and using it after is a compile error.
- Borrows: a function whose contract returns `Ref<T>` gives back part of
  a parameter without copying, and `Ref<mut T>` from a `!` function lets
  the caller change it in place. `^a` narrows which argument is borrowed,
  and a struct can hold a borrow when it names its source, as in
  `Token<^src>`. While a borrow is in use, what it points into cannot
  change; the borrow ends at its last use.

- A REPL. Run `make dev start`, or `build/aba` after `make build`, and type
  a form; it prints the value and its type, like `4:i64`. A form can span
  several lines: it runs once every bracket is closed. Tab completes names,
  a grey hint shows a function's contract, and the up arrow recalls the
  last 1,000 lines from `~/.aba_history`. Ctrl-C drops a half-typed form or
  stops a running one; Ctrl-D quits.
- `aba --eval "FORMS"` runs forms with no prompt or colour, stops at the
  first failure, and exits with code 1 when one fails.
- Contracts: `(contract double [i64] -> i64 "Double a number.")` gives a
  function its types and docs; every top-level function needs one. `(doc
  double)` prints the doc string, and `doc` also explains every form,
  built-in and type: `(doc defn)`, `(doc len)`, `(doc i64)`.
- The v0 language: `i64`, `f64`, `bool`, `String`, `Vector<T>`, `Option<T>`
  and `void`; `def`, `var`, `set!`, `let`, `if`, `fn`, `defn` and `clear`;
  and the built-ins `+ - * / < > =`, `String`, `print`, `len`, `push!`,
  `get` and `panic`.
- Errors in Rust's layout, each with a code, at most one note and one help
  line. `(explain E0001)` prints the long explanation with an example. An
  unknown name suggests a similar one (`dec` → `def`), and says when it is a
  form or a type.
- Panics for division by zero, `i64` overflow, calls more than 10,000 deep
  and `(panic "message")`, listing the calls that led to them. The session
  keeps everything defined before the panic.

### Security

- An import path has only names and `/`. `(import ../x)` and `(import /x)`
  are the error `is not a module path`, so a file cannot pull in code from
  outside its folder. A program that imported that way moves the module
  under the importing file's folder.
