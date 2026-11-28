//! Gathers Aba source, checks it, and produces generated Rust.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use aba_core::errors::ambiguous::Ambiguous;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Diagnostic};
use aba_core::errors::span::{Sources, Span};
use aba_core::lower::{Command, command, lower};
use aba_core::macros::{self, Macros};
use aba_core::trees::ast::{ContractKind, Expr, ExprKind, ImportExpr};
use aba_core::trees::form::{Form, FormKind};
use aba_core::types::Type;
use type_checker::{BUILTINS, COMMANDS, Checked, Checker, FORMS, Plan};

use crate::annotations::{self, Annotations};
use crate::c_bindings::CBinding;
use crate::dependencies::{self, Declared};
use crate::events::{Event, Outcome};
use crate::source::{FileSources, SourceLoader};
use crate::stdlib;
use crate::toolchain::c::{Header, NativeArtifacts, RecordId};

const EXTENSION: &str = "aba";

/// The diagnostic is boxed so a result stays small.
pub(crate) enum Stop {
    Panic(Box<Diagnostic>),
}

impl Stop {
    pub fn panic(diagnostic: Diagnostic) -> Stop {
        Stop::Panic(Box::new(diagnostic))
    }
}

fn only_contracts(span: Span) -> Stop {
    Stop::panic(
        Diagnostic::error(Code::BadForm, "a contract file holds only contracts")
            .at(span)
            .label("not a contract, trait, import or custom annotation definition")
            .help("put definitions in the module itself, beside this file"),
    )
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
    /// The folder imports are read from, for each file running; innermost last.
    pub(crate) dirs: Vec<PathBuf>,
    loaded: HashSet<String>,
    /// A path means one file wherever it is imported from.
    module_files: HashMap<String, PathBuf>,
    file_modules: HashMap<PathBuf, String>,
    /// The modules running now, to catch an import in a circle.
    loading: Vec<(String, String)>,
    macros: Macros,
    annotations: Annotations,
    in_contract_file: bool,
    module_has_contract_file: bool,
    gathering_file: bool,
    expansions: Vec<macros::Expansion>,
    rust_dependencies: HashMap<(usize, String), String>,
    c_dependencies: HashMap<(usize, String), CBinding>,
    c_types: HashMap<(Header, RecordId), Type>,
    artifacts: NativeArtifacts,
    /// Whether the type checker refused the last form, before it did anything.
    check_failed: bool,
    /// Type contracts that ran with the last form, ahead of their place in the file.
    early_run: Vec<String>,
    roots: Vec<PathBuf>,
    pub(crate) loader: Box<dyn SourceLoader>,
    /// Set while a program is gathered to be written as Rust: each form
    /// the checker accepts is added to it, and nothing runs.
    pub(crate) program: Option<aba_rust_codegen::Program>,
    /// Where each form of the entry being taken ends in the program.
    pub(crate) entered: Vec<usize>,
    /// What the forms of the entry being taken say without running: a
    /// contract's head, a name bound. Each is shown once its form has run.
    pub(crate) said: Vec<Said>,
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
        ExprKind::Vector(items) | ExprKind::GrowableVector(items) | ExprKind::Tuple(items) => {
            items.iter().all(is_constant)
        }
        _ => false,
    }
}

fn contract_name(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Contract(contract) => contract.name.clone(),
        _ => String::new(),
    }
}

fn written_contract_name(mut form: &Form) -> Option<&str> {
    while let FormKind::Annotated(_, target) = &form.kind {
        form = target;
    }
    let FormKind::List(items) = &form.kind else {
        return None;
    };
    let [head, name, ..] = items.as_slice() else {
        return None;
    };
    match (&head.kind, &name.kind) {
        (FormKind::Symbol(head), FormKind::Symbol(name)) if head == "contract" => {
            Some(name.split_once('<').map_or(name, |(name, _)| name))
        }
        _ => None,
    }
}

impl Compiler {
    fn new(roots: Vec<PathBuf>, loader: impl SourceLoader + 'static, script: bool) -> Self {
        let mut compiler = Self {
            sources: Sources::new(),
            checker: Checker::default(),
            dirs: vec![PathBuf::from(".")],
            loaded: HashSet::new(),
            module_files: HashMap::new(),
            file_modules: HashMap::new(),
            loading: Vec::new(),
            macros: Macros::default(),
            annotations: Annotations::default(),
            in_contract_file: false,
            module_has_contract_file: false,
            gathering_file: script,
            expansions: Vec::new(),
            rust_dependencies: HashMap::new(),
            c_dependencies: HashMap::new(),
            c_types: HashMap::new(),
            artifacts: NativeArtifacts::default(),
            check_failed: false,
            early_run: Vec::new(),
            roots,
            loader: Box::new(loader),
            program: Some(aba_rust_codegen::Program::new()),
            entered: Vec::new(),
            said: Vec::new(),
        };
        if script {
            compiler.checker.default_integer = Type::I32;
            compiler.checker.v1_scripts = true;
        } else {
            compiler.checker.slot_width = None;
        }
        compiler
    }

    pub fn for_sources(roots: Vec<PathBuf>, loader: impl SourceLoader + 'static) -> Self {
        Self::new(roots, loader, true)
    }

    pub fn for_files() -> Self {
        Self::for_sources(stdlib::roots(), FileSources)
    }

    pub(crate) fn for_evaluation(roots: Vec<PathBuf>) -> Self {
        Self::new(roots, FileSources, false)
    }

    fn reset_program(&mut self) {
        self.checker = Checker::default();
        self.macros = Macros::default();
        self.annotations = Annotations::default();
        self.loaded.clear();
        self.module_files.clear();
        self.file_modules.clear();
        self.loading.clear();
        self.in_contract_file = false;
        self.rust_dependencies.clear();
        self.c_dependencies.clear();
        self.c_types.clear();
        self.expansions.clear();
        self.early_run.clear();
        self.program = Some(aba_rust_codegen::Program::new());
        self.artifacts = NativeArtifacts::default();
        if self.gathering_file {
            self.checker.default_integer = Type::I32;
            self.checker.v1_scripts = true;
        } else {
            self.checker.slot_width = None;
        }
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

    pub(crate) fn enter_file(&mut self, path: &Path, text: &str) -> usize {
        let id = self.sources.add_named(text, &path.display().to_string());
        // `aba main.aba` has an empty parent. A native module's file must
        // not be a bare name, which the system would look for in its own
        // library folders before this one.
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
            _ => PathBuf::from("."),
        };
        self.dirs.push(dir);
        id
    }

    pub(crate) fn leave_file(&mut self) {
        self.dirs.pop();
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
                    let directory = self
                        .dirs
                        .last()
                        .map(PathBuf::as_path)
                        .unwrap_or(Path::new("."));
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
                let directory = self
                    .dirs
                    .last()
                    .map(PathBuf::as_path)
                    .unwrap_or(Path::new("."));
                let joined = directory.join(&*path);
                *path = self.loader.canonicalize(&joined).map_err(|error| {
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

    /// The text and file of `name`, the library module `module` or its contract file:
    /// read only from the root that serves `module`.
    fn library_source(&self, module: &str, name: &str) -> Option<(String, PathBuf)> {
        let root = stdlib::root_of_with(&self.roots, module, &|path| self.loader.is_file(path))?;
        let file = root.join(format!("{name}.{EXTENSION}"));
        let text = self.loader.read(&file).ok()?;
        Some((text, file))
    }

    pub(crate) fn read_script(&self, path: &Path, events: &mut dyn FnMut(Event)) -> Option<String> {
        match self.loader.read(path) {
            Ok(text) => Some(text),
            Err(error) => {
                let failure = Diagnostic::error(
                    Code::UnknownName,
                    format!("cannot read `{}`", path.display()),
                )
                .help(error.to_string());
                events(Event::Failure(failure));
                None
            }
        }
    }

    fn run_script_with_contracts(
        &mut self,
        path: &Path,
        text: &str,
        name: &str,
        id: usize,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        let file = path.with_extension("contracts.aba");
        let contracts = match self.loader.read(&file) {
            Ok(contracts) => contracts,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return self.gather_source(text, id, events);
            }
            Err(error) => {
                events(Event::Failure(
                    Diagnostic::error(Code::BadForm, format!("cannot read `{}`", file.display()))
                        .help(error.to_string()),
                ));
                return Outcome::Failed;
            }
        };
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let contracts = Some((contracts, file.display().to_string(), folder));
        let span = Span::new(id, 0, 0);
        let old = std::mem::replace(&mut self.module_has_contract_file, true);
        let result = self.run_contracted(name, contracts, text, name, span, events);
        self.module_has_contract_file = old;
        match result {
            Ok(()) => Outcome::Ran,
            Err(Stop::Panic(diagnostic)) => {
                events(Event::Failure(*diagnostic));
                Outcome::Failed
            }
        }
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
        let entry = !self.gathering_file && self.loading.is_empty();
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
                return Err(stop);
            }
            let (places, contracts): (Vec<usize>, Vec<Expr>) = later.into_iter().unzip();
            let names: Vec<String> = contracts.iter().map(contract_name).collect();
            self.checker.expect_later(contracts);
            let mut made: Vec<Event> = Vec::new();
            match entry {
                true => {
                    self.run_form(&form, &mut |event| made.push(event))?;
                    self.note_entered(made);
                }
                false => self.run_form(&form, events)?,
            }
            for name in std::mem::take(&mut self.early_run) {
                if let Some(at) = names.iter().position(|other| *other == name) {
                    early.push(places[at]);
                }
            }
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
            let Ok(form) = self.expand_macros(&form, &mut sites) else {
                continue;
            };
            let requested = written_contract_name(&form) == Some(name);
            match self.type_contract(form, &annotations, &mut sites) {
                Ok(Some(expr)) => found.push((at, expr)),
                Err(Stop::Panic(error)) if requested => {
                    self.expansions.extend(sites);
                    return Err(Stop::panic(self.with_macro_template(*error)));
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

    fn type_contract(
        &self,
        form: Form,
        annotations: &Annotations,
        sites: &mut Vec<macros::Expansion>,
    ) -> Result<Option<Expr>, Stop> {
        let form = annotations
            .expand(form, &self.checker, sites)
            .map_err(Stop::panic)?;
        let mut expr = lower(&form).map_err(Stop::panic)?;
        if matches!(&expr.kind, ExprKind::Contract(contract) if matches!(contract.kind, ContractKind::CHeaderType | ContractKind::CHeaderFunction))
        {
            return Ok(None);
        }
        self.resolve_extern_dependency(&mut expr)
            .map_err(Stop::panic)?;
        let ExprKind::Contract(contract) = &expr.kind else {
            return Ok(None);
        };
        let defines = matches!(
            contract.kind,
            ContractKind::Struct(_)
                | ContractKind::Variant(_)
                | ContractKind::Enum(_)
                | ContractKind::Alias(_)
                | ContractKind::Handle
                | ContractKind::RustType
        );
        if !defines {
            return Ok(None);
        }
        self.check_contract_placement(&expr)?;
        Ok(Some(expr))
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

    fn check_contract_placement(&self, expr: &Expr) -> Result<(), Stop> {
        if self.in_contract_file
            && !matches!(
                expr.kind,
                ExprKind::Contract(_) | ExprKind::Trait(_) | ExprKind::Import(_)
            )
        {
            return Err(only_contracts(expr.span));
        }
        let annotation = match &expr.kind {
            ExprKind::Contract(contract) => contract.public.or(contract.c_export),
            ExprKind::Trait(trait_expr) => trait_expr.public,
            _ => None,
        };
        if annotation.is_some() && self.module_has_contract_file && !self.in_contract_file {
            return Err(Stop::panic(self.with_macro_template(
                Diagnostic::error(
                    Code::BadForm,
                    "public and foreign-exported declarations belong in the module's contract file",
                )
                .at(expr.span.with_annotation(annotation)),
            )));
        }
        Ok(())
    }

    fn expand_macros(
        &self,
        form: &Form,
        sites: &mut Vec<macros::Expansion>,
    ) -> Result<Form, Diagnostic> {
        let resolve = &|name: &str| self.macro_key(name);
        if self.gathering_file {
            self.macros.expand_with_sites(form, resolve, sites)
        } else {
            self.macros.expand(form, resolve)
        }
    }

    fn run_form(&mut self, form: &Form, events: &mut dyn FnMut(Event)) -> Result<(), Stop> {
        self.check_failed = false;
        if dependencies::declaration(form).is_some() {
            return Ok(());
        }
        if macros::is_definition(form) && !self.in_contract_file {
            return self.define_macro(form, events);
        }
        let mut sites = Vec::new();
        let result = self
            .expand_macros(form, &mut sites)
            .and_then(|form| self.annotations.expand(form, &self.checker, &mut sites));
        self.expansions.extend(sites);
        let form = result.map_err(|error| Stop::panic(self.with_macro_template(error)))?;
        if let Some((definition, entries)) = annotations::definition(&form) {
            let name = self
                .annotations
                .define(&self.checker, definition, entries)
                .map_err(|error| Stop::panic(self.with_macro_template(error)))?;
            events(Event::Contract(format!("(defannotation {name})")));
            return Ok(());
        }
        if let Some(command) = command(&form).map_err(Stop::panic)? {
            return self.run_command(command, form.span, events);
        }
        let mut expr =
            lower(&form).map_err(|error| Stop::panic(self.with_macro_template(error)))?;
        let c_type = self
            .resolve_extern_dependency(&mut expr)
            .map_err(|error| Stop::panic(self.with_macro_template(error)))?;
        self.check_contract_placement(&expr)?;
        if self.gathering_file
            && self
                .loading
                .last()
                .is_some_and(|(_, name)| !name.starts_with("aba/"))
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
        let imported_action = self.gathering_file
            && !self.loading.is_empty()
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
            Plan::Contract(_, info, _) => events(Event::Contract(info.head.clone())),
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
        if self.in_contract_file {
            return Err(only_contracts(span));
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
            // The program drops the value where the clear is, and rustc says whether it may.
            Command::Clear(name, at) => {
                let stored = self.checker.stored_name(&name);
                let slots = self.checker.clear(&name, at).map_err(Stop::panic)?;
                if let Some(program) = &mut self.program {
                    program.clear(&stored, &slots, at);
                }
            }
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

    fn import(
        &mut self,
        import: &ImportExpr,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let path = &import.path;
        let key = if self.gathering_file {
            self.module_file(path)
                .map_or_else(|| path.clone(), |file| file.to_string_lossy().into_owned())
        } else {
            self.one_file_one_module(path, span)?;
            path.clone()
        };
        if !self.loaded.contains(&key) {
            if let Some(start) = self.loading.iter().position(|(loading, _)| loading == &key) {
                let chain: Vec<&str> = self.loading[start..]
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .chain(std::iter::once(path.as_str()))
                    .collect();
                return Err(Stop::panic(
                    Diagnostic::error(Code::BadForm, format!("`{path}` imports itself"))
                        .at(span)
                        .label("an import in a circle")
                        .note(chain.join(" imports "))
                        .help("move what both need into a third module"),
                ));
            }
            let contracts = self.contracts_source(path);
            let body = match (self.module_source(path, span), &contracts) {
                // a contract file may come before its module is written
                (Err(_), Some((_, _, dir))) => {
                    (String::new(), format!("{path}.{EXTENSION}"), dir.clone())
                }
                (body, _) => body?,
            };
            let (text, name, dir) = body;
            self.loading.push((key.clone(), path.clone()));
            self.dirs.push(dir);
            let outer = self.checker.enter_module(Some(key.clone()));
            // a module imported from a contract file is ordinary code
            let in_contract_file = std::mem::replace(&mut self.in_contract_file, false);
            let had_contract_file =
                std::mem::replace(&mut self.module_has_contract_file, contracts.is_some());
            let result = self.run_contracted(path, contracts, &text, &name, span, events);
            self.module_has_contract_file = had_contract_file;
            self.in_contract_file = in_contract_file;
            self.checker.enter_module(outer);
            self.dirs.pop();
            self.loading.pop();
            if let Err(stop) = result {
                self.checker.forget_module(&key);
                self.annotations.forget_module(&key);
                if let Some(file) = self.module_files.remove(path) {
                    self.file_modules.remove(&file);
                }
                return Err(stop);
            }
            self.loaded.insert(key.clone());
        }
        self.checker.add_import(&key, import.prefix.as_deref());
        Ok(())
    }

    /// The file a module path names, when it is a file of the program's own.
    fn module_file(&self, path: &str) -> Option<PathBuf> {
        if path.starts_with("aba/") {
            return None;
        }
        let dir = self.dirs.last().cloned().unwrap_or_default();
        self.loader
            .canonicalize(&dir.join(format!("{path}.{EXTENSION}")))
            .ok()
    }

    /// A path is read from the importing file's folder, so one path can name two files, and
    /// two paths one file. The first import of a path says which file it is.
    fn one_file_one_module(&mut self, path: &str, span: Span) -> Result<(), Stop> {
        let Some(file) = self.module_file(path) else {
            return Ok(());
        };
        if let Some(first) = self.module_files.get(path)
            && *first != file
        {
            return Err(Stop::panic(
                Diagnostic::error(
                    Code::AlreadyDefined,
                    format!("two files are the module `{path}`"),
                )
                .at(span)
                .label(format!("here it is {}", file.display()))
                .note(format!("it was first {}", first.display()))
                .help("give one of them another name, or import both from one folder"),
            ));
        }
        if let Some(module) = self.file_modules.get(&file)
            && module != path
        {
            return Err(Stop::panic(
                Diagnostic::error(
                    Code::AlreadyDefined,
                    format!("{} is already the module `{module}`", file.display()),
                )
                .at(span)
                .label(format!("here it would be `{path}` too"))
                .help(format!(
                    "import it by one path everywhere: (import {module})"
                )),
            ));
        }
        self.module_files.insert(path.to_string(), file.clone());
        self.file_modules.insert(file, path.to_string());
        Ok(())
    }

    /// A module's contract file, then its forms, then the check that it
    /// defines every function its contract file promised.
    fn run_contracted(
        &mut self,
        path: &str,
        contracts: Option<(String, String, PathBuf)>,
        text: &str,
        name: &str,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let mut promised = Vec::new();
        if let Some((contracts, shown, _)) = contracts {
            let before: HashSet<String> = self.checker.contracts.keys().cloned().collect();
            let id = self.sources.add_named(&contracts, &shown);
            if path.starts_with("aba/") {
                self.checker.legacy_library_sources.insert(id);
            }
            // restored, not cleared: a contract file may import a module
            // whose own contract file runs inside it
            let outer = std::mem::replace(&mut self.in_contract_file, true);
            let ran = self.run_module(&contracts, id, events);
            self.in_contract_file = outer;
            ran?;
            promised = self
                .checker
                .contracts
                .iter()
                .filter(|(key, info)| {
                    !before.contains(*key)
                        && info.link.is_none()
                        && matches!(info.ty, Type::Function(_))
                })
                .map(|(key, _)| key.clone())
                .collect();
            promised.sort();
        }
        let id = self.sources.add_named(text, name);
        if path.starts_with("aba/") {
            self.checker.legacy_library_sources.insert(id);
        }
        self.run_module(text, id, events)?;
        let missing: Vec<String> = promised
            .iter()
            .filter(|key| {
                !self.checker.globals.contains_key(*key)
                    && !self.checker.generics.contains_key(*key)
            })
            .map(|key| format!("`{}`", key.rsplit('/').next().unwrap_or(key)))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Stop::panic(
            Diagnostic::error(
                Code::BadForm,
                format!("`{path}` does not define all its contracts"),
            )
            .at(span)
            .label("imported here")
            .note(format!("missing: {}", missing.join(", ")))
            .help(format!("write each with defn in {name}")),
        ))
    }

    /// `queue.contracts.aba` beside `queue.aba`: its text, the name errors show, and its folder.
    fn contracts_source(&self, path: &str) -> Option<(String, String, PathBuf)> {
        let dir = self.dirs.last().cloned().unwrap_or_default();
        let key = format!("{path}.contracts");
        let (text, file) = if path.starts_with("aba/") {
            self.library_source(path, &key)?
        } else {
            let file = dir.join(format!("{key}.{EXTENSION}"));
            (self.loader.read(&file).ok()?, file)
        };
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        Some((text, file.display().to_string(), folder))
    }

    fn run_module(
        &mut self,
        text: &str,
        id: aba_core::errors::span::SourceId,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        // as a file: one that does not read runs nothing, and its forms are
        // read again one at a time as they run
        if let Some(Err(error)) = aba_core::reader::forms(text, id).find(Result::is_err) {
            return Err(Stop::panic(error));
        }
        let mut printed = |event: Event| {
            if matches!(event, Event::Printed(_)) {
                events(event);
            }
        };
        self.run_forms(text, id, None, &mut printed)
    }

    /// A module's text, the name errors show it under, and the folder its imports are read from.
    fn module_source(&mut self, path: &str, span: Span) -> Result<(String, String, PathBuf), Stop> {
        let dir = self.dirs.last().cloned().unwrap_or_default();
        let missing = |label: String| {
            Stop::panic(
                Diagnostic::error(Code::UnknownName, format!("no module `{path}`"))
                    .at(span)
                    .label(label)
                    .help("check the path: / goes between folders, and .aba is left off"),
            )
        };
        if path.starts_with("aba/") {
            let (text, file) = self.library_source(path, path).ok_or_else(|| {
                let tried: Vec<String> =
                    self.roots.iter().map(|r| r.display().to_string()).collect();
                let tried = match tried.is_empty() {
                    true => "no library folders".to_string(),
                    false => format!("looked in: {}", tried.join(", ")),
                };
                Stop::panic(
                    Diagnostic::error(Code::UnknownName, format!("no module `{path}`"))
                        .at(span)
                        .label("not on the library path")
                        .note(tried)
                        .help(format!(
                            "check the name, or set {} to the folder that holds aba/",
                            stdlib::PATH_VAR
                        )),
                )
            })?;
            let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
            return Ok((text, file.display().to_string(), folder));
        }
        let file = dir.join(format!("{path}.{EXTENSION}"));
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        match self.loader.read(&file) {
            Ok(text) => Ok((text, file.display().to_string(), folder)),
            Err(_) => Err(missing(format!("nothing at {}", file.display()))),
        }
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
        let outcome =
            self.run_script_with_contracts(path, source, &path.display().to_string(), id, events);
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
