//! The body of one function, written as Rust: this writes the `&`, `&mut`
//! and `*` that Aba leaves out, from the checker's tree and each type.

use std::collections::{HashMap, HashSet};

use aba_core::errors::span::Span;
use aba_core::trees::resolved::{
    Arg, Bound, Const, FnNode, Hook, Node, NodeKind, Op, Place, PlaceOp, RefStep, Slot, Wrap,
};
use aba_core::types::Type;

use crate::calls;
use crate::code::{Code, Kind, Var, Want};
use crate::emitter::Emitter;
use crate::names;
use crate::printer::{self, Unnamed};
use crate::shape;
use crate::tree;

/// One function's body being written.
pub struct Body<'emitter, 'program> {
    pub emitter: &'emitter Emitter<'program>,
    pub vars: HashMap<Slot, Var>,
    /// Inside a fn made where it is used: what each captured value is
    /// where the fn is made.
    pub captured: Vec<Code>,
    pub result: Type,
    /// At the top level, a top-level value is a local of `main`.
    pub at_top: bool,
    assigned: HashSet<Slot>,
    /// Locals written without `mut`, so rustc refuses a change to one.
    pub fixed: HashSet<Slot>,
    /// Locals the checker made itself, under a name with a space in it.
    kept: HashSet<Slot>,
    /// Values that must outlive the form being written, each as a `let` to
    /// write before it.
    held: Vec<String>,
    held_count: usize,
    /// Top-level values this body names by another name: inside a fn
    /// written at the top level that captured them by hand.
    pub global_overrides: HashMap<Slot, Var>,
    /// The Aba source of the form being written, for a panic to say where.
    spot: Option<Span>,
    pub loop_depth: usize,
    /// Whether the value being written goes into a struct or a case,
    /// whose iterators are boxed.
    pub boxes_items: bool,
    /// How many loops each local was made in.
    pub local_depth: HashMap<Slot, usize>,
    /// Per enclosing run of forms: the names later forms use, and how often
    /// the current form names each. A fn may take a name nothing names again.
    pub uses_after: Vec<UsesAfter>,
    /// Whether the fn written next is given to a dread, which outlives the
    /// code that made it: it takes each top-level value it names, as `move` does.
    pub fn_takes_globals: bool,
}

impl<'emitter, 'program> Body<'emitter, 'program> {
    pub fn new(emitter: &'emitter Emitter<'program>, result: Type, at_top: bool) -> Self {
        Body {
            emitter,
            vars: HashMap::new(),
            captured: Vec::new(),
            result,
            at_top,
            assigned: HashSet::new(),
            fixed: HashSet::new(),
            kept: HashSet::new(),
            held: Vec::new(),
            held_count: 0,
            global_overrides: HashMap::new(),
            spot: None,
            loop_depth: 0,
            boxes_items: false,
            local_depth: HashMap::new(),
            uses_after: Vec::new(),
            fn_takes_globals: false,
        }
    }

    /// The place of the form being written, to put back with `set_spot`.
    pub fn spot_now(&self) -> Option<Span> {
        self.spot
    }

    pub fn set_spot(&mut self, spot: Option<Span>) {
        self.spot = spot;
    }

    /// The last argument of a built-in that may panic: the place of the
    /// form being written, noted just before the built-in runs.
    pub fn here(&self) -> String {
        match self.spot {
            Some(span) => format!("rt::here({})", self.emitter.place_number(span)),
            None => "rt::here(rt::NOWHERE)".to_string(),
        }
    }

    /// The lines that hold what the code written so far is made from.
    pub fn take_held(&mut self) -> Vec<String> {
        std::mem::take(&mut self.held)
    }

    /// Gives a name for `value`, bound just before the form being written.
    /// Rust would drop it at the form's end; what borrows it needs it longer.
    pub fn hold(&mut self, value: &str) -> String {
        self.held_count += 1;
        let name = format!("held_{}", self.held_count);
        self.held.push(format!("let mut {name} = {value};"));
        name
    }

    /// Notes each local that `node` gives a new value with `set!`. Such a
    /// local holds a boxed fn, as each closure is a type of its own.
    pub fn note_assigned(&mut self, node: &Node) {
        tree::locals_set(node, &mut self.assigned);
    }

    /// Makes the Rust names of a function's parameters and locals.
    pub fn bind_locals(&mut self, function: &FnNode) {
        for (index, bound) in function.locals.iter().enumerate() {
            self.note_local(bound);
            let text = local_name(bound);
            self.emitter.note_name(&text, &bound.name);
            let var = match index < function.params as usize {
                true => parameter_var(text, function, index),
                false => Var::declared(text, &bound.ty),
            };
            self.vars.insert(bound.slot, var);
        }
    }

    /// Notes whether a local is fixed or one of the checker's own, which is
    /// written with `mut` as this crate may change it.
    pub fn note_local(&mut self, bound: &Bound) {
        let checkers = bound.name.starts_with(' ');
        if checkers {
            self.kept.insert(bound.slot);
        } else if !bound.mutable {
            self.fixed.insert(bound.slot);
        }
    }

    /// `let`, then `mut ` for a local the code may change.
    pub fn let_word(&self, slot: Slot) -> &'static str {
        match self.fixed.contains(&slot) {
            true => "let ",
            false => "let mut ",
        }
    }

    /// `mut ` for a parameter the code may change.
    pub fn mut_word(&self, slot: Slot) -> &'static str {
        match self.fixed.contains(&slot) {
            true => "",
            false => "mut ",
        }
    }

    /// The local in `slot`. A slot the function never bound is a bug in
    /// this crate, and is written so that rustc stops on it.
    pub fn var(&self, slot: Slot) -> Var {
        self.vars.get(&slot).cloned().unwrap_or_else(|| Var {
            text: format!("unknown_slot_{slot}"),
            kind: Kind::Place,
            value_type: Type::Nil,
            is_closure: false,
        })
    }

    pub fn place_var(&self, place: &Place) -> Var {
        match place {
            Place::Local(slot) => self.var(*slot),
            Place::Global(slot) => match self.global_overrides.get(slot) {
                Some(var) => var.clone(),
                None => self.emitter.global_var(*slot, self.at_top),
            },
        }
    }

    pub fn mark(&self, span: Span, text: &str) -> String {
        self.emitter.mark(span, text)
    }

    /// `code` in the form `want` asks for.
    pub fn coerce(&self, code: &Code, want: &Want) -> String {
        if code.value_type == Type::Never {
            return code.text.clone();
        }
        if let (Want::Value(Type::Items(item)), true) = (want, self.boxes_items) {
            let written = printer::type_text(item, Unnamed::Static);
            return format!("(Box::new({}) as rt::Items<'static, {written}>)", code.text);
        }
        match want {
            // A name written for nothing is read where it is, not moved.
            Want::Statement => match code.kind {
                Kind::Place | Kind::BorrowMut => format!("{{ let _ = &{}; }}", code.text),
                Kind::Value | Kind::Borrow | Kind::BorrowMutGiven => code.text.clone(),
            },
            Want::Borrow => code.to_borrow(),
            Want::BorrowOf(Type::Str) => code.to_text_view(),
            // An `Option` of borrows where an `Option` of values is read:
            // the values are copied out first, and that is lent.
            Want::BorrowOf(wanted)
                if matches!(code.value_type, Type::Option(_))
                    && !shape::is_alike(&code.value_type, wanted) =>
            {
                format!("&{}", as_value(code, wanted))
            }
            Want::BorrowOf(_) => code.to_borrow(),
            Want::BorrowMut => code.to_changing_borrow(),
            Want::Value(wanted) => as_value(code, wanted),
            // A text borrow may point at a slice, so its owned alternative
            // holds a String while the borrowed alternative holds an &str.
            Want::Lent { text: true, .. } => match code.kind {
                Kind::Value => format!("std::borrow::Cow::<str>::Owned({})", code.text),
                _ => format!("std::borrow::Cow::<str>::Borrowed({})", code.to_text_view()),
            },
            Want::Lent { text: false, .. } => match code.kind {
                Kind::Value | Kind::BorrowMutGiven => format!("rt::Lent::Owned({})", code.text),
                Kind::Place | Kind::Borrow | Kind::BorrowMut => {
                    format!("rt::Lent::Borrowed({})", code.to_borrow())
                }
            },
        }
    }

    /// Whether `node` chooses or groups, so that its value is the value
    /// of one of its ends.
    fn has_ends(node: &Node) -> bool {
        matches!(
            node.kind,
            NodeKind::If(..)
                | NodeKind::Do(_)
                | NodeKind::Match { .. }
                | NodeKind::Select { .. }
                | NodeKind::Scoped { .. }
        )
    }

    /// The code of `node` in the form `want` asks for. A form that
    /// chooses or groups hands `want` to each of its ends.
    pub fn write(&mut self, node: &Node, want: &Want) -> String {
        // A form that chooses, asked for a borrow: an end may make its value
        // there, which would not outlive the end. Each end gives a `Lent` instead.
        let value_type = shape::normal(&node.ty);
        let is_made_and_lent = match &node.kind {
            NodeKind::Do(forms) => self.made_and_lent(forms).is_some(),
            _ => false,
        };
        let asks_borrow = matches!(want, Want::Borrow | Want::BorrowOf(_));
        if asks_borrow && Self::has_ends(node) && value_type != Type::Never && !is_made_and_lent {
            // A name the form makes itself ends with its end, so the end gives it,
            // as Rust's `&match t { Ok(s) => s }` does. So too where the checker
            // lent each end and typed the form as a borrow.
            let given = self.names_made_at_ends(node);
            // Where every end gives a borrow, or lends a name from outside,
            // each end lends it, as Rust's `if c { &a } else { &b }` does.
            let ends_lend = matches!(value_type, Type::Ref { .. }) || ends_are_names(node);
            if !given.is_empty() || !ends_lend {
                let text = matches!(want, Want::BorrowOf(Type::Str));
                let lent = self.write(node, &Want::Lent { given, text });
                return format!("&*{lent}");
            }
        }
        match &node.kind {
            NodeKind::If(condition, then, other) => {
                let condition = self.write(condition, &Want::Value(Type::Bool));
                let then = self.write_block(then, want);
                let other = self.write_block(other, want);
                format!("if {condition} {then} else {other}")
            }
            NodeKind::Do(forms) => self.write_forms(forms, want),
            NodeKind::Scoped { body, .. } => self.write(body, want),
            NodeKind::Discard(body, _) => {
                let body = self.write(body, &Want::of_declared(&body.ty));
                format!("rt::discard({body})")
            }
            NodeKind::Match { value, arms, .. } => self.write_match(value, arms, want),
            NodeKind::Select {
                cases,
                default,
                span,
            } => self.write_select(cases, default.as_deref(), *span, want),
            NodeKind::Loop {
                cond: condition,
                body,
                ..
            } => {
                self.loop_depth += 1;
                let body = self.write_block(body, &Want::Statement);
                let written = match &condition.kind {
                    NodeKind::Const(Const::Bool(true)) => format!("loop {body}"),
                    _ => {
                        let condition = self.write(condition, &Want::Value(Type::Bool));
                        format!("while {condition} {body}")
                    }
                };
                self.loop_depth -= 1;
                written
            }
            NodeKind::Return(value) => {
                let want = Want::of_declared(&self.result);
                let value = self.write(value, &want);
                format!("return {value}")
            }
            NodeKind::Break => "break".to_string(),
            NodeKind::Continue => "continue".to_string(),
            NodeKind::Def(slot, value, span) => {
                let text = self.write_def(*slot, value, *span);
                match want {
                    Want::Statement => text,
                    _ => format!("{{ {text}; }}"),
                }
            }
            _ => {
                let mut code = self.code(node);
                // A name its form made ends with this end, which gives it.
                if let Want::Lent { given, .. } = want
                    && code.kind == Kind::Place
                    && local_read(node).is_some_and(|slot| given.contains(&slot))
                {
                    code.kind = Kind::Value;
                }
                self.coerce(&code, want)
            }
        }
    }

    /// Only names that hold their value: one that holds a borrow may be lent
    /// where it is, as what it points at outlives it.
    fn names_made_at_ends(&self, node: &Node) -> Vec<Slot> {
        let mut found: Vec<Slot> = Vec::new();
        tree::names_made_at_ends(node, &mut found);
        found.retain(|slot| {
            self.vars
                .get(slot)
                .is_some_and(|var| var.kind == Kind::Place)
        });
        found
    }

    /// `node` as a block of its own.
    pub fn write_block(&mut self, node: &Node, want: &Want) -> String {
        match &node.kind {
            NodeKind::Do(forms) if self.made_and_lent(forms).is_none() => {
                self.write_forms(forms, want)
            }
            _ => {
                let before = std::mem::take(&mut self.held);
                let inner = self.write(node, want);
                let held = std::mem::replace(&mut self.held, before);
                // A name made as the only form of a block ends with it.
                let end = match (is_def(node), want) {
                    (true, Want::Statement) => ";",
                    _ => "",
                };
                format!("{{ {} {inner}{end} }}", held.join(" "))
            }
        }
    }

    /// The value of a pair of forms that makes a value and lends it. The
    /// checker holds it under a name; Rust writes it where it is lent.
    fn made_and_lent<'node>(&self, forms: &'node [Node]) -> Option<&'node Node> {
        let [made, read] = forms else {
            return None;
        };
        let NodeKind::Def(slot, value, _) = &made.kind else {
            return None;
        };
        let reads = match &read.kind {
            NodeKind::Use {
                place: Place::Local(used),
                gives: false,
                ..
            } => used == slot,
            NodeKind::Local(used) => used == slot,
            _ => false,
        };
        (reads && self.kept.contains(slot)).then_some(value.as_ref())
    }

    fn write_forms(&mut self, forms: &[Node], want: &Want) -> String {
        if let Some(value) = self.made_and_lent(forms) {
            return self.write(value, want);
        }
        let Some((last, first)) = forms.split_last() else {
            return "{ }".to_string();
        };
        if let Some(code) = self.replaced_part(forms) {
            return self.coerce(&code, want);
        }
        if let Some(text) = self.swapped_items(forms) {
            return text;
        }
        let before = std::mem::take(&mut self.held);
        let mut lines: Vec<String> = Vec::with_capacity(forms.len());
        let watched = watch_uses(forms);
        let level = self.uses_after.len();
        let mut grouped = 0usize;
        for (index, form) in first.iter().enumerate() {
            if grouped > 0 {
                grouped -= 1;
                continue;
            }
            if self.is_kept_for_the_evaluator(form, &forms[index + 1..]) {
                continue;
            }
            // The whole value a pattern takes parts of is the name it was
            // matched from: the parts move out of it, as Rust's do.
            if self.aliases_the_whole(form) {
                continue;
            }
            if let Some((count, text)) = self.parts_taken_together(&first[index..]) {
                lines.push(text);
                grouped = count - 1;
                continue;
            }
            if let Some(watched) = &watched {
                self.uses_after.push(watched[index].clone());
            }
            let text = self.write(form, &Want::Statement);
            self.uses_after.truncate(level);
            lines.append(&mut self.held);
            if !text.is_empty() {
                lines.push(format!("{text};"));
            }
        }
        if let Some(watched) = &watched {
            self.uses_after.push(watched[forms.len() - 1].clone());
        }
        match (&last.kind, want) {
            (NodeKind::Def(..), _) | (_, Want::Statement) => {
                let text = self.write(last, &Want::Statement);
                lines.append(&mut self.held);
                if !text.is_empty() {
                    lines.push(format!("{text};"));
                }
            }
            _ => {
                let text = self.write(last, want);
                lines.append(&mut self.held);
                lines.push(text);
            }
        }
        self.uses_after.truncate(level);
        self.held = before;
        format!("{{\n{}\n}}", lines.join("\n"))
    }

    /// Binds the parts an arm changes out of one case in one pattern, giving
    /// the form count and the line: separate borrows would each take the whole.
    fn parts_taken_together(&mut self, forms: &[Node]) -> Option<(usize, String)> {
        let (_, matched, of, case, _) = self.part_taken(forms.first()?)?;
        let mut parts: Vec<(Slot, u32)> = Vec::new();
        for form in forms {
            match self.part_taken(form) {
                Some((slot, other, _, other_case, nth))
                    if other.text == matched.text && other_case == case =>
                {
                    parts.push((slot, nth));
                }
                _ => break,
            }
        }
        if parts.len() < 2 {
            return None;
        }
        let wanted: Vec<u32> = parts.iter().map(|(_, nth)| *nth).collect();
        let matched = matched.to_code();
        let place = self.emitter.to_inside(&of, &matched.to_place());
        let payload = self.emitter.payload_patterns(&of, case, &wanted);
        let mut names: Vec<String> = Vec::with_capacity(parts.len());
        let mut given: Vec<String> = Vec::with_capacity(parts.len());
        for ((slot, nth), held) in parts.iter().zip(&payload.held) {
            let var = self.var(*slot);
            let code = held_behind_borrow_mut(format!("part{nth}"), held);
            given.push(self.coerce(&code, &var.want()));
            names.push(var.text);
        }
        let text = format!(
            "let ({}) = match &mut {place} {{ {} => ({}), _ => rt::no_match() }};",
            names.join(", "),
            payload.pattern,
            given.join(", ")
        );
        Some((parts.len(), text))
    }

    /// For a form that binds a name to one value of a case, to change: the
    /// name's slot, the value matched, its type, the case and which value.
    fn part_taken(&self, form: &Node) -> Option<(Slot, Var, Type, u32, u32)> {
        let NodeKind::Def(slot, value, _) = &form.kind else {
            return None;
        };
        // The borrow is made where it is, or by a function the checker
        // made for it, which is lent the value matched.
        let (made, lent) = match &value.kind {
            NodeKind::MakeRef { .. } => (value.as_ref(), None),
            NodeKind::Call { callee, args, .. } => {
                let NodeKind::Function(function) = &callee.kind else {
                    return None;
                };
                let [Arg::Lend(place, _)] = args.as_slice() else {
                    return None;
                };
                (calls::part_made(function)?, Some(place))
            }
            _ => return None,
        };
        let &NodeKind::MakeRef {
            root, ref steps, ..
        } = &made.kind
        else {
            return None;
        };
        let [RefStep::Payload { of, case, nth }] = steps.as_slice() else {
            return None;
        };
        let matched = match lent {
            Some(place) if root == 0 => self.place_var(place),
            Some(_) => return None,
            None => self.var(root),
        };
        Some((*slot, matched, of.clone(), *case, *nth))
    }

    /// Whether `form` moves a matched local to the checker's name for the
    /// whole: the whole is then that local, and the form is not written.
    fn aliases_the_whole(&mut self, form: &Node) -> bool {
        let NodeKind::Def(slot, value, _) = &form.kind else {
            return false;
        };
        let NodeKind::Use {
            place: Place::Local(from),
            gives: true,
            ..
        } = &value.kind
        else {
            return false;
        };
        if !self.var(*slot).text.starts_with("whole") {
            return false;
        }
        let matched = self.var(*from);
        if matched.kind != Kind::Place {
            return false;
        }
        self.vars.insert(*slot, matched);
        true
    }

    /// Whether `form` only moves a matched value to a checker's name nothing
    /// reads after. The evaluator needs that move; a Rust pattern does it itself.
    fn is_kept_for_the_evaluator(&self, form: &Node, after: &[Node]) -> bool {
        let NodeKind::Def(slot, value, _) = &form.kind else {
            return false;
        };
        let moves = matches!(&value.kind, NodeKind::Use { gives: true, .. });
        let is_whole = self.var(*slot).text.starts_with("whole");
        moves && is_whole && !after.iter().any(|later| tree::names_local(later, *slot))
    }

    /// `(replace! place key value)` as the checker lowers it (read old, put
    /// new, give old), written as one `mem::replace`.
    fn replaced_part(&mut self, forms: &[Node]) -> Option<Code> {
        let [before @ .., read_old, change, give_old] = forms else {
            return None;
        };
        let NodeKind::Def(old, _, _) = &read_old.kind else {
            return None;
        };
        let gives_old = matches!(
            &give_old.kind,
            NodeKind::Use { place: Place::Local(given), gives: true, .. } if given == old
        );
        if !gives_old || !self.var(*old).text.starts_with("old") {
            return None;
        }
        let NodeKind::Change {
            op,
            place,
            held,
            args,
            ..
        } = &change.kind
        else {
            return None;
        };
        let mut lines: Vec<String> = Vec::with_capacity(before.len() + 2);
        for form in before {
            let text = self.write(form, &Want::Statement);
            lines.push(format!("{text};"));
        }
        let var = self.place_var(place);
        let part = self.part_put_to(*op, &var, held, args)?;
        // The new value is worked out before the part is borrowed, as the
        // checker has it: it may read the part.
        lines.push(format!("let put = {};", part.value));
        lines.push(format!("std::mem::replace({}, put)", part.target));
        let text = format!("{{\n{}\n}}", lines.join("\n"));
        Some(Code::value(text, &give_old.ty))
    }

    /// `(swap! v i j)` as the checker lowers it, written as one swap, which
    /// moves neither item out of the vector.
    fn swapped_items(&mut self, forms: &[Node]) -> Option<String> {
        let [at, to, one, other, put_other, put_one] = forms else {
            return None;
        };
        let slot_named = |form: &Node, prefix: &str| match &form.kind {
            NodeKind::Def(slot, _, _) => self.var(*slot).text.starts_with(prefix).then_some(*slot),
            _ => None,
        };
        let at_slot = slot_named(at, "at")?;
        let to_slot = slot_named(to, "to")?;
        slot_named(one, "one")?;
        slot_named(other, "other")?;
        let (
            NodeKind::Change {
                op: PlaceOp::PutIndex,
                place,
                ..
            },
            NodeKind::Change {
                op: PlaceOp::PutIndex,
                ..
            },
        ) = (&put_other.kind, &put_one.kind)
        else {
            return None;
        };
        let first = self.write(at, &Want::Statement);
        let second = self.write(to, &Want::Statement);
        let items = self.place_var(place).to_code().to_changing_borrow();
        let (at, to) = (self.var(at_slot).text, self.var(to_slot).text);
        let here = self.here();
        Some(format!(
            "{{\n{first};\n{second};\nrt::swap({items}, {at}, {to}, {here});\n}}"
        ))
    }

    fn write_def(&mut self, slot: Slot, value: &Node, span: Span) -> String {
        self.local_depth.insert(slot, self.loop_depth);
        // A name a fn changes is read out of what the fn captured. In
        // Rust the name is the captured place itself.
        if let NodeKind::Captured(index) = &value.kind
            && let Some(outer) = self.captured.get(*index as usize).cloned()
            && self.var(slot).kind == Kind::BorrowMut
            && matches!(outer.kind, Kind::Value | Kind::Place)
        {
            let var = Var {
                text: outer.text,
                kind: Kind::Place,
                value_type: outer.value_type,
                is_closure: false,
            };
            self.vars.insert(slot, var);
            return String::new();
        }
        let var = self.var(slot);
        // An iterator is the Rust iterator that was made: what it gives
        // each time is what that one gives, a borrow of each item.
        if matches!(var.value_type, Type::Items(_)) && var.kind == Kind::Place {
            let made = self.code(value);
            let text = format!("let mut {} = {}", var.text, made.text);
            let var = Var {
                value_type: made.value_type,
                ..var
            };
            self.vars.insert(slot, var);
            return self.mark(span, &text);
        }
        // A fn made here and never set again is the closure itself.
        if is_fn_made(value) && !self.assigned.contains(&slot) {
            let closure = self.code(value);
            let var = Var {
                is_closure: true,
                ..var
            };
            let text = format!("let mut {} = {}", var.text, closure.text);
            self.vars.insert(slot, var);
            return self.mark(span, &text);
        }
        // A value that says nothing of its own type, as `None` and `[]`:
        // the name's type is written, as it is in Aba.
        let written = match says_nothing(value) && var.kind == Kind::Place {
            true => format!(": {}", printer::type_text(&var.value_type, Unnamed::Erased)),
            false => String::new(),
        };
        let value = self.write(value, &var.want());
        let word = self.let_word(slot);
        self.mark(span, &format!("{word}{}{written} = {value}", var.text))
    }

    /// The code of `node` in the form it has by itself.
    pub fn code(&mut self, node: &Node) -> Code {
        let value_type = shape::normal(&node.ty);
        let spot = match &node.kind {
            NodeKind::Builtin { span, .. }
            | NodeKind::Call { span, .. }
            | NodeKind::Change { span, .. }
            | NodeKind::Item(_, _, span)
            | NodeKind::MakeRef { span, .. }
            | NodeKind::Yield(span) => Some(*span),
            _ => None,
        };
        if spot.is_some() {
            self.spot = spot;
        }
        match &node.kind {
            NodeKind::Const(value) => Code::value(self.constant(value, &value_type), &value_type),
            NodeKind::Local(slot) => read(&self.var(*slot), false),
            NodeKind::Global(slot) => self.emitter.function_value(*slot, &value_type),
            NodeKind::Use {
                place,
                named,
                gives,
                ..
            } => {
                let code = read(&self.place_var(place), *gives);
                Code {
                    text: self.mark(named.span, &code.text),
                    ..code
                }
            }
            NodeKind::Captured(index) => match self.captured.get(*index as usize) {
                Some(outer) => outer.clone(),
                None => Code::value(format!("unknown_capture_{index}"), &value_type),
            },
            NodeKind::Set {
                place,
                target,
                value,
            }
            | NodeKind::Replace {
                place,
                target,
                value,
                ..
            } => {
                let var = self.place_var(place);
                let code = self.set(&var, value);
                Code {
                    text: self.mark(target.span, &code.text),
                    ..code
                }
            }
            NodeKind::SetLocal(slot, value) => {
                let var = self.var(*slot);
                self.set(&var, value)
            }
            NodeKind::SetGlobal(slot, value) => {
                let var = self.emitter.global_var(*slot, self.at_top);
                self.set(&var, value)
            }
            NodeKind::SetRef(place, value, named, _) => {
                let var = self.place_var(place);
                let value = self.write(value, &Want::Value(var.value_type.clone()));
                let target = var.to_code().to_place();
                let text = self.mark(named.span, &format!("{target} = {value}"));
                Code::value(text, &Type::Nil)
            }
            NodeKind::Swap {
                place,
                target,
                value,
                ..
            } => {
                let var = self.place_var(place);
                let value = self.write(value, &Want::Value(var.value_type.clone()));
                let at = var.to_code().to_changing_borrow();
                let text = format!("std::mem::replace({at}, {value})");
                Code::value(self.mark(target.span, &text), &var.value_type)
            }
            NodeKind::Change {
                op,
                place,
                target,
                held,
                args,
                span,
            } => {
                let var = self.place_var(place);
                let code = self.change(*op, &var, held, args, &value_type);
                Code {
                    text: self.mark(target.span.to(*span), &code.text),
                    ..code
                }
            }
            NodeKind::Builtin { op, args, span } => {
                let code = self.builtin(*op, args, &value_type);
                Code {
                    text: self.mark(*span, &code.text),
                    ..code
                }
            }
            NodeKind::Call { callee, args, span } => {
                let code = self.call(callee, args, &value_type, *span);
                Code {
                    text: self.mark(*span, &code.text),
                    ..code
                }
            }
            NodeKind::MakeVector(items) => self.vector(items, &value_type),
            NodeKind::MakeStruct(definition, values) => {
                let of = Type::Struct(definition.clone());
                let fields = self.emitter.fields(&of);
                let mut parts: Vec<String> = Vec::with_capacity(values.len());
                for (index, value) in values {
                    let declared = fields.get(*index).cloned().unwrap_or(Type::Nil);
                    let before = std::mem::replace(&mut self.boxes_items, true);
                    let value = self.write(value, &Want::of_declared(&declared));
                    self.boxes_items = before;
                    parts.push(format!(
                        "{}: {value}",
                        names::struct_field(definition, *index)
                    ));
                }
                let name = if definition.is_anonymous() {
                    names::struct_path(definition)
                } else {
                    self.emitter.body_name(&of)
                };
                let body = format!("{name} {{ {} }}", parts.join(", "));
                Code::value(self.emitter.wrap_body(&of, &body), &value_type)
            }
            NodeKind::MakeVariant(definition, case, values) => {
                let of = Type::Variant(definition.clone());
                let cases = self.emitter.cases(&of);
                let held = cases.get(*case as usize).cloned().unwrap_or_default();
                let mut parts: Vec<String> = Vec::with_capacity(values.len());
                for (index, value) in values.iter().enumerate() {
                    let declared = held.get(index).cloned().unwrap_or(Type::Nil);
                    let before = std::mem::replace(&mut self.boxes_items, true);
                    parts.push(self.write(value, &Want::of_declared(&declared)));
                    self.boxes_items = before;
                }
                Code::value(self.emitter.variant_value(&of, *case, &parts), &value_type)
            }
            NodeKind::Equal { args, negate, .. } => {
                let left = self.code(&args[0]).to_borrow();
                let right = self.code(&args[1]).to_borrow();
                let word = if *negate { "!=" } else { "==" };
                Code::value(format!("({left} {word} {right})"), &Type::Bool)
            }
            NodeKind::Text {
                value, repr, hook, ..
            } => {
                let call = if *repr { "rt::repr" } else { "rt::show" };
                // The user's own function, where the checker found one for the type.
                let own = match hook.as_ref() {
                    Hook::Call(slot) | Hook::Late(slot, _) => self.emitter.user_function(*slot),
                    _ => None,
                };
                let text = match (shape::normal(&value.ty), own) {
                    (Type::Function(_), _) => "String::from(\"<fn>\")".to_string(),
                    (_, Some(path)) => {
                        let inner = self.code(value);
                        match shape::is_plain_copy(&inner.value_type) {
                            true => format!("{path}({})", inner.to_place()),
                            false => format!("{path}({})", inner.to_borrow()),
                        }
                    }
                    _ => {
                        let inner = self.code(value).to_borrow();
                        format!("{call}({inner})")
                    }
                };
                Code::value(text, &Type::Str)
            }
            NodeKind::Field(base, index) => self.field(base, *index),
            NodeKind::Wrap(wrap, inner) => {
                let (word, held) = match (wrap, &value_type) {
                    (Wrap::Some, Type::Option(item)) => ("Some", item.as_ref().clone()),
                    (Wrap::Ok, Type::Result(ok, _)) => ("Ok", ok.as_ref().clone()),
                    (Wrap::Err, Type::Result(_, err)) => ("Err", err.as_ref().clone()),
                    (Wrap::Some, _) => ("Some", inner.ty.clone()),
                    (Wrap::Ok, _) => ("Ok", inner.ty.clone()),
                    (Wrap::Err, _) => ("Err", inner.ty.clone()),
                };
                let inner = self.write(inner, &Want::of_declared(&held));
                // An `Ok` says nothing of its `Err`, and an `Err` nothing
                // of its `Ok`: both are written, as Aba knows them.
                let both = match &value_type {
                    Type::Result(ok, err) => format!(
                        "::<{}, {}>",
                        printer::type_text(ok, Unnamed::Erased),
                        printer::type_text(err, Unnamed::Erased)
                    ),
                    _ => String::new(),
                };
                Code::value(format!("{word}{both}({inner})"), &value_type)
            }
            NodeKind::Function(function) => self.closure(function, &[], &value_type),
            NodeKind::MakeClosure(function, captured) => {
                self.closure(function, captured, &value_type)
            }
            // the value made is a place of its own, as Rust's temporary
            // is: what asks for a borrow of it writes `&(..)`
            NodeKind::Borrow(made, span) => {
                let value = self.write(made, &Want::of_declared(&made.ty));
                Code {
                    text: self.mark(*span, &format!("({value})")),
                    kind: Kind::Place,
                    value_type: made.ty.clone(),
                    is_closure: false,
                }
            }
            NodeKind::Deref(inner, span) => {
                let inner = self.code(inner);
                if inner.value_type == Type::Str && inner.kind == Kind::Borrow {
                    return inner;
                }
                let mut place = inner.to_place();
                let mut pointee = inner.value_type;
                // A borrow to change reached through another borrow, as an item of a
                // vector of them: read through both when the value itself is asked for.
                let wanted = shape::normal(&node.ty);
                if let Type::Ref { inner, .. } = &pointee
                    && !shape::is_alike(&pointee, &wanted)
                    && shape::is_alike(inner, &wanted)
                {
                    place = format!("(*{place})");
                    pointee = inner.as_ref().clone();
                }
                Code {
                    text: self.mark(*span, &place),
                    kind: Kind::Place,
                    value_type: pointee,
                    is_closure: false,
                }
            }
            NodeKind::MakeRef { root, steps, span } => {
                let root = self.var(*root).to_code();
                let code = self.steps(root, steps);
                Code {
                    text: self.mark(*span, &code.text),
                    ..code
                }
            }
            NodeKind::Item(base, index, span) => {
                let base = self.code(base);
                let index = self.write(index, &Want::Value(Type::Usize));
                let item = match &base.value_type {
                    Type::Vector(item) | Type::Array(item, _) => item.as_ref().clone(),
                    _ => value_type.clone(),
                };
                self.spot = Some(*span);
                let text = format!("rt::item({}, {index}, {})", base.to_borrow(), self.here());
                held_behind_borrow(self.mark(*span, &text), &item)
            }
            NodeKind::Yield(_) => {
                Code::value(format!("rt::yield_now({})", self.here()), &Type::Nil)
            }
            NodeKind::Hash { value, .. } => {
                let value = self.code(value);
                Code::value(format!("rt::hash({})", value.to_borrow()), &Type::U64)
            }
            NodeKind::CBytes {
                value,
                layout,
                from_bytes,
                ..
            } => {
                let twin = format!("C_{}", names::ident(&layout.name));
                let inner = self.code(value).to_borrow();
                let text = match from_bytes {
                    true => format!("{twin}_from_bytes({inner})"),
                    false => format!("{twin}_bytes({inner})"),
                };
                Code::value(text, &value_type)
            }
            // A form that chooses or groups, where nothing says what its
            // value is for: its own type says.
            NodeKind::If(..)
            | NodeKind::Do(_)
            | NodeKind::Scoped { .. }
            | NodeKind::Discard(..)
            | NodeKind::Match { .. }
            | NodeKind::Select { .. }
            | NodeKind::Loop { .. }
            | NodeKind::Return(_)
            | NodeKind::Break
            | NodeKind::Continue
            | NodeKind::Def(..) => {
                let text = self.write(node, &Want::of_declared(&node.ty));
                Code::given(text, &node.ty)
            }
        }
    }

    fn set(&mut self, var: &Var, value: &Node) -> Code {
        let value = self.write(value, &var.want());
        Code::value(format!("{} = {value}", var.text), &Type::Nil)
    }

    fn vector(&mut self, items: &[Node], value_type: &Type) -> Code {
        if let Type::Tuple(types) = value_type {
            let text = printer::tuple_text(
                items
                    .iter()
                    .zip(types)
                    .map(|(node, ty)| self.write(node, &Want::of_declared(ty))),
            );
            return Code::value(text, value_type);
        }
        let item = match value_type {
            Type::Vector(item) | Type::Array(item, _) => item.as_ref().clone(),
            _ => Type::Nil,
        };
        let want = Want::of_declared(&item);
        let items: Vec<String> = items.iter().map(|node| self.write(node, &want)).collect();
        let text = match (value_type, items.is_empty()) {
            (Type::Array(..), _) => format!("[{}]", items.join(", ")),
            (_, true) => "Vec::new()".to_string(),
            (_, false) => format!("vec![{}]", items.join(", ")),
        };
        Code::value(text, value_type)
    }

    /// A value written out in the source, as a `ty`. A number always
    /// carries its type's suffix, so rustc reads it as the checker did.
    pub fn constant(&self, value: &Const, ty: &Type) -> String {
        let suffix = |fallback: &'static str| ty.read().number_name().unwrap_or(fallback);
        match value {
            Const::Int(number) if *number < 0 => format!("({number}{})", suffix("i64")),
            Const::Int(number) => format!("{number}{}", suffix("i64")),
            Const::UInt(number) => format!("{number}{}", suffix("u64")),
            Const::Float(number) => {
                let float = suffix("f64");
                match () {
                    () if number.is_nan() => format!("{float}::NAN"),
                    () if number.is_infinite() && *number > 0.0 => format!("{float}::INFINITY"),
                    () if number.is_infinite() => format!("{float}::NEG_INFINITY"),
                    () if *number < 0.0 => format!("({number:?}{float})"),
                    () => format!("{number:?}{float}"),
                }
            }
            Const::Char(letter) => format!("{letter:?}"),
            Const::Bool(truth) => truth.to_string(),
            Const::Nil => "()".to_string(),
            Const::Str(text) => format!("String::from({:?})", text.as_str()),
            Const::None => "None".to_string(),
            Const::Enum(definition, case) => {
                let case = &definition.cases[*case as usize].0;
                format!("{}::{}", names::ident(&definition.name), names::ident(case))
            }
            Const::Variant(definition, case) => {
                let of = Type::Variant(definition.clone());
                self.emitter.variant_value(&of, *case, &[])
            }
        }
    }

    fn field(&mut self, base: &Node, index: u32) -> Code {
        let base = self.code(base);
        let fields = self.emitter.fields(&base.value_type);
        let declared = fields.get(index as usize).cloned().unwrap_or(Type::Nil);
        let name = field_name(&base.value_type, index);
        let place = self
            .emitter
            .field_place(&base.value_type, &base.to_place(), &name);
        let var = Var::declared(place, &declared);
        // A field of a value made where it is read is a value too.
        match (var.kind, base.kind) {
            (Kind::Place, Kind::Value) => Code {
                kind: Kind::Value,
                ..var.to_code()
            },
            _ => var.to_code(),
        }
    }

    /// The place a chain of steps from `root` ends at.
    pub fn steps(&mut self, root: Code, steps: &[RefStep]) -> Code {
        let mut code = root;
        for step in steps {
            code = match step {
                RefStep::Field(index) => {
                    let fields = self.emitter.fields(&code.value_type);
                    let declared = fields.get(*index as usize).cloned().unwrap_or(Type::Nil);
                    let name = field_name(&code.value_type, *index);
                    let place = self
                        .emitter
                        .field_place(&code.value_type, &code.to_place(), &name);
                    Var::declared(place, &declared).to_code()
                }
                RefStep::Index(index) => {
                    let index = self.write(index, &Want::Value(Type::Usize));
                    let item = match &code.value_type {
                        Type::Vector(item) | Type::Array(item, _) => item.as_ref().clone(),
                        other => other.clone(),
                    };
                    let text =
                        format!("{}.aba_item_mut({index}, {})", code.to_place(), self.here());
                    held_behind_borrow_mut(text, &item)
                }
                RefStep::Payload { of, case, nth } => {
                    let place = self.emitter.to_inside(of, &code.to_place());
                    let payload = self.emitter.payload_pattern(of, *case, *nth);
                    let text = format!(
                        "(match &mut {place} {{ {} => part, _ => rt::no_match() }})",
                        payload.pattern
                    );
                    held_behind_borrow_mut(text, &payload.held)
                }
            };
        }
        code
    }
}

/// The Rust name of a local: its Aba name and its slot, as two locals
/// may be spelled the same.
pub fn local_name(bound: &Bound) -> String {
    format!("{}_{}", names::ident(&bound.name), bound.slot)
}

/// The name a struct's field `index` has in Rust.
pub fn field_name(of: &Type, index: u32) -> String {
    match of {
        Type::Struct(definition) => names::struct_field(definition, index as usize),
        _ => format!("field_{index}"),
    }
}

fn parameter_var(text: String, function: &FnNode, index: usize) -> Var {
    let declared = shape::normal(&function.locals[index].ty);
    let changes = function.changes.get(index).copied().unwrap_or(false);
    let owns = function.owns.get(index).copied().unwrap_or(false);
    match &declared {
        Type::Struct(def) if def.is_field_requirement() => Var::declared(text, &declared),
        Type::Ref { .. } => Var::declared(text, &declared),
        // A fn called at most once is the parameter's own: a call takes it.
        Type::Function(function) if function.once => Var::declared(text, &declared),
        // A parameter lent to change is the caller's place: a `set!` of
        // it writes there, so in Rust it is what the `&mut` points at.
        _ if changes => Var {
            text: format!("(*{text})"),
            kind: Kind::Place,
            value_type: declared,
            is_closure: false,
        },
        _ if !owns && !shape::is_plain_copy(&declared) => Var {
            text,
            kind: Kind::Borrow,
            value_type: declared,
            is_closure: false,
        },
        _ => Var::declared(text, &declared),
    }
}

/// Whether `node` is a value whose own type Rust may not be able to
/// tell: an empty vector, a `None`, or a value of a generic type.
pub fn says_nothing(node: &Node) -> bool {
    match &node.kind {
        NodeKind::Const(Const::None) => true,
        NodeKind::MakeVector(items) => items.iter().all(says_nothing),
        NodeKind::Wrap(_, held) => says_nothing(held),
        NodeKind::Builtin { op: Op::Chan, .. } => true,
        NodeKind::Scoped { body, .. } => says_nothing(body),
        // A case of a generic type may hold nothing of the type's own.
        NodeKind::MakeVariant(definition, ..) => !definition.generic.params.is_empty(),
        NodeKind::MakeStruct(definition, _) => !definition.generic.params.is_empty(),
        _ => false,
    }
}

/// What the forms after one form of a run, and the form itself, use.
#[derive(Clone, Debug, Default)]
pub struct UsesAfter {
    pub later: HashSet<Slot>,
    pub here: HashMap<Slot, usize>,
    /// Each name an earlier form of the run made, and the names its
    /// value uses: while it is used, what it may borrow is not free.
    pub earlier: Vec<(Slot, HashSet<Slot>)>,
}

/// What each form of a run and the forms after it use, when one makes a fn.
fn watch_uses(forms: &[Node]) -> Option<Vec<UsesAfter>> {
    if !forms.iter().any(tree::makes_closure) {
        return None;
    }
    let mut watched: Vec<UsesAfter> = vec![UsesAfter::default(); forms.len()];
    let mut later: HashSet<Slot> = HashSet::new();
    for (index, form) in forms.iter().enumerate().rev() {
        let mut here: HashMap<Slot, usize> = HashMap::new();
        tree::count_locals(form, &mut here);
        watched[index] = UsesAfter {
            later: later.clone(),
            here: here.clone(),
            earlier: Vec::new(),
        };
        later.extend(here.into_keys());
    }
    let mut earlier: Vec<(Slot, HashSet<Slot>)> = Vec::new();
    for (index, form) in forms.iter().enumerate() {
        watched[index].earlier = earlier.clone();
        if let NodeKind::Def(holder, value, _) = &form.kind {
            let mut used: HashMap<Slot, usize> = HashMap::new();
            tree::count_locals(value, &mut used);
            earlier.push((*holder, used.into_keys().collect()));
        }
    }
    Some(watched)
}

fn ends_are_names(node: &Node) -> bool {
    if node.ty == Type::Never {
        return true;
    }
    match &node.kind {
        NodeKind::If(_, then, other) => ends_are_names(then) && ends_are_names(other),
        NodeKind::Do(forms) => forms.last().is_some_and(ends_are_names),
        NodeKind::Scoped { body, .. } => ends_are_names(body),
        NodeKind::Match { arms, .. } => arms.iter().all(|(_, result)| ends_are_names(result)),
        NodeKind::Use { gives: false, .. } | NodeKind::Local(_) => true,
        _ => false,
    }
}

fn local_read(node: &Node) -> Option<Slot> {
    match &node.kind {
        NodeKind::Local(slot)
        | NodeKind::Use {
            place: Place::Local(slot),
            gives: false,
            ..
        } => Some(*slot),
        _ => None,
    }
}

fn is_def(node: &Node) -> bool {
    match &node.kind {
        NodeKind::Def(..) => true,
        NodeKind::Scoped { body, .. } => is_def(body),
        _ => false,
    }
}

fn is_fn_made(node: &Node) -> bool {
    match &node.kind {
        NodeKind::Function(_) | NodeKind::MakeClosure(..) => true,
        NodeKind::Scoped { body, .. } => is_fn_made(body),
        _ => false,
    }
}

fn read(var: &Var, gives: bool) -> Code {
    let kind = match (var.kind, gives) {
        (Kind::Place, true) => Kind::Value,
        (Kind::BorrowMut, true) => Kind::BorrowMutGiven,
        (kind, _) => kind,
    };
    Code {
        kind,
        ..var.to_code()
    }
}

fn as_value(code: &Code, wanted: &Type) -> String {
    let wanted = shape::normal(wanted);
    // An `Option<T>` where an `Option` of a borrow of it is asked for.
    if let (Type::Option(have), Type::Option(asked)) = (&code.value_type, &wanted)
        && !shape::is_alike(have, asked)
    {
        match asked.as_ref() {
            Type::Ref {
                mutable: false,
                inner,
                ..
            } if shape::is_alike(inner, have) => {
                let method = if **inner == Type::Str {
                    "as_deref"
                } else {
                    "as_ref"
                };
                return format!("{}.{method}()", code.to_place());
            }
            Type::Ref {
                mutable: true,
                inner,
                ..
            } if shape::is_alike(inner, have) => {
                return format!("{}.as_mut()", code.to_place());
            }
            _ => {}
        }
    }
    // An `Option` of a borrow of a `Copy` value, as `(get v i)` gives,
    // where an `Option` of the value is asked for: copied out.
    if let (Type::Option(have), Type::Option(asked)) = (&code.value_type, &wanted)
        && let Type::Ref {
            mutable: false,
            inner,
            ..
        } = have.as_ref()
        && shape::is_plain_copy(asked)
        && shape::is_alike(inner, asked)
    {
        return format!("{}.copied()", code.text);
    }
    // A closure, or a fn that was lent, where a fn of its own is asked
    // for: boxed here.
    if let Type::Function(function) = &wanted {
        let is_lent = matches!(code.kind, Kind::Borrow | Kind::BorrowMut);
        if code.is_closure || is_lent {
            let cast = printer::function_text(function, Unnamed::Erased);
            return format!("(Box::new({}) as {cast})", code.text);
        }
    }
    match code.kind {
        Kind::Value | Kind::Place => code.text.clone(),
        // Read through the borrow: a copy for a `Copy` type, and for any
        // other a move, which rustc refuses.
        Kind::Borrow | Kind::BorrowMut | Kind::BorrowMutGiven => format!("(*{})", code.text),
    }
}

/// What a `&T` to a place of the declared type `declared` gives: the
/// borrow the place holds, when it holds one, or the place lent.
pub fn held_behind_borrow(borrow: String, declared: &Type) -> Code {
    match shape::normal(declared) {
        Type::Ref {
            mutable: false,
            inner,
            ..
        } => Code {
            text: format!("(*{borrow})"),
            kind: Kind::Borrow,
            value_type: *inner,
            is_closure: false,
        },
        other if shape::is_plain_copy(&other) => Code::value(format!("(*{borrow})"), &other),
        other => Code {
            text: borrow,
            kind: Kind::Borrow,
            value_type: other,
            is_closure: false,
        },
    }
}

/// What a `&mut T` to a place of the declared type `declared` gives.
pub fn held_behind_borrow_mut(borrow: String, declared: &Type) -> Code {
    match shape::normal(declared) {
        Type::Ref {
            mutable: true,
            inner,
            ..
        } => Code {
            text: format!("(*{borrow})"),
            kind: Kind::BorrowMut,
            value_type: *inner,
            is_closure: false,
        },
        Type::Ref {
            mutable: false,
            inner,
            ..
        } => Code {
            text: format!("(*{borrow})"),
            kind: Kind::Borrow,
            value_type: *inner,
            is_closure: false,
        },
        other => Code {
            text: borrow,
            kind: Kind::BorrowMutGiven,
            value_type: other,
            is_closure: false,
        },
    }
}
