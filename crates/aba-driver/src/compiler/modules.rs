//! Loads a module and checks its contract file and implementation in order.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use aba_core::errors::{
    codes::Code,
    diagnostic::Diagnostic,
    span::{SourceId, Span},
};
use aba_core::trees::ast::ImportExpr;
use aba_core::types::Type;
use type_checker::ContractInfo;

use crate::events::{Event, Outcome};
use crate::source::SourceLoader;
use crate::stdlib;

use super::{Compiler, Stop};

const EXTENSION: &str = "aba";

#[derive(Default)]
enum SourceRole {
    #[default]
    Standalone,
    Implementation,
    ContractFile(Vec<String>),
}

struct ModuleSource {
    text: String,
    path: PathBuf,
}

pub(super) struct ModuleLoading {
    roots: Vec<PathBuf>,
    loader: Box<dyn SourceLoader>,
    dirs: Vec<PathBuf>,
    loaded: HashSet<String>,
    loading: Vec<(String, String)>,
    module_files: HashMap<String, PathBuf>,
    file_modules: HashMap<PathBuf, String>,
    role: SourceRole,
}

impl ModuleLoading {
    pub(super) fn new(roots: Vec<PathBuf>, loader: impl SourceLoader + 'static) -> Self {
        Self {
            roots,
            loader: Box::new(loader),
            dirs: Vec::new(),
            loaded: HashSet::new(),
            loading: Vec::new(),
            module_files: HashMap::new(),
            file_modules: HashMap::new(),
            role: SourceRole::Standalone,
        }
    }

    pub(super) fn reset(&mut self) {
        self.loaded.clear();
        self.loading.clear();
        self.module_files.clear();
        self.file_modules.clear();
        self.role = SourceRole::Standalone;
    }

    fn directory(&self) -> &Path {
        self.dirs.last().map_or(Path::new("."), PathBuf::as_path)
    }

    pub(super) fn is_importing(&self) -> bool {
        !self.loading.is_empty()
    }

    pub(super) fn in_local_import(&self) -> bool {
        self.loading
            .last()
            .is_some_and(|(_, name)| !name.starts_with("aba/"))
    }

    pub(super) fn in_contract_file(&self) -> bool {
        matches!(self.role, SourceRole::ContractFile(_))
    }

    pub(super) fn in_paired_implementation(&self) -> bool {
        matches!(self.role, SourceRole::Implementation)
    }

    pub(super) fn record_contract(&mut self, key: &str, info: &ContractInfo) {
        if let SourceRole::ContractFile(promised) = &mut self.role
            && info.link.is_none()
            && matches!(info.ty, Type::Function(_))
        {
            promised.push(key.to_string());
        }
    }

    pub(super) fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.loader.canonicalize(path)
    }

    fn library_root(&self, module: &str) -> Option<&PathBuf> {
        stdlib::root_of_with(&self.roots, module, &|path| self.loader.is_file(path))
    }

    fn read_contracts(&self, path: PathBuf) -> Result<Option<ModuleSource>, Stop> {
        match self.loader.read(&path) {
            Ok(text) => Ok(Some(ModuleSource { text, path })),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Stop::panic(
                Diagnostic::error(Code::BadForm, format!("cannot read `{}`", path.display()))
                    .help(error.to_string()),
            )),
        }
    }

    fn import_sources(
        &self,
        path: &str,
        span: Span,
    ) -> Result<(Option<ModuleSource>, ModuleSource), Stop> {
        let root = if path.starts_with("aba/") {
            self.library_root(path).ok_or_else(|| {
                let tried: Vec<_> = self
                    .roots
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect();
                let note = if tried.is_empty() {
                    "no library folders".to_string()
                } else {
                    format!("looked in: {}", tried.join(", "))
                };
                Stop::panic(
                    Diagnostic::error(Code::UnknownName, format!("no module `{path}`"))
                        .at(span)
                        .label("not on the library path")
                        .note(note)
                        .help(format!(
                            "check the name, or set {} to the folder that holds aba/",
                            stdlib::PATH_VAR
                        )),
                )
            })?
        } else {
            self.directory()
        };
        let body_path = root.join(format!("{path}.{EXTENSION}"));
        let contracts = self
            .read_contracts(body_path.with_extension("contracts.aba"))
            .map_err(|Stop::Panic(error)| Stop::panic(error.at(span)))?;
        let text = match self.loader.read(&body_path) {
            Ok(text) => text,
            // A contract file may come before its implementation is written.
            Err(error) if error.kind() == io::ErrorKind::NotFound && contracts.is_some() => {
                String::new()
            }
            Err(error) => {
                let label = if error.kind() == io::ErrorKind::NotFound {
                    format!("nothing at {}", body_path.display())
                } else {
                    format!("cannot read {}: {error}", body_path.display())
                };
                return Err(Stop::panic(
                    Diagnostic::error(Code::UnknownName, format!("no module `{path}`"))
                        .at(span)
                        .label(label)
                        .help("check the path: / goes between folders, and .aba is left off"),
                ));
            }
        };
        let body = ModuleSource {
            text,
            path: body_path,
        };
        Ok((contracts, body))
    }

    /// The file a module path names, when it is a file of the program's own.
    fn module_file(&self, path: &str) -> Option<PathBuf> {
        if path.starts_with("aba/") {
            return None;
        }
        self.loader
            .canonicalize(&self.directory().join(format!("{path}.{EXTENSION}")))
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
}

impl Compiler {
    pub(crate) fn directory(&self) -> &Path {
        self.modules.directory()
    }

    pub(crate) fn enter_directory(&mut self, dir: PathBuf) {
        self.modules.dirs.push(dir);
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
        self.enter_directory(dir);
        id
    }

    pub(crate) fn leave_file(&mut self) {
        self.modules.dirs.pop();
    }

    pub(crate) fn read_script(&self, path: &Path, events: &mut dyn FnMut(Event)) -> Option<String> {
        match self.modules.loader.read(path) {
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

    pub(super) fn run_script_with_contracts(
        &mut self,
        path: &Path,
        text: &str,
        id: SourceId,
        events: &mut dyn FnMut(Event),
    ) -> Outcome {
        let result = match self
            .modules
            .read_contracts(path.with_extension("contracts.aba"))
        {
            Ok(None) => return self.gather_source(text, id, events),
            Ok(Some(contracts)) => self.run_contracted(
                &path.display().to_string(),
                Some(contracts),
                text,
                path,
                Span::new(id, 0, 0),
                events,
            ),
            Err(stop) => Err(stop),
        };
        match result {
            Ok(()) => Outcome::Ran,
            Err(Stop::Panic(diagnostic)) => {
                events(Event::Failure(*diagnostic));
                Outcome::Failed
            }
        }
    }

    pub(super) fn import(
        &mut self,
        import: &ImportExpr,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let path = &import.path;
        let key = if self.mode.uses_script_rules() {
            self.modules
                .module_file(path)
                .map_or_else(|| path.clone(), |file| file.to_string_lossy().into_owned())
        } else {
            self.modules.one_file_one_module(path, span)?;
            path.clone()
        };
        if !self.modules.loaded.contains(&key) {
            if let Some(start) = self
                .modules
                .loading
                .iter()
                .position(|(loading, _)| loading == &key)
            {
                let chain: Vec<_> = self.modules.loading[start..]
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
            if let Err(stop) = self.load_import(path, &key, span, events) {
                self.checker.forget_module(&key);
                self.annotations.forget_module(&key);
                self.macros.forget_module(&key);
                if let Some(file) = self.modules.module_files.remove(path) {
                    self.modules.file_modules.remove(&file);
                }
                return Err(stop);
            }
            self.modules.loaded.insert(key.clone());
        }
        self.checker.add_import(&key, import.prefix.as_deref());
        Ok(())
    }

    fn load_import(
        &mut self,
        path: &str,
        key: &str,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let (contracts, body) = self.modules.import_sources(path, span)?;
        self.modules
            .loading
            .push((key.to_string(), path.to_string()));
        self.enter_directory(body.path.parent().unwrap_or(Path::new(".")).to_path_buf());
        let outer = self.checker.enter_module(Some(key.to_string()));
        let result = self.run_contracted(path, contracts, &body.text, &body.path, span, events);
        self.checker.enter_module(outer);
        self.leave_file();
        self.modules.loading.pop();
        result
    }

    fn run_contracted(
        &mut self,
        path: &str,
        contracts: Option<ModuleSource>,
        text: &str,
        file: &Path,
        span: Span,
        events: &mut dyn FnMut(Event),
    ) -> Result<(), Stop> {
        let body_role = if contracts.is_some() {
            SourceRole::Implementation
        } else {
            SourceRole::Standalone
        };
        let mut promised = if let Some(contracts) = contracts {
            let role = SourceRole::ContractFile(Vec::new());
            let loaded =
                self.check_module_source(path, &contracts.text, &contracts.path, role, events)?;
            let SourceRole::ContractFile(promised) = loaded else {
                unreachable!("contract file role is restored after nested imports");
            };
            promised
        } else {
            Vec::new()
        };
        self.check_module_source(path, text, file, body_role, events)?;
        promised.retain(|key| !self.checker.has_function_definition(key));
        if promised.is_empty() {
            return Ok(());
        }
        promised.sort();
        let missing: Vec<_> = promised
            .iter()
            .map(|key| format!("`{}`", key.rsplit('/').next().unwrap_or(key)))
            .collect();
        Err(Stop::panic(
            Diagnostic::error(
                Code::BadForm,
                format!("`{path}` does not define all its contracts"),
            )
            .at(span)
            .label("imported here")
            .note(format!("missing: {}", missing.join(", ")))
            .help(format!("write each with defn in {}", file.display())),
        ))
    }

    fn check_module_source(
        &mut self,
        path: &str,
        text: &str,
        file: &Path,
        role: SourceRole,
        events: &mut dyn FnMut(Event),
    ) -> Result<SourceRole, Stop> {
        let id = self.sources.add_named(text, &file.display().to_string());
        if path.starts_with("aba/") {
            self.checker.legacy_library_sources.insert(id);
        }
        let outer = std::mem::replace(&mut self.modules.role, role);
        let result = self.run_module(text, id, events);
        let current = std::mem::replace(&mut self.modules.role, outer);
        result.map(|()| current)
    }

    fn run_module(
        &mut self,
        text: &str,
        id: SourceId,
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
}
