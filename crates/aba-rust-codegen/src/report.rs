//! rustc's errors as Aba's: at the Aba source that caused them, in Aba's
//! words.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::types::Type;

use crate::crates;
use crate::program::{CrateLinked, Emitted, Placed};

/// A piece of the Rust source that a message of rustc's points at, by its
/// bytes, and what rustc says of it.
#[derive(Clone, Debug)]
pub struct Pointed {
    pub start: usize,
    pub end: usize,
    pub label: String,
}

/// One error rustc gave.
#[derive(Clone, Debug)]
pub struct Refusal {
    /// rustc's own code, as `E0502`. Some errors have none.
    pub code: Option<String>,
    pub message: String,
    /// Where the error is.
    pub primary: Option<Pointed>,
    /// The other places the error names.
    pub others: Vec<Pointed>,
    /// All rustc wrote of it, notes too, as it would show it.
    pub detail: String,
}

struct Words {
    code: Code,
    headline: String,
    label: &'static str,
    help: String,
}

/// What the linker could not find, at the contract that named it.
fn link_words(refusal: &Refusal, emitted: &Emitted) -> Option<(Words, Span)> {
    let detail = &refusal.detail;
    let linked_as = |library: &Option<String>| {
        let name = library.as_deref().unwrap_or("");
        let bare = name.rsplit('/').next().unwrap_or(name);
        let bare = bare.strip_prefix("lib").unwrap_or(bare);
        bare.split(".so").next().unwrap_or(bare).to_string()
    };
    for linked in &emitted.c_functions {
        let library = linked.library.as_deref().filter(|name| !name.is_empty());
        let shown = library.unwrap_or("aba");
        let lost_library = library.is_some()
            && detail.contains(&format!("-l{}", linked_as(&linked.library)))
            && ["cannot find", "unable to find", "not found"]
                .iter()
                .any(|said| detail.contains(said));
        if lost_library {
            let words = Words {
                code: Code::UnknownName,
                headline: format!("no library `{shown}`"),
                label: "extern names it here",
                help: "name a library the system has, as \"libm\"".to_string(),
            };
            return Some((words, linked.span));
        }
        let symbol = &linked.symbol;
        let lost_symbol = detail.contains(&format!("undefined reference to `{symbol}'"))
            || detail.contains(&format!("undefined symbol: {symbol}"))
            || detail.contains(&format!("\"_{symbol}\""));
        if lost_symbol {
            let words = Words {
                code: Code::UnknownName,
                headline: format!("`{shown}` has no `{symbol}`"),
                label: "extern names it here",
                help: "name the C function: @(extern \"C\" LIBRARY SYMBOL)".to_string(),
            };
            return Some((words, linked.span));
        }
    }
    None
}

struct Difference<'refusal> {
    /// The parameter, counted from 0, or `None` for the result.
    parameter: Option<usize>,
    /// The type the crate's function has there, as rustc writes it.
    rust: &'refusal str,
}

/// The two types of rustc's "expected `u64`, found `usize`".
fn expected_and_found(label: &str) -> Option<(&str, &str)> {
    let rest = label.strip_prefix("expected `")?;
    let (expected, rest) = rest.split_once("`, found `")?;
    Some((expected, rest.strip_suffix('`')?))
}

/// Whether Aba writes the Rust type `written` as Rust does: a number,
/// `bool` or `char`.
fn is_written_alike(written: &str) -> bool {
    Type::number_named(written).is_some() || matches!(written, "bool" | "char")
}

/// Why rustc refuses the Rust that calls a crate's function: the contract
/// does not say what the function takes or gives, so the program is wrong, not
/// Aba. When Aba's words cannot say how they differ, rustc's come as a note.
fn crate_words(
    refusal: &Refusal,
    emitted: &Emitted,
    linked: &CrateLinked,
) -> (Words, Option<String>) {
    let path = &linked.path;
    let name = &linked.name;
    let label = "this contract binds the Rust function";
    let mut differences: Vec<Difference> = Vec::new();
    if refusal.code.as_deref() == Some("E0308") {
        // rustc marks each argument of the wrong type, or the result
        for pointed in refusal.primary.iter().chain(&refusal.others) {
            let Some((expected, found)) = expected_and_found(&pointed.label) else {
                continue;
            };
            let written = emitted.rust.get(pointed.start..pointed.end);
            let difference = match written.and_then(crates::parameter_index) {
                Some(index) => Difference {
                    parameter: Some(index),
                    rust: expected,
                },
                None => Difference {
                    parameter: None,
                    rust: found,
                },
            };
            differences.push(difference);
        }
    }
    let Some(first) = differences.first() else {
        let said = in_aba_names(&refusal.message, emitted);
        // "mismatched types" says which types only in its label
        let rustc_label = refusal
            .primary
            .as_ref()
            .map(|pointed| pointed.label.as_str())
            .filter(|_| refusal.code.as_deref() == Some("E0308"));
        let note = match rustc_label {
            Some(rustc_label) if !rustc_label.is_empty() => {
                format!("rustc says: {said}: {rustc_label}")
            }
            _ => format!("rustc says: {said}"),
        };
        let words = Words {
            code: Code::ContractMismatch,
            headline: format!("the contract of `{name}` does not match `{path}`"),
            label,
            help: format!("write the types `{path}` takes and gives"),
        };
        return (words, Some(note));
    };
    let headline = match first.parameter {
        Some(index) => {
            let says = linked
                .function
                .params
                .get(index)
                .map(|parameter| parameter.ty.to_string())
                .unwrap_or_default();
            format!(
                "the contract says `{name}` takes `{says}`, but `{path}` takes `{}`",
                first.rust
            )
        }
        None => format!(
            "the contract says `{name}` gives `{}`, but `{path}` gives `{}`",
            linked.function.ret, first.rust
        ),
    };
    let fixes: Option<Vec<String>> = differences
        .iter()
        .map(|difference| {
            let place = match difference.parameter {
                Some(index) => format!("parameter {}", index + 1),
                None => "the result".to_string(),
            };
            is_written_alike(difference.rust).then(|| format!("`{}` for {place}", difference.rust))
        })
        .collect();
    let help = match fixes {
        Some(fixes) => format!("write {}", fixes.join(", ")),
        None => format!("write the types `{path}` takes and gives"),
    };
    let words = Words {
        code: Code::ContractMismatch,
        headline,
        label,
        help,
    };
    (words, None)
}

/// The Aba place of a place rustc names beside the error: only one with a
/// mark of its own, as a note that names the form before would mislead.
fn place_named(places: &[Placed], pointed: &Pointed) -> Option<Span> {
    let around = |placed: &&Placed| placed.start <= pointed.start && pointed.end <= placed.end;
    let at_start = |placed: &&Placed| placed.start <= pointed.start && pointed.start < placed.end;
    let size = |placed: &&Placed| placed.end - placed.start;
    let found = places
        .iter()
        .filter(around)
        .min_by_key(size)
        .or_else(|| places.iter().filter(at_start).min_by_key(size));
    found.map(|placed| placed.span)
}

/// The Aba source a piece of the Rust was written for: the smallest marked
/// piece around it or its start, else the biggest inside it, else the last before it.
fn place_of(places: &[Placed], pointed: &Pointed) -> Option<Span> {
    let around = |placed: &&Placed| placed.start <= pointed.start && pointed.end <= placed.end;
    let at_start = |placed: &&Placed| placed.start <= pointed.start && pointed.start < placed.end;
    let inside = |placed: &&Placed| pointed.start <= placed.start && placed.end <= pointed.end;
    let before = |placed: &&Placed| placed.end <= pointed.start;
    let size = |placed: &&Placed| placed.end - placed.start;
    let found = places
        .iter()
        .filter(around)
        .min_by_key(size)
        .or_else(|| places.iter().filter(at_start).min_by_key(size))
        .or_else(|| places.iter().filter(inside).max_by_key(size))
        .or_else(|| places.iter().filter(before).max_by_key(|placed| placed.end));
    found.map(|placed| placed.span)
}

/// `text` with each Rust name this crate made written as its Aba name.
fn in_aba_names(text: &str, emitted: &Emitted) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match emitted.names.iter().find(|renamed| renamed.rust == *word) {
            Some(renamed) => out.push_str(&renamed.aba),
            None => out.push_str(word),
        }
        word.clear();
    };
    for letter in text.chars() {
        match letter.is_ascii_alphanumeric() || letter == '_' {
            true => word.push(letter),
            false => {
                flush(&mut word, &mut out);
                out.push(letter);
            }
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The variable that, set, shows rustc's own words beside Aba's.
const SHOW_RUST_VARIABLE: &str = "ABA_SHOW_RUST";

/// The first thing a message names between backticks, as Aba names it.
/// A part of a value is named by the value: `p.a` is `p`.
fn named_in(message: &str, emitted: &Emitted) -> String {
    let quoted = message.split('`').nth(1).unwrap_or("this");
    let whole = quoted.trim_start_matches('*');
    let root = whole.split(['.', '[']).next().unwrap_or(whole);
    in_aba_names(root, emitted)
}

/// Whether a refusal is about borrows: what outlives what, or a value
/// used while it is borrowed or after it moved.
pub fn is_about_borrows(refusal: &Refusal) -> bool {
    let codes = [
        "E0382", "E0381", "E0499", "E0502", "E0503", "E0505", "E0506", "E0713", "E0597", "E0716",
        "E0515", "E0507", "E0508", "E0509", "E0373", "E0521", "E0621", "E0106", "E0310", "E0311",
        "E0525",
    ];
    if is_no_clone(refusal) || is_main_local_named(refusal) || moves_text_slice(refusal) {
        return true;
    }
    match refusal.code.as_deref() {
        Some(code) => codes.contains(&code),
        None => {
            refusal
                .message
                .contains("lifetime may not live long enough")
                || refusal.message.contains("captured variable cannot escape")
                || refusal.message.contains("not general enough")
        }
    }
}

fn type_mismatch(refusal: &Refusal) -> Option<(&str, &str)> {
    if refusal.code.as_deref() != Some("E0308") {
        return None;
    }
    expected_and_found(&refusal.primary.as_ref()?.label)
}

/// Moving out of a shared text view tries to use the unsized `str` as
/// a value, where Aba's owned text is a `String`.
fn moves_text_slice(refusal: &Refusal) -> bool {
    matches!(
        type_mismatch(refusal),
        Some(("String", "str") | ("str", "String"))
    ) || (refusal.code.as_deref() == Some("E0277")
        && refusal.message
            == "the size for values of type `str` cannot be known at compilation time")
}

/// Whether what rustc names is a part of a value, as `p.x` or `v[0]`, and
/// not a whole name: setting a part is changing the value, as `put!` does.
fn names_a_part(refusal: &Refusal) -> bool {
    let quoted = refusal.message.split('`').nth(1).unwrap_or("");
    quoted.contains(['.', '[', '*'])
}

/// Whether a refusal says a function names a local of `main`, as a Rust `fn`
/// cannot: the name is one this crate gave a top-level value, `name_g7`.
fn is_main_local_named(refusal: &Refusal) -> bool {
    if refusal.code.as_deref() != Some("E0425") {
        return false;
    }
    let Some(quoted) = refusal.message.split('`').nth(1) else {
        return false;
    };
    let Some((_, slot)) = quoted.rsplit_once("_g") else {
        return false;
    };
    !slot.is_empty() && slot.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether a refusal says a value has no `Clone`: it is, or holds, a value
/// with a user's `drop!`, which has one owner, as Rust gives it none.
fn is_no_clone(refusal: &Refusal) -> bool {
    let message = &refusal.message;
    match refusal.code.as_deref() {
        Some("E0277") => message.contains(": Clone` is not satisfied"),
        Some("E0599") => message.contains("`clone`"),
        _ => false,
    }
}

fn words_for(refusal: &Refusal, emitted: &Emitted) -> Words {
    let name = named_in(&refusal.message, emitted);
    let conflict = |label: &'static str| Words {
        code: Code::BorrowConflict,
        headline: format!("`{name}` is borrowed"),
        label,
        help: "finish using the borrow first; a borrow ends at its last use".to_string(),
    };
    let outlives = Words {
        code: Code::BorrowConflict,
        headline: "a borrow would outlive what its contract says".to_string(),
        label: "the contract does not say this borrow lasts that long",
        help: "name what it borrows in the contract, with a source name: ^a".to_string(),
    };
    if is_main_local_named(refusal) {
        // a var, written `let mut`, changes: no static can hold it
        let rust_name = refusal.message.split('`').nth(1).unwrap_or_default();
        let is_var = emitted.rust.contains(&format!("let mut {rust_name}"));
        let help = match is_var {
            true => "pass it in: a mut parameter to change it, a plain one to read it".to_string(),
            false => format!("pass it in as a parameter, or make it with @static (def {name} ...)"),
        };
        return Words {
            code: Code::VarInFunction,
            headline: format!("a function cannot name `{name}`"),
            label: "a top-level name that is not @static is the top-level code's own",
            help,
        };
    }
    if is_no_clone(refusal) {
        return Words {
            code: Code::UseAfterMove,
            headline: "`clone` of a value that has one owner".to_string(),
            label: "it is, or holds, a value with a drop!, which has no copy",
            help: "move it, or lend it".to_string(),
        };
    }
    let code = match type_mismatch(refusal) {
        Some(("&mut String", "&mut str")) => Some("E0596"),
        _ if moves_text_slice(refusal) => Some("E0507"),
        _ => refusal.code.as_deref(),
    };
    match code {
        Some("E0382") => Words {
            code: Code::UseAfterMove,
            headline: format!("`{name}` was moved"),
            label: "used after it was given away",
            help: "give a copy with clone, or lend it and keep it".to_string(),
        },
        Some("E0381") => Words {
            code: Code::UseAfterMove,
            headline: format!("`{name}` may have no value here"),
            label: "used where it may not have been given one",
            help: "give it a value on every path first".to_string(),
        },
        Some("E0499") => conflict("lent to change while it is already lent to change"),
        Some("E0502") if refusal.message.contains("as mutable") => {
            conflict("changed while a borrow of it is still in use")
        }
        Some("E0502") => conflict("read while it is lent to change"),
        Some("E0503") => conflict("used while it is lent to change"),
        Some("E0505") => conflict("given away while it is borrowed"),
        Some("E0506") => conflict("set while it is borrowed"),
        Some("E0713") => conflict("still borrowed when what holds the borrow is dropped"),
        Some("E0597") => Words {
            code: Code::BorrowConflict,
            headline: format!("`{name}` does not live long enough"),
            label: "a borrow of it is kept after it is gone",
            help: "make what is borrowed first, where it lasts as long".to_string(),
        },
        Some("E0716") => Words {
            code: Code::BorrowConflict,
            headline: "a borrow needs a value that lasts".to_string(),
            label: "this value is made here, and nothing holds it",
            help: "give it a name first, (def name ...), then pass the name".to_string(),
        },
        // a parameter the function has its own copy of, or took with own
        Some("E0515") if refusal.message.contains("function parameter") => Words {
            code: Code::BorrowConflict,
            headline: "a borrow of a parameter the function owns is given back".to_string(),
            label: "the function has its own copy of this, or took it with own: it ends with the call",
            help: "take the parameter as a Ref, or without own, or give back the value itself"
                .to_string(),
        },
        Some("E0515") => Words {
            code: Code::BorrowConflict,
            headline: "a borrow of a value that ends with the call is given back".to_string(),
            label: "this points into a value the function made",
            help: "borrow from a parameter, or give back the value itself".to_string(),
        },
        Some("E0507" | "E0508" | "E0509") => Words {
            code: Code::UseAfterMove,
            headline: "a value that is only lent is given away".to_string(),
            label: "it is not Copy, so it has one owner",
            help: "give a copy of it with clone, or take it out with replace!".to_string(),
        },
        Some("E0373") => Words {
            code: Code::BorrowConflict,
            headline: format!("a fn may outlive `{name}`, which it borrows"),
            label: "the fn borrows it here",
            help: "have the fn take it: (fn own [..] ..)".to_string(),
        },
        // a fn made without once is asked to be one that may be called
        // again, and gives away what it captured
        Some("E0525") if refusal.message.contains("only implements `FnOnce`") => Words {
            code: Code::BadBorrow,
            headline: "this fn gives away what it captured, so it can run only once".to_string(),
            label: "a fn made without once may be called again",
            help: "make it with once, (fn once [..] ..), or give away a copy with clone"
                .to_string(),
        },
        Some("E0525") => Words {
            code: Code::BadBorrow,
            headline: "this fn changes or gives away what it captured".to_string(),
            label: "a plain fn type is asked for here",
            help: "ask for a (fn mut ..), or have the fn only read what it captured".to_string(),
        },
        // a name made with def, as Rust's `let` without `mut`: set, or
        // lent to change
        Some("E0384" | "E0594")
            if refusal.message.contains("immutable variable")
                || (refusal.message.contains("cannot assign") && !names_a_part(refusal)) =>
        {
            Words {
                code: Code::SetNotVar,
                headline: format!("`{name}` cannot change"),
                label: "made with def, not var",
                help: format!("make it with var: (var {name} ...)"),
            }
        }
        Some("E0596" | "E0594") if refusal.message.contains("not declared as mutable") => Words {
            code: Code::MutArgumentNotVar,
            headline: format!("`{name}` cannot change"),
            label: "made with def, not var",
            help: format!("make it with var: (var {name} ...)"),
        },
        Some("E0596" | "E0594") if refusal.message.contains("behind a `&` reference") => Words {
            code: Code::MutArgumentNotVar,
            headline: format!("`{name}` cannot change"),
            label: "changed here, through a borrow that only reads",
            help: "borrow it as Ref<mut ...> to change what it points at".to_string(),
        },
        Some("E0596" | "E0594" | "E0384") => Words {
            code: Code::MutArgumentNotVar,
            headline: format!("`{name}` cannot change"),
            label: "changed here, and it is only read",
            help: "make it with var, or take it with mut".to_string(),
        },
        Some("E0106" | "E0621" | "E0521" | "E0310" | "E0311") => outlives,
        None if refusal
            .message
            .contains("lifetime may not live long enough") =>
        {
            outlives
        }
        None if refusal.message.contains("captured variable cannot escape") => outlives,
        None if refusal.message.contains("not general enough") => outlives,
        _ => Words {
            // A refusal that is not about borrows is Rust this crate wrote
            // wrong: the type checker has taken the program already.
            code: Code::BadForm,
            headline: "Aba wrote Rust for this that rustc does not take".to_string(),
            label: "written here",
            help: "this is a fault in Aba, not in the program: please report it with the program"
                .to_string(),
        },
    }
}

/// What rustc says of another place an error names, in Aba's words.
/// `None` for a place that adds nothing a reader needs.
fn other_words(label: &str) -> Option<&'static str> {
    // "move occurs because ... has type" is about the type, where the
    // name is made: the move itself is "value moved here"
    let table: [(&str, &str); 7] = [
        ("later used", "the borrow is used again at"),
        ("mutable borrow occurs here", "lent to change at"),
        ("immutable borrow occurs here", "lent at"),
        ("borrow occurs here", "lent at"),
        ("is borrowed here", "lent at"),
        ("value moved here", "given away at"),
        ("dropped here while still borrowed", "it ends at"),
    ];
    table
        .iter()
        .find(|(theirs, _)| label.contains(theirs))
        .map(|(_, ours)| *ours)
}

/// One of rustc's errors as an Aba error. `snippet` gives the Aba source at
/// a place, to name the other places the error is about.
pub fn diagnostic(
    refusal: &Refusal,
    emitted: &Emitted,
    snippet: &dyn Fn(Span) -> Option<String>,
) -> Diagnostic {
    // For whoever works on Aba itself: rustc's own words, by asking.
    let rustc_words =
        std::env::var_os(SHOW_RUST_VARIABLE).map(|_| in_aba_names(&refusal.message, emitted));
    let placed = refusal
        .primary
        .as_ref()
        .and_then(|pointed| place_of(&emitted.places, pointed));
    // The Rust that calls a crate's function is placed at its contract.
    let crate_linked = placed.and_then(|span| {
        emitted
            .crate_functions
            .iter()
            .find(|linked| linked.span == span)
    });
    let mut notes: Vec<String> = Vec::new();
    let (words, linked_at) = match (link_words(refusal, emitted), crate_linked) {
        (Some((words, span)), _) => (words, Some(span)),
        (None, Some(linked)) => {
            let (words, note) = crate_words(refusal, emitted, linked);
            notes.extend(note);
            (words, None)
        }
        (None, None) => (words_for(refusal, emitted), None),
    };
    let mut diagnostic = Diagnostic::error(words.code, words.headline)
        .label(words.label)
        .help(words.help);
    if let Some(span) = placed.or(linked_at) {
        diagnostic = diagnostic.at(span);
    }
    for other in &refusal.others {
        let Some(ours) = other_words(&other.label) else {
            continue;
        };
        let written = place_named(&emitted.places, other).and_then(snippet);
        if let Some(written) = written {
            let note = format!("{ours} `{written}`");
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
    }
    // rustc's words may be in a note already.
    let said_already = notes.iter().any(|note| note.starts_with("rustc says"));
    if let Some(words) = rustc_words.filter(|_| !said_already) {
        notes.push(format!("rustc says: {words}"));
    }
    let mut diagnostic = match notes.is_empty() {
        true => diagnostic,
        false => diagnostic.note(notes.join("; ")),
    };
    diagnostic.by_rustc = true;
    diagnostic
}
