//! `match` as Rust: the value matched, and each arm's pattern.

use aba_core::errors::span::Span;
use aba_core::trees::resolved::{Const, Node, Pat, SelectNode, Slot, Wrap};
use aba_core::types::Type;

use crate::body::{self, Body};
use crate::code::{Kind, Var, Want};
use crate::names;
use crate::shape;

impl Body<'_, '_> {
    /// A `match`, each arm's result in the form `want` asks for.
    pub fn write_match(&mut self, value: &Node, arms: &[(Pat, Node)], want: &Want) -> String {
        let matched = self.code(value);
        let of = matched.value_type.clone();
        let has_text_arm = arms
            .iter()
            .any(|(pattern, _)| matches!(pattern, Pat::Literal(Const::Str(_))));
        let place = self.emitter.to_inside(&of, &matched.to_place());
        let head = match of == Type::Str && has_text_arm {
            true => matched.to_text_view(),
            false => place,
        };
        // Whether the value is matched through a borrow, so that a name
        // of a pattern is a borrow of its part, as in Rust.
        let is_lent = matches!(matched.kind, Kind::Borrow | Kind::BorrowMut);
        let mut lines: Vec<String> = Vec::with_capacity(arms.len() + 1);
        let mut takes_any = false;
        for (pattern, result) in arms {
            takes_any |= matches!(pattern, Pat::Wild);
            let pattern = self.pattern(pattern, &of, is_lent);
            let result = self.write_block(result, want);
            lines.push(format!("{pattern} => {result}"));
        }
        // Aba's checker has seen that the arms take every value. Rust is
        // told so where its own check would not see it, as for numbers.
        if !takes_any {
            lines.push("#[allow(unreachable_patterns)] _ => rt::no_match()".to_string());
        }
        format!("match {head} {{\n{}\n}}", lines.join(",\n"))
    }

    /// A `select`: the first case that can go on runs. Each channel and
    /// each value to send is worked out once, before any case is tried.
    pub fn write_select(
        &mut self,
        cases: &[(SelectNode, Node)],
        default: Option<&Node>,
        span: Span,
        want: &Want,
    ) -> String {
        // A panic of the select is at the select, not at a form written
        // before it.
        self.set_spot(Some(span));
        let here = self.here();
        // Run for what it does, each case's value is thrown away where
        // the case ends: the cases need not agree on a type.
        let ended = |result: String| match want {
            Want::Statement => format!("{{ {result}; }}"),
            _ => result,
        };
        let mut lines: Vec<String> = Vec::new();
        let mut tries: Vec<String> = Vec::new();
        let mut waits: Vec<String> = Vec::new();
        for (index, (operation, result)) in cases.iter().enumerate() {
            let channel = self.code(&operation.chan).to_borrow();
            lines.push(format!("let select_channel_{index} = {channel};"));
            match &operation.value {
                Some(value) => {
                    let item = match shape::normal(&operation.chan.ty) {
                        Type::Chan(item) => *item,
                        other => other,
                    };
                    let value = self.write(value, &Want::of_declared(&item));
                    lines.push(format!("let mut select_value_{index} = Some({value});"));
                    let result = ended(self.write_block(result, want));
                    tries.push(format!(
                        "if rt::poll_send(select_channel_{index}, &mut select_value_{index}, {here}) {{ break {result}; }}\nselect_open += 1;"
                    ));
                    waits.push(format!(
                        "rt::Wait {{ channel: select_channel_{index}, sending: true }}"
                    ));
                }
                None => {
                    let taken = match operation.slot {
                        Some(slot) => format!("let mut {} = select_taken;", self.var(slot).text),
                        None => String::new(),
                    };
                    let result = ended(self.write_block(result, want));
                    tries.push(format!(
                        "match rt::poll_take(select_channel_{index}) {{\nrt::Polled::Went(select_taken) => {{ {taken} break {result}; }}\nrt::Polled::Wait => {{ select_open += 1; }}\nrt::Polled::Closed => {{}}\n}}"
                    ));
                    waits.push(format!(
                        "rt::Wait {{ channel: select_channel_{index}, sending: false }}"
                    ));
                }
            }
        }
        let otherwise = match default {
            Some(default) => format!("break {};", ended(self.write_block(default, want))),
            None => format!(
                "if select_open == 0 {{ rt::select_closed({here}); }}\nrt::wait_any(&[{}], {here});",
                waits.join(", ")
            ),
        };
        format!(
            "{{\n{}\nloop {{\nlet mut select_open = 0usize;\n{}\n{otherwise}\n}}\n}}",
            lines.join("\n"),
            tries.join("\n")
        )
    }

    /// How a pattern's name binds a part declared as `held`: by value, or by a
    /// borrow. A `Copy` part of a value matched through a borrow is a borrow too,
    /// as Rust makes `x` a `&i64` in `match l { Cons(x, _) => .. }` for a `&List`.
    fn binding(&mut self, slot: Option<Slot>, held: &Type, is_lent: bool) -> String {
        let Some(slot) = slot else {
            return "_".to_string();
        };
        // A name a pattern binds is made in the loop the match is in.
        self.local_depth.insert(slot, self.loop_depth);
        let var = self.var(slot);
        let held = shape::normal(held);
        let is_copy_name = var.kind == Kind::Place && shape::is_plain_copy(&var.value_type);
        let held_is_borrow = matches!(&held, Type::Ref { mutable: false, .. });
        if is_copy_name && (is_lent || held_is_borrow) {
            let text = var.text.clone();
            self.vars.insert(
                slot,
                Var {
                    kind: Kind::Borrow,
                    ..var
                },
            );
            return match held_is_borrow {
                true => text,
                false => format!("ref {text}"),
            };
        }
        // Either the part is a borrow already, or the name takes it.
        let takes_part = match (&held, var.kind) {
            (Type::Ref { mutable: false, .. }, Kind::Borrow) => true,
            (Type::Ref { mutable: true, .. }, Kind::BorrowMut) => true,
            (_, Kind::Borrow | Kind::BorrowMut) => false,
            _ => true,
        };
        match (takes_part, var.kind) {
            (true, _) => var.text,
            (false, Kind::BorrowMut) => format!("ref mut {}", var.text),
            (false, _) => format!("ref {}", var.text),
        }
    }

    fn pattern(&mut self, pattern: &Pat, of: &Type, is_lent: bool) -> String {
        match pattern {
            Pat::Wild => "_".to_string(),
            Pat::None => "None".to_string(),
            Pat::Literal(Const::Str(text)) => format!("{:?}", text.as_str()),
            Pat::Literal(value) => self.constant(value, of),
            Pat::Wrapped(wrap, slot) => {
                let (word, held) = match (wrap, of) {
                    (Wrap::Some, Type::Option(item)) => ("Some", item.as_ref().clone()),
                    (Wrap::Ok, Type::Result(ok, _)) => ("Ok", ok.as_ref().clone()),
                    (Wrap::Err, Type::Result(_, err)) => ("Err", err.as_ref().clone()),
                    (Wrap::Some, _) => ("Some", Type::Nil),
                    (Wrap::Ok, _) => ("Ok", Type::Nil),
                    (Wrap::Err, _) => ("Err", Type::Nil),
                };
                let binding = self.binding(*slot, &held, is_lent);
                format!("{word}({binding})")
            }
            Pat::Case(case, slots) => self.case_pattern(*case, slots, of, is_lent),
        }
    }

    fn case_pattern(
        &mut self,
        case: u32,
        slots: &[Option<Slot>],
        of: &Type,
        is_lent: bool,
    ) -> String {
        match of {
            Type::Nil => "()".to_string(),
            Type::Tuple(items) => crate::printer::tuple_text(
                slots
                    .iter()
                    .zip(items)
                    .map(|(slot, ty)| self.binding(*slot, ty, is_lent)),
            ),
            Type::Enum(definition) => {
                let case = &definition.cases[case as usize].0;
                format!(
                    "{}::{}",
                    names::type_ident(&definition.name),
                    names::ident(case)
                )
            }
            Type::Variant(definition) => {
                let cases = self.emitter.cases(of);
                let held = cases.get(case as usize).cloned().unwrap_or_default();
                let mut parts: Vec<String> = Vec::with_capacity(slots.len());
                for (index, slot) in slots.iter().enumerate() {
                    let part = held.get(index).cloned().unwrap_or(Type::Nil);
                    parts.push(self.binding(*slot, &part, is_lent));
                }
                let path = self.emitter.case_path(of, &definition.cases[case as usize]);
                match held.is_empty() {
                    true => path,
                    false => format!("{path}({})", parts.join(", ")),
                }
            }
            Type::Struct(_) => {
                let fields = self.emitter.fields(of);
                let mut parts: Vec<String> = Vec::with_capacity(slots.len());
                for (index, slot) in slots.iter().enumerate() {
                    let part = fields.get(index).cloned().unwrap_or(Type::Nil);
                    let binding = self.binding(*slot, &part, is_lent);
                    parts.push(format!("{}: {binding}", body::field_name(of, index as u32)));
                }
                format!("{} {{ {} }}", self.emitter.body_name(of), parts.join(", "))
            }
            _ => "_".to_string(),
        }
    }
}
