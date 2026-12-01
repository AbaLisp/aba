//! The built-ins, forms and types, their docs, and how calls to built-ins
//! are checked.

use std::rc::Rc;

use crate::checker::{Checker, count_error, typed};
use crate::scope::{Scope, Use};
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Expr, ExprKind};
use aba_core::trees::resolved::{
    Arg, Const, Hook, Named, Node, NodeKind, Op, Place, PlaceOp, Slot,
};
use aba_core::types::Type;

/// The built-in functions, each with the doc `(doc name)` prints.
pub const BUILTINS: [(&str, &str); 37] = [
    (
        "at",
        "Read an array or vector element. The index is checked and a non-copy element is borrowed.",
    ),
    (
        "wrapping-add",
        "Add two integers of the same type, wrapping on overflow.",
    ),
    (
        "gen-lock?",
        "Saves the resolved dependency lockfile when given true during a source run. Returns whether it saved the file.",
    ),
    (
        "+",
        concat!(
            "Adds numbers. All the numbers must be of one type, such as all i64\n",
            "or all f64.\n",
            "\n",
            "    (+ 1 2)         # 3\n",
            "    (+ 1 2 3)       # 6\n",
            "    (+ 1.5 2.25)    # 3.75\n",
            "\n",
            "Types never mix: (+ 1 1.5) is an error before the program runs;\n",
            "write (+ 1.0 1.5). A sum too big for its type stops the program (a\n",
            "panic). + does not join text. Use push! with an owned String.\n",
            "\n",
            "Rust: a + b + c",
        ),
    ),
    (
        "-",
        concat!(
            "Subtracts the rest of the numbers from the first. All the numbers\n",
            "must be of one type.\n",
            "\n",
            "    (- 10 3)               # 7\n",
            "    (- 10 3 2)             # 5: 10 - 3 - 2\n",
            "    (- (len [1 2 3]) 5)    # panic: usize overflow\n",
            "\n",
            "A usize or u8 has no minus numbers, so going below 0 stops the\n",
            "program (a panic). len gives a usize: check with < first.\n",
            "It takes 2 or more numbers: to make x negative, write (- 0 x).\n",
            "\n",
            "Rust: a - b - c",
        ),
    ),
    (
        "*",
        concat!(
            "Multiplies numbers. All the numbers must be of one type.\n",
            "\n",
            "    (* 2 3)        # 6\n",
            "    (* 2 3 4)      # 24\n",
            "    (* 1.5 2.0)    # 3.0\n",
            "\n",
            "Types never mix: (* 1.5 2) is an error before the program runs;\n",
            "write (* 1.5 2.0). A product too big for its type stops the program\n",
            "(a panic); it never wraps around to a small number.\n",
            "\n",
            "Rust: a * b * c",
        ),
    ),
    (
        "/",
        concat!(
            "Divides the first number by the rest. All the numbers must be of one\n",
            "type. Whole numbers, such as i64, drop the remainder.\n",
            "\n",
            "    (/ 7 2)        # 3: the remainder 1 is dropped\n",
            "    (/ 7.0 2.0)    # 3.5\n",
            "    (/ 100 2 5)    # 10: 100 / 2 / 5\n",
            "\n",
            "A whole number divided by 0 stops the program (a panic): check\n",
            "first, (if (== d 0) ... (/ n d)). f64 never panics: (/ 1.0 0.0) is\n",
            "inf. (/ -7 2) is -3: it rounds toward 0. % gives the remainder.\n",
            "\n",
            "Rust: a / b / c",
        ),
    ),
    (
        "%",
        concat!(
            "The remainder: what is left over when the first number is divided\n",
            "by the second.\n",
            "\n",
            "    (% 7 3)     # 1: 7 is two 3s and 1 left over\n",
            "    (% 8 2)     # 0: nothing left, so 8 is even\n",
            "    (% -7 3)    # -1: the sign follows the first number\n",
            "\n",
            "It takes exactly 2 numbers of one type; f64 works too.\n",
            "(% n 0) on whole numbers stops the program (a panic): check that\n",
            "the second number is not 0 first.\n",
            "\n",
            "Rust: a % b",
        ),
    ),
    (
        "bit-and",
        concat!(
            "A whole number is stored as bits, 1s and 0s. bit-and gives the bits\n",
            "that are 1 in every number given.\n",
            "\n",
            "    (bit-and 0b1100 0b1010)    # 8: 0b1000, the one bit both have\n",
            "    (bit-and 12 10)            # 8: the same, in decimal\n",
            "    (bit-and 255 15)           # 15: keeps only the lowest 4 bits\n",
            "\n",
            "0b1100 is 12 written in binary (base 2); results show in decimal.\n",
            "It takes 2 or more whole numbers of one type; an f64 or bool is an\n",
            "error before the program runs. It works on bits, not on true/false.\n",
            "\n",
            "Rust: a & b & c",
        ),
    ),
    (
        "bit-or",
        concat!(
            "A whole number is stored as bits, 1s and 0s. bit-or gives the bits\n",
            "that are 1 in any of the numbers given.\n",
            "\n",
            "    (bit-or 0b1100 0b1010)    # 14: 0b1110\n",
            "    (bit-or 12 10)            # 14: the same, in decimal\n",
            "    (bit-or 3 1)              # 3: not 4, it does not add\n",
            "\n",
            "0b1100 is 12 written in binary (base 2); results show in decimal.\n",
            "It takes 2 or more whole numbers of one type; an f64 or bool is an\n",
            "error before the program runs. It works on bits, not on true/false.\n",
            "\n",
            "Rust: a | b | c",
        ),
    ),
    (
        "bit-xor",
        concat!(
            "A whole number is stored as bits, 1s and 0s. bit-xor gives the bits\n",
            "where two numbers differ: 1 in one, 0 in the other. With more than\n",
            "two, a bit is 1 when an odd count of the numbers have it.\n",
            "\n",
            "    (bit-xor 0b1100 0b1010)    # 6: 0b0110, where they differ\n",
            "    (bit-xor 12 10)            # 6: the same, in decimal\n",
            "    (bit-xor 5 5)              # 0: equal bits cancel out\n",
            "\n",
            "0b1100 is 12 written in binary (base 2); results show in decimal.\n",
            "It takes 2 or more whole numbers of one type; an f64 or bool is an\n",
            "error before the program runs.\n",
            "\n",
            "Rust: a ^ b ^ c",
        ),
    ),
    (
        "bit-not",
        concat!(
            "Flips every bit of one whole number: each 1 becomes 0, each 0\n",
            "becomes 1. The type decides how many bits there are.\n",
            "\n",
            "    (def mask:u8 0b00001111)\n",
            "    (bit-not mask)    # 240: 0b11110000\n",
            "    (bit-not 5)       # -6: it is now below 0\n",
            "\n",
            "An i64 keeps its sign (minus or not) in its top bit, and that bit\n",
            "flips too. Use u8 or u32, which have no sign, for bit patterns.\n",
            "It takes 1 whole number; an f64 or bool is an error before it runs.\n",
            "\n",
            "Rust: !x (on a number, Rust's ! flips the bits)",
        ),
    ),
    (
        "shift-left",
        concat!(
            "(shift-left x n) moves the bits of the whole number x up n places,\n",
            "filling in 0s. Each place doubles x; bits past the top are lost.\n",
            "\n",
            "    (shift-left 1 4)    # 16: 1 doubled 4 times\n",
            "    (shift-left 3 2)    # 12: 0b11 becomes 0b1100\n",
            "    (def b:u8 200)\n",
            "    (shift-left b 1)    # 144: the top bit fell off, no panic\n",
            "\n",
            "n must be the same type as x. An n below 0, or of 8 or more for a\n",
            "u8 (64 or more for an i64), stops the program (a panic).\n",
            "\n",
            "Rust: x << n",
        ),
    ),
    (
        "shift-right",
        concat!(
            "(shift-right x n) moves the bits of the whole number x down n places.\n",
            "Each place halves x, rounding down; bits off the bottom are lost.\n",
            "\n",
            "    (shift-right 256 4)    # 16: 256 halved 4 times\n",
            "    (shift-right 7 1)      # 3: half of 7, rounded down\n",
            "    (shift-right -16 2)    # -4: the result keeps its minus sign\n",
            "\n",
            "n must be the same type as x. An n below 0, or of 8 or more for a\n",
            "u8 (64 or more for an i64), stops the program (a panic).\n",
            "\n",
            "Rust: x >> n",
        ),
    ),
    (
        "null?",
        concat!(
            "Whether a Ptr is null. A Ptr is an address a C function gave back;\n",
            "null is address 0, which C gives back to mean \"nothing\" or \"failed\".\n",
            "\n",
            "For a pointer p returned by a header-backed C binding, (null? p)\n",
            "tests for C NULL. See C imports in the README for declaring bindings.\n",
            "\n",
            "It takes only a Ptr; anything else is an error before the program\n",
            "runs. Check it before you pass the Ptr on to code that reads it.\n",
            "\n",
            "Rust: p.is_null()",
        ),
    ),
    (
        "==",
        concat!(
            "Whether two values are equal. It gives true or false (a bool).\n",
            "\n",
            "    (== 3 (+ 1 2))          # true\n",
            "    (== \"hi\" \"Hi\")          # false: h and H differ\n",
            "    (== (+ 0.1 0.2) 0.3)    # false: f64 math rounds a little\n",
            "\n",
            "Both must be of one type: (== 1 1.0) is an error before the program\n",
            "runs. A struct needs @(derive Equal) on its contract first.\n",
            "Dictionaries compare by entries, independent of insertion order.\n",
            "Their values must support Equal.\n",
            "Only == and < are built in: (if (== a b) false true) is not equal.\n",
            "\n",
            "Rust: a == b",
        ),
    ),
    (
        "<",
        concat!(
            "Whether the first value is less than the second. It gives true or\n",
            "false (a bool).\n",
            "\n",
            "    (< 1 2)                # true\n",
            "    (< 2 2)                # false: equal is not less\n",
            "    (< \"Zebra\" \"apple\")    # true: capital letters sort first\n",
            "\n",
            "Both must be one type with an order, such as numbers, char or str.\n",
            "A Vector, bool or Option is an error before the program runs.\n",
            "Only == and < are built in: for a > b, write (< b a).\n",
            "\n",
            "Rust: a < b",
        ),
    ),
    (
        "len",
        concat!(
            "How many items a Vector or Array holds. For text (a str) or Bytes,\n",
            "it counts bytes, not letters.\n",
            "\n",
            "    (len [10 20 30])   # 3\n",
            "    (len \"hello\")      # 5\n",
            "    (len \"héllo\")      # 6: é takes 2 bytes\n",
            "\n",
            "It gives a usize: a whole number, never below 0. To use it with an\n",
            "i64, convert: (i64 (len [1 2 3])) gives (Ok 3), a Result.\n",
            "(- (len xs) 1) panics when xs is empty: a usize cannot go below 0.\n",
            "\n",
            "Rust: v.len()",
        ),
    ),
    (
        "get",
        concat!(
            "Reads the item at a position in a Vector, Array or Bytes, counting\n",
            "from 0. It gives an Option: (Some item), or None if nothing is there.\n",
            "\n",
            "    (get [10 20 30] 1)    # (Some 20)\n",
            "    (get [10 20 30] 5)    # None: nothing is at 5\n",
            "    (match (get [10 20 30] 5) (Some x) x None 0)   # 0: the None case\n",
            "\n",
            "The position is a usize. A plain 1 works. Inside a function, (var i 0)\n",
            "becomes a usize when you use it here; at the top level write i:usize.\n",
            "On a str it gives a byte (a u8). (get p :x) reads field x of struct p.\n",
            "On a dictionary, get takes a key of the dictionary's key type.\n",
            "    (get !{\"a\" 10} \"a\")   # (Some 10)\n",
            "The result copies a copyable value and borrows other values.\n",
            "\n",
            "Rust: v.get(1); s.as_bytes().get(1) for a str; p.x for a field",
        ),
    ),
    (
        "remove!",
        concat!(
            "Remove a key from a mutable dictionary. Returns Some of the owned value,\n",
            "or None if the key is absent. The key must have the dictionary's key type.\n",
            "    (var d !{1 10})\n",
            "    (remove! d 1)  # (Some 10)\n",
            "    (remove! d 1)  # None",
        ),
    ),
    (
        "put!",
        concat!(
            "Puts a new value at a position in a Vector, Array or Bytes, in place\n",
            "of the old one. (put! p :x 5.0) changes field x of a struct p.\n",
            "On a dictionary, put! adds a new key or replaces its associated value.\n",
            "\n",
            "    (var v [1 2 3])\n",
            "    (put! v 0 9)    # v is now [9 2 3]\n",
            "    (put! v 5 9)    # panic: index 5 is out of range: the len is 3\n",
            "\n",
            "Needs a name made with var; def is an error before the program runs.\n",
            "A position past the end panics: check it against (len v) first. The\n",
            "new value must have the item's type. It gives nil: no result.\n",
            "\n",
            "Rust: v[0] = 9;  or  p.x = 5.0;",
        ),
    ),
    (
        "swap!",
        concat!(
            "Makes two items of a Vector or Array trade places, by position.\n",
            "Nothing is copied: the two items move.\n",
            "\n",
            "    (var v [1 2 3])\n",
            "    (swap! v 0 2)    # v is now [3 2 1]\n",
            "    (swap! v 0 7)    # panic: index 7 is out of range: the len is 3\n",
            "\n",
            "The name must be made with var. Positions are usize and start at 0.\n",
            "A position past the end panics: check it against (len v) first.\n",
            "It gives nil, which means no result. Bytes has no swap!.\n",
            "\n",
            "Rust: v.swap(0, 2)",
        ),
    ),
    (
        "push!",
        concat!(
            "Adds an item to the end of a Vector or Bytes, or appends to an owned String.\n",
            "\n",
            "    (var v ![1 2])\n",
            "    (push! v 3)      # v now has three items\n",
            "\n",
            "The binding must be made with var. A Vector takes its item type, Bytes\n",
            "takes a u8, and String takes a char or str. See (doc String) for an\n",
            "append example. Arrays have a fixed size, and quoted text is read-only.\n",
            "\n",
            "Rust: v.push(3), or s.push('!'), or s.push_str(\" there\")",
        ),
    ),
    (
        "pop!",
        concat!(
            "Takes the last item off a Vector or Bytes and gives it back as an\n",
            "Option: (Some item), or None if it was already empty.\n",
            "\n",
            "    (var v ![1 2 3])\n",
            "    (pop! v)                             # (Some 3); v now has two items\n",
            "    (match (pop! v) (Some x) x None 0)   # 2\n",
            "\n",
            "The name must be made with var. Use match, as above, to take the\n",
            "item out and to say what happens on None.\n",
            "Text and an Array have no pop!.\n",
            "\n",
            "Rust: v.pop()",
        ),
    ),
    (
        "panic",
        concat!(
            "Stops the program at once with your message, and shows the line\n",
            "where it stopped. Use it for things that should never happen.\n",
            "\n",
            "    (def n 2)\n",
            "    (if (== n 0) (panic \"n is zero\") (/ 10 n))   # 5\n",
            "    (panic \"out of stock\")    # stops with: panic: out of stock\n",
            "\n",
            "The message must be a str. A panic cannot be caught. For a failure\n",
            "the caller should handle, such as bad input, give back a Result\n",
            "instead: (Ok value) or (Err \"why\").\n",
            "\n",
            "Rust: panic!(\"out of stock\")",
        ),
    ),
    (
        "dread",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Wrap a function so it can pause part way, at a (yield), and carry\n",
            "on from there later. You run it a step at a time with (resume).\n",
            "\n",
            "    (def d (dread (fn [] (yield) 42)))   # d:Dread<i32>\n",
            "    (resume d)   # None: it paused at the yield\n",
            "    (resume d)   # (Some 42): it ran to the end\n",
            "\n",
            "The function must take no arguments, or Aba stops before running.\n",
            "A Vector it uses from outside is given to it for good. To keep v,\n",
            "make a copy first, (def w (clone v)), and use w inside instead.\n",
            "\n",
            "Rust: a coroutine, nightly only: #[coroutine] || { yield; 42 }",
        ),
    ),
    (
        "resume",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Run a dread from where it last paused until the next (yield) or\n",
            "its end. It gives an Option (a value that may be missing): None\n",
            "while it is paused, (Some v) once it ends with the value v.\n",
            "\n",
            "    (def d (dread (fn [] (yield) \"hi\")))    # d:Dread<str>\n",
            "    (resume d)                              # None: paused\n",
            "    (match (resume d) (Some w) w None \"\")   # \"hi\": it ended\n",
            "\n",
            "Resuming a dread that has finished panics: check (done? d) first.\n",
            "Use match, as above, to take the value out of the Option.\n",
            "\n",
            "Rust: Pin::new(&mut co).resume(()), on nightly only",
        ),
    ),
    (
        "done?",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Ask whether a dread has run to its end. It gives true once the\n",
            "dread has finished, and false before it starts or while it pauses.\n",
            "\n",
            "    (def d (dread (fn [] 1)))   # d:Dread<i32>\n",
            "    (done? d)                   # false: it has not run yet\n",
            "    (resume d)                  # (Some 1)\n",
            "    (done? d)                   # true\n",
            "\n",
            "Gives a bool. Check it before (resume d): resuming a finished\n",
            "dread panics.\n",
            "\n",
            "Rust: no method; resume gives CoroutineState::Complete at the end",
        ),
    ),
    (
        "weave",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Start a function as an abaism: a small task that takes turns with\n",
            "the rest of the program and passes values to it over channels.\n",
            "\n",
            "    (def ch:Chan<i64> (chan))            # ch:Chan<i64>\n",
            "    (def tx (clone ch))                  # tx:Chan<i64>, same channel\n",
            "    (weave (fn [] (send! tx (* 6 7))))   # nil: runs after this form\n",
            "    (take! ch)                           # 42: waits for the send\n",
            "\n",
            "The function must take no arguments. Each value it uses from\n",
            "outside is given to it: hand it a clone, as tx here, and keep ch.\n",
            "An abaism still waiting when the last form ends never finishes.\n",
            "\n",
            "Rust: std::thread::spawn(move || { ... });",
        ),
    ),
    (
        "chan",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Make a channel: a pipe that carries values of one type from one\n",
            "part of a program to another, often between abaisms (see weave).\n",
            "\n",
            "    (def ch:Chan<i64> (chan 2))   # ch:Chan<i64>, room for 2\n",
            "    (send! ch 7)                  # nil: 7 goes in\n",
            "    (take! ch)                    # 7: it comes out\n",
            "\n",
            "(chan) has no room: a send waits for a take, and panics with\n",
            "\"deadlock\" if no abaism can ever take. Say the type where it goes,\n",
            "as ch:Chan<i64>, or Aba stops before the program runs.\n",
            "\n",
            "Rust: std::sync::mpsc::sync_channel(2); (chan) is sync_channel(0)",
        ),
    ),
    (
        "send!",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Put a value into a channel. If the channel is full, or has no room\n",
            "at all, send! waits until another abaism takes from it.\n",
            "\n",
            "    (def ch:Chan<i64> (chan 1))   # ch:Chan<i64>, room for 1\n",
            "    (send! ch 5)                  # nil: 5 is in the channel\n",
            "    (take! ch)                    # 5\n",
            "\n",
            "The value must have the channel's type. A Vector you send is given\n",
            "away for good: send (clone v) to keep v. Sending on a closed\n",
            "channel, or waiting when no abaism can take, panics.\n",
            "\n",
            "Rust: tx.send(x).unwrap(), with tx from mpsc::sync_channel",
        ),
    ),
    (
        "take!",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Take the next value out of a channel. If it is empty, take! waits\n",
            "until another abaism sends one.\n",
            "\n",
            "    (def ch:Chan<str> (chan 1))   # ch:Chan<str>, room for 1\n",
            "    (send! ch \"hi\")               # nil\n",
            "    (take! ch)                    # \"hi\"\n",
            "\n",
            "Gives the value itself, not an Option. On a closed, empty channel\n",
            "it panics; (next! ch) gives None there instead. Waiting when no\n",
            "abaism can send also panics, with \"deadlock\".\n",
            "\n",
            "Rust: rx.recv().unwrap()",
        ),
    ),
    (
        "errno",
        concat!(
            "The errno value captured after a C function call. Read it when the\n",
            "function reports failure and its C documentation says it sets errno.\n",
            "\n",
            "    (errno)    # 0 before any C calls\n",
            "\n",
            "It gives an i32. Read it right after the failed call: the next C\n",
            "call replaces it. After a call that worked, the number means nothing,\n",
            "and before any C call it is 0.\n",
            "\n",
            "Rust: std::io::Error::last_os_error().raw_os_error()",
        ),
    ),
    (
        "iter",
        concat!(
            "Goes over the items of a Vector, Array, str or Bytes one at a time:\n",
            "each (next! it) gives (Some item), then None when none are left.\n",
            "\n",
            "    (var it (iter [10 20]))\n",
            "    (next! it)    # (Some 10)\n",
            "    (next! it)    # (Some 20)\n",
            "    (next! it)    # None: no items left\n",
            "    (var entries (iter !{1 10 2 20}))\n",
            "    (next! entries)  # (Some (tuple 1 10))\n",
            "\n",
            "A dictionary yields key-value tuples in insertion order. Each half is\n",
            "copied if copyable and borrowed otherwise.\n",
            "Keep it in a var: next! changes it. A str gives its chars. To change\n",
            "the items, use iter!. Changing the collection while the iterator is\n",
            "in use is an error before the program runs.\n",
            "\n",
            "Rust: v.iter(), or s.chars() for a str",
        ),
    ),
    (
        "iter!",
        concat!(
            "Like iter, but lets you change each item of a Vector made with var.\n",
            "\n",
            "    (var v ![1 2 3])\n",
            "    (var it (iter! v))\n",
            "    (loop (match (next! it) (Some x) (set! x (* x 10)) None (break)))\n",
            "    v    # [10 20 30]\n",
            "\n",
            "Each x is a Ref<mut i32>: a borrow that points at the item in v, so\n",
            "(set! x 5) writes into v. While the iterator is in use, nothing else\n",
            "may read or change v; that is an error before the program runs.\n",
            "\n",
            "Rust: v.iter_mut()",
        ),
    ),
    (
        "close!",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Close a channel, to say no more values will come. Values already\n",
            "in it can still be taken.\n",
            "\n",
            "    (def ch:Chan<i64> (chan 2))   # ch:Chan<i64>, room for 2\n",
            "    (send! ch 1)                  # nil\n",
            "    (close! ch)                   # nil: no more sends\n",
            "    (take! ch)                    # 1: what was sent is kept\n",
            "    (next! ch)                    # None: closed and empty\n",
            "\n",
            "After close!, a send!, a second close!, or a take! on the empty\n",
            "channel panics. (next! ch) gives None there instead.\n",
            "\n",
            "Rust: drop(tx); a channel closes when its last sender is dropped",
        ),
    ),
    (
        "clone",
        concat!(
            "Makes a full copy of a value. Giving a Vector or owned String to a new name\n",
            "moves it and the old name stops working; clone keeps both working.\n",
            "\n",
            "    (def a ![1 2])\n",
            "    (def b (clone a))    # b is [1 2]\n",
            "    a                    # [1 2]: a still works\n",
            "\n",
            "Without clone, (def b a) and then a is an error before the program\n",
            "runs (E0022: a was moved). Numbers, bools and chars copy by\n",
            "themselves. A copy of a big value costs time and memory.\n",
            "\n",
            "Rust: let b = a.clone();",
        ),
    ),
];

/// The session's commands: they act on a live session and are not part of the language.
pub const COMMANDS: [(&str, &str); 2] = [
    (
        "doc",
        concat!(
            "Print the doc of a name, form or type: the doc string from its\n",
            "contract, or the text Aba keeps for its own names.\n",
            "\n",
            "    (contract double [i64] i64 \"Twice n.\")\n",
            "    (doc double)        # prints: Twice n.\n",
            "    (doc Vector<i64>)   # prints the doc of Vector\n",
            "\n",
            "Write it on its own, not inside another form. An unknown name is an\n",
            "error; one with no contract or no doc string prints a line saying so.\n",
            "It prints with aba --eval, not when a file runs.\n",
            "\n",
            "Rust: cargo doc --open, which shows the /// comments",
        ),
    ),
    (
        "explain",
        concat!(
            "Print the long explanation of an error code, with a wrong example and\n",
            "a fixed one. Every error shows its code, as in error[E0022].\n",
            "\n",
            "    (explain E0022)   # prints why a moved name cannot be used\n",
            "    (explain E9999)   # error[E0021]: unknown error code `E9999`\n",
            "\n",
            "Write the code as the error shows it, with a capital E; e0022 is not\n",
            "found. Write it on its own, not inside another form. It prints with\n",
            "aba --eval, not when a file runs.\n",
            "\n",
            "Rust: rustc --explain E0382",
        ),
    ),
];

pub const FORMS: [(&str, &str); 25] = [
    (
        "def",
        concat!(
            "Give a value a name that never changes. After this, the name means\n",
            "that value.\n",
            "\n",
            "    (def max-users 100)   # max-users is 100, an i32\n",
            "    (def price 2.5)       # price is 2.5, an f64\n",
            "    (def small:u8 200)    # name:type picks the type: 200 as a u8\n",
            "\n",
            "A def cannot change: (set! max-users 5) is an error before the\n",
            "program runs. Use var for a value that changes. A def of a fn that\n",
            "is not inside another form needs a (contract ...) before it.\n",
            "\n",
            "Rust: let max_users = 100;",
        ),
    ),
    (
        "var",
        concat!(
            "Give a value a name that can change later. Change it with set!, or\n",
            "with a built-in whose name ends in !, such as push!.\n",
            "\n",
            "    (var count 0)              # count is 0 for now\n",
            "    (set! count (+ count 1))   # count is now 1\n",
            "    (var i:usize 0)            # i is 0, a usize, for positions\n",
            "\n",
            "The type never changes: (set! count 1.5) is an error before the\n",
            "program runs. Inside a function, (var i 0) takes its type from how\n",
            "you use it: (get v i) makes it a usize. At the top level, write it.\n",
            "\n",
            "Rust: let mut count = 0;",
        ),
    ),
    (
        "set!",
        concat!(
            "Change the value of a var. The old value is thrown away and the new\n",
            "one takes its place.\n",
            "\n",
            "    (var count 0)              # count is 0\n",
            "    (set! count (+ count 1))   # gives nil; count is now 1\n",
            "    count                      # 1\n",
            "\n",
            "Only a var can change: set! on a def is an error before the program\n",
            "runs. The new value must have the same type as the old one.\n",
            "set! takes a name; to change an item or a field, use put!.\n",
            "\n",
            "Rust: count = count + 1;",
        ),
    ),
    (
        "replace!",
        concat!(
            "Put a new value in a var, or in one item or field of it, and give\n",
            "back the old value.\n",
            "\n",
            "    (var name \"Ada\")         # name is \"Ada\"\n",
            "    (replace! name \"Bo\")     # \"Ada\"; name is now \"Bo\"\n",
            "    (var words ![\"a\" \"b\"])    # a Vector of two strs\n",
            "    (replace! words 1 \"z\")   # \"b\"; words is now [\"a\" \"z\"]\n",
            "\n",
            "get only lends you a str or Vector item to look at; replace! gives\n",
            "you the item itself to keep, with no copy. Name a struct field with\n",
            "a colon: (replace! bag :items ![]). A position past the end panics.\n",
            "\n",
            "Rust: std::mem::replace(&mut name, String::from(\"Bo\"))",
        ),
    ),
    (
        "if",
        concat!(
            "Choose between two values with a bool (true or false). When the\n",
            "test is true it gives the first value, otherwise the second.\n",
            "\n",
            "    (if (< 2 5) \"small\" \"big\")   # \"small\"\n",
            "    (if (< 9 5) \"small\" \"big\")   # \"big\"\n",
            "\n",
            "The test must be a bool: (if 0 ...) is an error before the program\n",
            "runs. Both values are needed, and both must have the same type.\n",
            "Write nil for a side with nothing to do: (if done (break) nil).\n",
            "\n",
            "Rust: if 2 < 5 { \"small\" } else { \"big\" }",
        ),
    ),
    (
        "do",
        concat!(
            "Run several forms in order, as one form. The value of the last form\n",
            "is the value of the whole do.\n",
            "\n",
            "    (do 1 2 3)                         # 3\n",
            "    (do (def w 3) (def h 4) (* w h))   # 12\n",
            "\n",
            "Use it where one form is expected but you need several, as in a\n",
            "branch of an if. Names made inside a do are gone when it ends.\n",
            "An empty (do) gives nil.\n",
            "\n",
            "Rust: { let w = 3; let h = 4; w * h }",
        ),
    ),
    (
        "fn",
        concat!(
            "Make a function: code that takes values (its parameters) and gives\n",
            "back the value of its last form. def gives it a name.\n",
            "\n",
            "    ((fn [x:i64] (* x x)) 4)                   # 16: made and called\n",
            "    (contract square [i64] i64 \"x times x.\")   # takes i64, gives i64\n",
            "    (def square (fn [x] (* x x)))              # its code\n",
            "    (square 5)                                 # 25\n",
            "\n",
            "Each parameter needs a type, as in x:i64, unless a contract gives\n",
            "it. A def of a fn that is not inside another form needs a contract\n",
            "first, or it is an error before the program runs. No return needed.\n",
            "\n",
            "Rust: fn square(x: i64) -> i64 { x * x }",
        ),
    ),
    (
        "return",
        concat!(
            "Leave a function early and give back a value. The rest of the\n",
            "function does not run.\n",
            "\n",
            "    (contract safe-div [i64 i64] i64 \"a / b, or 0 when b is 0.\")\n",
            "    (def safe-div (fn [a b] (if (== b 0) (return 0) nil) (/ a b)))\n",
            "    (safe-div 10 2)   # 5\n",
            "    (safe-div 10 0)   # 0: it returned early\n",
            "\n",
            "Only inside a function; the value must be the type it gives back.\n",
            "As the last form it is an error: the last form is already the\n",
            "result, so drop the return. If the fn gives nil, write (return nil).\n",
            "\n",
            "Rust: return 0;",
        ),
    ),
    (
        "try",
        concat!(
            "Take the value out of (Some v) or (Ok v). On None or (Err why), the\n",
            "fn stops there and gives that None or Err back to its caller.\n",
            "\n",
            "    (contract to-byte [i64] Result<u8 str> \"n as a u8, plus 1.\")\n",
            "    (def to-byte (fn [n] (Ok (+ (try (u8 n)) 1))))\n",
            "    (to-byte 41)    # (Ok 42)\n",
            "    (to-byte 300)   # (Err \"300 does not fit in u8\")\n",
            "\n",
            "Result<u8 str> is (Ok a-u8) or (Err a-str). try works only in a fn\n",
            "that gives back the same kind: a Result with the same Err type, or\n",
            "an Option. Anywhere else it is an error before the program runs.\n",
            "\n",
            "Rust: Ok(u8::try_from(n)? + 1)",
        ),
    ),
    (
        "loop",
        concat!(
            "Run its body again and again, until a (break) inside it stops it.\n",
            "\n",
            "    (var n 1)                          # n is 1\n",
            "    (loop (if (< n 100) nil (break))   # stop once n is 100 or more\n",
            "          (set! n (* n 2)))            # double n\n",
            "    n                                  # 128\n",
            "\n",
            "A loop whose break never runs goes on forever. A loop gives nil; to\n",
            "get an answer out, set a var before (break), or return from the fn.\n",
            "\n",
            "Rust: loop { if n >= 100 { break; } n *= 2; }",
        ),
    ),
    (
        "break",
        concat!(
            "Stop the loop it is in at once, and go on after the loop.\n",
            "\n",
            "    (var i 0)                          # i is 0\n",
            "    (loop (set! i (+ i 1))             # add 1 to i\n",
            "          (if (== i 3) (break) nil))   # stop when i is 3\n",
            "    i                                  # 3\n",
            "\n",
            "In a loop inside a loop, it stops only the inner one. It carries no\n",
            "value: (break 5) is an error, so set a var first to keep an answer.\n",
            "break outside a loop is an error before the program runs.\n",
            "\n",
            "Rust: break;",
        ),
    ),
    (
        "yield",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Pause the dread that is running this code. It waits there until\n",
            "the next (resume), then carries on; (yield) itself gives nil.\n",
            "\n",
            "    (def d (dread (fn [] (yield) (yield) 3)))   # d:Dread<i32>\n",
            "    (resume d)   # None: paused at the first yield\n",
            "    (resume d)   # None: paused at the second\n",
            "    (resume d)   # (Some 3): ran to the end\n",
            "\n",
            "It works from inside any function the dread calls. Outside a dread\n",
            "it panics. In an abaism (see weave) it lets the others run first.\n",
            "\n",
            "Rust: yield; in the #[coroutine] closure itself, nightly only",
        ),
    ),
    (
        "select",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Wait on several channels and run the first case that is ready.\n",
            "Each case is a wait, then the value to give: [x (take! ch)] takes\n",
            "into x, (send! ch v) sends v, and _ is for when none is ready.\n",
            "\n",
            "    (def a:Chan<i64> (chan 1))     # a:Chan<i64>, room for 1\n",
            "    (send! a 7)                    # nil\n",
            "    (select [x (take! a)] x _ 0)   # 7: a had a value\n",
            "    (select [x (take! a)] x _ 0)   # 0: a is empty now\n",
            "\n",
            "Cases are tried in order and must all give one type. Without _\n",
            "it waits; with every channel closed and no _, it panics.\n",
            "\n",
            "Rust: select! { recv(a) -> x => .., default => 0 } (crossbeam)",
        ),
    ),
    (
        "continue",
        concat!(
            "Skip the rest of this round of a loop, and start the next round.\n",
            "\n",
            "    (var i 0) (var total 0)            # a counter and a sum\n",
            "    (loop (set! i (+ i 1))             # count 1, 2, 3, ...\n",
            "          (if (< 5 i) (break) nil)     # stop after 5\n",
            "          (if (== i 3) (continue) nil) # skip 3\n",
            "          (set! total (+ total i)))    # add i to the sum\n",
            "    total                              # 12: 1 + 2 + 4 + 5\n",
            "\n",
            "Change the counter before (continue), or the same round runs again\n",
            "forever. In a loop inside a loop, it acts on the inner one.\n",
            "\n",
            "Rust: continue;",
        ),
    ),
    (
        "match",
        concat!(
            "Check a value against cases, each a pattern then a result, and give\n",
            "the result of the first pattern that fits. (Some x) names the part\n",
            "inside x.\n",
            "\n",
            "    (match (get [10 20 30] 1) (Some x) x None 0)   # 20\n",
            "    (match (get [10 20 30] 5) (Some x) x None 0)   # 0: nothing at 5\n",
            "    (match 3 1 \"one\" 2 \"two\" _ \"many\")             # \"many\"\n",
            "\n",
            "Every possible value needs a case, or it is an error before the\n",
            "program runs; _ is a case that fits anything. All cases give one\n",
            "type. get gives (Some item), or None when nothing is there.\n",
            "\n",
            "Rust: match v.get(1) { Some(x) => *x, None => 0 }",
        ),
    ),
    (
        "contract",
        concat!(
            "Give a name its types and a doc string, before you define it. For a\n",
            "function, list the types it takes in [ ], then the type it gives back.\n",
            "\n",
            "    (contract double [i64] i64 \"Twice n.\")   # i64: a whole number\n",
            "    (def double (fn [n] (* n 2)))\n",
            "    (double 21)   # 42\n",
            "    (contract limit i64 \"Most users at once.\")   # a value: one type\n",
            "\n",
            "A named struct parameter requires that exact type. Use (struct [x:i32])\n",
            "in the parameter list to accept any struct with an i32 field x.\n",
            "    (contract x-of [(struct [x:i32])] i32)\n",
            "    (def x-of (fn [p] (get p :x)))\n",
            "    (contract move-x! [mut (struct [x:i32]) i32] nil)\n",
            "    (def move-x! (fn [p dx] (put! p :x (+ (get p :x) dx))))\n",
            "    (var point {:x 10 :label \"home\"})\n",
            "    (move-x! point 2)\n",
            "    (x-of point)  # 12\n",
            "\n",
            "A top-level function with no contract is an error before it runs.\n",
            "So is a wrong type: in (double 2.5), 2.5 is an f64, not an i64.\n",
            "A name ending in ? must give back a bool. (doc double) shows the doc.\n",
            "\n",
            "Rust: fn double(n: i64) -> i64, with a /// doc comment above it",
        ),
    ),
    (
        "struct",
        concat!(
            "A struct is a type that holds named values, called fields. Write it\n",
            "inside a contract, each field as name:Type, then make one by name.\n",
            "\n",
            "    (contract Point (struct [x:f64 y:f64]) \"A point.\")\n",
            "    (def p (Point :x 1.0 :y 2.0))   # f64: a decimal number\n",
            "    (def q:Point {:y 2.0 :x 1.0})  # constructs a Point\n",
            "    (var r {:x 1.0 :y 2.0})       # infers an anonymous struct\n",
            "    (put! r :x 3.0)\n",
            "    (get p :x)   # 1.0\n",
            "\n",
            "Give every field. A missing or misspelled one, or 1 where an f64 wants\n",
            "1.0, is an error before it runs. Change a field with put! on a var.\n",
            "The written field order is part of an anonymous struct's type.\n",
            "For == and copying, add @(derive Equal Copy) above the contract.\n",
            "\n",
            "Rust: struct Point { x: f64, y: f64 }",
        ),
    ),
    (
        "enum",
        concat!(
            "An enum is a type with a fixed list of plain names, such as the four\n",
            "points of a compass. Write it inside a contract.\n",
            "\n",
            "    (contract Direction (enum [North East South West]) \"A heading.\")\n",
            "    Direction/East                       # Direction/East\n",
            "    (i64 Direction/East)                 # (Ok 1): counted from 0\n",
            "    (< Direction/North Direction/West)   # true: ordered by number\n",
            "\n",
            "Write the type in front: East alone is an unknown name. It copies, and\n",
            "== and < work on it. To pick the numbers, give every name one:\n",
            "(enum [Low 1 High 10]). For cases that carry values, see variant.\n",
            "\n",
            "Rust: enum Direction { North, East, South, West }",
        ),
    ),
    (
        "variant",
        concat!(
            "A variant is a type that is one of several cases, and each case may\n",
            "carry values of its own. Write it inside a contract.\n",
            "\n",
            "    (contract Shape (variant (Circle f64) (Rect f64 f64) Empty)\n",
            "      \"A shape.\")\n",
            "    (def s (Shape/Rect 3.0 4.5))   # a Rect that holds 3.0 and 4.5\n",
            "    (match s (Shape/Rect w h) (* w h) _ 0.0)   # 13.5: w, h from s\n",
            "\n",
            "Write each case as Shape/Case. Take the values out with match; a match\n",
            "that misses a case is an error before it runs, and _ covers the rest.\n",
            "Option (Some or None) and Result (Ok or Err) are built-in variants.\n",
            "\n",
            "Rust: enum Shape { Circle(f64), Rect(f64, f64), Empty }",
        ),
    ),
    (
        "trait",
        concat!(
            "A trait is a named set of contracts that many types can share, so one\n",
            "name works on each of them. Each type gives the code with an impl.\n",
            "\n",
            "    (trait Describe \"Things that can say what they are.\"\n",
            "      (contract describe [Self] str \"A few words on it.\"))\n",
            "    (impl Describe i32 (def describe (fn [n] \"a number\")))\n",
            "    (describe 5)   # \"a number\"\n",
            "\n",
            "Self stands for the type of each impl: i32 here. A call on a type with\n",
            "no impl, like (describe true), is an error before the program runs.\n",
            "A def in the trait, after its contract, is a default an impl may skip.\n",
            "\n",
            "Rust: trait Describe { fn describe(&self) -> String; }",
        ),
    ),
    (
        "impl",
        concat!(
            "Give a trait's functions for one type, so the trait's names work on\n",
            "that type. Write a def for each contract the trait has no default for.\n",
            "\n",
            "    (contract Money (struct [cents:i64]) \"An amount.\")\n",
            "    (impl Equal Money\n",
            "      (def == (fn [a b] (== (get a :cents) (get b :cents)))))\n",
            "    (== (Money :cents 5) (Money :cents 5))   # true\n",
            "\n",
            "Equal is the built-in trait behind ==. A missing, misspelled or extra\n",
            "def is an error before the program runs. Copy has no functions, so it\n",
            "takes @(derive Copy) above the type's contract, not an impl.\n",
            "\n",
            "Rust: impl PartialEq for Money { fn eq(&self, other: &Self) -> bool }",
        ),
    ),
    (
        "defmacro",
        concat!(
            "Make a macro: a function on code. It takes the code you write and\n",
            "turns it into other code before the program is checked or run.\n",
            "\n",
            "    (defmacro square \"n times n.\" [x] `(* ,x ,x))\n",
            "    (square 5)   # 25: it became (* 5 5)\n",
            "\n",
            "The ` marks the code to give back, and ,x puts the argument in it.\n",
            "An argument is pasted in as code, so ,x written twice runs it twice.\n",
            "A call that fits no [ ] is an error; built-in names like if are taken.\n",
            "\n",
            "Rust: macro_rules! square { ($x:expr) => { $x * $x }; }",
        ),
    ),
    (
        "defannotation",
        concat!(
            "Give a name to a template that makes built-in annotation entries.\n",
            "The :on vector names the allowed declaration kinds.\n",
            "\n",
            "    (defannotation smoke-test :on [function-contract] [] `[test])\n",
            "    @smoke-test (contract check-config [] nil)\n",
            "\n",
            "Use @public on the definition to share it with other modules.\n",
        ),
    ),
    (
        "import",
        concat!(
            "Load another file, a module, and use what it shares, each name with\n",
            "the module's name and / in front.\n",
            "\n",
            "Use @public to share contracts, traits, and custom annotation definitions.\n",
            "The path has names and / only, no .aba; .. or a leading / is an error.\n",
            "For names with no prefix, see (doc use).\n",
            "\n",
        ),
    ),
    (
        "use",
        concat!(
            "Load another file, a module, and use what it shares by the names\n",
            "alone, with no module name in front.\n",
            "\n",
            "If two modules share a name, import them and qualify the name. A name\n",
            "you define yourself wins over one from use. See (doc import) for paths.",
        ),
    ),
];

/// The types, each with the doc `(doc name)` prints. `Vector<i64>` gives the
/// doc of `Vector`.
pub const TYPES: [(&str, &str); 30] = [
    (
        "String",
        concat!(
            "Owned growable UTF-8 text. Declare these runtime functions inline\n",
            "to make a String and read it as str:\n",
            "\n",
            "    @(extern \"Rust\" \"rt\" \"rt::own_text\")\n",
            "    (contract own-text [str] String)\n",
            "    @(extern \"Rust\" \"rt\" \"rt::text_view\")\n",
            "    (contract text-view [String] Ref<str>)\n",
            "    (var s (own-text \"hi\"))\n",
            "    (push! s '!')\n",
            "    (text-view s)   # \"hi!\"\n",
            "\n",
            "Rust: String\n",
        ),
    ),
    (
        "Tuple",
        "A fixed sequence of possibly different types. (tuple 1 true) constructs Tuple<i32 bool> in a file.",
    ),
    (
        "i8",
        concat!(
            "A whole number from -128 to 127, kept in one byte. A plain number\n",
            "like 42 defaults to i32, so write the type on the name to get an i8.\n",
            "\n",
            "    (def n:i8 100)\n",
            "    (+ n 27)           # 127\n",
            "    (i8 300)           # (Err \"300 does not fit in i8\")\n",
            "\n",
            "Math that goes past 127 or below -128 panics: the program stops.\n",
            "(i8 x) converts another number and gives a Result: (Ok n) when it\n",
            "fits, (Err why) when it does not. Take it apart with match.\n",
            "\n",
            "Rust: i8",
        ),
    ),
    (
        "i16",
        concat!(
            "A whole number from -32768 to 32767, kept in two bytes. Write the\n",
            "type on the name to get one, as in t:i16.\n",
            "\n",
            "    (def t:i16 -40)\n",
            "    (* t 2)            # -80\n",
            "    (i16 40000)        # (Err \"40000 does not fit in i16\")\n",
            "\n",
            "Math that goes past its range panics: the program stops. An i16\n",
            "does not mix with an i64 in math. (i16 x) converts another number\n",
            "and gives a Result, to take apart with match.\n",
            "\n",
            "Rust: i16",
        ),
    ),
    (
        "i32",
        concat!(
            "A whole number from -2147483648 to 2147483647, kept in four bytes.\n",
            "An unconstrained integer literal defaults to i32.\n",
            "\n",
            "    (def d:i32 -5)\n",
            "    (* d 3)            # -15\n",
            "    (def big:i64 3000000000)\n",
            "    (i32 big)          # (Err \"3000000000 does not fit in i32\")\n",
            "\n",
            "A number you write must fit, or it is an error before the program\n",
            "runs. Math that goes past the range panics: the program stops.\n",
            "(i32 x) converts another number and gives a Result.\n",
            "\n",
            "Rust: i32",
        ),
    ),
    (
        "i64",
        concat!(
            "A whole number from -9223372036854775808 to 9223372036854775807.\n",
            "Write the type on the binding, or supply a literal where an i64 is expected.\n",
            "\n",
            "    (def n:i64 42)\n",
            "    (/ n 5)            # 8: whole numbers drop the fraction\n",
            "    (i64 3.7)          # (Ok 3): the fraction is cut off\n",
            "\n",
            "Going past the range or dividing by 0 panics: the program stops. It\n",
            "does not mix with other number types: (+ 1 1.5) is an error before\n",
            "the program runs. (i64 x) converts a number or a char, as a Result.\n",
            "\n",
            "Rust: i64",
        ),
    ),
    (
        "i128",
        concat!(
            "A whole number from -170141183460469231731687303715884105728 to\n",
            "170141183460469231731687303715884105727, for when i64 is too small.\n",
            "\n",
            "    (def n:i128 9223372036854775807)\n",
            "    (* n n)       # 85070591730234615847396907784232501249\n",
            "\n",
            "Annotate the binding as i128 to write literals in this range.\n",
            "Arithmetic outside the range panics.\n",
            "(i128 x) converts another number and gives a Result.\n",
            "\n",
            "Rust: i128",
        ),
    ),
    (
        "isize",
        concat!(
            "A whole number that can be negative, sized to fit a memory address:\n",
            "64 bits on most computers, so the same range as an i64 there.\n",
            "\n",
            "    (def step:isize -1)\n",
            "    (* step 5)                # -5\n",
            "    (isize (len [1 2 3]))     # (Ok 3): a length as an isize\n",
            "\n",
            "isize and i64 are different types, even at the same size, and do\n",
            "not mix in math. (isize x) converts, and gives a Result. Going past\n",
            "the range panics: the program stops.\n",
            "\n",
            "Rust: isize",
        ),
    ),
    (
        "u8",
        concat!(
            "A whole number from 0 to 255: one byte. Bytes holds u8s, so it is\n",
            "the type for raw data, such as what a file or network gives.\n",
            "\n",
            "    (def b:u8 250)\n",
            "    (+ b 5)            # 255\n",
            "    (u8 300)           # (Err \"300 does not fit in u8\")\n",
            "    (u8 'A')           # (Ok 65): the char's code number\n",
            "\n",
            "Math that goes past 255 or below 0 panics: the program stops.\n",
            "(u8 x) converts a number or a char and gives a Result: (Ok n) when\n",
            "it fits, (Err why) when it does not. Take it apart with match.\n",
            "\n",
            "Rust: u8",
        ),
    ),
    (
        "u16",
        concat!(
            "A whole number from 0 to 65535, kept in two bytes. A network port\n",
            "number fits in one.\n",
            "\n",
            "    (def port:u16 8080)\n",
            "    (+ port 1)         # 8081\n",
            "    (u16 70000)        # (Err \"70000 does not fit in u16\")\n",
            "\n",
            "A u16 cannot be negative: math that goes below 0 or past 65535\n",
            "panics, which stops the program. (u16 x) converts another number\n",
            "and gives a Result, to take apart with match.\n",
            "\n",
            "Rust: u16",
        ),
    ),
    (
        "u32",
        concat!(
            "A whole number from 0 to 4294967295, kept in four bytes. A char's\n",
            "code number fits in one.\n",
            "\n",
            "    (u32 'a')          # (Ok 97): the code number of 'a'\n",
            "    (u32 -1)           # (Err \"-1 does not fit in u32\")\n",
            "    (def c:u32 4000000000)\n",
            "    (+ c 1)            # 4000000001\n",
            "\n",
            "A u32 cannot be negative: math that goes below 0 or past the top\n",
            "panics, which stops the program. (u32 x) converts a number or a\n",
            "char and gives a Result, to take apart with match.\n",
            "\n",
            "Rust: u32",
        ),
    ),
    (
        "u64",
        concat!(
            "A whole number from 0 to 18446744073709551615, kept in eight bytes.\n",
            "Use u128 for larger unsigned integers.\n",
            "\n",
            "    (def big:u64 18446744073709551615)\n",
            "    big                # 18446744073709551615\n",
            "    (u64 -1)           # (Err \"-1 does not fit in u64\")\n",
            "\n",
            "Annotate the binding as u64 to write literals in this range.\n",
            "Arithmetic outside the range panics.\n",
            "\n",
            "Rust: u64",
        ),
    ),
    (
        "u128",
        concat!(
            "A whole number from 0 to 340282366920938463463374607431768211455,\n",
            "for when u64 is too small.\n",
            "\n",
            "    (def h:u128 18446744073709551615)\n",
            "    (* h h)       # 340282366920938463426481119284349108225\n",
            "\n",
            "Annotate the binding as u128 to write literals in this range.\n",
            "Arithmetic outside the range panics.\n",
            "stops. (u128 x) converts another number and gives a Result.\n",
            "\n",
            "Rust: u128",
        ),
    ),
    (
        "usize",
        concat!(
            "A whole number from 0 up, sized to fit a memory address (64 bits on\n",
            "most computers). len gives one, and get takes one as a position.\n",
            "\n",
            "    (len [10 20 30])          # 3\n",
            "    (def i:usize 2)\n",
            "    (get [10 20 30] i)        # (Some 30)\n",
            "\n",
            "Inside a function, (var i 0) becomes a usize when you use it as a\n",
            "position. At the top level, write the type: (def i:usize 2). A usize\n",
            "cannot go below 0: (- i 1) when i is 0 panics. (usize x) converts.\n",
            "\n",
            "Rust: usize",
        ),
    ),
    (
        "f32",
        concat!(
            "A number with a fraction, in half the space of an f64. It keeps\n",
            "about 7 digits, where an f64 keeps 16; use f64 unless you need f32.\n",
            "\n",
            "    (def x:f32 1.5)\n",
            "    (+ x 0.25)         # 1.75\n",
            "    (f32 16777217)     # (Ok 16777216.0): rounded to fit\n",
            "\n",
            "A number with a point is an f64 unless where it goes says f32, and\n",
            "an f32 does not mix with an f64 in math. (f32 x) converts, as a\n",
            "Result.\n",
            "\n",
            "Rust: f32",
        ),
    ),
    (
        "f64",
        concat!(
            "A number with a fraction, such as 1.5 or -0.25. A number written\n",
            "with a point and no type is an f64.\n",
            "\n",
            "    (/ 7.0 2.0)        # 3.5\n",
            "    (+ 0.1 0.2)        # 0.30000000000000004: close, not exact\n",
            "    (f64 2)            # (Ok 2.0): a whole number as an f64\n",
            "\n",
            "Write 2.0, not 2, where an f64 goes: (+ 1 1.5) is an error, as 1 is\n",
            "an integer. Dividing by 0.0 does not panic; it gives inf. (i64 x) turns\n",
            "an f64 into a whole number, cutting off the fraction, as a Result.\n",
            "\n",
            "Rust: f64",
        ),
    ),
    (
        "char",
        concat!(
            "One character of text, such as a letter, a digit or an emoji,\n",
            "written in single quotes: 'a'. Text in double quotes is a str.\n",
            "\n",
            "    'a'                # 'a'\n",
            "    (u32 'a')          # (Ok 97): the character's code number\n",
            "    (char 98)          # (Ok 'b'): the character with code 98\n",
            "\n",
            "'a' and \"a\" are different types: (== 'a' \"a\") is an error before\n",
            "the program runs. (char n) gives an Err when n is the code of no\n",
            "character, such as -1.\n",
            "\n",
            "Rust: char",
        ),
    ),
    (
        "bool",
        concat!(
            "true or false. Comparisons give one, and if needs one to choose\n",
            "which branch to run.\n",
            "\n",
            "    (< 1 2)                   # true\n",
            "    (== 1 2)                  # false\n",
            "    (if (< 1 2) \"yes\" \"no\")   # \"yes\"\n",
            "\n",
            "Only a bool works as a condition: 0, nil and \"\" are not false, and\n",
            "(if 1 ...) is an error before the program runs. Names that give a\n",
            "bool end in ?, such as done? and null?.\n",
            "\n",
            "Rust: bool",
        ),
    ),
    (
        "nil",
        concat!(
            "Nothing: the value a form gives when it has nothing to give back.\n",
            "nil is both the value and the name of its type.\n",
            "\n",
            "    (var xs ![1 2])\n",
            "    (push! xs 3)       # nil: it changes xs and gives nothing back\n",
            "\n",
            "With aba --eval a nil result prints nothing. A contract whose result\n",
            "is nil says the function gives nothing back. nil is not false or 0:\n",
            "(if nil 1 2) is an error. For a value that may be missing, use an\n",
            "Option.\n",
            "\n",
            "Rust: () (the unit type)",
        ),
    ),
    (
        "str",
        concat!(
            "Read-only UTF-8 text in double quotes, such as \"hello\". A var lets\n",
            "you replace the value with set!. For growable text, see (doc String).\n",
            "\n",
            "    (len \"hello\")      # 5\n",
            "    (str 42)           # (Ok \"42\"): a number as text\n",
            "    (var s \"hi\")\n",
            "    (set! s \"hello\")\n",
            "\n",
            "len counts bytes: (len \"héllo\") is 6. Use iter to visit characters.\n",
            "(str x) converts a value to text and gives a Result.\n",
            "\n",
            "Rust: str",
        ),
    ),
    (
        "Array",
        concat!(
            "A fixed number of values of one type, side by side. The count is\n",
            "part of the type: Array<f64 3> holds exactly 3 f64s.\n",
            "\n",
            "    (def pos:Array<f64 3> [1.0 2.0 3.0])\n",
            "    (get pos 0)        # (Some 1.0): positions start at 0\n",
            "    (get pos 5)        # None: there is no item 5\n",
            "\n",
            "[1 2 3] makes an Array<i32 3> without a type annotation. An Array cannot\n",
            "grow: push! on one is an error, and so is the wrong count of items.\n",
            "Use a Vector when the count changes.\n",
            "\n",
            "Rust: [f64; 3]",
        ),
    ),
    (
        "Dict",
        concat!(
            "A dictionary holds keys and values of one type each. Its keys support Equal and Hash.\n",
            "\n",
            "    (def scores !{\"Ada\" 10 \"Bo\" 20})\n",
            "    (get scores \"Ada\")        # (Some 10)\n",
            "    (get scores \"missing\")    # None\n",
            "    (var empty:Dict<str i32> !{})\n",
            "\n",
            "A nonempty literal infers Dict<K V> from its entries. An empty one needs a type.\n",
            "Literal keys must be unique. Lookup copies copyable values and borrows the rest.",
        ),
    ),
    (
        "Vector",
        concat!(
            "A list of values of one type that can grow and shrink. ![1 2 3]\n",
            "makes one; its type is written Vector<i32>, a Vector of i32s.\n",
            "\n",
            "    (get ![10 20 30] 0)   # (Some 10): positions start at 0\n",
            "    (get ![10 20 30] 5)   # None: nothing is at 5\n",
            "    (var xs ![1 2])\n",
            "    (push! xs 3)         # nil: xs is now ![1 2 3]\n",
            "\n",
            "Name it with var to change it. An empty one needs its type written:\n",
            "(var xs:Vector<str> ![]). (def b xs) hands xs to b, so xs cannot be\n",
            "used after; (clone xs) makes a copy.\n",
            "\n",
            "Rust: Vec<i32>, made with vec![1, 2, 3]",
        ),
    ),
    (
        "Items",
        concat!(
            "Goes over the values of a Vector, Array, str or Bytes one at a time.\n",
            "(iter xs) makes one, and each (next! it) gives the next value.\n",
            "\n",
            "    (var it (iter [10 20]))\n",
            "    (next! it)         # (Some 10)\n",
            "    (next! it)         # (Some 20)\n",
            "    (next! it)         # None: nothing is left\n",
            "\n",
            "Name it with var, since next! changes it. A str gives its chars one\n",
            "at a time: (iter \"hi\") is an Items<char>.\n",
            "\n",
            "Rust: impl Iterator<Item = i32>; (next! it) is it.next()",
        ),
    ),
    (
        "Bytes",
        concat!(
            "Raw bytes in a row that can grow, each a u8 (a number from 0 to\n",
            "255). Use it for binary data.\n",
            "\n",
            "    (Bytes 3)          # (Bytes [0 0 0]): 3 zero bytes\n",
            "    (Bytes \"hi\")       # (Ok (Bytes [104 105])): the text's bytes\n",
            "    (var b (Bytes 0))\n",
            "    (push! b 33)       # nil: b is now (Bytes [33])\n",
            "\n",
            "(Bytes \"hi\") gives a Result; take it apart with match. A number past\n",
            "255 is an error before the program runs. (str b) turns bytes back\n",
            "into text, as a Result: an Err when they are not valid text (UTF-8).\n",
            "\n",
            "Rust: Vec<u8>",
        ),
    ),
    (
        "Option",
        concat!(
            "A value that may be missing: (Some 5) holds a value, None holds\n",
            "nothing. Things that may find nothing, such as get, give one.\n",
            "\n",
            "    (get [10 20] 1)        # (Some 20)\n",
            "    (get [10 20] 5)        # None: nothing is at 5\n",
            "    (match (get [10 20] 5) (Some x) x None 0)   # 0\n",
            "\n",
            "(Some 3) is not 3: (+ (Some 3) 1) is an error. Take the value out\n",
            "with match, and say what to give for None. A None on its own needs\n",
            "its type written: (def o:Option<i64> None).\n",
            "\n",
            "Rust: Option<i64>: Some(5) or None",
        ),
    ),
    (
        "Result",
        concat!(
            "The answer from something that can fail: (Ok value) when it worked,\n",
            "(Err why) when it did not. Conversions such as (u8 x) give one.\n",
            "\n",
            "    (u8 200)           # (Ok 200)\n",
            "    (u8 300)           # (Err \"300 does not fit in u8\")\n",
            "    (match (u8 300) (Ok n) n (Err why) 0)   # 0\n",
            "\n",
            "Result<u8 str> holds a u8, or a str saying why it failed. A match\n",
            "must cover Ok and Err, or the program will not run. In a function\n",
            "that gives a Result, (try r) gives what Ok holds or returns the Err.\n",
            "\n",
            "Rust: Result<u8, String>: Ok(200) or Err(why)",
        ),
    ),
    (
        "Ptr",
        concat!(
            "An address in memory that a C function gave. Aba cannot look inside\n",
            "it; it can pass it to C, compare two with ==, and test it with null?.\n",
            "\n",
            "A header-backed C binding can return a Ptr. See C imports in the README.\n",
            "\n",
            "null? is true for C's NULL, the empty address C often gives when it\n",
            "fails: check it before you pass a Ptr on. Only C makes a Ptr: there\n",
            "is no (Ptr ...), and no math on one.\n",
            "\n",
            "Rust: *mut c_void (C's void*)",
        ),
    ),
    (
        "Chan",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "Carries values of one type between abaisms: tasks started with\n",
            "weave, which take turns. send! puts a value in; take! takes one out.\n",
            "\n",
            "    (def ch:Chan<i64> (chan))\n",
            "    (def tx (clone ch))\n",
            "    (weave (fn [] (send! tx 42)))\n",
            "    (take! ch)         # 42\n",
            "\n",
            "Write its type on the name. (chan) holds nothing, so send! waits for\n",
            "a taker; (chan 8) holds 8. The fn given to weave takes the names it\n",
            "uses, so hand it a clone made before the fn, as tx is above.\n",
            "\n",
            "Rust: std::sync::mpsc::sync_channel; one Chan is both ends",
        ),
    ),
    (
        "Dread",
        concat!(
            "Experimental concurrency feature. See Experimental concurrency in the README.\n",
            "\n",
            "A function that can pause and later carry on where it left off.\n",
            "(dread f) wraps a fn that takes nothing; (yield) inside it pauses.\n",
            "\n",
            "    (def d (dread (fn [] (yield) 42)))\n",
            "    (resume d)         # None: it paused at yield\n",
            "    (resume d)         # (Some 42): it finished with 42\n",
            "    (done? d)          # true\n",
            "\n",
            "A Dread<i32> is one whose fn ends with an i32. yield also pauses\n",
            "from inside functions the fn calls. Resuming a finished one panics,\n",
            "so check (done? d) first.\n",
            "\n",
            "Rust: none in stable Rust; nightly's std::ops::Coroutine is close",
        ),
    ),
];

/// The part of a value that a key names, for `put!` and `replace!`: the
/// place the value is at, how a new part is put in, and what the part holds.
struct Part {
    place: Place,
    named: Named,
    /// The type of the whole value.
    of: Type,
    op: PlaceOp,
    /// The type of the part.
    holds: Type,
    /// The index, for an item; a field has none.
    index: Option<Node>,
}

impl Checker {
    fn part(
        &self,
        name: &str,
        target: &Expr,
        key: &Expr,
        scope: &mut Scope,
    ) -> Result<Part, Diagnostic> {
        let wrong = |arg: &Expr, expected: &str, found: &Type| {
            Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
                .at(arg.span)
                .label(format!("expected {expected}, found `{found}`"))
                .help(format!("`{name}` takes {expected} here"))
        };
        let (place, of, named) = self.place(target, scope)?;
        let (op, holds, index) = match (&of, &key.kind) {
            (Type::Dict(key_ty, value_ty), _) if name == "put!" => {
                let (_, node) = self.check(key, scope, Some(key_ty), Use::Move)?;
                (PlaceOp::PutDict, value_ty.as_ref().clone(), Some(node))
            }
            (Type::Struct(def), ExprKind::Keyword(field)) => {
                let Some((index, field_ty)) = self.field_of(def, field) else {
                    return Err(self.unknown_field(def, field, key.span));
                };
                (PlaceOp::PutField(index as u32), field_ty.clone(), None)
            }
            _ => {
                let Some(item) = item_of(&of) else {
                    return Err(wrong(
                        target,
                        "an `Array`, `Vector`, `Bytes` or struct",
                        &of,
                    ));
                };
                let (index_ty, index_node) = self.infer_quiet(key, scope, &Type::Usize)?;
                if !self.settles(&index_ty, &Type::Usize) {
                    return Err(wrong(key, "a `usize` index", &index_ty));
                }
                (PlaceOp::PutIndex, item, Some(index_node))
            }
        };
        Ok(Part {
            place,
            named,
            of,
            op,
            holds,
            index,
        })
    }

    /// Reads what a changing form's target holds, through the borrow `place` made
    /// of it: working the part out again would touch the value while it is borrowed.
    fn read_place(
        &self,
        target: &Expr,
        named: &Named,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        match &target.kind {
            ExprKind::Name(_) => self.check_read(target, scope),
            _ => {
                let through = Expr {
                    kind: ExprKind::Name(named.written.to_string()),
                    span: target.span,
                };
                self.check_read(&through, scope)
            }
        }
    }

    /// `(replace! place key value)`, as Rust's `mem::replace(&mut bag.items, value)`:
    /// the value goes where the part is, and the old one comes back, owned.
    pub(super) fn check_replace_part(
        &self,
        name: &str,
        target: &Expr,
        key: &Expr,
        value: &Expr,
        span: Span,
        scope: &mut Scope,
    ) -> Result<(Type, Node), Diagnostic> {
        let part = self.part(name, target, key, scope)?;
        // a name of its own for what the checker works out once: no code
        // can write a name with a space in it
        let mut steps = Vec::new();
        let mut keep = |scope: &mut Scope, what: &str, node: Node| {
            let ty = node.ty.clone();
            let name: Rc<str> = format!(" {what}{}", scope.next_slot).into();
            let slot = scope.bind(&name, ty.clone(), false);
            steps.push(NodeKind::Def(slot, Box::new(node), span).of(Type::Nil));
            (slot, name, ty)
        };
        // the index is worked out once, the old part read, the new one
        // put in, and the old one given
        let index = part.index.map(|node| keep(scope, "at", node).0);
        let at = |slot: Slot| NodeKind::Local(slot).of(Type::Usize);
        let (_, whole) = self.read_place(target, &part.named, scope)?;
        let read = match (&part.op, index) {
            (PlaceOp::PutField(field), _) => NodeKind::Field(Box::new(whole), *field),
            (_, Some(slot)) => NodeKind::Item(Box::new(whole), Box::new(at(slot)), span),
            (_, None) => unreachable!("an item is put at an index"),
        };
        let (old, old_name, _) = keep(scope, "old", read.of(part.holds.clone()));
        let (_, value_node) = self.check(value, scope, Some(&part.holds), Use::Move)?;
        let value_node = match part.op {
            PlaceOp::PutField(field) => {
                self.checked_c_bit_field(&part.of, field as usize, value, value_node)?
            }
            _ => value_node,
        };
        let mut args: Vec<Node> = index.map(at).into_iter().collect();
        args.push(value_node);
        steps.push(
            NodeKind::Change {
                op: part.op,
                place: part.place,
                target: part.named,
                held: part.of,
                args,
                span,
            }
            .of(Type::Nil),
        );
        let given = NodeKind::Use {
            place: Place::Local(old),
            named: Named {
                written: old_name.clone(),
                held: old_name,
                span,
            },
            gives: true,
            takes: true,
        };
        steps.push(given.of(part.holds.clone()));
        Ok(typed(part.holds, NodeKind::Do(steps)))
    }
}

/// The type a copy of a `ty` has: what `ty` was lent, the copy owns.
fn owned(ty: &Type) -> Type {
    let part = |item: &Type| Box::new(owned(item));
    match ty {
        Type::Ref {
            mutable: false,
            inner,
            ..
        } => owned(inner),
        Type::Option(item) => Type::Option(part(item)),
        Type::Vector(item) => Type::Vector(part(item)),
        Type::Array(item, length) => Type::Array(part(item), *length),
        Type::Result(ok, err) => Type::Result(part(ok), part(err)),
        other => other.clone(),
    }
}

pub(super) fn lent(item: Type) -> Type {
    match item.is_copy() {
        true => item,
        false => Type::Ref {
            mutable: false,
            source: None,
            inner: Box::new(item),
        },
    }
}

pub(super) fn is_builtin(name: &str) -> bool {
    BUILTINS.iter().any(|(builtin, _)| *builtin == name)
}

fn literal(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Int(_) | ExprKind::UInt(_) | ExprKind::Float(_)
    )
}

fn wrong(arg: &Expr, expected: &str, found: &Type) -> Diagnostic {
    Diagnostic::error(Code::WrongArgumentType, "wrong argument type")
        .at(arg.span)
        .label(format!("expected {expected}, found `{found}`"))
        .help(format!("pass {expected} here"))
}

fn missing_trait(arg: &Expr, ty: &Type, trait_name: &str, what: &str) -> Diagnostic {
    let help = match (trait_name, ty) {
        ("Equal", Type::Struct(_) | Type::Variant(_)) => {
            format!(
                "derive it on the contract of `{ty}`, @(derive Equal), or add (impl Equal {ty} ...)"
            )
        }
        (_, Type::Struct(_) | Type::Variant(_)) => format!("add (impl {trait_name} {ty} ...)"),
        (_, Type::Param(_)) => format!("add the bound to the contract: {ty}:{trait_name}"),
        _ => format!("compare values whose type is {trait_name}, such as numbers"),
    };
    Diagnostic::error(Code::MissingTrait, format!("`{ty}` is not {trait_name}"))
        .at(arg.span)
        .label(format!("{what} needs {trait_name}"))
        .help(help)
}

impl Checker {
    /// Checks every argument as one type: the first that is not a bare number
    /// decides it. `wanted` says which types will do, when the form takes only some.
    fn same_type(
        &self,
        args: &[Expr],
        scope: &mut Scope,
        wanted: Option<&dyn Fn(&Type) -> bool>,
        asked: Option<&Type>,
    ) -> Result<(Type, Vec<Node>), Diagnostic> {
        // numbers written with no type, and nothing else, are the number
        // type the place asks for, as Rust's `v[1 - 1]` is a usize
        let asked = asked.filter(|ty| ty.is_number());
        let (named, literals): (Vec<usize>, Vec<usize>) =
            (0..args.len()).partition(|&index| !literal(&args[index]));
        let mut checked: Vec<Option<(Type, Node)>> = (0..args.len()).map(|_| None).collect();
        let mut ty = Type::Never;
        for index in named.into_iter().chain(literals) {
            let (found, node) = match (wanted, asked) {
                (_, Some(asked)) if literal(&args[index]) => {
                    self.check(&args[index], scope, Some(asked), Use::Read)?
                }
                (Some(wanted), _) => self.read_or_item(&args[index], scope, wanted)?,
                (None, _) => self.check_read(&args[index], scope)?,
            };
            let decides = found != Type::Never;
            checked[index] = Some((found.clone(), node));
            if decides {
                ty = found;
                break;
            }
        }
        let mut nodes = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let (found, node) = match checked[index].take() {
                Some(done) => done,
                None => self.infer_quiet(arg, scope, &ty)?,
            };
            // a number written with no type takes the type of the others,
            // and says nothing of what an untyped name beside it is
            let takes_theirs = literal(arg) && self.is_open(&self.filled(&ty));
            if !takes_theirs && !self.settles(&found, &ty) {
                return Err(wrong(arg, &format!("`{ty}`"), &found));
            }
            nodes.push(node);
        }
        Ok((ty, nodes))
    }

    /// Reads `arg`. When what it gives will not do and it is an item by its
    /// index whose own type will, it is the item where it is.
    fn read_or_item(
        &self,
        arg: &Expr,
        scope: &mut Scope,
        wanted: &dyn Fn(&Type) -> bool,
    ) -> Result<(Type, Node), Diagnostic> {
        // only `(get v i)` can be either: anything else is read once
        if !by_index(arg) {
            return self.check_read(arg, scope);
        }
        // each way is worked out on a copy of the scope, kept when it does
        let mut probe = scope.clone();
        if let Ok((ty, node)) = self.check_read(arg, &mut probe)
            && wanted(&ty)
        {
            *scope = probe;
            return Ok((ty, node));
        }
        let mut probe = scope.clone();
        if let Ok(Some((lent, node))) = self.item_lent(arg, None, &mut probe)
            && wanted(lent.read())
        {
            *scope = probe;
            return Ok(crate::expr::strip(lent, node, arg.span));
        }
        self.check_read(arg, scope)
    }

    /// Checks `arg` hoping for `expected`, but reports a different type as
    /// a wrong argument rather than a mismatch.
    fn infer_quiet(
        &self,
        arg: &Expr,
        scope: &mut Scope,
        expected: &Type,
    ) -> Result<(Type, Node), Diagnostic> {
        match self.check(arg, scope, Some(expected), Use::Read) {
            Err(error)
                if error.kind == aba_core::errors::diagnostic::Kind::Error(Code::TypeMismatch) =>
            {
                self.check_read(arg, scope)
            }
            other => other,
        }
    }

    pub(super) fn check_builtin(
        &self,
        name: &str,
        args: &[Expr],
        span: Span,
        scope: &mut Scope,
        expected: Option<&Type>,
    ) -> Result<(Type, Node), Diagnostic> {
        let call = |op: Op, args: Vec<Node>| NodeKind::Builtin { op, args, span };
        match name {
            "+" | "-" | "*" | "/" | "%" => {
                let rem = name == "%";
                if rem && args.len() != 2 {
                    return Err(count_error(span, name, "2 arguments"));
                }
                if args.len() < 2 {
                    return Err(count_error(span, name, "at least 2 arguments"));
                }
                let (ty, nodes) = self.same_type(args, scope, Some(&Type::is_number), expected)?;
                if !ty.is_number() {
                    let need = if rem { "a whole number" } else { "a number" };
                    return Err(wrong(&args[0], need, &ty));
                }
                let op = match name {
                    "+" => Op::Add,
                    "-" => Op::Sub,
                    "*" => Op::Mul,
                    "/" => Op::Div,
                    _ => Op::Rem,
                };
                Ok(typed(ty, call(op, nodes)))
            }
            "wrapping-add" => {
                if args.len() != 2 {
                    return Err(count_error(span, name, "2 arguments"));
                }
                let (ty, nodes) = self.same_type(args, scope, Some(&Type::is_integer), expected)?;
                if !ty.is_integer() {
                    return Err(wrong(&args[0], "a whole number", &ty));
                }
                Ok(typed(ty, call(Op::WrappingAdd, nodes)))
            }
            "bit-and" | "bit-or" | "bit-xor" | "bit-not" | "shift-left" | "shift-right" => {
                let (op, takes) = match name {
                    "bit-and" => (Op::BitAnd, None),
                    "bit-or" => (Op::BitOr, None),
                    "bit-xor" => (Op::BitXor, None),
                    "bit-not" => (Op::BitNot, Some(1)),
                    "shift-left" => (Op::ShiftLeft, Some(2)),
                    _ => (Op::ShiftRight, Some(2)),
                };
                match takes {
                    Some(1) if args.len() != 1 => {
                        return Err(count_error(span, name, "1 argument"));
                    }
                    Some(2) if args.len() != 2 => {
                        return Err(count_error(span, name, "2 arguments"));
                    }
                    None if args.len() < 2 => {
                        return Err(count_error(span, name, "at least 2 arguments"));
                    }
                    _ => {}
                }
                let (ty, nodes) = self.same_type(args, scope, Some(&Type::is_integer), expected)?;
                if !ty.is_integer() {
                    return Err(wrong(&args[0], "a whole number", &ty));
                }
                Ok(typed(ty, call(op, nodes)))
            }
            "==" | "<" => {
                if args.len() != 2 {
                    return Err(count_error(span, name, "2 arguments"));
                }
                // `<` takes what can be put in order, which an `Option`
                // cannot; `==` takes an `Option` as it is
                let ordered: &dyn Fn(&Type) -> bool = &Type::is_comp;
                let whole: &dyn Fn(&Type) -> bool = &|ty| !matches!(ty, Type::Option(_));
                let mut as_written = scope.clone();
                let (ty, nodes) = match name {
                    "<" => self.same_type(args, scope, Some(ordered), None)?,
                    // an item by its index against a value of its own
                    // type, as Rust's `nums[1] == 2`
                    _ => match self.same_type(args, &mut as_written, None, None) {
                        Ok(done) => {
                            *scope = as_written;
                            done
                        }
                        Err(_) => self.same_type(args, scope, Some(whole), None)?,
                    },
                };
                if name == "==" {
                    let Some(hook) = self.equal_hook(&ty) else {
                        return Err(missing_trait(&args[0], &ty, "Equal", &format!("`{name}`")));
                    };
                    let node = match hook {
                        Hook::Plain => call(Op::Eq, nodes),
                        Hook::Call(slot) => NodeKind::Call {
                            callee: Box::new(self.impl_fn("Equal", "==", &ty, slot)),
                            args: nodes.into_iter().map(Arg::Value).collect(),
                            span,
                        },
                        hook => {
                            let [a, b]: [Node; 2] = nodes.try_into().expect("== takes 2 arguments");
                            NodeKind::Equal {
                                hook: Rc::new(hook),
                                args: Box::new([a, b]),
                                negate: false,
                                span,
                            }
                        }
                    };
                    return Ok(typed(Type::Bool, node));
                }
                let op = Op::Lt;
                let bound = matches!(&ty, Type::Param(p) if p.has("Comp"));
                if ty.is_comp() || bound {
                    return Ok(typed(Type::Bool, call(op, nodes)));
                }
                let Some(slot) = self.impl_slot("Comp", &ty, "compare") else {
                    return Err(missing_trait(&args[0], &ty, "Comp", &format!("`{name}`")));
                };
                // the order compare gives is compared with Order/Equal
                let order = self.enums[crate::checker::ORDER].clone();
                let compared = NodeKind::Call {
                    callee: Box::new(self.impl_fn("Comp", "compare", &ty, slot)),
                    args: nodes.into_iter().map(Arg::Value).collect(),
                    span,
                }
                .of(Type::Enum(order.clone()));
                let equal = NodeKind::Const(Const::Enum(order.clone(), 1)).of(Type::Enum(order));
                Ok(typed(Type::Bool, call(op, vec![compared, equal])))
            }
            "len" => {
                let [arg] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                let sized = |ty: &Type| {
                    ty.item().is_some()
                        || matches!(ty.read(), Type::Str | Type::String | Type::Bytes)
                };
                let (ty, node) = self.read_or_item(arg, scope, &sized)?;
                if ty.item().is_none()
                    && !matches!(ty.read(), Type::Str | Type::String | Type::Bytes)
                {
                    return Err(wrong(arg, "an `Array`, `Vector`, `str` or `Bytes`", &ty));
                }
                Ok(typed(Type::Usize, call(Op::Len, vec![node])))
            }
            "at" => {
                let [target, key] = args else {
                    return Err(count_error(span, name, "2 arguments"));
                };
                let (ty, value) = self.check_read(target, scope)?;
                let Some(item) = ty.item() else {
                    return Err(wrong(target, "an array or vector", &ty));
                };
                let (_, index) = self.check(key, scope, Some(&Type::Usize), Use::Read)?;
                Ok(typed(
                    lent(item.clone()),
                    NodeKind::Item(Box::new(value), Box::new(index), span),
                ))
            }
            "get" => {
                let [target, key] = args else {
                    return Err(count_error(span, name, "2 arguments"));
                };
                // an item read by its index on the way to a part of it is the item where
                // it is, as Rust's `people[a].age`: it panics when there is none
                let (ty, target_node) = match self.item_lent(target, None, scope)? {
                    Some((lent, node)) => crate::expr::strip(lent, node, target.span),
                    None => self.check_read(target, scope)?,
                };
                match (&ty, &key.kind) {
                    (Type::Struct(def), ExprKind::Keyword(field)) => {
                        let Some((index, field_ty)) = self.field_of(def, field) else {
                            return Err(self.unknown_field(def, field, key.span));
                        };
                        Ok(typed(
                            field_ty.clone(),
                            NodeKind::Field(Box::new(target_node), index as u32),
                        ))
                    }
                    (Type::Struct(_), _) => Err(wrong(key, "a field name like `:x`", &ty)),
                    (Type::Dict(key_type, value), _) => {
                        let (_, key) = self.check(key, scope, Some(key_type), Use::Read)?;
                        Ok(typed(
                            Type::Option(Box::new(lent(value.as_ref().clone()))),
                            call(Op::Get, vec![target_node, key]),
                        ))
                    }
                    // a str's byte at an offset, read in place, as Rust's
                    // s.as_bytes().get(i) reads it
                    (Type::Str, _) => {
                        let (index_ty, index_node) = self.infer_quiet(key, scope, &Type::Usize)?;
                        if !self.settles(&index_ty, &Type::Usize) {
                            return Err(wrong(key, "a `usize` index", &index_ty));
                        }
                        Ok(typed(
                            Type::Option(Box::new(Type::U8)),
                            call(Op::Get, vec![target_node, index_node]),
                        ))
                    }
                    _ => {
                        let Some(item) = item_of(&ty) else {
                            return Err(wrong(
                                target,
                                "an `Array`, `Vector`, `Bytes`, `str` or struct",
                                &ty,
                            ));
                        };
                        let (index_ty, index_node) = self.infer_quiet(key, scope, &Type::Usize)?;
                        if !self.settles(&index_ty, &Type::Usize) {
                            return Err(wrong(key, "a `usize` index", &index_ty));
                        }
                        Ok(typed(
                            Type::Option(Box::new(lent(item))),
                            call(Op::Get, vec![target_node, index_node]),
                        ))
                    }
                }
            }
            "remove!" => {
                let [target, key] = args else {
                    return Err(count_error(span, name, "2 arguments"));
                };
                let (place, held, target_name) = self.place(target, scope)?;
                let Type::Dict(key_type, value) = &held else {
                    return Err(wrong(target, "a dictionary", &held));
                };
                let (_, key) = self.check(key, scope, Some(key_type), Use::Read)?;
                let ty = Type::Option(value.clone());
                Ok(typed(
                    ty,
                    NodeKind::Change {
                        op: PlaceOp::RemoveDict,
                        place,
                        target: target_name,
                        held,
                        args: vec![key],
                        span,
                    },
                ))
            }
            "put!" => {
                let [target, key, value] = args else {
                    return Err(count_error(span, name, "3 arguments"));
                };
                // a part whose value has a `drop!`: the old value is taken out and dropped
                // as the new one goes in, as Rust's `v[0] = mk("c")` drops what `v[0]` held
                let mut probe = scope.clone();
                let part = self.part(name, target, key, &mut probe)?;
                if !matches!(part.op, PlaceOp::PutDict) && self.needs_drop(&part.holds) {
                    let (old, node) =
                        self.check_replace_part(name, target, key, value, span, scope)?;
                    let hook = Rc::new(self.drop_hook(&old));
                    return Ok(typed(Type::Nil, NodeKind::Discard(Box::new(node), hook)));
                }
                // the value is worked out before the part is borrowed, so it may read the
                // part, as Rust's `s.counts[0] = first(&s.counts) + 1` does
                let early = match &target.kind {
                    ExprKind::Name(_) => None,
                    _ => {
                        let mut probe = scope.clone();
                        let holds = self.part(name, target, key, &mut probe)?.holds;
                        let (_, node) = self.check(value, scope, Some(&holds), Use::Move)?;
                        let mut held = Vec::new();
                        let node = self.hold_if_leaving(node, true, span, scope, &mut held);
                        scope.prelude.extend(held);
                        Some(node)
                    }
                };
                let part = self.part(name, target, key, scope)?;
                let value_node = match early {
                    Some(node) => node,
                    None => self.check(value, scope, Some(&part.holds), Use::Move)?.1,
                };
                let value_node = match part.op {
                    PlaceOp::PutField(field) => {
                        self.checked_c_bit_field(&part.of, field as usize, value, value_node)?
                    }
                    _ => value_node,
                };
                // a value put into a part that borrows is marked with the part's type, so
                // the borrow checker can tell what is borrowed under which source name
                let value_node = match part.holds.sources().is_empty() {
                    true => value_node,
                    false => {
                        let body = Box::new(value_node);
                        let drops = Vec::new();
                        NodeKind::Scoped { body, drops }.of(part.holds.clone())
                    }
                };
                let mut nodes: Vec<Node> = part.index.into_iter().collect();
                nodes.push(value_node);
                Ok(typed(
                    Type::Nil,
                    NodeKind::Change {
                        op: part.op,
                        place: part.place,
                        target: part.named,
                        held: part.of,
                        args: nodes,
                        span,
                    },
                ))
            }
            "swap!" => {
                let [target, first, second] = args else {
                    return Err(count_error(span, name, "3 arguments"));
                };
                let (place, of, named) = self.place(target, scope)?;
                let Some(item) = of.item().cloned() else {
                    return Err(wrong(target, "an `Array` or `Vector`", &of));
                };
                let mut steps = Vec::new();
                // each index is worked out once and each item put where the other was. The
                // names only stand in for the items: the vector owns both, so neither is dropped
                let mut keep = |scope: &mut Scope, what: &str, node: Node| {
                    let ty = node.ty.clone();
                    let name: Rc<str> = format!(" {what}{}", scope.next_slot).into();
                    let slot = scope.bind(&name, ty.clone(), false);
                    if let Some(local) = scope.locals.last_mut() {
                        local.lent = true;
                    }
                    steps.push(NodeKind::Def(slot, Box::new(node), span).of(Type::Nil));
                    let named = Named {
                        written: name.clone(),
                        held: name,
                        span,
                    };
                    let read = NodeKind::Use {
                        place: Place::Local(slot),
                        named,
                        gives: false,
                        takes: false,
                    };
                    read.of(ty)
                };
                let mut index = |scope: &mut Scope, key: &Expr, what: &str| {
                    let (ty, node) = self.infer_quiet(key, scope, &Type::Usize)?;
                    match self.settles(&ty, &Type::Usize) {
                        true => Ok(keep(scope, what, node)),
                        false => Err(wrong(key, "a `usize` index", &ty)),
                    }
                };
                let at = index(scope, first, "at")?;
                let to = index(scope, second, "to")?;
                let (_, whole) = self.read_place(target, &named, scope)?;
                let item_at = |index: &Node| {
                    NodeKind::Item(Box::new(whole.clone()), Box::new(index.clone()), span)
                        .of(item.clone())
                };
                let one = keep(scope, "one", item_at(&at));
                let other = keep(scope, "other", item_at(&to));
                for (index, value) in [(at, other), (to, one)] {
                    steps.push(
                        NodeKind::Change {
                            op: PlaceOp::PutIndex,
                            place,
                            target: named.clone(),
                            held: of.clone(),
                            args: vec![index, value],
                            span,
                        }
                        .of(Type::Nil),
                    );
                }
                Ok(typed(Type::Nil, NodeKind::Do(steps)))
            }
            "push!" | "pop!" => {
                let needed = if name == "push!" { 2 } else { 1 };
                if args.len() != needed {
                    return Err(count_error(span, name, &crate::checker::plural(needed)));
                }
                // the value is worked out before the part is borrowed, so it may read the
                // part, as in Rust's `s.items.push(s.items.len())`
                let early = match (name, &args[0].kind) {
                    ("push!", kind) if !matches!(kind, ExprKind::Name(_)) => {
                        let mut probe = scope.clone();
                        let (_, part, _) = self.place(&args[0], &mut probe)?;
                        let item = match &part {
                            Type::Vector(item) => Some(item.as_ref().clone()),
                            Type::Bytes => Some(Type::U8),
                            _ => None,
                        };
                        match (item, &part) {
                            (Some(item), _) => {
                                let (_, node) =
                                    self.check(&args[1], scope, Some(&item), Use::Move)?;
                                let mut held = Vec::new();
                                let node = self.hold_if_leaving(node, true, span, scope, &mut held);
                                scope.prelude.extend(held);
                                Some(node)
                            }
                            // a text pushed onto a text that is a part
                            (None, Type::Str | Type::String) => {
                                let (_, node) = self.check_read(&args[1], scope)?;
                                let mut held = Vec::new();
                                let node = self.hold_if_leaving(node, true, span, scope, &mut held);
                                scope.prelude.extend(held);
                                Some(node)
                            }
                            (None, _) => None,
                        }
                    }
                    _ => None,
                };
                let (mut place, mut ty, target) = self.place(&args[0], scope)?;
                // A part that is a borrow to change, as a field may be:
                // what it points at is changed, as Rust's `*w.out` is.
                if let Type::Ref {
                    mutable: true,
                    inner,
                    ..
                } = ty.clone()
                {
                    let (lent, node) = self.check(&args[0], scope, None, Use::Read)?;
                    // named as the code names the part, so an error says it;
                    // the space keeps any code from writing it
                    let name = match &args[0].kind {
                        ExprKind::Name(written) => format!(" {written}"),
                        _ => " part".to_string(),
                    };
                    let slot = scope.bind(&name, lent, false);
                    scope
                        .prelude
                        .push(NodeKind::Def(slot, Box::new(node), span).of(Type::Nil));
                    place = Place::Local(slot);
                    ty = *inner;
                }
                if self.v1_scripts && ty == Type::Str && name == "push!" {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        "cannot append to read-only text",
                    )
                    .at(args[0].span)
                    .help("use an owned String; (doc String) shows how to make one"));
                }
                if matches!(ty, Type::Str | Type::String) && name == "push!" {
                    let (found, node) = match early {
                        Some(node) => (node.ty.clone(), node),
                        None => self.check_read(&args[1], scope)?,
                    };
                    if !matches!(found.read(), Type::Str | Type::String | Type::Char) {
                        return Err(wrong(&args[1], "a `str` or `char`", &found));
                    }
                    let push = NodeKind::Change {
                        op: PlaceOp::Push,
                        place,
                        target: target.clone(),
                        held: ty.clone(),
                        args: vec![node],
                        span,
                    };
                    return Ok(typed(Type::Nil, push));
                }
                let byte = Box::new(Type::U8);
                let item = match &ty {
                    Type::Vector(item) => item,
                    // a byte is a u64 from 0 to 255; a bigger one panics
                    Type::Bytes => &byte,
                    _ => {
                        return Err(wrong(
                            &args[0],
                            "a `Vector` or `Bytes` (an Array has a fixed size)",
                            &ty,
                        ));
                    }
                };
                if name == "pop!" {
                    let gives = Type::Option(item.clone());
                    return Ok(typed(
                        gives,
                        NodeKind::Change {
                            op: PlaceOp::Pop,
                            place,
                            target: target.clone(),
                            held: ty.clone(),
                            args: Vec::new(),
                            span,
                        },
                    ));
                }
                let node = match early {
                    Some(node) => node,
                    None => self.check(&args[1], scope, Some(item), Use::Move)?.1,
                };
                // an item that borrows is marked with the type the vector holds, so the
                // borrow checker can tell what is borrowed under which source name
                let node = match item.sources().is_empty() {
                    true => node,
                    false => {
                        let body = Box::new(node);
                        let drops = Vec::new();
                        NodeKind::Scoped { body, drops }.of(item.as_ref().clone())
                    }
                };
                Ok(typed(
                    Type::Nil,
                    NodeKind::Change {
                        op: PlaceOp::Push,
                        place,
                        target: target.clone(),
                        held: ty.clone(),
                        args: vec![node],
                        span,
                    },
                ))
            }
            "gen-lock?" => {
                let [enabled] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                let (_, node) = self.check(enabled, scope, Some(&Type::Bool), Use::Read)?;
                Ok(typed(Type::Bool, call(Op::GenLock, vec![node])))
            }
            "panic" => {
                let [message] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                let (ty, node) = self.check_read(message, scope)?;
                if ty != Type::Str {
                    return Err(wrong(message, "a `str`", &ty));
                }
                Ok(typed(Type::Never, call(Op::Panic, vec![node])))
            }
            "dread" | "weave" => {
                let [function] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                // a fn that owns what it changes has one holder: the dread takes it, so
                // nothing else can call it meanwhile
                let mut probe = scope.clone();
                let found = self.check_read(function, &mut probe)?.0;
                // nothing drops what a dread holds when the dread is done or let go, so it
                // cannot take a fn that owns a value with a `drop!`
                if matches!(&found, Type::Function(f) if f.owns) {
                    self.refuse_copy(
                        function.span,
                        &found,
                        &format!("a {name} taking this fn"),
                        "leave out own, so the fn borrows the value, or give the fn what it needs from it",
                    )?;
                }
                // a dread runs after the code that made it has gone on, so it takes the fn,
                // as Rust's `thread::spawn` does. A top-level function is named, not given
                let named = matches!(&function.kind, ExprKind::Name(name) if matches!(
                    self.find(name, scope),
                    crate::names::Found::Global { .. }
                ));
                let _ = found;
                let (ty, node) = match named {
                    false => self.check(function, scope, None, Use::Move)?,
                    true => self.check_read(function, scope)?,
                };
                match &ty {
                    Type::Function(f) if f.params.is_empty() && name == "dread" => Ok(typed(
                        Type::Dread(Box::new(f.ret.clone())),
                        call(Op::Dread, vec![node]),
                    )),
                    // what a woven fn gives goes nowhere, so nothing would
                    // drop it
                    Type::Function(f) if f.params.is_empty() && self.needs_drop(&f.ret) => {
                        self.refuse_copy(
                            function.span,
                            &f.ret,
                            "a woven fn that gives this",
                            "end the fn with nil, or send the value on a channel",
                        )?;
                        Ok(typed(Type::Nil, call(Op::Weave, vec![node])))
                    }
                    Type::Function(f) if f.params.is_empty() => {
                        Ok(typed(Type::Nil, call(Op::Weave, vec![node])))
                    }
                    _ => Err(wrong(function, "a function that takes nothing", &ty)),
                }
            }
            "chan" => {
                let open = match expected {
                    Some(Type::Chan(_)) => None,
                    _ => self.open_type().map(|item| Type::Chan(Box::new(item))),
                };
                let Some(Type::Chan(item)) = open.as_ref().or(expected) else {
                    return Err(Diagnostic::error(
                        Code::UnknownItemType,
                        "the type of this chan is unknown",
                    )
                    .at(span)
                    .label("nothing here says what it carries")
                    .help("say where it goes: (def ch:Chan<i64> (chan))"));
                };
                if self.needs_drop(item) {
                    return Err(Diagnostic::error(
                        Code::BadForm,
                        format!("a channel cannot carry a `{item}` yet"),
                    )
                    .at(span)
                    .label("what is left in it would never be dropped")
                    .help("send something that needs no dropping, such as an id for it"));
                }
                let nodes = match args {
                    [] => Vec::new(),
                    [room] => vec![self.check(room, scope, Some(&Type::Usize), Use::Read)?.1],
                    _ => return Err(count_error(span, name, "0 or 1 argument")),
                };
                Ok(typed(Type::Chan(item.clone()), call(Op::Chan, nodes)))
            }
            "send!" | "take!" => {
                let sending = name == "send!";
                let takes = if sending { "2 arguments" } else { "1 argument" };
                let (channel, value) = match (args, sending) {
                    ([channel, value], true) => (channel, Some(value)),
                    ([channel], false) => (channel, None),
                    _ => return Err(count_error(span, name, takes)),
                };
                let (ty, channel_node) = self.check_read(channel, scope)?;
                let Type::Chan(item) = ty.read() else {
                    return Err(wrong(channel, "a `Chan`", &ty));
                };
                let item = item.as_ref().clone();
                match value {
                    Some(value) => {
                        let (found, value_node) = self.given_to_channel(value, &item, scope)?;
                        if !found.fits(&item) {
                            return Err(wrong(value, &format!("`{item}`"), &found));
                        }
                        Ok(typed(
                            Type::Nil,
                            call(Op::Send, vec![channel_node, value_node]),
                        ))
                    }
                    None => Ok(typed(item, call(Op::Take, vec![channel_node]))),
                }
            }
            "null?" => {
                let [arg] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                let (ty, node) = self.check_read(arg, scope)?;
                if !matches!(ty.read(), Type::Ptr) {
                    return Err(Diagnostic::error(
                        Code::TypeMismatch,
                        format!("null? needs a Ptr, found {ty}"),
                    )
                    .at(arg.span)
                    .help("pass the pointer returned by a C call"));
                }
                Ok(typed(Type::Bool, call(Op::Null, vec![node])))
            }
            "errno" => {
                if !args.is_empty() {
                    return Err(count_error(span, name, "nothing"));
                }
                Ok(typed(Type::I32, call(Op::Errno, Vec::new())))
            }
            "iter" => {
                let [items] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                // its type first, on a copy of the scope, so its moves count once
                let mut probe = scope.clone();
                let (ty, _) = self.check(items, &mut probe, None, Use::Read)?;
                // a borrow a call gives is not the call's own to go over
                let borrowed = matches!(ty, Type::Ref { .. });
                let item = match ty.read() {
                    Type::Vector(item) | Type::Array(item, _) => item.as_ref().clone(),
                    Type::Dict(key, value) => {
                        let pair = Type::Tuple(vec![
                            lent(key.as_ref().clone()),
                            lent(value.as_ref().clone()),
                        ]);
                        let (_, node) = self.check_read(items, scope)?;
                        return Ok(typed(
                            Type::Items(Box::new(pair)),
                            call(Op::Iter, vec![node]),
                        ));
                    }
                    Type::Str => Type::Char,
                    Type::Bytes => Type::U8,
                    // a channel is lent while it is gone over, and each value taken from it is
                    // the taker's own, as Rust's `rx.iter()` gives them
                    Type::Chan(item) => {
                        let item = item.as_ref().clone();
                        let (_, node) = self.check_read(items, scope)?;
                        return Ok(typed(
                            Type::Items(Box::new(item)),
                            call(Op::Iter, vec![node]),
                        ));
                    }
                    // already an iterator: itself, moved
                    other if self.instance_args(crate::traits::ITER, other).is_some() => {
                        return self.check(items, scope, None, Use::Move);
                    }
                    _ => {
                        return Err(wrong(
                            items,
                            "an `Array`, `Vector`, `Dict`, `str`, `Bytes`, or something that is Iter",
                            &ty,
                        ));
                    }
                };
                let (_, node) = self.check_read(items, scope)?;
                // over a name the items are lent, as Rust's `for x in &v`; a value made
                // here is the iterator's own, and so are its items, as with `into_iter`
                let made_here =
                    !borrowed && crate::drops::ownership(&node) == crate::drops::Ownership::Owned;
                let item = match made_here {
                    true => item,
                    false => lent(item),
                };
                Ok(typed(
                    Type::Items(Box::new(item)),
                    call(Op::Iter, vec![node]),
                ))
            }
            // a vector's items, each lent to change in its turn, as Rust's `iter_mut`:
            // the vector is borrowed to change while the iterator or an item of it lives
            "iter!" => {
                let [items] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                // its type first, on a copy of the scope
                let mut probe = scope.clone();
                let (ty, _) = self.check(items, &mut probe, None, Use::Read)?;
                let Type::Vector(item) = ty.read() else {
                    return Err(wrong(items, "a `Vector` held by a var", &ty));
                };
                let lent = |inner: Type| Type::Ref {
                    mutable: true,
                    source: None,
                    inner: Box::new(inner),
                };
                let whole = lent(ty.read().clone());
                let (_, node) = self.check(items, scope, Some(&whole), Use::Read)?;
                // over a vector of borrows to change, each item is the borrow kept there,
                // lent on, as through Rust's `for r in kept.iter_mut()`
                let each = match item.as_ref() {
                    kept @ Type::Ref { mutable: true, .. } => kept.clone(),
                    item => lent(item.clone()),
                };
                Ok(typed(
                    Type::Items(Box::new(each)),
                    call(Op::Iter, vec![node]),
                ))
            }
            "clone" => {
                let [value] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                // a borrow, where a borrow of the same is asked for: the copy is the
                // borrow, as Rust's `x.clone()` is for a `T` that is a `&str`
                if let Some(Type::Ref {
                    mutable: false,
                    inner: wanted,
                    ..
                }) = expected
                {
                    let mut probe = scope.clone();
                    let found = self.check(value, &mut probe, None, Use::Read);
                    let borrow = matches!(
                        &found,
                        Ok((Type::Ref { mutable: false, inner, .. }, _)) if inner.same_but_sources(wanted)
                    );
                    if borrow {
                        return self.check(value, scope, None, Use::Read);
                    }
                }
                let (ty, node) = self.check_read(value, scope)?;
                // the copy owns all of itself: an item it was lent is its
                // own in the copy, as Rust's `.cloned()` gives
                let ty = owned(&ty);
                // a dread is one run of its fn: a second name for it would
                // be the same run, not a copy
                if matches!(ty, Type::Dread(_)) {
                    self.refuse_copy(
                        value.span,
                        &ty,
                        "`clone` of a dread",
                        "make another with dread, from the same fn",
                    )?;
                }
                // a borrow that may change has one holder: a copy of what
                // holds it would be a second
                if ty.holds_mut_borrow() {
                    self.refuse_copy(
                        value.span,
                        &ty,
                        "`clone` of this",
                        "it holds a Ref<mut>, which has one holder: move it",
                    )?;
                }
                // two copies of a value that is dropped would be dropped
                // twice, and nothing says yet how one is copied
                if self.needs_drop(&ty) {
                    self.refuse_copy(
                        value.span,
                        &ty,
                        "`clone` of this",
                        "move it, or lend it: a value that is dropped has one owner",
                    )?;
                }
                // a fn that owns what it changes has one holder, as a value that is dropped
                // has: nothing says yet how one is copied
                if self.owns_state(&ty) {
                    self.refuse_copy(
                        value.span,
                        &ty,
                        "`clone` of this",
                        "it is, or holds, a (fn mut ..), which owns what it changes: move it, or make another",
                    )?;
                }
                Ok(typed(ty, call(Op::Clone, vec![node])))
            }
            "close!" => {
                let [channel] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                let (ty, node) = self.check_read(channel, scope)?;
                if !matches!(ty.read(), Type::Chan(_)) {
                    return Err(wrong(channel, "a `Chan`", &ty));
                }
                Ok(typed(Type::Nil, call(Op::Close, vec![node])))
            }
            "resume" | "done?" => {
                let [dread] = args else {
                    return Err(count_error(span, name, "1 argument"));
                };
                let (ty, node) = self.check_read(dread, scope)?;
                let Type::Dread(result) = ty.read() else {
                    return Err(wrong(dread, "a `Dread`", &ty));
                };
                if name == "resume" {
                    Ok(typed(
                        Type::Option(result.clone()),
                        call(Op::Resume, vec![node]),
                    ))
                } else {
                    Ok(typed(Type::Bool, call(Op::DreadDone, vec![node])))
                }
            }
            _ => unreachable!("every built-in is handled: {name}"),
        }
    }
}

/// The type of one item of a collection `get` and `put!` take: a `u64`
/// for each byte of `Bytes`.
fn item_of(ty: &Type) -> Option<Type> {
    match ty.read() {
        Type::Bytes => Some(Type::U8),
        _ => ty.item().cloned(),
    }
}

/// Whether `arg` is written `(get v i)`, an item by its index: the item
/// where one is asked for, or the `Option` of it that `get` gives.
pub(super) fn by_index(arg: &Expr) -> bool {
    matches!(
        &arg.kind,
        ExprKind::Call(head, args)
            if matches!(&head.kind, ExprKind::Name(name) if name == "get")
                && matches!(args.as_slice(), [_, key] if !matches!(key.kind, ExprKind::Keyword(_)))
    )
}
