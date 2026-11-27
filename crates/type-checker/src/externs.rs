//! Extern contracts: a contract bound to a C function in a library, or to
//! a native function in Rust, instead of a `defn`.

use std::sync::Arc;

use crate::checker::Checker;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{ContractExpr, ContractKind, ExternExpr, ParamText};
use aba_core::types::{CStruct, CType, FnType, Link, Mode, Param, Type, TypeText, Types};

/// The crate a contract names for a function of Aba's runtime, the Rust
/// every program links: `@(extern "Rust" "rt" "rt::println")`.
const RUNTIME_CRATE: &str = "rt";

const RUST_EXTERN_HELP: &str = "write @(extern \"Rust\" \"rt\" \"rt::println\") for Aba's runtime, or @(extern \"Rust\" \"crate version\" \"crate::function\")";

fn runtime_function(path: &str, span: Span) -> Result<String, Diagnostic> {
    let name = path.strip_prefix("rt::").unwrap_or("");
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    match is_name {
        true => Ok(name.to_string()),
        false => Err(bad(
            span,
            format!("`{path}` is not a function of Aba's runtime"),
            "write it rt::name, as rt::println",
        )),
    }
}

fn bad(span: Span, headline: impl Into<String>, help: &str) -> Diagnostic {
    Diagnostic::error(Code::BadForm, headline)
        .at(span)
        .help(help.to_string())
}

fn not_for_c(span: Span, written: &str) -> Diagnostic {
    Diagnostic::error(Code::UnknownType, format!("`{written}` cannot cross to C"))
        .at(span)
        .label("not a C type")
        .help("C takes numbers such as i32 or f64, bool, char, str and Ptr; a result may be nil")
}

/// A type as written, for messages.
pub(super) fn written(text: &TypeText) -> String {
    match text {
        TypeText::Name(name, args) if args.is_empty() => name.clone(),
        TypeText::Name(name, args) => {
            let args: Vec<String> = args.iter().map(written).collect();
            format!("{name}<{}>", args.join(" "))
        }
        TypeText::Number(n) => n.to_string(),
        TypeText::Function(..) => "a function type".to_string(),
    }
}

fn not_in_c_struct(span: Span, written: &str) -> Diagnostic {
    Diagnostic::error(Code::UnknownType, format!("`{written}` cannot be in a C struct"))
        .at(span)
        .label("not plain C data")
        .help("a C struct holds numbers such as i32, bool, char, Ptr, other C structs and Array<T n> of them; for text, hold a Ptr or an Array<u8 n>")
}

/// Whether a value of this type can cross to and from a native function.
fn native_type(ty: &Type, types: &Types) -> bool {
    crosses(ty, types, &mut Vec::new())
}

/// `native_type`, with the variants already seen, as one may hold itself.
fn crosses(ty: &Type, types: &Types, seen: &mut Vec<String>) -> bool {
    match ty {
        number if number.is_number() => true,
        Type::Char | Type::Bool | Type::Nil | Type::Str | Type::String | Type::Ptr => true,
        Type::Ref {
            mutable: false,
            inner,
            ..
        } => crosses(inner, types, seen),
        Type::Array(item, _) | Type::Vector(item) | Type::Option(item) => {
            crosses(item, types, seen)
        }
        Type::Result(ok, err) => crosses(ok, types, seen) && crosses(err, types, seen),
        Type::Enum(_) | Type::Handle(_) => true,
        Type::Variant(def) if seen.contains(&def.name) => true,
        Type::Variant(def) => {
            seen.push(def.name.clone());
            let cases = types.cases(def).unwrap_or_default();
            cases
                .iter()
                .flatten()
                .all(|held| crosses(held, types, seen))
        }
        _ => false,
    }
}

fn too_big(span: Span, name: &str) -> Diagnostic {
    Diagnostic::error(Code::BadForm, format!("`{name}` is too big for C"))
        .at(span)
        .label("it would take more bytes than an isize can count")
        .help("make the array smaller")
}

impl Checker {
    /// The C type a parameter or result of a C contract stands for, and
    /// its Aba type: a C type's name, or a struct marked `(extern "C")`.
    pub(super) fn c_type(&self, text: &TypeText, span: Span) -> Result<(CType, Type), Diagnostic> {
        match text {
            TypeText::Name(name, args) if args.is_empty() => match CType::named(name) {
                Some(found) => Ok(found),
                None => {
                    let key = self.qualify(name).map_err(|a| a.at(span))?;
                    match self.aliases.get(&key) {
                        Some((ty, Some(c))) => Ok((c.clone(), ty.clone())),
                        _ => self.c_struct(text, span, &|| not_for_c(span, name)),
                    }
                }
            },
            other => Err(not_for_c(span, &written(other))),
        }
    }

    /// A struct marked `(extern "C")`, by name, and its layout; `refused`
    /// for any other type.
    fn c_struct(
        &self,
        text: &TypeText,
        span: Span,
        refused: &dyn Fn() -> Diagnostic,
    ) -> Result<(CType, Type), Diagnostic> {
        let ty = self.resolve(text, span)?;
        if matches!(&ty, Type::Handle(handle) if handle.c_pointer) {
            return Ok((CType::Ptr, ty));
        }
        let layout = match &ty {
            Type::Struct(def) => self.types.borrow().c_layout(def).cloned(),
            _ => None,
        };
        match (layout, &ty) {
            (Some(layout), _) => Ok((CType::Struct(layout), ty)),
            (None, Type::Struct(_)) => Err(Diagnostic::error(
                Code::UnknownType,
                format!("`{ty}` is not a C struct"),
            )
            .at(span)
            .label("laid out by Aba, not as C lays it out")
            .help(format!(
                "mark its contract @(extern \"C\") to lay `{ty}` out as C does"
            ))),
            _ => Err(refused()),
        }
    }

    pub(super) fn c_field(&self, text: &TypeText, span: Span) -> Result<(CType, Type), Diagnostic> {
        match text {
            TypeText::Name(name, args) if args.is_empty() => match CType::named(name) {
                Some((CType::Str | CType::Bytes | CType::Void, _)) => {
                    Err(not_in_c_struct(span, name))
                }
                Some(found) => Ok(found),
                None => {
                    let (c, ty) = self.c_type(text, span)?;
                    match c {
                        CType::Str | CType::Bytes | CType::Void => Err(not_in_c_struct(span, name)),
                        _ => Ok((c, ty)),
                    }
                }
            },
            TypeText::Name(name, args) if name == "Array" => match args.as_slice() {
                [item, TypeText::Number(n)] => {
                    let (c, ty) = self.c_field(item, span)?;
                    if aba_core::types::c_array_size(&c, *n).is_none() {
                        return Err(too_big(span, &written(text)));
                    }
                    Ok((CType::Array(Arc::new(c), *n), Type::Array(Box::new(ty), *n)))
                }
                _ => Err(not_in_c_struct(span, &written(text))),
            },
            other => Err(not_in_c_struct(span, &written(other))),
        }
    }

    /// The `@(extern "C")` on a struct's contract: C's layout, with no
    /// library, and not generic.
    pub(super) fn check_c_struct_link(
        &self,
        contract: &ContractExpr,
        link: &ExternExpr,
    ) -> Result<(), Diagnostic> {
        let help = "write @(extern \"C\"), or @(extern \"C\" :size 16) to check its size";
        if link.abi != "C" {
            return Err(bad(
                link.span,
                format!("a struct cannot be laid out as `{}` does", link.abi),
                help,
            ));
        }
        if !link.args.is_empty() {
            return Err(bad(link.span, "a C struct binds to no library", help));
        }
        if link.variadic.is_some() || link.callback_context.is_some() {
            return Err(bad(
                link.span,
                "function options are for a C function",
                help,
            ));
        }
        if link.blocking {
            return Err(bad(link.span, ":blocking is for a C function", help));
        }
        if !contract.params.is_empty() || !contract.sources.is_empty() {
            return Err(bad(
                link.span,
                "a C struct cannot be generic or hold a borrow",
                "give each field a C type",
            ));
        }
        Ok(())
    }

    /// A C struct's layout, checked against its `:size`.
    pub(super) fn c_layout(
        &self,
        name: &str,
        fields: Vec<CType>,
        link: &ExternExpr,
    ) -> Result<Arc<CStruct>, Diagnostic> {
        let Some(mut layout) = CStruct::new(name, fields) else {
            return Err(too_big(link.span, name));
        };
        if let Some((size, span)) = link.size
            && size != layout.size as u64
        {
            let placed: Vec<String> = layout
                .fields
                .iter()
                .map(|(field, at)| format!("{at}..{}", at + field.size()))
                .collect();
            return Err(Diagnostic::error(
                Code::BadForm,
                format!("`{name}` is {} bytes, not {size}", layout.size),
            )
            .at(span)
            .label("the size C's header gives")
            .note(format!(
                "its fields sit at bytes {}, aligned to {}",
                placed.join(", "),
                layout.align
            ))
            .help("check each field's type against the C header"));
        }
        if let Some((align, fields)) = &link.c_layout
            && (layout.align != *align || layout.fields.iter().map(|(_, offset)| offset).ne(fields))
        {
            return Err(bad(
                link.span,
                format!("`{name}` has an unsupported C field layout"),
                "import a C record with the target's ordinary field alignment",
            ));
        }
        layout.bit_fields.clone_from(&link.c_bit_fields);
        Ok(Arc::new(layout))
    }

    pub(super) fn check_extern(
        &self,
        contract: &ContractExpr,
        link: &ExternExpr,
        span: Span,
    ) -> Result<(FnType, Link), Diagnostic> {
        let name = &contract.name;
        let ContractKind::Function(params, ret) = &contract.kind else {
            return Err(bad(
                span,
                format!("`{name}` is not a function or a struct"),
                "only a function or struct contract can be extern",
            ));
        };
        if !contract.params.is_empty() {
            return Err(bad(
                span,
                "an extern contract cannot be generic",
                "give each type, as the other language does",
            ));
        }
        if let Some((_, at)) = link.size {
            return Err(bad(
                at,
                "`:size` is for a C struct",
                "put @(extern \"C\" :size N) on a struct's contract",
            ));
        }
        if let Some(count) = link.variadic
            && (link.abi != "C" || count > params.len())
        {
            return Err(bad(
                link.span,
                "invalid variadic C signature",
                "use :variadic N on a C function with at least N parameters",
            ));
        }
        if link.blocking && link.abi != "C" {
            return Err(bad(
                link.span,
                "only a C function can be :blocking",
                "a native that finishes later gives a Chan<T> instead",
            ));
        }
        if link.callback_context.is_some() && !link.header_library {
            return Err(bad(
                link.span,
                "callback contexts require a C header",
                "import the function with (c-function)",
            ));
        }
        match link.abi.as_str() {
            "C" => self.check_c(name, params, ret, link, span),
            "Rust" => self.check_rust(params, ret, link, span),
            other => Err(bad(
                link.span,
                format!("Aba cannot call `{other}`"),
                "extern takes \"C\" or \"Rust\"",
            )),
        }
    }

    fn check_c(
        &self,
        name: &str,
        params: &[ParamText],
        ret: &TypeText,
        link: &ExternExpr,
        span: Span,
    ) -> Result<(FnType, Link), Diagnostic> {
        let help = "write @(extern \"C\"), @(extern \"C\" \"libm\") or @(extern \"C\" \"libm\" \"symbol\")";
        let (library, symbol) = match link.args.as_slice() {
            [] => (None, None),
            [library] => (Some(library.clone()), None),
            [library, symbol] => (Some(library.clone()), Some(symbol.clone())),
            _ => return Err(bad(link.span, "too much text in extern", help)),
        };
        let library = library.filter(|l| !l.is_empty());
        // `str-len` in Aba is `str_len` in C; a module's path is not part of it
        let symbol =
            symbol.unwrap_or_else(|| name.rsplit('/').next().unwrap_or(name).replace('-', "_"));
        let mut c_params = Vec::with_capacity(params.len());
        let mut aba_params = Vec::with_capacity(params.len());
        for (index, param) in params.iter().enumerate() {
            let (c, ty) = match &param.ty {
                TypeText::Function(callback_params, callback_ret, ..) if link.header_library => {
                    let context = link
                        .callback_context
                        .filter(|context| context.callback == index);
                    let mut params = callback_params
                        .iter()
                        .map(|(_, ty)| self.c_type(ty, param.span).map(|(c, _)| c))
                        .collect::<Result<Vec<_>, _>>()?;
                    if let Some(context) = context {
                        params.insert(context.parameter, CType::Ptr);
                    }
                    let (ret, _) = self.c_type(callback_ret, param.span)?;
                    (
                        CType::Callback {
                            params,
                            ret: Box::new(ret),
                            context,
                        },
                        self.resolve(&param.ty, param.span)?,
                    )
                }
                _ => self.c_type(&param.ty, param.span)?,
            };
            let passes_pointer = param.mode == Mode::Mut;
            if c == CType::Void || (passes_pointer && c == CType::Str) {
                return Err(not_for_c(param.span, &written(&param.ty)));
            }
            c_params.push(c);
            aba_params.push(Param {
                mode: param.mode,
                ty,
                source: None,
            });
        }
        let (c_ret, aba_ret) = self.c_type(ret, span)?;
        if c_ret == CType::Bytes {
            return Err(bad(
                span,
                "C cannot give back Bytes",
                "C gives no length: pass a mut Bytes of the size you need, and let C fill it",
            ));
        }
        let function = FnType {
            params: aba_params,
            ret: aba_ret,
            changes: false,
            source: None,
            owns: false,
            once: false,
        };
        let link = Link::C {
            library,
            header_library: link.header_library,
            native_shim: link.native_shim.clone(),
            symbol,
            params: c_params,
            ret: c_ret,
            blocking: link.blocking,
            variadic: link.variadic,
        };
        Ok((function, link))
    }

    fn check_rust(
        &self,
        params: &[ParamText],
        ret: &TypeText,
        link: &ExternExpr,
        span: Span,
    ) -> Result<(FnType, Link), Diagnostic> {
        if link.named_dependency
            && let [_, path] = link.args.as_slice()
        {
            return self.check_crate_function(params, ret, path.clone(), None, span);
        }
        let (native, from_crate) = match link.args.as_slice() {
            // A function of Aba's runtime, which is built with aba, so it
            // has no version: the path says which one.
            [from_crate, path] if from_crate == RUNTIME_CRATE => {
                (runtime_function(path, link.span)?, None)
            }
            // A crate from crates.io: the crate and its version, and the function's path.
            [from_crate, path] => (path.clone(), Some(from_crate.clone())),
            _ => {
                return Err(bad(
                    link.span,
                    "say where the Rust function comes from",
                    RUST_EXTERN_HELP,
                ));
            }
        };
        if let Some(from_crate) = from_crate {
            return self.check_crate_function(params, ret, native, Some(from_crate), span);
        }
        let cannot = |ty: &Type, at: Span| {
            Diagnostic::error(Code::UnknownType, format!("`{ty}` cannot cross to Rust"))
                .at(at)
                .label("not a native type")
                .help("natives take numbers, bool, char, str, Ptr, enums and variants, and Vector, Option and Result of them")
        };
        let mut aba_params = Vec::with_capacity(params.len());
        for param in params {
            let ty = self.resolve(&param.ty, param.span)?;
            if param.mode == Mode::Mut && ty != Type::String {
                return Err(bad(
                    param.span,
                    "a native cannot change its arguments",
                    "give the new value back as the result",
                ));
            }
            // an Aba function the native calls back, while its call runs
            let crosses = match &ty {
                Type::Function(f) => {
                    f.params
                        .iter()
                        .all(|p| p.mode == Mode::Read && native_type(&p.ty, &self.types.borrow()))
                        && native_type(&f.ret, &self.types.borrow())
                }
                other => native_type(other, &self.types.borrow()),
            };
            if !crosses {
                return Err(cannot(&ty, param.span));
            }
            aba_params.push(Param {
                mode: param.mode,
                ty,
                source: None,
            });
        }
        let ret = self.resolve(ret, span)?;
        // a channel a result worked out later arrives on
        let later = matches!(&ret, Type::Chan(item) if native_type(item, &self.types.borrow()));
        if !native_type(&ret, &self.types.borrow()) && !later {
            return Err(cannot(&ret, span));
        }
        let function = FnType {
            params: aba_params,
            ret,
            changes: false,
            source: None,
            owns: false,
            once: false,
        };
        Ok((
            function,
            Link::Rust {
                name: native,
                from_crate: None,
                exact: false,
            },
        ))
    }

    /// A contract bound to a function of a crate from crates.io. Its values cross
    /// as Aba writes them in Rust; rustc checks that the function takes them.
    fn check_crate_function(
        &self,
        params: &[ParamText],
        ret: &TypeText,
        path: String,
        from_crate: Option<String>,
        span: Span,
    ) -> Result<(FnType, Link), Diagnostic> {
        let params = self.params_of(params, &[])?;
        let ret = self.resolve(ret, span)?;
        if from_crate.is_none() {
            self.check_borrow_sources(&params, &ret, span)?;
        }
        let function = FnType {
            params,
            ret,
            changes: false,
            source: None,
            owns: false,
            once: false,
        };
        let link = Link::Rust {
            name: path,
            exact: from_crate.is_none(),
            from_crate,
        };
        Ok((function, link))
    }
}
