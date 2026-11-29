//! Macros: `(defmacro NAME "doc" [PARAMS] TEMPLATE)`. Expanding runs before
//! lowering and is hygienic, as Rust's macros are: a name a template writes
//! and binds is the expansion's own; any other means what it does at the call.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::errors::ambiguous::Ambiguous;
use crate::errors::codes::Code;
use crate::errors::diagnostic::Diagnostic;
use crate::errors::span::Span;
use crate::trees::form::{Form, FormKind};

/// How many expansions may sit inside one another.
const MAX_DEPTH: usize = 256;

/// How many forms one top-level form's expansions may make in all: a macro
/// that doubles its argument stays under `MAX_DEPTH` but grows without end.
const MAX_MADE: usize = 100_000;

const REST: &str = "&";

#[derive(Debug, Clone)]
struct Params {
    items: Vec<Param>,
    rest: Option<String>,
}

#[derive(Debug, Clone)]
enum Param {
    Name(String),
    /// `[name value & more]`: matches a `[ ]` form.
    List(Params),
    /// `(f & args)`: matches a `( )` form, such as a call.
    Call(Params),
}

enum Bound {
    One(Form),
    Many(Vec<Form>),
}

#[derive(Debug, Clone)]
struct Case {
    params: Params,
    template: Form,
}

#[derive(Debug, Clone)]
pub struct Macro {
    pub doc: Option<String>,
    cases: Vec<Case>,
}

/// Where an expanded form originated.
#[derive(Debug, Clone, Copy)]
pub struct Expansion {
    pub expanded: Span,
    pub template: Span,
}

/// Every macro a session has, by key: the defining module's path and the
/// name, `aba/flow/when`, or the bare name for one defined outside a module.
#[derive(Debug, Default)]
pub struct Macros {
    table: HashMap<String, Macro>,
}

/// Turns a name, where it is written, into a macro's key: `None` when it
/// names no macro, `Ambiguous` when more than one `use`d module has one.
pub type Resolve<'a> = &'a dyn Fn(&str) -> Result<Option<String>, Ambiguous>;

/// What a name pinned to one macro starts with, before that macro's key.
/// The reader never puts it in a name, so nothing written can look pinned.
const PINNED: char = '#';

/// What joins a name a template wrote to the expansion that wrote it: `t#3`.
/// The reader never puts it in a name; a marked name never starts with it.
const MARK: char = '#';

fn marked(text: &str, mark: usize) -> String {
    match text.split_once(':') {
        Some((name, ty)) => format!("{name}{MARK}{mark}:{ty}"),
        None => format!("{text}{MARK}{mark}"),
    }
}

/// `text` with every mark taken off, as it was written: `t#3` is `t`. A `#`
/// after a space or an opening bracket, as a pinned name's is, stays.
pub fn as_written(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(MARK) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut before: Option<char> = None;
    while let Some(c) = chars.next() {
        let after_name = before.is_some_and(|b| !b.is_whitespace() && !"([{`'\"".contains(b));
        if c == MARK && after_name && chars.peek().is_some_and(char::is_ascii_digit) {
            while chars.next_if(char::is_ascii_digit).is_some() {}
            continue;
        }
        out.push(c);
        before = Some(c);
    }
    out.into()
}

fn bound_name(text: &str) -> &str {
    text.split_once(':').map_or(text, |(name, _)| name)
}

fn shown(name: &str) -> &str {
    name.trim_start_matches(PINNED)
        .rsplit('/')
        .next()
        .unwrap_or(name)
}

/// Pins each macro call in `form` to the macro its head names where the
/// template is defined. What a call fills in is the caller's, so left alone.
fn pin(form: &mut Form, resolve: Resolve) {
    match &mut form.kind {
        FormKind::List(items) => {
            if let Some(Form {
                kind: FormKind::Symbol(name),
                ..
            }) = items.first_mut()
                && let Ok(Some(key)) = resolve(name)
            {
                *name = format!("{PINNED}{key}");
            }
            for item in items.iter_mut().skip(1) {
                pin(item, resolve);
            }
        }
        FormKind::Vector(items)
        | FormKind::GrowableVector(items)
        | FormKind::Table(items)
        | FormKind::Dictionary(items) => {
            for item in items {
                pin(item, resolve);
            }
        }
        FormKind::Quote(inner) | FormKind::Annotated(_, inner) => pin(inner, resolve),
        _ => {}
    }
}

impl Macro {
    /// Pins the macro calls in each template to the macros they name where
    /// this one is defined, so they mean the same wherever it is used.
    pub fn pin(&mut self, resolve: Resolve) {
        for case in &mut self.cases {
            pin(&mut case.template, resolve);
        }
    }
}

fn bad(span: Span, headline: impl Into<String>, help: &str) -> Diagnostic {
    Diagnostic::error(Code::BadForm, headline)
        .at(span)
        .help(help.to_string())
}

fn symbol(form: &Form) -> Option<&str> {
    match &form.kind {
        FormKind::Symbol(name) => Some(name),
        _ => None,
    }
}

/// `(defmacro ...)`, the form that defines a macro.
pub fn is_definition(form: &Form) -> bool {
    matches!(&form.kind, FormKind::List(items) if items.first().and_then(symbol) == Some("defmacro"))
}

const PARAMS_HELP: &str =
    "parameters look like [x & rest], with [a b] to match a [ ] form and (f & args) a ( ) one";

fn params(form: &Form) -> Result<Params, Diagnostic> {
    let FormKind::Vector(items) = &form.kind else {
        return Err(bad(form.span, "macro parameters go in `[ ]`", PARAMS_HELP));
    };
    param_list(items)
}

fn param_list(items: &[Form]) -> Result<Params, Diagnostic> {
    let help = PARAMS_HELP;
    let mut list = Params {
        items: Vec::new(),
        rest: None,
    };
    let mut forms = items.iter();
    while let Some(item) = forms.next() {
        match (symbol(item), &item.kind) {
            (Some(REST), _) => {
                let name = forms.next().and_then(symbol);
                match (name, forms.next()) {
                    (Some(name), None) => list.rest = Some(name.to_string()),
                    _ => return Err(bad(item.span, "`&` takes one name, last", help)),
                }
            }
            (Some(name), _) => list.items.push(Param::Name(name.to_string())),
            (None, FormKind::Vector(inner)) => list.items.push(Param::List(param_list(inner)?)),
            (None, FormKind::List(inner)) => list.items.push(Param::Call(param_list(inner)?)),
            _ => return Err(bad(item.span, "not a macro parameter", help)),
        }
    }
    Ok(list)
}

fn bind(params: &Params, forms: &[Form], bound: &mut HashMap<String, Bound>) -> bool {
    let fits = match params.rest {
        Some(_) => forms.len() >= params.items.len(),
        None => forms.len() == params.items.len(),
    };
    if !fits {
        return false;
    }
    for (param, form) in params.items.iter().zip(forms) {
        match param {
            Param::Name(name) => {
                bound.insert(name.clone(), Bound::One(form.clone()));
            }
            Param::List(inner) => match &form.kind {
                FormKind::Vector(items) if bind(inner, items, bound) => {}
                _ => return false,
            },
            Param::Call(inner) => match &form.kind {
                FormKind::List(items) if bind(inner, items, bound) => {}
                _ => return false,
            },
        }
    }
    if let Some(rest) = &params.rest {
        bound.insert(
            rest.clone(),
            Bound::Many(forms[params.items.len()..].to_vec()),
        );
    }
    true
}

/// Takes `forms` from what an expansion may still make, or errors when none
/// are left: one expansion must not fill memory before it is counted.
fn spend(left: &Cell<usize>, forms: usize, at: Span) -> Result<(), Diagnostic> {
    match left.get().checked_sub(forms) {
        Some(rest) => {
            left.set(rest);
            Ok(())
        }
        None => Err(
            Diagnostic::error(Code::TooDeep, "a macro grows without end")
                .at(at)
                .label(format!("its expansions made more than {MAX_MADE} forms"))
                .help("make each case give back something smaller than it took"),
        ),
    }
}

fn fill(
    template: &Form,
    bound: &HashMap<String, Bound>,
    at: Span,
    mark: usize,
    left: &Cell<usize>,
) -> Result<Vec<Form>, Diagnostic> {
    let hole = |inner: &Form| -> Result<&Bound, Diagnostic> {
        symbol(inner)
            .and_then(|name| bound.get(name))
            .ok_or_else(|| bad(inner.span, "a hole names a parameter", ",x fills in x"))
    };
    let made = |kind: FormKind| Form { kind, span: at };
    Ok(match &template.kind {
        FormKind::Unquote(inner) => match hole(inner)? {
            Bound::One(form) => {
                spend(left, form.size(), at)?;
                vec![form.clone()]
            }
            Bound::Many(_) => {
                return Err(bad(
                    inner.span,
                    "a rest parameter is spliced",
                    "write ,@rest",
                ));
            }
        },
        FormKind::Splice(inner) => match hole(inner)? {
            Bound::Many(forms) => {
                spend(left, forms.iter().map(Form::size).sum(), at)?;
                forms.clone()
            }
            Bound::One(_) => {
                return Err(bad(
                    inner.span,
                    "only a rest parameter is spliced",
                    "write ,x",
                ));
            }
        },
        FormKind::List(items) => {
            spend(left, 1, at)?;
            vec![made(FormKind::List(fill_all(
                items, bound, at, mark, left,
            )?))]
        }
        FormKind::Vector(items) => {
            spend(left, 1, at)?;
            vec![made(FormKind::Vector(fill_all(
                items, bound, at, mark, left,
            )?))]
        }
        FormKind::Dictionary(items) => {
            spend(left, 1, at)?;
            vec![made(FormKind::Dictionary(fill_all(
                items, bound, at, mark, left,
            )?))]
        }
        FormKind::Table(items) => {
            spend(left, 1, at)?;
            vec![made(FormKind::Table(fill_all(
                items, bound, at, mark, left,
            )?))]
        }
        FormKind::GrowableVector(items) => {
            spend(left, 1, at)?;
            vec![made(FormKind::GrowableVector(fill_all(
                items, bound, at, mark, left,
            )?))]
        }
        // a pinned name already names one macro, wherever it is used
        FormKind::Symbol(name) if !name.starts_with(PINNED) => {
            vec![made(FormKind::Symbol(marked(name, mark)))]
        }
        FormKind::Quote(_) => {
            return Err(bad(
                template.span,
                "a quote inside a template",
                "write the form itself",
            ));
        }
        other => vec![made(other.clone())],
    })
}

fn fill_all(
    items: &[Form],
    bound: &HashMap<String, Bound>,
    at: Span,
    mark: usize,
    left: &Cell<usize>,
) -> Result<Vec<Form>, Diagnostic> {
    let mut filled = Vec::with_capacity(items.len());
    for item in items {
        filled.extend(fill(item, bound, at, mark, left)?);
    }
    Ok(filled)
}

impl Macros {
    pub fn get(&self, key: &str) -> Option<&Macro> {
        self.table.get(key)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.table.contains_key(key)
    }

    fn lookup(&self, head: &str, resolve: Resolve) -> Result<Option<(String, &Macro)>, Ambiguous> {
        let key = match head.strip_prefix(PINNED) {
            Some(key) => key.to_string(),
            None => match resolve(&as_written(head))? {
                Some(key) => key,
                None => return Ok(None),
            },
        };
        Ok(self.table.get(&key).map(|found| (key, found)))
    }

    /// Reads a `defmacro` form, and gives the macro's name with it.
    pub fn read(form: &Form) -> Result<(String, Macro), Diagnostic> {
        let (name, template, _) = Self::read_definition(form, false)?;
        Ok((name, template))
    }

    pub fn read_annotation(form: &Form) -> Result<(String, Macro, &[Form]), Diagnostic> {
        Self::read_definition(form, true)
    }

    fn read_definition(
        form: &Form,
        annotation: bool,
    ) -> Result<(String, Macro, &[Form]), Diagnostic> {
        let (kind, help) = if annotation {
            (
                "defannotation",
                "(defannotation name :on [function-contract] [] `[test])",
            )
        } else {
            ("defmacro", "(defmacro name \"doc\" [x & rest] `(...))")
        };
        let FormKind::List(items) = &form.kind else {
            unreachable!("is_definition checked the form");
        };
        let Some(name) = items.get(1).and_then(symbol) else {
            return Err(bad(form.span, format!("`{kind}` needs a name"), help));
        };
        let starts_lower = name.chars().next().is_some_and(|c| !c.is_uppercase());
        if !starts_lower || name.contains('/') {
            let noun = if annotation { "annotation" } else { "macro" };
            return Err(bad(
                form.span,
                format!("`{name}` cannot name this {noun}"),
                &format!("use kebab-case to name the {noun}, without /"),
            ));
        }
        let mut rest = &items[2..];
        let mut doc = None;
        if let Some(FormKind::Str(text)) = rest.first().map(|f| &f.kind) {
            doc = Some(text.clone());
            rest = &rest[1..];
        }
        let targets = if annotation {
            match rest {
                [
                    Form {
                        kind: FormKind::Keyword(on),
                        ..
                    },
                    Form {
                        kind: FormKind::Vector(targets),
                        ..
                    },
                    args @ ..,
                ] if on == "on" && !targets.is_empty() => {
                    rest = args;
                    targets.as_slice()
                }
                _ => {
                    return Err(bad(
                        form.span,
                        "declare the annotation's allowed targets with :on",
                        help,
                    ));
                }
            }
        } else {
            &[]
        };
        let cases = match rest {
            [params_form, template] if matches!(params_form.kind, FormKind::Vector(_)) => {
                vec![Case {
                    params: params(params_form)?,
                    template: template.clone(),
                }]
            }
            cases if !cases.is_empty() => cases
                .iter()
                .map(|case| match &case.kind {
                    FormKind::List(parts) if parts.len() == 2 => Ok(Case {
                        params: params(&parts[0])?,
                        template: parts[1].clone(),
                    }),
                    _ => Err(bad(case.span, "a case is ([params] template)", help)),
                })
                .collect::<Result<_, _>>()?,
            _ => {
                return Err(bad(
                    form.span,
                    format!("`{kind}` needs parameters and a template"),
                    help,
                ));
            }
        };
        Ok((name.to_string(), Macro { doc, cases }, targets))
    }

    pub fn annotation_entries(
        name: &str,
        template: &Macro,
        args: &[Form],
        at: Span,
        sites: &mut Vec<Expansion>,
    ) -> Result<Vec<Form>, Diagnostic> {
        let traced = RefCell::new(Vec::new());
        let mark = sites.len() + 1;
        let result = Self::apply(
            name,
            template,
            args,
            at,
            mark,
            &Cell::new(MAX_MADE),
            &traced,
        );
        let traced = traced.into_inner();
        let use_span = traced.first().map_or(at, |site| site.expanded);
        sites.extend(traced);
        let expanded = settled(result?, &HashSet::new());
        match expanded.kind {
            FormKind::Vector(mut entries) => {
                for entry in &mut entries {
                    entry.span = use_span;
                }
                Ok(entries)
            }
            _ => Err(bad(
                expanded.span,
                "an annotation template must produce a vector of built-in entries",
                "write a template such as `[test]",
            )),
        }
    }

    pub fn define(&mut self, key: String, found: Macro) {
        self.table.insert(key, found);
    }

    pub fn forget_module(&mut self, module: &str) {
        self.table
            .retain(|key, _| key.rsplit_once('/').map(|(owner, _)| owner) != Some(module));
    }

    /// The form with every macro call in it expanded. `resolve` finds the
    /// macro a call's head names, from where the form is written.
    pub fn expand(&self, form: &Form, resolve: Resolve) -> Result<Form, Diagnostic> {
        self.expand_with_sites(form, resolve, &mut Vec::new())
    }

    pub fn expand_with_sites(
        &self,
        form: &Form,
        resolve: Resolve,
        sites: &mut Vec<Expansion>,
    ) -> Result<Form, Diagnostic> {
        let counts = Counts::default();
        let expanded = self.expand_at(form, 0, 0, &counts, resolve);
        sites.extend(counts.sites.into_inner());
        let expanded = expanded?;
        if counts.marks.get() == 0 {
            return Ok(expanded);
        }
        let mut own = HashSet::new();
        binders(&expanded, true, &mut own);
        Ok(settled(expanded, &own))
    }

    /// `expand`, for a form inside `nesting` others, made by `depth`
    /// expansions one inside the next.
    fn expand_at(
        &self,
        form: &Form,
        nesting: usize,
        depth: usize,
        counts: &Counts,
        resolve: Resolve,
    ) -> Result<Form, Diagnostic> {
        let rebuilt = |kind: FormKind| Form {
            kind,
            span: form.span,
        };
        let all = |items: &[Form]| -> Result<Vec<Form>, Diagnostic> {
            items
                .iter()
                .map(|item| self.expand_at(item, nesting + 1, depth, counts, resolve))
                .collect()
        };
        Ok(match &form.kind {
            FormKind::List(items) => {
                let head = items.first().and_then(symbol);
                let head_span = items.first().map_or(form.span, |first| first.span);
                if head.is_some_and(|head| as_written(head) == "defannotation") {
                    return Ok(form.clone());
                }
                if head.is_some_and(|head| as_written(head) == "defmacro") {
                    return Err(bad(
                        form.span,
                        "`defmacro` goes at the top level",
                        "move it out of the form it is in",
                    ));
                }
                let found = match head {
                    Some(head) => self
                        .lookup(head, resolve)
                        .map_err(|ambiguous| ambiguous.at(head_span))?,
                    None => None,
                };
                match found {
                    Some((key, found)) => {
                        let name = shown(&key);
                        if depth >= MAX_DEPTH {
                            return Err(bad(
                                form.span,
                                format!("`{name}` never stops expanding"),
                                "make each case reach one that does not call the macro again",
                            ));
                        }
                        let mark = counts.marks.get() + 1;
                        counts.marks.set(mark);
                        let left = Cell::new(MAX_MADE.saturating_sub(counts.made.get()));
                        let expanded = Self::apply(
                            name,
                            found,
                            &items[1..],
                            form.span,
                            mark,
                            &left,
                            &counts.sites,
                        )?;
                        let made = &counts.made;
                        made.set(made.get().saturating_add(expanded.size()));
                        let expanded_depth = expanded.depth();
                        if made.get() > MAX_MADE || expanded_depth > crate::reader::max_nesting() {
                            return Err(Diagnostic::error(
                                Code::TooDeep,
                                format!("`{name}` grows without end"),
                            )
                            .at(form.span)
                            .label(format!("its expansions made more than {MAX_MADE} forms"))
                            .help("make each case give back something smaller than it took"));
                        }
                        // the forms around the call count too, or expansions inside expansions
                        // pass the limit a little at a time
                        if nesting + expanded_depth > crate::reader::max_nesting() {
                            return Err(crate::reader::too_deep(form.span));
                        }
                        self.expand_at(&expanded, nesting, depth + 1, counts, resolve)?
                    }
                    None => rebuilt(FormKind::List(all(items)?)),
                }
            }
            FormKind::Vector(items) => rebuilt(FormKind::Vector(all(items)?)),
            FormKind::GrowableVector(items) => rebuilt(FormKind::GrowableVector(all(items)?)),
            FormKind::Table(items) => rebuilt(FormKind::Table(all(items)?)),
            FormKind::Dictionary(items) => rebuilt(FormKind::Dictionary(all(items)?)),
            FormKind::Annotated(names, inner) => rebuilt(FormKind::Annotated(
                names.clone(),
                Box::new(self.expand_at(inner, nesting + 1, depth, counts, resolve)?),
            )),
            _ => form.clone(),
        })
    }

    fn apply(
        name: &str,
        found: &Macro,
        args: &[Form],
        at: Span,
        mark: usize,
        left: &Cell<usize>,
        sites: &RefCell<Vec<Expansion>>,
    ) -> Result<Form, Diagnostic> {
        for case in &found.cases {
            let mut bound = HashMap::new();
            if !bind(&case.params, args, &mut bound) {
                continue;
            }
            let template = &case.template;
            let at = Span {
                expansion: std::num::NonZeroU32::new(mark as u32),
                ..at
            };
            sites.borrow_mut().push(Expansion {
                expanded: at,
                template: template.span,
            });
            return match &template.kind {
                FormKind::Quote(inner) => match fill(inner, &bound, at, mark, left)
                    .map_err(|diagnostic| diagnostic.at(at))?
                    .as_slice()
                {
                    [one] => Ok(one.clone()),
                    _ => Err(bad(
                        at,
                        format!("`{name}` made no single form"),
                        "a template is one form",
                    )),
                },
                FormKind::Symbol(param) if bound.contains_key(param) => match &bound[param] {
                    Bound::One(form) => Ok(form.clone()),
                    Bound::Many(_) => Err(bad(
                        at,
                        "a rest parameter is not one form",
                        "splice it in a template: `(do ,@rest)",
                    )),
                },
                other => Ok(Form {
                    kind: other.clone(),
                    span: at,
                }),
            };
        }
        Err(bad(
            at,
            format!("no case of `{name}` fits"),
            &format!("(doc {name}) says how to call it"),
        ))
    }
}

#[derive(Default)]
struct Counts {
    sites: RefCell<Vec<Expansion>>,
    made: Cell<usize>,
    /// Expansions, each the mark of the names it wrote.
    marks: Cell<usize>,
}

/// Adds to `own` each marked name `form` binds. A top-level `def` or `var`, or
/// one directly in an `impl`, is an item and stays visible, as in a Rust macro.
fn binders(form: &Form, item: bool, own: &mut HashSet<String>) {
    let mut add = |name: &Form| {
        if let Some(text) = symbol(name) {
            let name = bound_name(text);
            if as_written(name) != name && as_written(name) != "_" {
                own.insert(name.to_string());
            }
        }
    };
    let items = match &form.kind {
        FormKind::Annotated(_, inner) => return binders(inner, item, own),
        FormKind::Quote(inner) => return binders(inner, false, own),
        FormKind::Vector(items)
        | FormKind::GrowableVector(items)
        | FormKind::Table(items)
        | FormKind::Dictionary(items) => {
            for inner in items {
                binders(inner, false, own);
            }
            return;
        }
        FormKind::List(items) => items,
        _ => return,
    };
    let head = items.first().and_then(symbol).map(as_written);
    let args = items.get(1..).unwrap_or_default();
    match head.as_deref() {
        Some("def" | "var") if !item => {
            if let Some(name) = args.first() {
                add(name);
            }
        }
        Some("fn") => {
            for name in vector(args.first()) {
                add(name);
            }
        }
        Some("select") => {
            for case in args.iter().step_by(2) {
                if let Some(name) = vector(Some(case)).first() {
                    add(name);
                }
            }
        }
        Some("match") => {
            for pattern in args.iter().skip(1).step_by(2) {
                if let FormKind::List(parts) = &pattern.kind {
                    for name in parts.iter().skip(1) {
                        add(name);
                    }
                }
            }
        }
        _ => {}
    }
    let inside_impl = head.as_deref() == Some("impl");
    for inner in items {
        binders(inner, inside_impl, own);
    }
}

fn vector(form: Option<&Form>) -> &[Form] {
    match form.map(|f| &f.kind) {
        Some(FormKind::Vector(parts)) => parts,
        _ => &[],
    }
}

fn settled(form: Form, own: &HashSet<String>) -> Form {
    let all = |items: Vec<Form>| items.into_iter().map(|f| settled(f, own)).collect();
    let kind = match form.kind {
        FormKind::Symbol(text) if own.contains(bound_name(&text)) => FormKind::Symbol(text),
        FormKind::Symbol(text) => FormKind::Symbol(as_written(&text).into_owned()),
        FormKind::List(items) => FormKind::List(all(items)),
        FormKind::Vector(items) => FormKind::Vector(all(items)),
        FormKind::GrowableVector(items) => FormKind::GrowableVector(all(items)),
        FormKind::Dictionary(items) => FormKind::Dictionary(all(items)),
        FormKind::Table(items) => FormKind::Table(all(items)),
        FormKind::Annotated(names, inner) => {
            FormKind::Annotated(names, Box::new(settled(*inner, own)))
        }
        FormKind::Quote(inner) => FormKind::Quote(Box::new(settled(*inner, own))),
        other => other,
    };
    Form {
        kind,
        span: form.span,
    }
}
