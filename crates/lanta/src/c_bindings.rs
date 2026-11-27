//! Resolve named C contracts before the language type checker sees them.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Binder, ContractExpr, ContractKind, ParamText};
use aba_core::types::{CBitField, Mode, TypeText};

use crate::c_headers::{Declaration, Header, HeaderType, LibraryDebug, RecordId, Shim, Signature};

pub(crate) struct CBinding {
    pub(crate) header: Header,
    declaration: Span,
    declarations: RefCell<BTreeMap<String, Declaration>>,
    imported: Rc<RefCell<BTreeMap<RecordId, Imported>>>,
    scalars: Rc<RefCell<BTreeMap<String, String>>>,
    library_debug: LibraryDebug,
    shims: RefCell<Vec<Shim>>,
}

struct Imported {
    aba: String,
    c: String,
    mirror: Option<Mirror>,
}

#[derive(Clone)]
struct Mirror {
    native: String,
    fields: Vec<(String, String)>,
}

impl CBinding {
    pub(crate) fn new(header: Header, declaration: Span, same_header: Option<&Self>) -> Self {
        Self {
            header,
            declaration,
            declarations: RefCell::new(BTreeMap::new()),
            imported: same_header.map_or_else(Rc::default, |binding| Rc::clone(&binding.imported)),
            scalars: same_header.map_or_else(Rc::default, |binding| Rc::clone(&binding.scalars)),
            library_debug: LibraryDebug::default(),
            shims: RefCell::new(Vec::new()),
        }
    }

    fn type_text(&self, ty: &HeaderType) -> Result<TypeText, String> {
        match ty {
            HeaderType::Scalar {
                typedef: Some(alias),
                ..
            } => self
                .scalars
                .borrow()
                .get(alias)
                .map(|name| named(name))
                .ok_or_else(|| missing_type(alias)),
            HeaderType::Scalar { aba, .. } => Ok(named(aba)),
            HeaderType::Record {
                id: RecordId::Opaque(_),
                ..
            } => Err("an opaque C struct cannot cross by value".into()),
            HeaderType::Record { id, name } => self
                .imported
                .borrow()
                .get(id)
                .map(|record| named(&record.aba))
                .ok_or_else(|| missing_type(name)),
            HeaderType::Array(item, length) => Ok(TypeText::Name(
                "Array".into(),
                vec![self.type_text(item)?, TypeText::Number(*length)],
            )),
            HeaderType::Pointer { target, constant } => match pointer_kind(target, *constant) {
                Some(PointerKind::Void) => Ok(named("Ptr")),
                Some(PointerKind::Text) => Ok(named("str")),
                Some(PointerKind::Opaque { id, name }) => self
                    .imported
                    .borrow()
                    .get(id)
                    .map(|record| named(&record.aba))
                    .ok_or_else(|| missing_type(name)),
                None => Err("this C pointer type is unsupported".into()),
            },
            HeaderType::Callback(_) => Err("a C callback must be a function parameter".into()),
        }
    }

    fn c_type_text(&self, ty: &HeaderType) -> Result<String, String> {
        match ty {
            HeaderType::Scalar { c, .. } => Ok(c.clone()),
            HeaderType::Record { id, name } => self
                .imported
                .borrow()
                .get(id)
                .map(|record| record.c.clone())
                .ok_or_else(|| missing_type(name)),
            HeaderType::Pointer { target, constant } => match pointer_kind(target, *constant) {
                Some(PointerKind::Void) => Ok("void *".into()),
                Some(PointerKind::Text) => Ok("const char *".into()),
                Some(PointerKind::Opaque { .. }) => {
                    let target = self.c_type_text(target)?;
                    Ok(format!(
                        "{}{target} *",
                        if *constant { "const " } else { "" }
                    ))
                }
                None => Err("this C pointer type is unsupported".into()),
            },
            _ => Err("this C argument cannot cross the direct C ABI".into()),
        }
    }

    fn mirror(&self, ty: &HeaderType) -> Option<Mirror> {
        let HeaderType::Record { id, .. } = ty else {
            return None;
        };
        self.imported
            .borrow()
            .get(id)
            .and_then(|record| record.mirror.clone())
    }

    fn needs_mirror(&self, ty: &HeaderType) -> bool {
        match ty {
            HeaderType::Array(item, _) => self.needs_mirror(item),
            _ => self.mirror(ty).is_some(),
        }
    }

    fn shim(
        &self,
        signature: &Signature,
        name: &str,
        c_result: &str,
        c_params: &[String],
    ) -> Result<Option<Shim>, String> {
        let result = self.mirror(&signature.result);
        let params: Vec<_> = signature.params.iter().map(|ty| self.mirror(ty)).collect();
        if result.is_none() && params.iter().all(Option::is_none) {
            return Ok(None);
        }
        let render = |generated: &str| {
            let mut source =
                String::from("#pragma pack(push, 0)\n#pragma scalar_storage_order default\n");
            let mut abi_parameters = Vec::new();
            let mut call_parameters = Vec::new();
            let mut locals = String::new();
            for (index, (ty, mirror)) in c_params.iter().zip(&params).enumerate() {
                let arg = format!("aba_arg_{index}");
                match mirror {
                    Some(mirror) => {
                        let neutral = format!("{generated}_input_{index}");
                        source.push_str(&mirror.declaration(&neutral));
                        abi_parameters.push(format!("{neutral} {arg}"));
                        let native = format!("aba_native_{index}");
                        locals.push_str(&format!("    {} {native} = {{0}};\n", mirror.native));
                        locals.push_str(&mirror.copy_fields(&native, &arg));
                        call_parameters.push(native);
                    }
                    None => {
                        let declaration = if ty.contains("(*)") {
                            ty.replace("(*)", &format!("(*{arg})"))
                        } else {
                            format!("{ty} {arg}")
                        };
                        abi_parameters.push(declaration);
                        call_parameters.push(arg);
                    }
                }
            }
            let call = format!("{name}({})", call_parameters.join(", "));
            let (result_type, finish) = match &result {
                Some(mirror) => {
                    let neutral = format!("{generated}_result");
                    source.push_str(&mirror.declaration(&neutral));
                    let finish = format!(
                        "    {} aba_result = {call};\n    {neutral} aba_converted = {{0}};\n{}    return aba_converted;\n",
                        mirror.native,
                        mirror.copy_fields("aba_converted", "aba_result")
                    );
                    (neutral, finish)
                }
                None if c_result == "void" => ("void".to_owned(), format!("    {call};\n")),
                None => (c_result.to_owned(), format!("    return {call};\n")),
            };
            source.push_str("#pragma pack(pop)\n");
            let abi_parameters = if abi_parameters.is_empty() {
                "void".to_owned()
            } else {
                abi_parameters.join(", ")
            };
            source.push_str(&format!(
                "{result_type} {generated}({abi_parameters}) {{\n{locals}{finish}}}\n"
            ));
            source
        };
        self.header.compile_shim(render).map(Some)
    }

    fn callback_type(
        &self,
        signature: &Signature,
        context: Option<usize>,
    ) -> Result<TypeText, String> {
        let value = |ty: &HeaderType| -> Result<TypeText, String> {
            if self.needs_mirror(ty) {
                return Err("C callbacks with bit-field records by value are unsupported".into());
            }
            let text = self.type_text(ty)?;
            if text == named("str") {
                return Err("C text in a callback signature is unsupported".into());
            }
            Ok(text)
        };
        let params = signature
            .params
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != context)
            .map(|(_, ty)| Ok((Mode::Read, value(ty)?)))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(TypeText::Function(
            params,
            Box::new(value(&signature.result)?),
            context.is_some(),
            None,
            false,
            false,
        ))
    }

    fn c_parameter_text(&self, ty: &HeaderType) -> Result<String, String> {
        let HeaderType::Callback(signature) = ty else {
            return self.c_type_text(ty);
        };
        let result = self.c_type_text(&signature.result)?;
        let params = signature
            .params
            .iter()
            .map(|ty| self.c_type_text(ty))
            .collect::<Result<Vec<_>, _>>()?;
        let params = if params.is_empty() {
            "void".to_owned()
        } else {
            params.join(", ")
        };
        Ok(format!("{result} (*)({params})"))
    }

    pub(crate) fn resolve(
        &self,
        contract: &mut ContractExpr,
    ) -> Result<Option<RecordId>, Diagnostic> {
        let Some(link) = &mut contract.link else {
            return Ok(None);
        };
        let at = link.span;
        let diagnostic = |why| Diagnostic::error(Code::BadForm, why).at(at);
        let [_, symbol] = &link.args[..] else {
            return Err(diagnostic(
                "a C binding needs a dependency and a C declaration".into(),
            ));
        };
        let failure = |why| diagnostic(format!("cannot import C declaration `{symbol}`: {why}"));
        if link.size.is_some() || link.variadic.is_some() {
            return Err(failure(
                "its signature and layout come from the C compiler".to_owned(),
            ));
        }
        match &contract.kind {
            ContractKind::CHeaderType => {
                if link.callback_context.is_some() {
                    return Err(failure(
                        ":callback-context applies to C functions".to_owned(),
                    ));
                }
                if link.blocking {
                    return Err(failure(":blocking applies to functions".to_owned()));
                }
                let cached = self.declarations.borrow().get(symbol).cloned();
                let declaration = match cached {
                    Some(declaration) => declaration,
                    None => {
                        let declaration = self.header.declaration(symbol).map_err(failure)?;
                        self.declarations
                            .borrow_mut()
                            .insert(symbol.clone(), declaration.clone());
                        declaration
                    }
                };
                let record = match declaration {
                    Declaration::Record(record) => record,
                    Declaration::Scalar(aba) => {
                        self.scalars
                            .borrow_mut()
                            .insert(symbol.clone(), contract.name.clone());
                        contract.kind = ContractKind::Alias(named(aba));
                        contract.link = None;
                        return Ok(None);
                    }
                };
                if let Some(previous) = self.imported.borrow().get(&record.id)
                    && previous.aba != contract.name
                {
                    contract.kind = ContractKind::Alias(named(&previous.aba));
                    contract.link = None;
                    return Ok(None);
                }
                if matches!(record.id, RecordId::Opaque(_)) {
                    contract.kind = ContractKind::CHeaderHandle;
                    self.imported.borrow_mut().insert(
                        record.id.clone(),
                        Imported {
                            aba: contract.name.clone(),
                            c: symbol.clone(),
                            mirror: None,
                        },
                    );
                    contract.link = None;
                    return Ok(Some(record.id));
                }
                if record
                    .fields
                    .iter()
                    .any(|field| self.needs_mirror(&field.ty))
                {
                    return Err(failure(
                        "a nested C bit-field record is unsupported".to_owned(),
                    ));
                }
                let mut bits = Vec::new();
                let mut fields = Vec::new();
                for field in &record.fields {
                    let bit_field = field
                        .bits
                        .map(|(width, _)| {
                            let HeaderType::Scalar { aba, .. } = field.ty else {
                                return Err("expected an integer C bit-field".to_owned());
                            };
                            let width = u8::try_from(width)
                                .ok()
                                .filter(|width| (1..=64).contains(width))
                                .ok_or("unsupported C bit-field width")?;
                            if aba == "bool" && width == 1 {
                                return Ok(None);
                            }
                            if !matches!(aba.as_bytes().first(), Some(b'i' | b'u')) {
                                return Err("expected an integer C bit-field".to_owned());
                            }
                            Ok(Some(CBitField {
                                width,
                                signed: aba.starts_with('i'),
                            }))
                        })
                        .transpose()
                        .map_err(failure)?
                        .flatten();
                    bits.push(bit_field);
                    fields.push(Binder {
                        name: field.name.clone(),
                        ty: Some(self.type_text(&field.ty).map_err(failure)?),
                        span: at,
                    });
                }
                let mirror = if record.fields.iter().any(|field| field.bits.is_some()) {
                    let fields = record
                        .fields
                        .iter()
                        .map(|field| {
                            self.c_type_text(&field.ty)
                                .map(|ty| (field.name.clone(), ty))
                        })
                        .collect::<Result<_, _>>()
                        .map_err(failure)?;
                    link.c_bit_fields = bits;
                    Some(Mirror {
                        native: symbol.clone(),
                        fields,
                    })
                } else {
                    link.size = Some((record.size as u64, at));
                    link.c_layout = Some((
                        record.align,
                        record.fields.iter().map(|field| field.offset).collect(),
                    ));
                    None
                };
                contract.kind = ContractKind::Struct(fields);
                self.imported.borrow_mut().insert(
                    record.id.clone(),
                    Imported {
                        aba: contract.name.clone(),
                        c: symbol.clone(),
                        mirror,
                    },
                );
                link.args.clear();
                link.named_dependency = false;
                return Ok(Some(record.id));
            }
            ContractKind::CHeaderFunction => {
                if !contract.unsafe_call {
                    return Err(failure(
                        "mark the raw C contract @unsafe and expose a safe wrapper".to_owned(),
                    ));
                }
                let signature = self.header.function(symbol).map_err(failure)?;
                self.header
                    .check_export(symbol, &signature, &self.library_debug)
                    .map_err(|why| Diagnostic::error(Code::BadForm, why).at(self.declaration))?;
                let context = link.callback_context;
                if let Some(context) = context {
                    let valid = match signature.params.get(context.callback) {
                        Some(HeaderType::Callback(callback)) => {
                            void_pointer(signature.params.get(context.argument))
                                && void_pointer(callback.params.get(context.parameter))
                        }
                        _ => false,
                    };
                    if !valid {
                        return Err(failure(":callback-context must identify a callback and a void * slot in each C signature".to_owned()));
                    }
                    if context.argument < context.callback {
                        link.callback_context.as_mut().unwrap().callback -= 1;
                    }
                }
                let params = signature
                    .params
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !context.is_some_and(|context| context.argument == *index))
                    .map(|(index, ty)| {
                        let callback_context = context.filter(|context| context.callback == index);
                        let ty = match ty {
                            HeaderType::Callback(callback) => {
                                if link.blocking {
                                    return Err(failure(
                                        ":blocking is incompatible with same-thread C callbacks"
                                            .to_owned(),
                                    ));
                                }
                                self.callback_type(
                                    callback,
                                    callback_context.map(|context| context.parameter),
                                )
                            }
                            other => self.type_text(other),
                        }
                        .map_err(failure)?;
                        Ok(ParamText {
                            ty,
                            mode: if callback_context.is_some() {
                                Mode::Own
                            } else {
                                Mode::Read
                            },
                            source: None,
                            span: at,
                        })
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let result = self.type_text(&signature.result).map_err(failure)?;
                let c_params = signature
                    .params
                    .iter()
                    .map(|ty| self.c_parameter_text(ty))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(failure)?;
                let c_result = self.c_type_text(&signature.result).map_err(failure)?;
                self.header
                    .check_signature(symbol, &c_result, &c_params)
                    .map_err(failure)?;
                if let Some(shim) = self
                    .shim(&signature, symbol, &c_result, &c_params)
                    .map_err(failure)?
                {
                    link.native_shim = Some(shim.path().to_string_lossy().into_owned());
                    link.args[1] = shim.symbol.clone();
                    self.shims.borrow_mut().push(shim);
                }
                contract.kind = ContractKind::Function(params, result);
                link.args[0] = self.header.library.to_string_lossy().into_owned();
                link.header_library = true;
                link.named_dependency = false;
            }
            _ => {
                return Err(failure(
                    "use (c-type) or (c-function) in the contract".to_owned(),
                ));
            }
        }
        Ok(None)
    }
}

impl Mirror {
    fn declaration(&self, name: &str) -> String {
        let fields = self
            .fields
            .iter()
            .map(|(field, ty)| format!("    {ty} {field};\n"))
            .collect::<String>();
        format!("typedef struct {{\n{fields}}} {name};\n")
    }

    fn copy_fields(&self, into: &str, from: &str) -> String {
        self.fields
            .iter()
            .map(|(field, _)| format!("    {into}.{field} = {from}.{field};\n"))
            .collect()
    }
}

fn named(name: &str) -> TypeText {
    TypeText::Name(name.into(), Vec::new())
}

fn missing_type(name: &str) -> String {
    format!("C type `{name}` is not imported; add its (c-type) contract")
}

enum PointerKind<'a> {
    Void,
    Text,
    Opaque { id: &'a RecordId, name: &'a str },
}

fn pointer_kind(target: &HeaderType, constant: bool) -> Option<PointerKind<'_>> {
    match (target, constant) {
        (HeaderType::Scalar { aba: "nil", .. }, false) => Some(PointerKind::Void),
        (HeaderType::Scalar { c, .. }, true) if c == "char" => Some(PointerKind::Text),
        (
            HeaderType::Record {
                id: id @ RecordId::Opaque(_),
                name,
            },
            _,
        ) => Some(PointerKind::Opaque { id, name }),
        _ => None,
    }
}

fn void_pointer(ty: Option<&HeaderType>) -> bool {
    matches!(ty, Some(HeaderType::Pointer { target, constant: false })
        if matches!(target.as_ref(), HeaderType::Scalar { aba: "nil", .. }))
}
