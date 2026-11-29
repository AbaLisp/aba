//! Aba's built-ins as Rust: the operators, the conversions, and the forms
//! that change a value where it lives.

use aba_core::trees::resolved::{Node, NodeKind, Op, PlaceOp};
use aba_core::types::Type;

use crate::body::{self, Body};
use crate::code::{Code, Kind, Var, Want};
use crate::names;
use crate::printer::{self, Unnamed};
use crate::shape;

fn arithmetic_word(op: Op) -> &'static str {
    match op {
        Op::Add => "add",
        Op::Sub => "sub",
        Op::Mul => "mul",
        Op::Div => "div",
        _ => "rem",
    }
}

fn comparison_word(op: Op) -> &'static str {
    match op {
        Op::Eq => "==",
        Op::Ne => "!=",
        Op::Lt => "<",
        Op::Gt => ">",
        Op::Le => "<=",
        _ => ">=",
    }
}

/// The part of a value that a `put!` changes, as a `&mut` to it, and the
/// value put there.
pub struct PartPut {
    pub target: String,
    pub value: String,
}

impl Body<'_, '_> {
    /// The part a `put!` changes and what it puts there. `None` for any
    /// other built-in, and for a part this crate cannot name.
    pub fn part_put_to(
        &mut self,
        op: PlaceOp,
        var: &Var,
        held: &Type,
        args: &[Node],
    ) -> Option<PartPut> {
        let target = var.to_code();
        let held = shape::normal(held);
        match (op, &held) {
            (PlaceOp::PutField(index), Type::Struct(_)) => {
                let fields = self.emitter.fields(&held);
                let declared = fields.get(index as usize).cloned().unwrap_or(Type::Nil);
                let value = self.write(&args[0], &Want::of_declared(&declared));
                let name = body::field_name(&held, index);
                let field = self.emitter.field_place(&held, &target.to_place(), &name);
                Some(PartPut {
                    target: format!("&mut {field}"),
                    value,
                })
            }
            (PlaceOp::PutIndex, Type::Vector(item) | Type::Array(item, _)) => {
                let index = self.write(&args[0], &Want::Value(Type::Usize));
                let value = self.write(&args[1], &Want::of_declared(item));
                let here = self.here();
                Some(PartPut {
                    target: format!("{}.aba_item_mut({index}, {here})", target.to_place()),
                    value,
                })
            }
            _ => None,
        }
    }

    /// A built-in that changes the value at `var` where it is.
    pub fn change(
        &mut self,
        op: PlaceOp,
        var: &Var,
        held: &Type,
        args: &[Node],
        value_type: &Type,
    ) -> Code {
        let target = var.to_code();
        let held = shape::normal(held);
        let place = target.to_place();
        match op {
            PlaceOp::Push => Code::value(self.push(&target, &held, &args[0]), &Type::Nil),
            PlaceOp::Pop => match &held {
                Type::Bytes => Code::value(
                    format!("rt::pop_byte({})", target.to_changing_borrow()),
                    value_type,
                ),
                _ => Code::value(format!("{place}.pop()"), value_type),
            },
            // What an iterator gives is what the Rust iterator gives.
            PlaceOp::Next => match &var.value_type {
                Type::Items(item) => {
                    let given = Type::Option(item.clone());
                    Code::value(format!("{place}.next()"), &given)
                }
                _ => Code::value(format!("{place}.next()"), value_type),
            },
            PlaceOp::PutIndex => {
                let index = self.write(&args[0], &Want::Value(Type::Usize));
                let at = target.to_changing_borrow();
                let text = match &held {
                    Type::Bytes => {
                        let byte = self.write(&args[1], &Want::Value(Type::U8));
                        format!("rt::put_byte({at}, {index}, {byte}, {})", self.here())
                    }
                    // Written as Rust's `v[i] = x`: the value is worked out before the
                    // item is borrowed, so it may read the vector.
                    Type::Vector(item) | Type::Array(item, _) => {
                        let value = self.write(&args[1], &Want::of_declared(item));
                        let place = target.to_place();
                        format!("*{place}.aba_item_mut({index}, {}) = {value}", self.here())
                    }
                    _ => self.emitter.note_unbuilt("put! on this type"),
                };
                Code::value(text, &Type::Nil)
            }
            PlaceOp::PutDict => {
                let Type::Dict(key, value) = &held else {
                    unreachable!("dictionary place")
                };
                let key = self.write(&args[0], &Want::of_declared(key));
                let value = self.write(&args[1], &Want::of_declared(value));
                Code::value(format!("({place}).put({key}, {value})"), &Type::Nil)
            }
            PlaceOp::RemoveDict => {
                let Type::Dict(key, _) = &held else {
                    unreachable!("dictionary place")
                };
                let (key_type, key) = self.dictionary_key(&args[0], key);
                Code::value(format!("({place}).remove::<{key_type}>({key})"), value_type)
            }
            PlaceOp::PutField(index) => {
                let fields = self.emitter.fields(&held);
                let declared = fields.get(index as usize).cloned().unwrap_or(Type::Nil);
                let value = self.write(&args[0], &Want::of_declared(&declared));
                let name = body::field_name(&held, index);
                let field = self.emitter.field_place(&held, &place, &name);
                Code::value(format!("{field} = {value}"), &Type::Nil)
            }
        }
    }

    fn push(&mut self, target: &Code, held: &Type, pushed: &Node) -> String {
        match held {
            Type::Str | Type::String => {
                let more = self.code(pushed);
                // A text made here is given; one with a name is lent.
                let is_given = shape::is_plain_copy(&more.value_type) || more.kind == Kind::Value;
                let more = match is_given {
                    true => self.coerce(&more, &Want::Value(more.value_type.clone())),
                    false => more.to_borrow(),
                };
                format!("rt::push_text({}, {more})", target.to_changing_borrow())
            }
            Type::Bytes => {
                let byte = self.write(pushed, &Want::Value(Type::U8));
                let here = self.here();
                format!(
                    "rt::push_byte({}, {byte}, {here})",
                    target.to_changing_borrow()
                )
            }
            Type::Vector(item) => {
                let value = self.write(pushed, &Want::of_declared(item));
                format!("{}.push({value})", target.to_place())
            }
            _ => self.emitter.note_unbuilt("push! on this type"),
        }
    }

    /// A built-in that works on values.
    pub fn builtin(&mut self, op: Op, args: &[Node], value_type: &Type) -> Code {
        match op {
            Op::WrappingAdd => {
                let want = Want::Value(value_type.clone());
                let left = self.write(&args[0], &want);
                let right = self.write(&args[1], &want);
                Code::value(format!("({left}).wrapping_add({right})"), value_type)
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem => {
                Code::value(self.arithmetic(op, args, value_type), value_type)
            }
            Op::BitAnd | Op::BitOr | Op::BitXor => {
                let word = match op {
                    Op::BitAnd => " & ",
                    Op::BitOr => " | ",
                    _ => " ^ ",
                };
                let want = Want::Value(value_type.clone());
                let parts: Vec<String> = args.iter().map(|arg| self.write(arg, &want)).collect();
                Code::value(format!("({})", parts.join(word)), value_type)
            }
            Op::BitNot => {
                let inner = self.write(&args[0], &Want::Value(value_type.clone()));
                Code::value(format!("(!{inner})"), value_type)
            }
            Op::ShiftLeft | Op::ShiftRight => {
                let word = if op == Op::ShiftLeft { "shl" } else { "shr" };
                let left = self.write(&args[0], &Want::Value(value_type.clone()));
                let by = self.write(&args[1], &Want::of_declared(&args[1].ty));
                let here = self.here();
                Code::value(format!("rt::{word}({left}, {by}, {here})"), value_type)
            }
            Op::Eq | Op::Ne | Op::Lt | Op::Gt | Op::Le | Op::Ge => {
                Code::value(self.comparison(op, args), &Type::Bool)
            }
            Op::Not => {
                let inner = self.write(&args[0], &Want::Value(Type::Bool));
                Code::value(format!("(!{inner})"), &Type::Bool)
            }
            Op::Len => {
                let of = self.code(&args[0]).to_borrow();
                Code::value(format!("rt::len({of})"), &Type::Usize)
            }
            Op::Get => self.get(args, value_type),
            Op::MakeDict => self.dictionary(args, value_type),
            Op::GenLock => {
                self.emitter.needs_lockfile.set(true);
                let enabled = self.write(&args[0], &Want::Value(Type::Bool));
                Code::value(format!("rt::gen_lock({enabled})"), &Type::Bool)
            }
            Op::CBitFieldRange => {
                let value = self.write(&args[0], &Want::Value(value_type.clone()));
                let minimum = self.write(&args[1], &Want::Value(Type::I128));
                let maximum = self.write(&args[2], &Want::Value(Type::I128));
                Code::value(
                    format!(
                        "rt::c_bit_range({value}, {minimum}, {maximum}, {})",
                        self.here()
                    ),
                    value_type,
                )
            }
            Op::Panic => {
                let message = self.code(&args[0]).to_borrow();
                let here = self.here();
                Code::value(format!("rt::panic_at({message}, {here})"), &Type::Never)
            }
            Op::Clone => Code::value(self.clone_of(&args[0]), value_type),
            Op::Iter => self.iter(&args[0], value_type),
            Op::ToNumber | Op::ToChar => {
                let code = self.code(&args[0]);
                let from = self.coerce(&code, &Want::Value(code.value_type.clone()));
                // an enum crosses as its number, a char as its code point
                let from = match code.value_type.read() {
                    Type::Enum(_) => format!("({from} as i64)"),
                    Type::Char => format!("u32::from({from})"),
                    _ => from,
                };
                let to = match value_type {
                    Type::Result(ok, _) => ok.as_ref().clone(),
                    other => other.clone(),
                };
                let to = printer::type_text(&to, Unnamed::Result);
                // a conversion that cannot fail is wrapped in Ok where it
                // is used, and so is unwrapped here
                let tail = match value_type {
                    Type::Result(..) => "",
                    _ => ".expect(\"the conversion always fits\")",
                };
                Code::value(format!("rt::convert::<_, {to}>({from}){tail}"), value_type)
            }
            Op::ToStr => {
                let of = self.code(&args[0]);
                let text = match &of.value_type {
                    Type::Vector(_) => format!("rt::join_chars({})", of.to_borrow()),
                    Type::Bytes => format!("rt::bytes_text({})", of.to_borrow()),
                    Type::Str => format!("{}.to_owned()", of.to_text_view()),
                    _ => format!("rt::show({})", of.to_borrow()),
                };
                Code::value(text, value_type)
            }
            Op::ToBytes => {
                let of = self.code(&args[0]);
                let text = match &of.value_type {
                    Type::Str => format!("rt::text_bytes({})", of.to_borrow()),
                    _ => {
                        let size = self.coerce(&of, &Want::Value(Type::Usize));
                        format!("rt::zero_bytes({size}, {})", self.here())
                    }
                };
                Code::value(text, &Type::Bytes)
            }
            Op::Errno => Code::value("rt::errno()".to_string(), &Type::I32),
            Op::Null => {
                let pointer = self.write(&args[0], &Want::Value(Type::Ptr));
                Code::value(format!("({pointer}.0 == 0)"), &Type::Bool)
            }
            Op::Compare => {
                let left = self.code(&args[0]).to_borrow();
                let right = self.code(&args[1]).to_borrow();
                // The cases of the Order the comparison gives, in order:
                // less, equal, greater.
                let cases: Vec<String> = match value_type {
                    Type::Enum(definition) => definition
                        .cases
                        .iter()
                        .map(|(case, _)| {
                            format!("{}::{}", names::ident(&definition.name), names::ident(case))
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let text = match cases.as_slice() {
                    [less, equal, greater] => format!(
                        "(match rt::compare({left}, {right}) {{ -1 => {less}, 0 => {equal}, _ => {greater} }})"
                    ),
                    _ => self.emitter.note_unbuilt("compare into this type"),
                };
                Code::value(text, value_type)
            }
            Op::Dread | Op::Weave => {
                self.fn_takes_globals = matches!(
                    args[0].kind,
                    NodeKind::Function(_) | NodeKind::MakeClosure(..)
                );
                let function = self.code(&args[0]);
                // The dread takes the fn, as `thread::spawn` does. A fn that was lent is
                // given as its borrow: what it points at may have no size to move.
                let given = function.text.clone();
                let word = if op == Op::Dread { "dread" } else { "weave" };
                Code::value(format!("rt::{word}({given})"), value_type)
            }
            Op::Resume => {
                let dread = self.code(&args[0]).to_borrow();
                Code::value(format!("rt::resume({dread}, {})", self.here()), value_type)
            }
            Op::DreadDone => {
                let dread = self.code(&args[0]).to_borrow();
                Code::value(format!("rt::done({dread})"), &Type::Bool)
            }
            Op::Chan => {
                let room = match args.first() {
                    Some(room) => self.write(room, &Want::Value(Type::Usize)),
                    None => "0usize".to_string(),
                };
                Code::value(format!("rt::chan({room}, {})", self.here()), value_type)
            }
            Op::Send => {
                let channel = self.code(&args[0]).to_borrow();
                let item = match shape::normal(&args[0].ty) {
                    Type::Chan(item) => *item,
                    Type::Ref { inner, .. } => match *inner {
                        Type::Chan(item) => *item,
                        other => other,
                    },
                    other => other,
                };
                let value = self.write(&args[1], &Want::of_declared(&item));
                let here = self.here();
                Code::value(format!("rt::send({channel}, {value}, {here})"), &Type::Nil)
            }
            Op::Take | Op::TakeNext | Op::Close => {
                let channel = self.code(&args[0]).to_borrow();
                let word = match op {
                    Op::Take => "take",
                    Op::TakeNext => "take_next",
                    _ => "close",
                };
                Code::value(
                    format!("rt::{word}({channel}, {})", self.here()),
                    value_type,
                )
            }
        }
    }

    fn arithmetic(&mut self, op: Op, args: &[Node], value_type: &Type) -> String {
        let want = Want::Value(value_type.clone());
        let mut total = self.write(&args[0], &want);
        // `(- n)` is the number taken from nothing.
        if args.len() == 1 && op == Op::Sub {
            let zero = match value_type.number_name() {
                Some(name) => format!("0{name}"),
                None => "0i64".to_string(),
            };
            return format!("rt::sub({zero}, {total}, {})", self.here());
        }
        let word = arithmetic_word(op);
        // The place is noted after both sides are worked out, so a
        // built-in inside one of them cannot leave its own behind.
        let spot = self.spot_now();
        for next in &args[1..] {
            let next = self.write(next, &want);
            self.set_spot(spot);
            total = format!("rt::{word}({total}, {next}, {})", self.here());
        }
        total
    }

    fn comparison(&mut self, op: Op, args: &[Node]) -> String {
        let left = self.code(&args[0]);
        let right = self.code(&args[1]);
        let both_copy =
            shape::is_plain_copy(&left.value_type) && shape::is_plain_copy(&right.value_type);
        // An `Option` of a borrow, as `get` gives, is compared with one of the
        // value as Rust compares them: both as options of borrows.
        let holds_borrow = |code: &Code| matches!(&code.value_type, Type::Option(item) if matches!(shape::normal(item), Type::Ref { .. }));
        let is_option = |code: &Code| matches!(&code.value_type, Type::Option(_));
        let as_borrows = |code: &Code| format!("{}.as_ref()", code.to_place());
        if left.value_type == Type::Str && right.value_type == Type::Str {
            return format!(
                "({} {} {})",
                left.to_text_view(),
                comparison_word(op),
                right.to_text_view()
            );
        }
        let (left, right) = match (both_copy, holds_borrow(&left), holds_borrow(&right)) {
            (_, true, false) if is_option(&right) => (left.to_place(), as_borrows(&right)),
            (_, false, true) if is_option(&left) => (as_borrows(&left), right.to_place()),
            (true, ..) => {
                let want = Want::Value(left.value_type.clone());
                (self.coerce(&left, &want), self.coerce(&right, &want))
            }
            (false, ..) => (left.to_borrow(), right.to_borrow()),
        };
        format!("({left} {} {right})", comparison_word(op))
    }

    /// `(clone x)`: a copy that owns all of itself, so a copy of a borrow
    /// is a copy of what it points at.
    fn clone_of(&mut self, cloned: &Node) -> String {
        let of = self.code(cloned);
        let place = of.to_place();
        let is_text_borrow = |ty: &Type| matches!(ty, Type::Ref { mutable: false, inner, .. } if **inner == Type::Str);
        match &of.value_type {
            Type::Str => format!("{}.to_owned()", of.to_text_view()),
            Type::Option(item) if is_text_borrow(item) => format!("{place}.map(str::to_owned)"),
            Type::Vector(item) if is_text_borrow(item) => {
                format!("{place}.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>()")
            }
            Type::Option(item) if matches!(item.as_ref(), Type::Ref { .. }) => {
                format!("{place}.cloned()")
            }
            Type::Vector(item) if matches!(item.as_ref(), Type::Ref { .. }) => {
                format!("{place}.iter().map(|item| (*item).clone()).collect::<Vec<_>>()")
            }
            _ => format!("{place}.clone()"),
        }
    }

    fn iter(&mut self, over: &Node, value_type: &Type) -> Code {
        let mut of = self.code(over);
        // A vector made for the loop alone gives its items away, when the
        // checker says each is the loop's to keep: Rust's `into_iter`.
        let gives_items = matches!(
            value_type,
            Type::Items(item) if !matches!(shape::normal(item), Type::Ref { .. })
        );
        let is_vector = matches!(of.value_type, Type::Vector(_) | Type::Array(..));
        if of.kind == Kind::Value && gives_items && is_vector {
            return Code::value(format!("({}).into_iter()", of.text), value_type);
        }
        // An iterator over a value made here borrows it for as long as
        // the iterator is used, so the value is held under a name.
        if of.kind == Kind::Value {
            of = Code {
                text: self.hold(&of.text),
                kind: Kind::Place,
                ..of
            };
        }
        let lends_to_change = matches!(
            value_type,
            Type::Items(item) if matches!(item.as_ref(), Type::Ref { mutable: true, .. })
        );
        match (&of.value_type, lends_to_change) {
            (Type::Vector(item) | Type::Array(item, _), true) => {
                // A borrow to change kept there is the item, borrowed
                // again, and not a borrow of that borrow.
                let item = shape::normal(item);
                let (word, given) = match &item {
                    Type::Ref { mutable: true, .. } => ("iter_mut_again", item.clone()),
                    _ => ("iter_mut", shape::borrow_mut_of(item.clone())),
                };
                let text = format!("rt::{word}({})", of.to_changing_borrow());
                Code::value(text, &Type::Items(Box::new(given)))
            }
            (Type::Vector(item) | Type::Array(item, _), false) => {
                let item = shape::normal(item);
                // A borrow kept there is copied out, and any other item
                // is lent, a `Copy` one too: Rust's `v.iter()`.
                let (word, given) = match &item {
                    Type::Ref { mutable: false, .. } => ("iter_copied", item.clone()),
                    _ => ("iter", shape::borrow_of(item.clone())),
                };
                let mut text = format!("rt::{word}({})", of.to_borrow());
                if item == Type::Str {
                    text.push_str(".map(String::as_str)");
                }
                Code::value(text, &Type::Items(Box::new(given)))
            }
            (Type::Dict(key, value), _) => {
                let key = dictionary_lent("key", key);
                let value = dictionary_lent("value", value);
                let place = of.to_place();
                Code::value(
                    format!("({place}).iter().map(|(key, value)| ({key}, {value}))"),
                    value_type,
                )
            }
            (Type::Str, _) => {
                let text = format!("rt::iter_chars({})", of.to_borrow());
                Code::value(text, &Type::Items(Box::new(Type::Char)))
            }
            (Type::Bytes, _) => {
                let text = format!("rt::iter_bytes({})", of.to_borrow());
                Code::value(text, &Type::Items(Box::new(Type::U8)))
            }
            (Type::Chan(item), _) => {
                let text = format!("rt::iter_chan({})", of.to_borrow());
                Code::value(text, &Type::Items(item.clone()))
            }
            _ => Code::value(self.emitter.note_unbuilt("iter on this type"), value_type),
        }
    }

    fn dictionary(&mut self, entries: &[Node], value_type: &Type) -> Code {
        let Type::Dict(key, value) = value_type else {
            unreachable!("dictionary literal type")
        };
        let written = printer::type_text(value_type, printer::Unnamed::Erased);
        let mut text = format!("{{ let mut __aba_dict = <{written}>::new();");
        for [key_node, value_node] in entries.as_chunks::<2>().0 {
            let key = self.write(key_node, &Want::of_declared(key));
            let value = self.write(value_node, &Want::of_declared(value));
            text.push_str(&format!(
                " __aba_dict.insert_literal({key}, {value}, {});",
                self.here()
            ));
        }
        text.push_str(" __aba_dict }");
        Code::value(text, value_type)
    }

    fn dictionary_key(&mut self, expression: &Node, key: &Type) -> (String, String) {
        let code = self.code(expression);
        let key = shape::normal(key);
        let pointee = match &key {
            Type::Ref { inner, .. } => inner,
            _ => &key,
        };
        if *pointee == Type::Str {
            return ("str".to_string(), code.to_text_view());
        }
        (
            printer::type_text(pointee, printer::Unnamed::Erased),
            code.to_borrow(),
        )
    }

    fn get(&mut self, args: &[Node], value_type: &Type) -> Code {
        let of = self.code(&args[0]);
        if let Type::Dict(key, item) = &of.value_type {
            let (key_type, key) = self.dictionary_key(&args[1], key);
            let place = of.to_place();
            let got = format!("({place}).get::<{key_type}>({key})");
            let text = if item.is_copy() {
                format!("{got}.copied()")
            } else if **item == Type::Str {
                format!("{got}.map(String::as_str)")
            } else {
                got
            };
            return Code::value(text, value_type);
        }
        let index = self.write(&args[1], &Want::Value(Type::Usize));
        let lends_to_change = matches!(
            value_type,
            Type::Option(item) if matches!(item.as_ref(), Type::Ref { mutable: true, .. })
        );
        let option = |item: Type| Type::Option(Box::new(item));
        match &of.value_type {
            Type::Vector(item) | Type::Array(item, _) => {
                let item = shape::normal(item);
                if lends_to_change && !matches!(item, Type::Ref { .. }) {
                    let text = format!("rt::get_mut({}, {index})", of.to_changing_borrow());
                    return Code::value(text, &option(shape::borrow_mut_of(item)));
                }
                let got = format!("rt::get({}, {index})", of.to_borrow());
                match &item {
                    Type::Ref { mutable: false, .. } => {
                        Code::value(format!("{got}.copied()"), &option(item))
                    }
                    Type::Ref {
                        mutable: true,
                        inner,
                        ..
                    } => {
                        let have = option(shape::borrow_of(inner.as_ref().clone()));
                        Code::value(format!("{got}.map(|item| &**item)"), &have)
                    }
                    Type::Str => Code::value(
                        format!("{got}.map(String::as_str)"),
                        &option(shape::borrow_of(item)),
                    ),
                    _ => Code::value(got, &option(shape::borrow_of(item))),
                }
            }
            Type::Str => {
                let text = format!("rt::get_text_byte({}, {index})", of.to_borrow());
                Code::value(text, &option(Type::U8))
            }
            Type::Bytes => {
                let text = format!("rt::get_byte({}, {index})", of.to_borrow());
                Code::value(text, &option(Type::U8))
            }
            _ => Code::value(self.emitter.note_unbuilt("get on this type"), value_type),
        }
    }
}

// How a borrowed key or value is handed out by a dictionary iterator.
fn dictionary_lent(name: &str, item: &Type) -> String {
    if item.is_copy() {
        format!("*{name}")
    } else if *item == Type::Str {
        format!("{name}.as_str()")
    } else {
        name.to_string()
    }
}
