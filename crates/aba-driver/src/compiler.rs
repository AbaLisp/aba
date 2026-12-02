//! Gathers Aba source, checks it, and produces generated Rust.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use aba_core::errors::ambiguous::Ambiguous;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Diagnostic};
use aba_core::errors::span::{Sources, Span};
use aba_core::lower::Command;
use aba_core::macros::{self, Macros};
use aba_core::trees::ast::{ContractKind, Expr, ExprKind};
use aba_core::trees::form::Form;
use aba_core::types::Type;
use type_checker::{BUILTINS, COMMANDS, Checked, Checker, FORMS, Plan};

use crate::annotations::{self, Annotations};
use crate::c_bindings::CBinding;
use crate::dependencies::{self, Declared};
use crate::events::{Event, Outcome};
use crate::source::{FileSources, SourceLoader};
use crate::stdlib;
use crate::toolchain::c::{Header, NativeArtifacts, RecordId};

mod declarations;
mod modules;

use declarations::Prepared;
use modules::ModuleLoading;

/// The diagnostic is boxed so a result stays small.
pub(crate) enum Stop {
    Panic(Box<Diagnostic>),
}

impl Stop {
    pub fn panic(diagnostic: Diagnostic) -> Stop {
        Stop::Panic(Box::new(diagnostic))
    }
}

fn contract_file_error(span: Span) -> Diagnostic {
    Diagnostic::error(Code::BadForm, "a contract file holds only contracts")
        .at(span)
        .label("not a contract, trait, import or custom annotation definition")
        .help("put definitions in the module itself, beside this file")
}

/// Generated code and the native inputs that its linker may still need.
pub struct CompiledSource {
    generated: aba_rust_codegen::Emitted,
    _artifacts: NativeArtifacts,
}

impl CompiledSource {
    pub fn generated(&self) -> &aba_rust_codegen::Emitted {
        &self.generated
    }

    pub(crate) fn take_c_header(&mut self) -> Option<String> {
        self.generated.c_header.take()
    }
}

pub struct Compiler {
    pub(crate) sources: Sources,
    pub(crate) checker: Checker,
    modules: ModuleLoading,
    macros: Macros,
    annotations: Annotations,
    mode: CompileMode,
    expansions: Vec<macros::Expansion>,
    rust_dependencies: HashMap<(usize, String), String>,
    c_dependencies: HashMap<(usize, String), CBinding>,
    c_types: HashMap<(Header, RecordId), Type>,
    artifacts: NativeArtifacts,
    /// Whether the type checker refused the last form, before it did anything.
    check_failed: bool,
    /// Set by `check_source`: a form of the source that is refused does not
    /// end the check. Its problem is kept here and the next form is taken.
    kept_going: Option<KeptGoing>,
    /// Type contracts that ran with the last form, ahead of their place in the file.
    early_run: Vec<String>,
    /// Set while a program is gathered to be written as Rust: each form
    /// the checker accepts is added to it, and nothing runs.
    pub(crate) program: Option<aba_rust_codegen::Program>,
    /// Where each form of the entry being taken ends in the program.
    pub(crate) entered: Vec<usize>,
    /// What the forms of the entry being taken say without running: a
    /// contract's head, a name bound. Each is shown once its form has run.
    pub(crate) said: Vec<Said>,
}

/// What a check that keeps going has found so far.
#[derive(Default)]
struct KeptGoing {
    problems: Vec<Diagnostic>,
    /// The names the refused forms would have defined. A later problem
    /// that names one is that failure again, and is left out.
    undefined: Vec<String>,
}

/// The name a top-level form defines: `double` in `(def double ...)`,
/// `(contract double<T> ...)` and `@public (trait double ...)`.
fn defined_name(form: &Form) -> Option<String> {
    use aba_core::trees::form::FormKind;
    let mut form = form;
    while let FormKind::Annotated(_, inner) = &form.kind {
        form = inner;
    }
    let FormKind::List(items) = &form.kind else {
        return None;
    };
    let [head, name, ..] = items.as_slice() else {
        return None;
    };
    let (FormKind::Symbol(head), FormKind::Symbol(name)) = (&head.kind, &name.kind) else {
        return None;
    };
    let defines = matches!(
        head.as_str(),
        "def" | "var" | "contract" | "trait" | "defmacro" | "defannotation"
    );
    let bare = name.split([':', '<']).next().unwrap_or(name);
    (defines && !bare.is_empty()).then(|| bare.to_string())
}

/// Whether `form` is an `import` or a `use`, under any annotations.
fn is_import(form: &Form) -> bool {
    use aba_core::trees::form::FormKind;
    let mut form = form;
    while let FormKind::Annotated(_, inner) = &form.kind {
        form = inner;
    }
    matches!(&form.kind, FormKind::List(items)
        if matches!(items.first().map(|head| &head.kind),
            Some(FormKind::Symbol(head)) if head == "import" || head == "use"))
}

/// Whether `diagnostic` names `name`, as Aba writes a name: in backquotes.
fn names(diagnostic: &Diagnostic, name: &str) -> bool {
    let quoted = format!("`{name}`");
    let parts = [&diagnostic.label, &diagnostic.note, &diagnostic.help];
    diagnostic.headline.contains(&quoted)
        || parts
            .into_iter()
            .flatten()
            .any(|part| part.contains(&quoted))
}

#[derive(Clone, Copy)]
enum CompileMode {
    File,
    Eval,
    Session,
}

impl CompileMode {
    fn uses_script_rules(self) -> bool {
        matches!(self, Self::File | Self::Eval)
    }

    fn checker(self) -> Checker {
        let mut checker = Checker::default();
        if self.uses_script_rules() {
            checker.default_integer = Type::I32;
            checker.v1_scripts = true;
        }
        checker
    }
}

/// Something a form says without running, and where the form ends in the
/// program: it is shown once everything before that has run.
pub(crate) struct Said {
    pub(crate) ends_at: usize,
    pub(crate) event: Event,
}
fn is_constant(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::UInt(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::Str(_)
        | ExprKind::Nil => true,
        ExprKind::Vector(items)
        | ExprKind::GrowableVector(items)
        | ExprKind::Dictionary(items)
        | ExprKind::Tuple(items) => items.iter().all(is_constant),
        ExprKind::StructLiteral(fields) => fields.iter().skip(1).step_by(2).all(is_constant),
        _ => false,
    }
}

fn contract_name(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Contract(contract) => contract.name.clone(),
        _ => String::new(),
    }
}

impl Compiler {
    fn new(roots: Vec<PathBuf>, loader: impl SourceLoader + 'static, mode: CompileMode) -> Self {
        Self {
            sources: Sources::new(),
            checker: mode.checker(),
            modules: ModuleLoading::new(roots, loader),
            macros: Macros::default(),
            annotations: Annotations::default(),
            mode,
            expansions: Vec::new(),
            rust_dependencies: HashMap::new(),
            c_dependencies: HashMap::new(),
            c_types: HashMap::new(),
            artifacts: NativeArtifacts::default(),
            check_failed: false,
            kept_going: None,
            early_run: Vec::new(),
            program: Some(aba_rust_codegen::Program::new()),
            entered: Vec::new(),
            said: Vec::new(),
        }
    }

    pub fn for_sources(roots: Vec<PathBuf>, loader: impl SourceLoader + 'static) -> Self {
        Self::new(roots, loader, CompileMode::File)
    }

    pub fn for_files() -> Self {
        Self::for_sources(stdlib::roots(), FileSources)
    }

    pub(crate) fn for_evaluation(roots: Vec<PathBuf>) -> Self {
        Self::new(roots, FileSources, CompileMode::Eval)
    }

    pub(crate) fn for_session(roots: Vec<PathBuf>) -> Self {
        Self::new(roots, FileSources, CompileMode::Session)
    }

    fn reset_program(&mut self) {
        self.checker = self.mode.checker();
        self.macros = Macros::default();
        self.annotations = Annotations::default();
        self.modules.reset();
        self.rust_dependencies.clear();
        self.c_dependencies.clear();
        self.c_types.clear();
        self.expansions.clear();
        self.early_run.clear();
        self.program = Some(aba_rust_codegen::Program::new());
        self.artifacts = NativeArtifacts::default();
    }

    pub(crate) fn reset_evaluation(&mut self) {
        self.reset_program();
    }

    fn gather_source(&mut self, source: &str, id: usize, events: &mut dyn FnMut(Event)) -> Outcome {
        if let Some(Err(error)) = aba_core::reader::forms(source, id).find(Result::is_err) {
            events(Event::Failure(error));
            return Outcome::Failed;
        }
        match self.run_forms(source, id, None, events) {
            Ok(()) => Outcome::Ran,
            Err(Stop::Panic(diagnostic)) => {
                events(Event::Failure(*diagnostic));
                Outcome::Failed
            }
        }
    }

    fn collect_dependencies(&mut self, source: &str, id: usize) -> Result<(), Stop> {
        for form in aba_core::reader::forms(source, id) {
            let form = form.map_err(Stop::panic)?;
            let Some(declaration) = dependencies::declaration(&form) else {
                continue;
            };
            let (alias, declared) = declaration.map_err(Stop::panic)?;
            let key = (id, alias.to_string());
            if self.rust_dependencies.contains_key(&key) || self.c_dependencies.contains_key(&key) {
                return Err(Stop::panic(
                    Diagnostic::error(
                        Code::AlreadyDefined,
                        format!("dependency `{alias}` is declared twice"),
                    )
                    .at(form.span),
                ));
            }
            let mut dependency = match declared {
                Declared::Rust(dependency) => dependency,
                Declared::C(dependency) => {
                    let directory = self.directory();
                    let header = dependency.resolve(directory).map_err(|why| {
                        Stop::panic(Diagnostic::error(Code::BadForm, why).at(form.span))
                    })?;
                    let same_header =
                        self.c_dependencies
                            .iter()
                            .find_map(|((source, _), binding)| {
                                (*source == id && binding.header == header).then_some(binding)
                            });
                    let binding = CBinding::new(header, form.span, same_header);
                    self.c_dependencies.insert(key, binding);
                    continue;
                }
            };
            if let Some(path) = dependency.path.as_mut() {
                let directory = self.directory();
                let joined = directory.join(&*path);
                *path = self.modules.canonicalize(&joined).map_err(|error| {
                    Stop::panic(
                        Diagnostic::error(
                            Code::BadForm,
                            format!("cannot locate Rust crate at `{}`", joined.display()),
                        )
                        .at(form.span)
                        .help(error.to_string()),
                    )
                })?;
            }
            if let Some(program) = &mut self.program {
                self.rust_dependencies
                    .insert(key, program.add_dependency(dependency));
            }
        }
        Ok(())
    }

    fn resolve_extern_dependency(
        &self,
        expr: &mut Expr,
    ) -> Result<Option<(Header, RecordId)>, Diagnostic> {
        let ExprKind::Contract(contract) = &mut expr.kind else {
            return Ok(None);
        };
        let Some(link) = contract.link.as_mut().filter(|link| link.named_dependency) else {
            return Ok(None);
        };
        if link.abi == "C" {
            let Some(alias) = link.args.first() else {
                return Err(
                    Diagnostic::error(Code::BadForm, "a C extern needs a dependency name")
                        .at(link.span),
                );
            };
            let binding = self
                .c_dependencies
                .get(&(link.span.source, alias.clone()))
                .ok_or_else(|| {
                    Diagnostic::error(
                        Code::UnknownName,
                        format!("no C dependency named `{alias}` in this file"),
                    )
                    .at(link.span)
                })?;
            let Some(record) = binding.resolve(contract, &self.artifacts)? else {
                return Ok(None);
            };
            let key = (binding.header.clone(), record);
            if let Some(existing) = self.c_types.get(&key).filter(|ty| self.has_c_type(ty)) {
                contract.kind = ContractKind::CHeaderAlias(existing.clone());
                contract.link = None;
                return Ok(None);
            }
            return Ok(Some(key));
        }
        let [alias, path] = link.args.as_mut_slice() else {
            return Err(Diagnostic::error(
                Code::BadForm,
                "a Rust extern needs a dependency name and a path",
            )
            .at(link.span));
        };
        let root = self
            .rust_dependencies
            .get(&(link.span.source, alias.clone()))
            .map(String::as_str)
            .or_else(|| (alias == "std").then_some("std"))
            .ok_or_else(|| {
                Diagnostic::error(
                    Code::UnknownName,
                    format!("no Rust dependency named `{alias}` in this file"),
                )
                .at(link.span)
            })?;
        if !dependencies::is_rust_path(path) {
            return Err(
                Diagnostic::error(Code::BadForm, "a Rust extern needs a Rust item path")
                    .at(link.span),
            );
        }
        *path = format!("{root}::{path}");
        Ok(None)
    }

    fn has_c_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Struct(def) => self
                .checker
                .structs
                .get(&def.name)
                .is_some_and(|current| std::rc::Rc::ptr_eq(def, current)),
            Type::Handle(def) => self
                .checker
                .handles
                .get(&def.name)
                .is_some_and(|current| std::rc::Rc::ptr_eq(def, current)),
            _ => false,
        }
    }

    pub(crate) fn program_len(&self) -> usize {
        self.program
            .as_ref()
            .map_or(0, aba_rust_codegen::Program::len)
    }

    /// A form that names a type whose contract comes later is checked with that contract,
    /// which then runs ahead of its place: two types may hold each other.
    pub(crate) fn run_forms(
        &mut self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        limit: Option<usize>,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        self.collect_dependencies(source, id)?;
        // the forms that ran ahead of their place
        let mut early: Vec<usize> = Vec::new();
        // a form of the entry itself, not of a module it imports
        let entry = !matches!(self.mode, CompileMode::File) && !self.modules.is_importing();
        for (index, form) in aba_core::reader::forms(source, id).enumerate() {
            let form = form.expect("the same text read the same way a moment ago");
            if limit.is_some_and(|limit| index >= limit) {
                break;
            }
            if early.contains(&index) {
                if entry {
                    self.entered.push(self.program_len());
                }
                continue;
            }
            let mut made: Vec<Event> = Vec::new();
            let ran = match entry {
                true => self.run_form(&form, &mut |event| made.push(event)),
                false => self.run_form(&form, events),
            };
            let Err(stop) = ran else {
                if entry {
                    self.note_entered(made);
                }
                continue;
            };
            // only a form the checker refused has done nothing yet
            let unknown = self.checker.take_unknown_type();
            let later = match unknown.filter(|_| self.check_failed) {
                Some(name) => self.later_types(source, id, index, &name, &early)?,
                None => Vec::new(),
            };
            if later.is_empty() {
                self.keep_going(stop, &form)?;
                continue;
            }
            let (places, contracts): (Vec<usize>, Vec<Expr>) = later.into_iter().unzip();
            let names: Vec<String> = contracts.iter().map(contract_name).collect();
            self.checker.expect_later(contracts);
            let mut made: Vec<Event> = Vec::new();
            let again = match entry {
                true => self
                    .run_form(&form, &mut |event| made.push(event))
                    .map(|()| self.note_entered(made)),
                false => self.run_form(&form, events),
            };
            if let Err(stop) = again {
                self.keep_going(stop, &form)?;
                continue;
            }
            for name in std::mem::take(&mut self.early_run) {
                if let Some(at) = names.iter().position(|other| *other == name) {
                    early.push(places[at]);
                }
            }
        }
        Ok(())
    }

    /// Takes the problem that refused `form`. A check that keeps going
    /// keeps it and gives `Ok`, so the next form is taken, unless `form`
    /// is inside a module being imported: an import that fails still ends
    /// there, and the importing form is the one refused. A refused import
    /// ends the check too: every use of the module after it would be
    /// refused for that one reason.
    fn keep_going(&mut self, stop: Stop, form: &Form) -> Result<(), Stop> {
        let importing = self.modules.is_importing() || is_import(form);
        let Some(kept) = self.kept_going.as_mut().filter(|_| !importing) else {
            return Err(stop);
        };
        let Stop::Panic(diagnostic) = stop;
        let repeated = kept.undefined.iter().any(|name| names(&diagnostic, name));
        kept.undefined.extend(defined_name(form));
        if !repeated {
            kept.problems.push(*diagnostic);
        }
        Ok(())
    }

    fn note_entered(&mut self, made: Vec<Event>) {
        let ends_at = self.program_len();
        self.entered.push(ends_at);
        for event in made {
            self.said.push(Said { ends_at, event });
        }
    }

    fn later_types(
        &mut self,
        source: &str,
        id: aba_core::errors::span::SourceId,
        index: usize,
        name: &str,
        early: &[usize],
    ) -> Result<Vec<(usize, Expr)>, Stop> {
        let mut annotations = self.annotations.clone();
        let mut sites = Vec::new();
        let mut found = Vec::new();
        for (at, form) in aba_core::reader::forms(source, id)
            .enumerate()
            .skip(index + 1)
        {
            let Ok(form) = form else { break };
            if early.contains(&at) {
                continue;
            }
            // Lookahead sees definitions in source order without making them
            // visible to normal checking before their written position.
            if let Some((definition, entries)) = annotations::definition(&form) {
                let _ = annotations.define(&self.checker, definition, entries);
                continue;
            }
            if macros::is_definition(&form) {
                continue;
            }
            match self.prepare_form(&form, &annotations, &mut sites, Some(name)) {
                Ok(Prepared::Expression { expr, .. }) => found.push((at, expr)),
                Err((error, true)) => {
                    self.expansions.extend(sites);
                    return Err(Stop::panic(self.with_macro_template(error)));
                }
                _ => {}
            }
        }
        if found.iter().any(|(_, expr)| contract_name(expr) == name) {
            self.expansions.extend(sites);
            return Ok(found);
        }
        Ok(Vec::new())
    }

    pub(crate) fn with_macro_template(&self, diagnostic: Diagnostic) -> Diagnostic {
        let Some(expansion) = self
            .expansions
            .iter()
            .rev()
            .find(|site| Some(site.expanded) == diagnostic.span)
        else {
            return diagnostic;
        };
        let template = self.sources.position(expansion.template);
        let path = self.sources.name(expansion.template.source);
        let context = format!(
            "macro template at {path}:{}:{}",
            template.line, template.column
        );
        let note = match &diagnostic.note {
            Some(note) => format!("{note}\n{context}"),
            None => context,
        };
        diagnostic.note(note)
    }

    fn run_form(&mut self, form: &Form, events: &mut dyn FnMut(Event)) -> Result<(), Stop> {
        self.check_failed = false;
        if dependencies::declaration(form).is_some() {
            return Ok(());
        }
        if macros::is_definition(form) && !self.modules.in_contract_file() {
            return self.define_macro(form, events);
        }
        let mut sites = Vec::new();
        let prepared = self.prepare_form(form, &self.annotations, &mut sites, None);
        self.expansions.extend(sites);
        let (mut expr, c_type) = match prepared {
            Ok(Prepared::Expression { expr, c_type }) => (expr, c_type),
            Ok(Prepared::AnnotationDefinition(form)) => {
                let (definition, entries) =
                    annotations::definition(&form).expect("a prepared annotation definition");
                let name = self
                    .annotations
                    .define(&self.checker, definition, entries)
                    .map_err(|error| Stop::panic(self.with_macro_template(error)))?;
                events(Event::Contract(format!("(defannotation {name})")));
                return Ok(());
            }
            Ok(Prepared::Command(command, span)) => return self.run_command(command, span, events),
            Ok(Prepared::Ignored) => unreachable!("only lookahead skips prepared forms"),
            Err((error, _)) => return Err(Stop::panic(self.with_macro_template(error))),
        };
        if self.mode.uses_script_rules()
            && self.modules.is_importing()
            && let ExprKind::Def {
                value,
                mutable,
                storage,
                ..
            } = &mut expr.kind
            && !matches!(value.kind, ExprKind::Fn(_))
        {
            if *mutable || !is_constant(value) {
                return Err(Stop::panic(
                    Diagnostic::error(
                        Code::BadForm,
                        "imported module values must be compile-time constants",
                    )
                    .at(expr.span)
                    .help("put runtime initialization inside a function and call it explicitly"),
                ));
            }
            storage.static_at.get_or_insert(expr.span);
            storage.lazy_at.get_or_insert(expr.span);
        }
        match &expr.kind {
            ExprKind::Import(import) => return self.import(import, expr.span, events),
            ExprKind::Def { binder, .. } => self.not_a_macro(&binder.name, binder.span)?,
            ExprKind::Contract(contract) => self.not_a_macro(&contract.name, expr.span)?,
            _ => {}
        }
        let mut checked = match self.checker.check_top(&expr) {
            Ok(checked) => checked,
            Err(error) => {
                self.check_failed = true;
                return Err(Stop::panic(self.with_macro_template(error)));
            }
        };
        // a type contract from later in the file that this form named runs
        // here, ahead of its place
        self.early_run.clear();
        for (name, plan) in std::mem::take(&mut checked.early) {
            self.not_a_macro(&name, expr.span)?;
            let early = Checked {
                plan,
                instances: Vec::new(),
                early: Vec::new(),
            };
            self.finish_form(expr.span, early, events)?;
            self.early_run.push(name);
        }
        let imported = match (c_type, &checked.plan) {
            (Some(key), Plan::Contract(_, info, _)) => Some((key, info.ty.clone())),
            _ => None,
        };
        self.finish_form(expr.span, checked, events)?;
        if let Some((key, ty)) = imported {
            self.c_types.insert(key, ty);
        }
        Ok(())
    }

    fn gather_form(
        &mut self,
        span: Span,
        checked: &Checked,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let imported_action = self.mode.uses_script_rules()
            && self.modules.is_importing()
            && matches!(checked.plan, Plan::Value { .. });
        if imported_action {
            // Checking the action may have instantiated a shared generic that a
            // caller also uses. Keep those definitions without emitting the action.
            if let Some(program) = &mut self.program {
                program.add_copies(&checked.instances);
            }
            return Ok(());
        }
        if let Some(program) = &mut self.program {
            program.add(checked, span);
        }
        match &checked.plan {
            Plan::Contract(key, info, _) => {
                self.modules.record_contract(key, info);
                events(Event::Contract(info.head.clone()));
            }
            Plan::GenericImpl(generic) => events(Event::Contract(generic.head.clone())),
            Plan::Impl(plan) => events(Event::Contract(plan.head.clone())),
            Plan::Define { name, info, .. } => {
                events(match (&info.ty, self.checker.contracts.get(name)) {
                    (Type::Function(_), Some(contract)) => Event::Contract(contract.head.clone()),
                    (ty, _) => Event::Binding {
                        name: name.clone(),
                        ty: ty.to_string(),
                    },
                });
            }
            Plan::Generic { name, .. } => {
                if let Some(head) = self.contract_head(name) {
                    events(Event::Contract(head));
                }
            }
            // A trait's head is said once its defaults pass, below, and
            // a value is shown by the program as it runs.
            Plan::Trait(..) | Plan::Value { .. } => {}
        }
        self.checker.apply(checked);
        let Plan::Trait(definition, head, _) = &checked.plan else {
            return Ok(());
        };
        match self.checker.check_defaults(&definition.name) {
            Ok(copies) => {
                if let Some(program) = &mut self.program {
                    program.add_copies(&copies);
                }
                events(Event::Contract(head.clone()));
                Ok(())
            }
            Err(error) => {
                self.checker.drop_trait(&definition.name);
                Err(Stop::panic(error))
            }
        }
    }

    fn finish_form(
        &mut self,
        span: Span,
        checked: Checked,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        self.gather_form(span, &checked, events)
    }

    fn run_command(
        &mut self,
        command: Command,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        if self.modules.in_contract_file() {
            return Err(Stop::panic(contract_file_error(span)));
        }
        match command {
            Command::Doc(name, at) => {
                let key = self.macro_key(&name).map_err(|a| Stop::panic(a.at(at)))?;
                let text = match key.and_then(|key| self.macros.get(&key)) {
                    Some(found) if !self.is_form(&name) => found
                        .doc
                        .clone()
                        .unwrap_or(format!("`{name}` has no doc string.")),
                    _ => self.checker.doc(&name, at).map_err(Stop::panic)?,
                };
                events(Event::Text(text));
            }
            Command::Explain(code, at) => match Code::parse(&code) {
                Some(found) => events(Event::Text(found.explanation().to_string())),
                None => {
                    return Err(Stop::panic(
                        Diagnostic::error(
                            Code::UnknownCode,
                            format!("unknown error code `{code}`"),
                        )
                        .at(at)
                        .label("no error has this code")
                        .help("codes look like E0001"),
                    ));
                }
            },
        }
        Ok(())
    }

    /// `(defmacro ...)`: the macro is used from the next form on.
    fn define_macro(&mut self, form: &Form, events: &mut dyn FnMut(Event)) -> Result<(), Stop> {
        let (name, mut found) = Macros::read(form).map_err(Stop::panic)?;
        // stored as the module's names are, so only an import reaches it
        let key = match self.checker.module() {
            Some(module) => format!("{module}/{name}"),
            None => name.clone(),
        };
        let built_in = self.is_form(&name) || BUILTINS.iter().any(|(b, _)| *b == name);
        let defined =
            self.checker.contracts.contains_key(&key) || self.checker.globals.contains_key(&key);
        if built_in || defined {
            let what = if defined { "defined" } else { "built in" };
            return Err(Stop::panic(
                Diagnostic::error(Code::AlreadyDefined, format!("`{name}` is already {what}"))
                    .at(form.span)
                    .label("a macro would hide it")
                    .help("pick another name"),
            ));
        }
        // a call to itself is to this macro, which is not stored yet
        found.pin(&|written| match written == name {
            true => Ok(Some(key.clone())),
            false => self.macro_key(written),
        });
        events(Event::Contract(format!("(defmacro {name})")));
        self.checker.add_macro(&key);
        self.macros.define(key, found);
        Ok(())
    }

    /// `Ambiguous` when two `use`d modules each have a macro by that name.
    fn macro_key(&self, name: &str) -> Result<Option<String>, Ambiguous> {
        self.checker
            .resolve_name(name, &|key| self.macros.contains(key))
    }

    fn is_form(&self, name: &str) -> bool {
        FORMS.iter().chain(&COMMANDS).any(|(form, _)| *form == name)
    }

    /// A name a macro has cannot also be defined: calls to it would expand.
    fn not_a_macro(&self, name: &str, span: Span) -> Result<(), Stop> {
        // two used modules' macros by this name still make it a macro
        if matches!(self.macro_key(name), Ok(None)) {
            return Ok(());
        }
        Err(Stop::panic(
            Diagnostic::error(Code::AlreadyDefined, format!("`{name}` is already a macro"))
                .at(span)
                .label("calls to it would expand the macro")
                .help("pick another name"),
        ))
    }

    /// The event as the user sees it, without a final newline.
    pub fn render(&self, event: &Event, colour: Colour) -> String {
        match event {
            Event::Failure(diagnostic) => diagnostic
                .render(&self.sources, colour)
                .trim_end()
                .to_string(),
            other => other.render(colour).unwrap_or_default(),
        }
    }

    /// The contract head of `name`, e.g. `(contract double [i64] i64)`.
    fn contract_head(&self, name: &str) -> Option<String> {
        self.checker
            .contracts
            .get(name)
            .map(|c| c.head.clone())
            .or_else(|| self.checker.method_head(name))
    }

    /// Gathers the file at `path`, and every module it imports, as one program, and gives
    /// the Rust it means. Nothing runs.
    pub fn emit_file(
        &mut self,
        path: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Option<CompiledSource> {
        self.emit_file_as(path, &aba_rust_codegen::Run::Whole, events)
    }

    /// Checks a source and returns its generated Rust. The path identifies its
    /// diagnostic location and the directory for relative imports.
    pub fn emit_source(
        &mut self,
        source: &str,
        path: &Path,
        events: &mut dyn FnMut(Event),
    ) -> Option<CompiledSource> {
        self.emit_source_as(source, path, &aba_rust_codegen::Run::Whole, events)
    }

    /// Checks a source as `emit_source` does and gives every problem the
    /// type checker finds in it, in the order written: the first of each
    /// top-level form it refuses. A problem that only repeats an earlier
    /// one, by naming what a refused form would have defined, is left out.
    /// Nothing runs and no Rust is written.
    ///
    /// The first source of a new compiler has the id 0; `source` names
    /// the file of any other id a problem's place has.
    pub fn check_source(&mut self, source: &str, path: &Path) -> Vec<Diagnostic> {
        self.kept_going = Some(KeptGoing::default());
        let mut problems = Vec::new();
        let mut events = |event| {
            if let Event::Failure(problem) = event {
                problems.push(problem);
            }
        };
        self.reset_program();
        let id = self.enter_file(path, source);
        let outcome = self.run_script_with_contracts(path, source, id, &mut events);
        self.leave_file();
        let whole = self
            .kept_going
            .as_ref()
            .is_some_and(|kept| kept.problems.is_empty());
        // a C export is checked as the Rust is written, which only a
        // program with every form in it can be
        if let (Outcome::Ran, true, Some(program)) = (outcome, whole, self.program.take()) {
            let emitted =
                program.emit_for(&self.checker.types.borrow(), &aba_rust_codegen::Run::Whole);
            for error in emitted.c_export_errors {
                events(Event::Failure(self.with_macro_template(error)));
            }
        }
        let kept = self.kept_going.take().unwrap_or_default();
        // what stopped the check, such as a text that does not read, comes
        // after what was kept on the way to it
        let mut found = kept.problems;
        found.extend(problems);
        found
    }

    /// The name a source was read under, a file's path, and its text.
    pub fn source(&self, id: aba_core::errors::span::SourceId) -> (&str, &str) {
        (self.sources.name(id), self.sources.text(id))
    }

    pub(crate) fn emit_file_as(
        &mut self,
        path: &Path,
        run: &aba_rust_codegen::Run,
        events: &mut dyn FnMut(Event),
    ) -> Option<CompiledSource> {
        let source = self.read_script(path, events)?;
        self.emit_source_as(&source, path, run, events)
    }

    fn emit_source_as(
        &mut self,
        source: &str,
        path: &Path,
        run: &aba_rust_codegen::Run,
        events: &mut dyn FnMut(Event),
    ) -> Option<CompiledSource> {
        self.reset_program();
        let id = self.enter_file(path, source);
        let outcome = self.run_script_with_contracts(path, source, id, events);
        self.leave_file();
        let program = self.program.take()?;
        if outcome == Outcome::Failed {
            return None;
        }
        let emitted = program.emit_for(&self.checker.types.borrow(), run);
        if !emitted.c_export_errors.is_empty() {
            for error in emitted.c_export_errors {
                events(Event::Failure(self.with_macro_template(error)));
            }
            return None;
        }
        Some(CompiledSource {
            generated: emitted,
            _artifacts: std::mem::take(&mut self.artifacts),
        })
    }
}
