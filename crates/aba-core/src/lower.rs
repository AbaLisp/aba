//! Lowering: forms to the core expressions the checker uses. Macros have
//! already been expanded, so only core forms and `for` and `each` are left.

use std::collections::HashSet;
use std::rc::Rc;

use crate::errors::codes::Code;
use crate::errors::diagnostic::Diagnostic;
use crate::errors::span::Span;
use crate::trees::ast::{
    Arm, Binder, ContractExpr, ContractKind, EnumCase, Expr, ExprKind, ExternExpr, FnExpr,
    ImplExpr, ImplFn, ImportExpr, ParamDecl, ParamText, Pattern, SelectCase, SelectOp, Storage,
    TraitExpr, VariantCase,
};
use crate::trees::form::{Form, FormKind};
use crate::types::{CCallbackContext, Mode, TypeText};

const NOT_YET: [&str; 1] = ["quote"];

/// A session command: a form that acts on a live session, so it means
/// nothing in a compiled program.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Doc(String, Span),
    /// `(explain CODE)`: the code as written, and where the form is.
    Explain(String, Span),
}

const COMMANDS: [&str; 2] = ["doc", "explain"];

/// Reads a top-level form as a session command, when it is one. One with
/// the wrong shape is an error that says how to write it.
pub fn command(form: &Form) -> Result<Option<Command>, Diagnostic> {
    let FormKind::List(items) = &form.kind else {
        return Ok(None);
    };
    let Some((head, args)) = items.split_first() else {
        return Ok(None);
    };
    let name = match &head.kind {
        FormKind::Symbol(name) if COMMANDS.contains(&name.as_str()) => name.as_str(),
        _ => return Ok(None),
    };
    if name == "explain" {
        return match args {
            [
                Form {
                    kind: FormKind::Symbol(code),
                    ..
                },
            ] => Ok(Some(Command::Explain(code.clone(), form.span))),
            _ => Err(bad_form(
                form.span,
                "`explain` takes one error code",
                "(explain E0001)",
            )),
        };
    }
    let [target] = args else {
        return Err(bad_form(
            form.span,
            format!("`{name}` takes one name"),
            format!("({name} double)"),
        ));
    };
    let target = binder(target)?;
    Ok(Some(Command::Doc(target.name, target.span)))
}

/// The error for a form that is written inside another but belongs at the
/// top level.
pub fn top_level_only(span: Span) -> Diagnostic {
    Diagnostic::error(Code::BadForm, "this form goes only at the top level")
        .at(span)
        .label("inside another form")
        .help("write it on its own, outside any other form")
}

fn bad_form(span: Span, headline: impl Into<String>, help: impl Into<String>) -> Diagnostic {
    Diagnostic::error(Code::BadForm, headline)
        .at(span)
        .help(help)
}

fn not_yet(span: Span, what: &str) -> Diagnostic {
    Diagnostic::error(Code::NotInV0, format!("{what} is not built yet"))
        .at(span)
        .label("part of the design, coming later")
        .help("(explain E0005) lists what is built")
}

fn expr(kind: ExprKind, span: Span) -> Expr {
    Expr { kind, span }
}

fn lower_all(forms: &[Form]) -> Result<Vec<Expr>, Diagnostic> {
    forms.iter().map(lower).collect()
}

/// Turns one form into an expression, or says what is wrong with its shape.
pub fn lower(form: &Form) -> Result<Expr, Diagnostic> {
    let span = form.span;
    Ok(match &form.kind {
        FormKind::Int(n) => expr(ExprKind::Int(*n), span),
        FormKind::UInt(n) => expr(ExprKind::UInt(*n), span),
        FormKind::Float(x) => expr(ExprKind::Float(*x), span),
        FormKind::Bool(b) => expr(ExprKind::Bool(*b), span),
        FormKind::Char(c) => expr(ExprKind::Char(*c), span),
        FormKind::Str(text) => expr(ExprKind::Str(text.clone()), span),
        FormKind::Vector(items) => expr(ExprKind::Vector(lower_all(items)?), span),
        FormKind::GrowableVector(items) => expr(ExprKind::GrowableVector(lower_all(items)?), span),
        FormKind::Keyword(name) => expr(ExprKind::Keyword(name.clone()), span),
        FormKind::Table(items) => expr(ExprKind::StructLiteral(lower_all(items)?), span),
        FormKind::Dictionary(items) => expr(ExprKind::Dictionary(lower_all(items)?), span),
        FormKind::Quote(_) | FormKind::Unquote(_) | FormKind::Splice(_) => {
            return Err(bad_form(
                span,
                "quoting is only for macro templates",
                "(defmacro twice [x] `(do ,x ,x))",
            ));
        }
        FormKind::Annotated(names, inner) => lower_annotated(names, inner)?,
        FormKind::Symbol(name) if name == "nil" => expr(ExprKind::Nil, span),
        FormKind::Symbol(name) if name.contains(':') => {
            return Err(bad_form(
                span,
                format!("a type cannot go on `{name}` here"),
                "types go where a name is bound: (def n:i64 1)",
            ));
        }
        FormKind::Symbol(name) => expr(ExprKind::Name(name.clone()), span),
        FormKind::List(items) => lower_list(items, span)?,
    })
}

/// The name introducing an annotation, with or without arguments.
pub fn annotation_name(form: &Form) -> Option<&str> {
    match &form.kind {
        FormKind::Symbol(name) => Some(name),
        FormKind::List(items) => match items.first().map(|item| &item.kind) {
            Some(FormKind::Symbol(name)) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

pub fn builtin_annotation(name: &str) -> bool {
    matches!(
        name,
        "public" | "export" | "extern" | "derive" | "static" | "lazy" | "unsafe" | "test"
    ) || derived_name(name).is_some()
}

fn lower_annotated(names: &[Form], inner: &Form) -> Result<Expr, Diagnostic> {
    apply_annotations(lower(inner)?, names)
}

/// Applies a built-in annotation group to an already lowered declaration.
pub fn apply_annotations(mut lowered: Expr, names: &[Form]) -> Result<Expr, Diagnostic> {
    let mut seen = HashSet::new();
    for entry in names {
        let name = annotation_name(entry).unwrap_or("");
        if !builtin_annotation(name) {
            return Err(bad_form(
                entry.span,
                format!("unknown annotation `{name}`"),
                "use a built-in annotation or define it with defannotation",
            ));
        }
        if !seen.insert(name) {
            return Err(bad_form(
                entry.span,
                format!("duplicate {name} annotation"),
                "write each built-in annotation once per declaration",
            ));
        }
        match (&entry.kind, name) {
            (FormKind::List(items), "derive") => derive(items, &mut lowered, entry.span)?,
            (FormKind::List(items), "extern") => {
                let ExprKind::Contract(contract) = &mut lowered.kind else {
                    return Err(bad_form(
                        entry.span,
                        "`@(extern ...)` goes on a contract",
                        "mark the foreign contract",
                    ));
                };
                let link = extern_expr(items, entry.span).map_err(|error| {
                    let at = error
                        .span
                        .unwrap_or(entry.span)
                        .with_annotation(Some(entry.span));
                    error.at(at)
                })?;
                if link.abi == "C" {
                    match contract.kind {
                        ContractKind::Struct(_) => {}
                        ContractKind::CHeaderType | ContractKind::CHeaderFunction
                            if link.named_dependency => {}
                        _ => {
                            return Err(bad_form(
                                entry.span,
                                "a C import needs a named dependency and a header contract",
                                "use @(extern \"C\" dependency \"symbol\") on a (c-function) or (c-type) contract",
                            ));
                        }
                    }
                }
                contract.link = Some(Box::new(link));
            }
            (FormKind::List(items), "export") => {
                let help = "write @(export [c]) on an Aba function's contract";
                let [
                    _,
                    Form {
                        kind: FormKind::Vector(destinations),
                        ..
                    },
                ] = items.as_slice()
                else {
                    return Err(bad_form(
                        entry.span,
                        "write a list of foreign export destinations",
                        help,
                    ));
                };
                if destinations.is_empty() {
                    return Err(bad_form(
                        entry.span,
                        "a foreign export needs at least one destination",
                        help,
                    ));
                }
                let mut c = false;
                for destination in destinations {
                    match &destination.kind {
                        FormKind::Symbol(name) if name == "c" && !c => c = true,
                        FormKind::Symbol(name) if name == "c" => {
                            return Err(bad_form(
                                destination.span.with_annotation(Some(entry.span)),
                                "duplicate export destination `c`",
                                help,
                            ));
                        }
                        FormKind::Symbol(name) => {
                            return Err(bad_form(
                                destination.span.with_annotation(Some(entry.span)),
                                format!("unknown export destination `{name}`"),
                                help,
                            ));
                        }
                        _ => {
                            return Err(bad_form(
                                destination.span.with_annotation(Some(entry.span)),
                                "an export destination is a name",
                                help,
                            ));
                        }
                    }
                }
                let ExprKind::Contract(contract) = &mut lowered.kind else {
                    return Err(bad_form(entry.span, "a C export goes on a contract", help));
                };
                contract.c_export = Some(entry.span);
            }
            (FormKind::Symbol(_), "public") => match &mut lowered.kind {
                ExprKind::Contract(contract) => contract.public = Some(entry.span),
                ExprKind::Trait(trait_expr) => trait_expr.public = Some(entry.span),
                _ => {
                    return Err(bad_form(
                        entry.span,
                        "`@public` goes on a contract, trait or custom annotation definition",
                        "mark the declaration as public",
                    ));
                }
            },
            (FormKind::Symbol(_), "export") => {
                return Err(bad_form(
                    entry.span,
                    "`@export` is written `@public` for Aba module visibility",
                    "use @(export [c]) for a foreign export",
                ));
            }
            (FormKind::Symbol(_), "static" | "lazy") => {
                let ExprKind::Def { storage, .. } = &mut lowered.kind else {
                    return Err(bad_form(
                        entry.span,
                        format!("`@{name}` goes on a def"),
                        "@[static lazy] (def config (load-config))",
                    ));
                };
                match name {
                    "static" => storage.static_at = Some(entry.span),
                    _ => storage.lazy_at = Some(entry.span),
                }
            }
            (FormKind::Symbol(_), "unsafe") => match &mut lowered.kind {
                ExprKind::Contract(contract)
                    if matches!(
                        contract.kind,
                        ContractKind::Function(..) | ContractKind::CHeaderFunction
                    ) =>
                {
                    contract.unsafe_call = true
                }
                _ => {
                    return Err(bad_form(
                        entry.span,
                        "`@unsafe` goes on a function contract",
                        "mark the raw contract",
                    ));
                }
            },
            (FormKind::Symbol(_), "test") => match &mut lowered.kind {
                ExprKind::Contract(contract)
                    if matches!(contract.kind, ContractKind::Function(..)) =>
                {
                    contract.test = Some(entry.span);
                }
                _ => {
                    return Err(bad_form(
                        entry.span,
                        "`@test` goes on a function's contract",
                        "@test (contract adds-up [] nil)",
                    ));
                }
            },
            (FormKind::Symbol(_), old) if derived_name(old).is_some() => {
                let written = derived_name(old).unwrap();
                return Err(bad_form(
                    entry.span,
                    format!("`@{old}` is written `@(derive {written})`"),
                    "mark a struct or variant contract",
                ));
            }
            _ => {
                return Err(bad_form(
                    entry.span,
                    format!("invalid form of the `{name}` annotation"),
                    "use @name for a flag or @(name args...) for a parameterized annotation",
                ));
            }
        }
    }
    if let ExprKind::Def { storage, .. } = &lowered.kind
        && let Some(lazy_at) = storage.lazy_at
        && storage.static_at.is_none()
    {
        return Err(bad_form(
            lazy_at,
            "`@lazy` goes with `@static`",
            "write both: @[static lazy]",
        ));
    }
    Ok(lowered)
}

/// The traits a struct or variant may derive, as Rust's `#[derive]`
/// names them: Aba's name for each, and the old annotation it replaces.
const DERIVED: [(&str, &str); 4] = [
    ("Copy", "copy"),
    ("Equal", "equal"),
    ("Hash", "hash"),
    ("Comp", "comp"),
];

fn derived_name(word: &str) -> Option<&'static str> {
    DERIVED
        .iter()
        .find(|(_, old)| *old == word)
        .map(|(name, _)| *name)
}

fn derive(items: &[Form], lowered: &mut Expr, span: Span) -> Result<(), Diagnostic> {
    let example = "@(derive Equal Hash)\n(contract P (struct [x:i64]) \"doc\")";
    let ExprKind::Contract(contract) = &mut lowered.kind else {
        return Err(bad_form(
            span,
            "`@(derive ...)` goes on a struct's or variant's contract",
            example,
        ));
    };
    if !matches!(
        contract.kind,
        ContractKind::Struct(_) | ContractKind::Variant(_)
    ) {
        return Err(bad_form(
            span,
            "`@(derive ...)` goes on a struct's or variant's contract",
            example,
        ));
    }
    contract.derive_at = Some(span);
    let mut seen = HashSet::new();
    for item in &items[1..] {
        let FormKind::Symbol(name) = &item.kind else {
            return Err(bad_form(
                item.span.with_annotation(Some(span)),
                "a derived trait is a name, as Equal",
                example,
            ));
        };
        if !seen.insert(name) {
            return Err(bad_form(
                item.span.with_annotation(Some(span)),
                format!("duplicate derived trait `{name}`"),
                example,
            ));
        }
        match name.as_str() {
            "Copy" => contract.copy = true,
            "Equal" => contract.equal = true,
            "Hash" => contract.hash = true,
            "Comp" => contract.comp = true,
            _ => {
                return Err(bad_form(
                    item.span.with_annotation(Some(span)),
                    format!("`{name}` cannot be derived"),
                    "derive Copy, Equal, Hash or Comp",
                ));
            }
        }
    }
    Ok(())
}

fn extern_expr(items: &[Form], span: Span) -> Result<ExternExpr, Diagnostic> {
    let help =
        "write @(extern \"C\" dependency \"symbol\") or @(extern \"Rust\" \"rt\" \"rt::println\")";
    let mut callback_context = None;
    let Some((head, rest)) = items.split_first() else {
        return Err(not_yet(span, "this annotation"));
    };
    match &head.kind {
        FormKind::Symbol(word) if word == "extern" => {}
        FormKind::Symbol(word) => {
            return Err(bad_form(
                head.span,
                format!("unknown annotation `{word}`"),
                "parameterized annotations include extern, derive, and export",
            ));
        }
        _ => return Err(not_yet(span, "this annotation")),
    }
    let mut texts = Vec::with_capacity(rest.len());
    let mut named_dependency = false;
    let mut size = None;
    let mut items = rest.iter();
    while let Some(item) = items.next() {
        match &item.kind {
            FormKind::Str(text) => texts.push(text.clone()),
            FormKind::Symbol(name) if matches!(texts.as_slice(), [abi] if abi == "Rust" || abi == "C") =>
            {
                texts.push(name.clone());
                named_dependency = true;
            }
            FormKind::Keyword(option) if option == "callback-context" => {
                let Some(context) = items.next().and_then(c_callback_context) else {
                    return Err(bad_form(
                        item.span,
                        "invalid C callback context mapping",
                        "write :callback-context {:callback 0 :argument 1 :parameter 1} with zero-based indices",
                    ));
                };
                if callback_context.replace(context).is_some() {
                    return Err(bad_form(
                        item.span,
                        "duplicate C callback context",
                        "give one context mapping",
                    ));
                }
            }
            FormKind::Keyword(option) if option == "size" => {
                let bytes = items.next().and_then(|n| match n.kind {
                    FormKind::Int(n) => u64::try_from(n).ok(),
                    _ => None,
                });
                let Some(bytes) = bytes else {
                    return Err(bad_form(
                        item.span,
                        "`:size` takes a number of bytes",
                        "write @(extern \"C\" :size 16)",
                    ));
                };
                size = Some((bytes, item.span));
            }
            FormKind::Keyword(option) => {
                return Err(bad_form(
                    item.span,
                    format!("unknown extern option `:{option}`"),
                    "a C callback can use :callback-context and a C struct can use :size",
                ));
            }
            _ => return Err(bad_form(item.span, "extern takes text", help)),
        }
    }
    let Some((abi, args)) = texts.split_first() else {
        return Err(bad_form(span, "extern needs a language", help));
    };
    Ok(ExternExpr {
        abi: abi.clone(),
        args: args.to_vec(),
        named_dependency,
        size,
        c_layout: None,
        callback_context,
        c_bit_fields: Vec::new(),
        native_shim: None,
        span,
    })
}

fn c_callback_context(form: &Form) -> Option<CCallbackContext> {
    let FormKind::Table(entries) = &form.kind else {
        return None;
    };
    if entries.len() != 6 {
        return None;
    }
    let mut callback = None;
    let mut argument = None;
    let mut parameter = None;
    for [key, value] in entries.as_chunks::<2>().0 {
        let (FormKind::Keyword(key), FormKind::Int(value)) = (&key.kind, &value.kind) else {
            return None;
        };
        let target = match key.as_str() {
            "callback" => &mut callback,
            "argument" => &mut argument,
            "parameter" => &mut parameter,
            _ => return None,
        };
        if target.replace(usize::try_from(*value).ok()?).is_some() {
            return None;
        }
    }
    Some(CCallbackContext {
        callback: callback?,
        argument: argument?,
        parameter: parameter?,
    })
}

fn lower_list(items: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let Some((head, args)) = items.split_first() else {
        return Err(bad_form(
            span,
            "an empty form `()`",
            "put a function and its arguments inside",
        ));
    };
    let name = match &head.kind {
        FormKind::Symbol(name) => name.as_str(),
        _ => "",
    };
    if NOT_YET.contains(&name) {
        return Err(not_yet(head.span, &format!("`{name}`")));
    }
    let body = |forms: &[Form]| lower_all(forms);
    match name {
        "def" | "var" => lower_def(name, args, span),
        "replace!" => match args {
            [target, value] => Ok(expr(
                ExprKind::Replace(binder(target)?, Box::new(lower(value)?)),
                span,
            )),
            [target, key, value] => Ok(expr(
                ExprKind::ReplacePart(
                    Box::new(lower(target)?),
                    Box::new(lower(key)?),
                    Box::new(lower(value)?),
                ),
                span,
            )),
            _ => Err(bad_form(
                span,
                "`replace!` needs a name and a value",
                "(replace! slot (Some 1)), or for a part of it (replace! bag :items [])",
            )),
        },
        "set!" => match args {
            [target, value] => Ok(expr(
                ExprKind::Set(typeless(target, "set!")?, Box::new(lower(value)?)),
                span,
            )),
            _ => Err(bad_form(
                span,
                "`set!` needs a name and a value",
                "(set! count 1)",
            )),
        },
        "do" => Ok(expr(ExprKind::Do(body(args)?), span)),
        "unsafe" => match args {
            [call] => Ok(expr(ExprKind::UnsafeCall(Box::new(lower(call)?)), span)),
            _ => Err(bad_form(
                span,
                "`unsafe` needs one call",
                "(unsafe (raw-call ...))",
            )),
        },
        "tuple" => Ok(if args.is_empty() {
            expr(ExprKind::Nil, span)
        } else {
            expr(ExprKind::Tuple(lower_all(args)?), span)
        }),
        "if" => match args {
            [cond, then, other] => Ok(expr(
                ExprKind::If(
                    Box::new(lower(cond)?),
                    Box::new(lower(then)?),
                    Box::new(lower(other)?),
                ),
                span,
            )),
            [cond, action] => Ok(expr(
                ExprKind::If(
                    Box::new(lower(cond)?),
                    Box::new(expr(
                        ExprKind::Do(vec![lower(action)?, expr(ExprKind::Nil, span)]),
                        span,
                    )),
                    Box::new(expr(ExprKind::Nil, span)),
                ),
                span,
            )),
            _ => Err(bad_form(
                span,
                "`if` needs a condition and one or two branches",
                "(if (< a b) a b)",
            )),
        },
        "fn" => match args {
            [
                Form {
                    kind: FormKind::Symbol(word),
                    ..
                },
                params,
                rest @ ..,
            ] if word == "own" && !rest.is_empty() => Ok(expr(
                ExprKind::Fn(Rc::new(lower_fn(params, rest, true, false)?)),
                span,
            )),
            [
                Form {
                    kind: FormKind::Symbol(word),
                    ..
                },
                params,
                rest @ ..,
            ] if word == "once" && !rest.is_empty() => Ok(expr(
                ExprKind::Fn(Rc::new(lower_fn(params, rest, false, true)?)),
                span,
            )),
            [params, rest @ ..] if !rest.is_empty() => Ok(expr(
                ExprKind::Fn(Rc::new(lower_fn(params, rest, false, false)?)),
                span,
            )),
            _ => Err(bad_form(
                span,
                "`fn` needs parameters and a body",
                "(fn [x:i64] (* x x))",
            )),
        },
        "return" => match args {
            [value] => Ok(expr(ExprKind::Return(Box::new(lower(value)?)), span)),
            _ => Err(bad_form(span, "`return` takes one value", "(return 0)")),
        },
        "try" => match args {
            [value] => Ok(expr(ExprKind::Try(Box::new(lower(value)?)), span)),
            _ => Err(bad_form(
                span,
                "`try` takes one value",
                "(try (parse text))",
            )),
        },
        "break" | "continue" if !args.is_empty() => Err(bad_form(
            span,
            format!("`{name}` takes nothing"),
            format!("write ({name}) on its own"),
        )),
        "break" => Ok(expr(ExprKind::Break, span)),
        "yield" if args.is_empty() => Ok(expr(ExprKind::Yield, span)),
        "yield" => Err(bad_form(
            span,
            "`yield` takes nothing",
            "write (yield) on its own; values go through channels",
        )),
        "continue" => Ok(expr(ExprKind::Continue, span)),
        "loop" => Ok(expr(ExprKind::Loop(body(args)?), span)),
        "match" => lower_match(args, span),
        "select" => lower_select(args, span),
        "contract" => lower_contract(args, span),
        "trait" => lower_trait(args, span),
        "import" | "use" => lower_import(name, args, span),
        "impl" => lower_impl(args, span),
        "struct" => Err(bad_form(
            span,
            "a struct goes in its contract",
            "(contract P (struct [x:f64]) \"doc\")",
        )),
        "enum" => Err(bad_form(
            span,
            "an enum goes in its contract",
            "(contract Direction (enum [North East]) \"doc\")",
        )),
        "variant" => Err(bad_form(
            span,
            "a variant goes in its contract",
            "(contract Shape (variant (Circle f64) Empty) \"doc\")",
        )),
        // a session reads its commands before lowering, so one that gets
        // here is inside another form
        _ if COMMANDS.contains(&name) => Err(top_level_only(span)),
        _ => Ok(expr(
            ExprKind::Call(Box::new(lower(head)?), lower_all(args)?),
            span,
        )),
    }
}

/// The name `form` writes for `what` to change: one that has its type
/// already, so none is written on it.
fn typeless(form: &Form, what: &str) -> Result<Binder, Diagnostic> {
    let named = binder(form)?;
    match named.ty {
        None => Ok(named),
        Some(_) => Err(bad_form(
            form.span,
            format!("`{what}` takes a name alone"),
            format!("`{}` has its type already: drop the type", named.name),
        )),
    }
}

fn binder(form: &Form) -> Result<Binder, Diagnostic> {
    let FormKind::Symbol(text) = &form.kind else {
        return Err(bad_form(
            form.span,
            "expected a name here",
            "a name looks like `count`",
        ));
    };
    let (name, ty) = match text.split_once(':') {
        None => (text.as_str(), None),
        Some((name, type_name)) => {
            too_deep_type(type_name, form.span)?;
            let ty = TypeText::parse(type_name).ok_or_else(|| {
                bad_form(
                    form.span,
                    format!("`{type_name}` is not a type"),
                    "a type looks like i64 or Vector<i64>",
                )
            })?;
            (name, Some(ty))
        }
    };
    Ok(Binder {
        name: name.to_string(),
        ty,
        span: form.span,
    })
}

fn lower_def(word: &str, args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let [target, value] = args else {
        return Err(bad_form(
            span,
            format!("`{word}` needs a name and a value"),
            format!("({word} count 0)"),
        ));
    };
    Ok(expr(
        ExprKind::Def {
            binder: binder(target)?,
            value: Box::new(lower(value)?),
            mutable: word == "var",
            storage: Storage::default(),
        },
        span,
    ))
}

fn lower_fn(params: &Form, body: &[Form], owns: bool, once: bool) -> Result<FnExpr, Diagnostic> {
    let FormKind::Vector(params) = &params.kind else {
        return Err(bad_form(
            params.span,
            "parameters go in `[ ]`",
            "(fn [x:i64] (* x x))",
        ));
    };
    Ok(FnExpr {
        params: params.iter().map(binder).collect::<Result<_, _>>()?,
        body: lower_all(body)?,
        owns,
        once,
    })
}

fn lower_match(args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let help = "(match x (Some v) v None 0)";
    let [value, cases @ ..] = args else {
        return Err(bad_form(span, "`match` needs a value and its cases", help));
    };
    if cases.is_empty() || cases.len() % 2 != 0 {
        return Err(bad_form(
            span,
            "`match` cases come in pattern and result pairs",
            help,
        ));
    }
    let arms = cases
        .chunks(2)
        .map(|pair| {
            Ok(Arm {
                pattern: pattern(&pair[0])?,
                span: pair[0].span,
                result: lower(&pair[1])?,
            })
        })
        .collect::<Result<_, Diagnostic>>()?;
    Ok(expr(ExprKind::Match(Box::new(lower(value)?), arms), span))
}

fn pattern(form: &Form) -> Result<Pattern, Diagnostic> {
    let bad = || {
        bad_form(
            form.span,
            "not a pattern",
            "patterns look like (Some x), None, (Point :x x), 0 or _",
        )
    };
    // what a pattern holds is a name for the part, or `_`: the name takes
    // its type from the value, and no pattern goes inside another
    let part = |item: &Form| -> Result<Option<Binder>, Diagnostic> {
        match &item.kind {
            FormKind::Symbol(name) if name == "_" => Ok(None),
            FormKind::Symbol(name) if !name.contains(['/', ':']) => Ok(Some(binder(item)?)),
            FormKind::Symbol(name) if name.contains(':') => Err(bad_form(
                item.span,
                "a pattern's name takes its type from the value",
                "write the name alone, as (Some x)",
            )),
            _ => Err(bad_form(
                item.span,
                "a pattern inside a pattern is a name or `_`",
                "give the part a name and compare it: (Some x) (== x 0)",
            )),
        }
    };
    let inner = |items: &[Form]| -> Result<Option<Binder>, Diagnostic> {
        match items {
            [item] => part(item),
            _ => Err(bad()),
        }
    };
    let case_binder = part;
    match &form.kind {
        FormKind::Symbol(name) if name == "_" => Ok(Pattern::Wild),
        FormKind::Symbol(name) if name == "None" => Ok(Pattern::None),
        FormKind::Symbol(name) if name.contains('/') => Ok(Pattern::Case(name.clone(), Vec::new())),
        FormKind::List(items) => match items.split_first() {
            Some((
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
                rest,
            )) => match head.as_str() {
                "tuple" => Ok(Pattern::Tuple(
                    rest.iter().map(part).collect::<Result<_, _>>()?,
                )),
                "Some" => Ok(Pattern::Some(inner(rest)?)),
                "Ok" => Ok(Pattern::Ok(inner(rest)?)),
                "Err" => Ok(Pattern::Err(inner(rest)?)),
                case if case.contains('/') => Ok(Pattern::Case(
                    case.to_string(),
                    rest.iter().map(case_binder).collect::<Result<_, _>>()?,
                )),
                name if name.starts_with(char::is_uppercase) => {
                    let mut fields = Vec::new();
                    for pair in rest.chunks(2) {
                        match pair {
                            [
                                Form {
                                    kind: FormKind::Keyword(field),
                                    ..
                                },
                                to,
                            ] => fields.push((field.clone(), case_binder(to)?)),
                            _ => {
                                return Err(bad_form(
                                    form.span,
                                    "a struct pattern names each field",
                                    format!(
                                        "write ({name} :field name), with _ for a field to pass over"
                                    ),
                                ));
                            }
                        }
                    }
                    Ok(Pattern::Struct(name.to_string(), fields))
                }
                _ => Err(bad()),
            },
            _ => Err(bad()),
        },
        FormKind::Int(_)
        | FormKind::UInt(_)
        | FormKind::Float(_)
        | FormKind::Bool(_)
        | FormKind::Char(_)
        | FormKind::Str(_) => Ok(Pattern::Literal(lower(form)?)),
        _ => Err(bad()),
    }
}

/// How deep a written type may nest: `Option<Option<i64>>` is 3 deep.
/// Parsing and resolving a type walk it; nothing hand-written comes close.
const MAX_TYPE_DEPTH: usize = 64;

/// Errors when `text` nests past `MAX_TYPE_DEPTH`; checked before it is parsed.
fn too_deep_type(text: &str, span: Span) -> Result<(), Diagnostic> {
    if TypeText::nesting(text) < MAX_TYPE_DEPTH {
        return Ok(());
    }
    Err(Diagnostic::error(Code::TooDeep, "a type nested too deep")
        .at(span)
        .label(format!(
            "more than {MAX_TYPE_DEPTH} types inside one another"
        ))
        .help("name the inner type with a contract and use that name"))
}

fn type_text(form: &Form) -> Result<TypeText, Diagnostic> {
    match &form.kind {
        FormKind::Symbol(name) if name == "->" => Err(bad_form(
            form.span,
            "contracts have no arrow",
            "write (contract NAME [TYPES] RETURN \"doc\")",
        )),
        FormKind::Symbol(name) => {
            too_deep_type(name, form.span)?;
            TypeText::parse(name).ok_or_else(|| {
                bad_form(
                    form.span,
                    format!("`{name}` is not a type"),
                    "a type looks like i64",
                )
            })
        }
        // `(fn [..] ret)`, with `own`, `mut` and `^a` before its parameters, in any
        // order, as Rust's `dyn FnMut() + 'a`
        FormKind::List(items) => {
            let wrong = || {
                bad_form(
                    form.span,
                    "expected a type here",
                    "a function type looks like (fn [i64] i64)",
                )
            };
            let [head, said @ .., params, ret] = items.as_slice() else {
                return Err(wrong());
            };
            let (FormKind::Symbol(head), FormKind::Vector(params)) = (&head.kind, &params.kind)
            else {
                return Err(wrong());
            };
            if head != "fn" {
                return Err(wrong());
            }
            let (mut owns, mut changes, mut source) = (false, false, None);
            let mut once = false;
            for word in said {
                let FormKind::Symbol(word) = &word.kind else {
                    return Err(wrong());
                };
                match word.as_str() {
                    "own" if !owns => owns = true,
                    "mut" if !changes => changes = true,
                    "once" if !once => once = true,
                    name if name.starts_with('^') && name.len() > 1 && source.is_none() => {
                        source = Some(name[1..].to_string());
                    }
                    _ => return Err(wrong()),
                }
            }
            Ok(TypeText::Function(
                fn_type_params(params)?,
                Box::new(type_text(ret)?),
                changes,
                source,
                owns,
                once,
            ))
        }
        _ => Err(bad_form(
            form.span,
            "expected a type here",
            "a type looks like i64 or Vector<i64>",
        )),
    }
}

fn parameter_type(form: &Form, mode: Mode) -> Result<TypeText, Diagnostic> {
    if let FormKind::List(parts) = &form.kind
        && let [
            Form {
                kind: FormKind::Symbol(head),
                ..
            },
            Form {
                kind: FormKind::Vector(fields),
                ..
            },
        ] = parts.as_slice()
        && head == "struct"
    {
        let help = "write a parameter as (struct [x:i32]), optionally preceded by mut";
        if mode == Mode::Own {
            return Err(bad_form(
                form.span,
                "a field-based parameter borrows the struct",
                help,
            ));
        }
        let mut names = std::collections::HashSet::new();
        let mut requirement = Vec::with_capacity(fields.len());
        for field in fields {
            let field = binder(field)?;
            let ty = field
                .ty
                .ok_or_else(|| bad_form(field.span, "a required field needs a type", help))?;
            if !names.insert(field.name.clone()) {
                return Err(bad_form(
                    field.span,
                    format!("required field `{}` is given twice", field.name),
                    help,
                ));
            }
            requirement.push((field.name, ty));
        }
        return Ok(TypeText::Fields(requirement));
    }
    type_text(form)
}

fn fn_type_params(params: &[Form]) -> Result<Vec<(Mode, TypeText)>, Diagnostic> {
    let mut list = Vec::new();
    let mut mode = Mode::Read;
    for form in params {
        match &form.kind {
            FormKind::Symbol(word) if word == "own" => mode = Mode::Own,
            FormKind::Symbol(word) if word == "mut" => mode = Mode::Mut,
            _ => {
                list.push((mode, parameter_type(form, mode)?));
                mode = Mode::Read;
            }
        }
    }
    Ok(list)
}

fn lower_contract(args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let help = "(contract double [i64] i64 \"Double a number.\")";
    let Some((target, rest)) = args.split_first() else {
        return Err(bad_form(span, "`contract` needs a name and a type", help));
    };
    let (name, sources, params) = contract_name(target)?;
    let (kind, rest) = match rest {
        [
            Form {
                kind: FormKind::Vector(params),
                ..
            },
            ret,
            rest @ ..,
        ] => (
            ContractKind::Function(param_texts(params)?, type_text(ret)?),
            rest,
        ),
        [
            Form {
                kind: FormKind::List(items),
                span: struct_span,
            },
            rest @ ..,
        ] => match items.as_slice() {
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
                ty,
            ] if head == "alias" => (ContractKind::Alias(type_text(ty)?), rest),
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
                Form {
                    kind: FormKind::Vector(fields),
                    ..
                },
            ] if head == "enum" => (ContractKind::Enum(enum_cases(fields, *struct_span)?), rest),
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
            ] if head == "handle" => (ContractKind::Handle, rest),
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
            ] if head == "rust-type" => (ContractKind::RustType, rest),
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
            ] if head == "c-type" => (ContractKind::CHeaderType, rest),
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
            ] if head == "c-function" => (ContractKind::CHeaderFunction, rest),
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
                cases @ ..,
            ] if head == "variant" && !cases.is_empty() => {
                (ContractKind::Variant(variant_cases(cases)?), rest)
            }
            [
                Form {
                    kind: FormKind::Symbol(head),
                    ..
                },
                Form {
                    kind: FormKind::Vector(fields),
                    ..
                },
            ] if head == "struct" => {
                let fields: Vec<Binder> = fields.iter().map(binder).collect::<Result<_, _>>()?;
                if let Some(field) = fields.iter().find(|f| f.ty.is_none()) {
                    return Err(bad_form(
                        field.span,
                        format!("field `{}` has no type", field.name),
                        "write it as x:f64",
                    ));
                }
                (ContractKind::Struct(fields), rest)
            }
            _ => {
                return Err(bad_form(
                    *struct_span,
                    "expected (struct [fields]), (enum [names]) or (variant cases)",
                    "(struct [x:f64 y:f64])",
                ));
            }
        },
        [ty, rest @ ..] => (ContractKind::Value(type_text(ty)?), rest),
        [] => {
            return Err(bad_form(
                span,
                "`contract` needs a type after the name",
                help,
            ));
        }
    };
    let doc = match rest {
        [] => None,
        [
            Form {
                kind: FormKind::Str(doc),
                ..
            },
        ] => Some(doc.clone()),
        [
            Form {
                kind: FormKind::Symbol(arrow),
                span: arrow_span,
            },
            ..,
        ] if arrow == "->" => {
            return Err(bad_form(
                *arrow_span,
                "contracts have no arrow",
                "write (contract NAME [TYPES] RETURN \"doc\")",
            ));
        }
        _ => return Err(bad_form(span, "a contract ends with its doc string", help)),
    };
    Ok(expr(
        ExprKind::Contract(Box::new(ContractExpr {
            name,
            kind,
            doc,
            copy: false,
            equal: false,
            hash: false,
            comp: false,
            derive_at: None,
            public: None,
            c_export: None,
            unsafe_call: false,
            test: None,
            sources,
            params,
            link: None,
        })),
        span,
    ))
}

/// Where the `< >` of a name's type parameters opens: the `<` the last `>`
/// closes, as a name may hold `<` or `>`: `<=<T:Comp>`. `None` without any.
fn params_open(written: &str) -> Option<usize> {
    if !written.ends_with('>') {
        return None;
    }
    let mut depth = 0usize;
    for (at, c) in written.char_indices().rev() {
        match c {
            '>' => depth += 1,
            '<' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn contract_name(target: &Form) -> Result<(String, Vec<String>, Vec<ParamDecl>), Diagnostic> {
    let bad = |headline: &str| {
        bad_form(
            target.span,
            headline.to_string(),
            "write it as first<T>, index-of<T:Equal> or Token<^src>",
        )
    };
    let FormKind::Symbol(written) = &target.kind else {
        return Err(bad("expected a name here"));
    };
    let Some(open) = params_open(written) else {
        return Ok((binder(target)?.name, Vec::new(), Vec::new()));
    };
    let name = written[..open].to_string();
    let inner = written[open + 1..]
        .strip_suffix('>')
        .ok_or_else(|| bad("the < > after the name does not close"))?;
    let mut sources = Vec::new();
    let mut params = Vec::new();
    for part in top_level_words(inner) {
        if let Some(source) = part.strip_prefix('^') {
            sources.push(source.to_string());
            continue;
        }
        params.push(param_decl(part, target.span)?);
    }
    if name.is_empty() || (sources.is_empty() && params.is_empty()) {
        return Err(bad("empty < > after the name"));
    }
    Ok((name, sources, params))
}

/// The words of `text` split at spaces outside `< >`, so a bound such as
/// `I:Iter<Map<K V>>` stays one word.
fn top_level_words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (at, c) in text.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            c if c.is_whitespace() && depth == 0 => {
                if let Some(from) = start.take() {
                    words.push(&text[from..at]);
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(at);
    }
    if let Some(from) = start {
        words.push(&text[from..]);
    }
    words
}

fn param_decl(text: &str, span: Span) -> Result<ParamDecl, Diagnostic> {
    let (param, bounds) = text.split_once(':').unwrap_or((text, ""));
    let starts_upper = param.chars().next().is_some_and(char::is_uppercase);
    if !starts_upper || param.contains(['<', '>', '/']) {
        return Err(bad_form(
            span,
            format!("`{param}` is not a type parameter"),
            "a type parameter is a capitalised name, like T or T:Equal",
        ));
    }
    Ok(ParamDecl {
        name: param.to_string(),
        bounds: bounds
            .split('+')
            .filter(|b| !b.is_empty())
            .map(str::to_string)
            .collect(),
    })
}

fn param_texts(params: &[Form]) -> Result<Vec<ParamText>, Diagnostic> {
    let mut list = Vec::new();
    let mut mode = Mode::Read;
    let mut source = None;
    for form in params {
        match &form.kind {
            FormKind::Symbol(word) if word == "mut" => mode = Mode::Mut,
            FormKind::Symbol(word) if word == "own" => mode = Mode::Own,
            FormKind::Symbol(word) if word.starts_with('^') => source = Some(word[1..].to_string()),
            _ => {
                list.push(ParamText {
                    mode,
                    ty: parameter_type(form, mode)?,
                    source: source.take(),
                    span: form.span,
                });
                mode = Mode::Read;
            }
        }
    }
    Ok(list)
}

fn enum_cases(items: &[Form], at: Span) -> Result<Vec<EnumCase>, Diagnostic> {
    let help = "(enum [North East]) or (enum [Low 1 High 10])";
    let mut cases: Vec<EnumCase> = Vec::new();
    for item in items {
        match &item.kind {
            FormKind::Symbol(name) if !name.contains(':') => cases.push(EnumCase {
                name: name.clone(),
                number: None,
                span: item.span,
            }),
            FormKind::Int(n) => match cases.last_mut() {
                Some(case) if case.number.is_none() => {
                    let number = i64::try_from(*n)
                        .map_err(|_| bad_form(item.span, "an enum number must fit an i64", help))?;
                    case.number = Some(number);
                }
                _ => return Err(bad_form(item.span, "a number with no name before it", help)),
            },
            _ => return Err(bad_form(item.span, "an enum holds names", help)),
        }
    }
    if cases.is_empty() {
        return Err(bad_form(at, "an enum needs a name", help));
    }
    Ok(cases)
}

fn variant_cases(items: &[Form]) -> Result<Vec<VariantCase>, Diagnostic> {
    let help = "(variant (Circle f64) (Rect f64 f64) Empty)";
    items
        .iter()
        .map(|item| match &item.kind {
            FormKind::Symbol(name) if !name.contains(':') => Ok(VariantCase {
                name: name.clone(),
                types: Vec::new(),
                span: item.span,
            }),
            FormKind::List(parts) => match parts.split_first() {
                Some((
                    Form {
                        kind: FormKind::Symbol(name),
                        ..
                    },
                    types,
                )) if !types.is_empty() => Ok(VariantCase {
                    name: name.clone(),
                    types: types.iter().map(type_text).collect::<Result<_, _>>()?,
                    span: item.span,
                }),
                _ => Err(bad_form(item.span, "a case is a name and its types", help)),
            },
            _ => Err(bad_form(item.span, "a case is a name and its types", help)),
        })
        .collect()
}

fn lower_trait(args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let help = "(trait Area \"doc\" (contract area [Self] f64 \"doc\"))";
    let [target, rest @ ..] = args else {
        return Err(bad_form(span, "`trait` needs a name", help));
    };
    let (name, sources, params) = contract_name(target)?;
    if !sources.is_empty() {
        return Err(bad_form(
            target.span,
            "a trait takes types, not sources",
            "write it as Iter<T>",
        ));
    }
    let (doc, rest) = match rest {
        [
            Form {
                kind: FormKind::Str(doc),
                ..
            },
            rest @ ..,
        ] => (Some(doc.clone()), rest),
        _ => (None, rest),
    };
    let mut contracts: Vec<(ContractExpr, Span)> = Vec::new();
    let mut defaults = Vec::new();
    for form in rest {
        let lowered = lower(form)?;
        match lowered.kind {
            ExprKind::Contract(contract) if matches!(contract.kind, ContractKind::Function(..)) => {
                contracts.push((*contract, lowered.span));
            }
            ExprKind::Def { binder, value, .. } if matches!(value.kind, ExprKind::Fn(_)) => {
                if !contracts.iter().any(|(c, _)| c.name == binder.name) {
                    return Err(bad_form(
                        form.span,
                        format!("`{}` has no contract in the trait", binder.name),
                        "a default comes after its contract",
                    ));
                }
                let ExprKind::Fn(function) = value.kind else {
                    unreachable!("matched a fn just above");
                };
                defaults.push(ImplFn {
                    binder,
                    function,
                    span: lowered.span,
                });
            }
            _ => {
                return Err(bad_form(
                    form.span,
                    "a trait holds function contracts and their defaults",
                    help,
                ));
            }
        }
    }
    Ok(expr(
        ExprKind::Trait(TraitExpr {
            name,
            params,
            doc,
            public: None,
            contracts,
            defaults,
        }),
        span,
    ))
}

fn lower_impl(args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let help = "(impl Area Point (def area (fn [p] 0.0))), or (impl Show Stack<T> [T:Show] ...)";
    let [trait_name, ty, rest @ ..] = args else {
        return Err(bad_form(span, "`impl` needs a trait and a type", help));
    };
    let (params, rest) = match rest {
        [
            Form {
                kind: FormKind::Vector(params),
                ..
            },
            rest @ ..,
        ] => {
            let params = params
                .iter()
                .map(|form| match &form.kind {
                    FormKind::Symbol(text) => param_decl(text, form.span),
                    _ => Err(bad_form(form.span, "a type parameter is a name", help)),
                })
                .collect::<Result<Vec<_>, _>>()?;
            (params, rest)
        }
        _ => (Vec::new(), rest),
    };
    let mut functions = Vec::new();
    for form in rest {
        let lowered = lower(form)?;
        let bad = || bad_form(form.span, "an impl holds (def NAME (fn ...)) forms", help);
        let ExprKind::Def { binder, value, .. } = lowered.kind else {
            return Err(bad());
        };
        let ExprKind::Fn(function) = value.kind else {
            return Err(bad());
        };
        functions.push(ImplFn {
            binder,
            function,
            span: lowered.span,
        });
    }
    Ok(expr(
        ExprKind::Impl(ImplExpr {
            trait_name: binder(trait_name)?,
            ty: type_text(ty)?,
            ty_span: ty.span,
            params,
            functions,
        }),
        span,
    ))
}

fn lower_import(word: &str, args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let help = "(import queue), (import queue :as q) or (use queue)";
    let path = match args.first().map(|f| &f.kind) {
        Some(FormKind::Symbol(path)) if !path.contains(':') => path.clone(),
        _ => {
            return Err(bad_form(
                span,
                format!("`{word}` needs a module path"),
                help,
            ));
        }
    };
    let plain = std::path::Path::new(&path)
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)));
    if !plain {
        return Err(
            Diagnostic::error(Code::BadForm, format!("`{path}` is not a module path"))
                .at(span)
                .label("`..`, `.` or a leading `/` leaves the folder a module path starts from")
                .help("keep the module under the importing file's folder, and name it from there"),
        );
    }
    let last = path.rsplit('/').next().unwrap_or(&path).to_string();
    let prefix = match (word, &args[1..]) {
        ("use", []) => None,
        ("import", []) => Some(last),
        (
            "import",
            [
                Form {
                    kind: FormKind::Keyword(keyword),
                    ..
                },
                Form {
                    kind: FormKind::Symbol(short),
                    ..
                },
            ],
        ) if keyword == "as" && !short.contains('/') => Some(short.clone()),
        _ => {
            return Err(bad_form(
                span,
                format!("this `{word}` has extra parts"),
                help,
            ));
        }
    };
    Ok(expr(ExprKind::Import(ImportExpr { path, prefix }), span))
}

fn lower_select(args: &[Form], span: Span) -> Result<Expr, Diagnostic> {
    let help = "(select [x (take! a)] (use x) (send! b 1) \"sent\" _ \"nothing ready\")";
    if args.is_empty() || !args.len().is_multiple_of(2) {
        return Err(bad_form(
            span,
            "`select` cases come in what to wait for and result pairs",
            help,
        ));
    }
    let mut cases = Vec::new();
    let mut default = None;
    for pair in args.chunks(2) {
        let (case, result) = (&pair[0], lower(&pair[1])?);
        let bad = || bad_form(case.span, "a select case waits for a take or a send", help);
        let op = match &case.kind {
            FormKind::Symbol(word) if word == "_" && default.is_none() => {
                default = Some(Box::new(result));
                continue;
            }
            FormKind::Vector(items) => {
                let [name, take] = items.as_slice() else {
                    return Err(bad());
                };
                let FormKind::List(parts) = &take.kind else {
                    return Err(bad());
                };
                match parts.as_slice() {
                    [
                        Form {
                            kind: FormKind::Symbol(head),
                            ..
                        },
                        chan,
                    ] if head == "take!" => {
                        let binder = match &name.kind {
                            FormKind::Symbol(word) if word == "_" => None,
                            _ => Some(binder(name)?),
                        };
                        SelectOp::Take(binder, lower(chan)?)
                    }
                    _ => return Err(bad()),
                }
            }
            FormKind::List(parts) => match parts.as_slice() {
                [
                    Form {
                        kind: FormKind::Symbol(head),
                        ..
                    },
                    chan,
                    value,
                ] if head == "send!" => SelectOp::Send(lower(chan)?, lower(value)?),
                _ => return Err(bad()),
            },
            _ => return Err(bad()),
        };
        cases.push(SelectCase { op, result });
    }
    if cases.is_empty() {
        return Err(bad_form(span, "`select` needs a case that waits", help));
    }
    Ok(expr(ExprKind::Select(cases, default), span))
}
