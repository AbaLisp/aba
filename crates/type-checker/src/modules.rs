//! Modules: a module's names are stored with its path in front,
//! `queue/new`, and `qualify` turns a name as written into the one stored,
//! from inside the module, through an import's prefix, or through `use`.

use crate::checker::Checker;
use crate::plan::Plan;
use aba_core::errors::ambiguous::Ambiguous;
use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Diagnostic;
use aba_core::errors::span::Span;
use aba_core::trees::ast::{Expr, ExprKind};

/// What one module, or typed code, has imported.
#[derive(Debug, Default, Clone)]
pub struct Imports {
    /// Each prefix, and the module path it stands for: `q` for `queue`.
    prefixes: Vec<(String, String)>,
    /// The modules brought in by `use`, with no prefix.
    opened: Vec<String>,
}

fn slash_error(name: &str, span: Span) -> Diagnostic {
    Diagnostic::error(Code::BadForm, format!("`{name}` has a / in it"))
        .at(span)
        .label("/ joins a module or type to a name")
        .help("pick a name without /")
}

impl Checker {
    /// The module whose code is checked next; `None` for typed code and a
    /// file run with `aba FILE`. Gives back the one before.
    pub fn enter_module(&mut self, module: Option<String>) -> Option<String> {
        self.module.replace(module)
    }

    /// Records an import in the module being checked: with a prefix, or for
    /// `use`, without.
    pub fn add_import(&mut self, path: &str, prefix: Option<&str>) {
        let imports = self
            .imports
            .entry(self.module.borrow().clone())
            .or_default();
        match prefix {
            Some(prefix) => {
                imports.prefixes.retain(|(p, _)| p != prefix);
                imports
                    .prefixes
                    .push((prefix.to_string(), path.to_string()));
            }
            None if !imports.opened.iter().any(|o| o == path) => {
                imports.opened.push(path.to_string());
            }
            None => {}
        }
    }

    /// Whether a stored function contract has an ordinary or generic definition.
    pub fn has_function_definition(&self, key: &str) -> bool {
        self.globals.contains_key(key) || self.generics.contains_key(key)
    }

    /// Drops everything a module defined, after it failed part way.
    pub fn forget_module(&mut self, module: &str) {
        let owned: Vec<String> = self
            .owners
            .iter()
            .filter(|(_, owner)| *owner == module)
            .map(|(name, _)| name.clone())
            .collect();
        for name in owned {
            self.forget_definition(&name);
            self.owners.remove(&name);
            self.exports.remove(&name);
        }
        self.impls
            .retain(|_, info| info.module.as_deref() != Some(module));
        self.generic_impls
            .retain(|g| g.module.as_deref() != Some(module));
        self.imports.remove(&Some(module.to_string()));
        // a macro's name has no `/`, so its module is the rest of its key
        self.macro_keys
            .retain(|key| key.rsplit_once('/').map(|(owner, _)| owner) != Some(module));
    }

    fn known(&self, key: &str) -> bool {
        self.contracts.contains_key(key)
            || self.globals.contains_key(key)
            || self.structs.contains_key(key)
            || self.enums.contains_key(key)
            || self.variants.contains_key(key)
            || self.handles.contains_key(key)
            || self.traits.contains_key(key)
            || self.methods.contains_key(key)
    }

    /// The name a written name is stored under. Another module's name counts only
    /// when exported; anything else comes back as written, so the lookup fails.
    pub(super) fn qualify(&self, name: &str) -> Result<String, Ambiguous> {
        let visible = |key: &str| self.known(key) && self.exports.contains(key);
        let found = self.find_key(name, &|key| self.known(key), &visible)?;
        // a name written as another module's full path would be found as
        // it is stored, exported or not: it becomes a key nothing has, as
        // no name has a space in it
        let module = self.module.borrow();
        let elsewhere = self
            .owners
            .get(name)
            .is_some_and(|owner| Some(owner) != module.as_ref());
        Ok(found.unwrap_or_else(|| match elsewhere {
            true => format!(" {name}"),
            false => name.to_string(),
        }))
    }

    /// The key `name` stands for: the module's own when `own` takes it, then
    /// through an import's prefix, then a `use`, each when `reached` takes it.
    fn find_key(
        &self,
        name: &str,
        own: &dyn Fn(&str) -> bool,
        reached: &dyn Fn(&str) -> bool,
    ) -> Result<Option<String>, Ambiguous> {
        let module = self.module.borrow();
        // a name of the code's own hides what a `use` brings, as an item
        // hides a glob import in Rust; outside a module it is stored as
        // written
        let own_key = match module.as_ref() {
            Some(module) => format!("{module}/{name}"),
            None => name.to_string(),
        };
        // a name another module owns is reached through an import, which
        // gives only what that module exports: never by its full path
        let elsewhere = match (self.owners.get(&own_key), module.as_ref()) {
            (Some(owner), mine) => Some(owner) != mine,
            (None, _) => false,
        };
        if own(&own_key) && !elsewhere {
            return Ok(Some(own_key));
        }
        let Some(imports) = self.imports.get(&*module) else {
            return Ok(None);
        };
        if let Some((prefix, rest)) = name.split_once('/')
            && let Some((_, path)) = imports.prefixes.iter().find(|(p, _)| p == prefix)
        {
            let key = format!("{path}/{rest}");
            if reached(&key) {
                return Ok(Some(key));
            }
        }
        let modules: Vec<&String> = imports
            .opened
            .iter()
            .filter(|path| reached(&format!("{path}/{name}")))
            .collect();
        match modules.as_slice() {
            [] => Ok(None),
            [path] => Ok(Some(format!("{path}/{name}"))),
            _ => Err(Ambiguous {
                name: name.to_string(),
                modules: modules.into_iter().cloned().collect(),
            }),
        }
    }

    /// The module whose code is checked now; `None` for typed code and a
    /// file run with `aba FILE`.
    pub fn module(&self) -> Option<String> {
        self.module.borrow().clone()
    }

    /// The key a written name stands for among those `known` takes: the module's
    /// own, then through an import's prefix, then a `use`, then as written.
    pub fn resolve_name(
        &self,
        name: &str,
        known: &dyn Fn(&str) -> bool,
    ) -> Result<Option<String>, Ambiguous> {
        if let Some(key) = self.find_key(name, known, known)? {
            return Ok(Some(key));
        }
        Ok(known(name).then(|| name.to_string()))
    }

    /// Custom annotations share module lookup order and require explicit
    /// visibility when reached through another module.
    pub fn resolve_annotation(
        &self,
        name: &str,
        known: &dyn Fn(&str) -> bool,
        public: &dyn Fn(&str) -> bool,
    ) -> Result<Option<String>, Ambiguous> {
        let module = self.module.borrow().clone();
        let own = |key: &str| {
            key.rsplit_once('/').map(|(owner, _)| owner) == module.as_deref() && known(key)
        };
        self.find_key(name, &own, public)
    }

    /// The ways the code checked now can write `key`, one of the keys
    /// `known` takes: each that `resolve_name` turns back into `key`.
    pub fn written_names(&self, key: &str, known: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.ways_to_write(key)
            .into_iter()
            .filter(|written| self.resolve_name(written, known) == Ok(Some(key.to_string())))
            .collect()
    }

    /// The ways the code checked now can write `key`: each that `qualify` turns
    /// back into `key`, so another module's name counts only when exported.
    pub(super) fn reachable_names(&self, key: &str) -> Vec<String> {
        self.ways_to_write(key)
            .into_iter()
            .filter(|written| matches!(self.qualify(written), Ok(found) if found == key))
            .collect()
    }

    fn ways_to_write(&self, key: &str) -> Vec<String> {
        let last = key.rsplit('/').next().unwrap_or(key);
        let mut candidates = vec![key.to_string(), last.to_string()];
        if let Some(imports) = self.imports.get(&*self.module.borrow()) {
            for (prefix, _) in &imports.prefixes {
                candidates.push(format!("{prefix}/{last}"));
            }
        }
        candidates.dedup();
        candidates
    }

    /// The module the code checked now imported as `prefix`, or loaded
    /// under that path, for the help an unknown name gets.
    pub(super) fn module_named(&self, prefix: &str) -> Option<String> {
        let imports = self.imports.get(&*self.module.borrow());
        let imported = imports
            .and_then(|imports| imports.prefixes.iter().find(|(p, _)| p == prefix))
            .map(|(_, path)| path.clone());
        imported.or_else(|| {
            self.owners
                .values()
                .any(|owner| owner == prefix)
                .then(|| prefix.to_string())
        })
    }

    /// A private name of a module this code imported, for the help an
    /// unknown name gets.
    pub(super) fn private_match(&self, name: &str) -> Option<String> {
        let imports = self.imports.get(&*self.module.borrow())?;
        let mut keys: Vec<String> = imports
            .opened
            .iter()
            .map(|path| format!("{path}/{name}"))
            .collect();
        if let Some((prefix, rest)) = name.split_once('/')
            && let Some((_, path)) = imports.prefixes.iter().find(|(p, _)| p == prefix)
        {
            keys.push(format!("{path}/{rest}"));
        }
        keys.into_iter()
            .find(|key| self.known(key) && !self.exports.contains(key))
    }

    /// The form with each name it defines stored under the module's path.
    /// Outside a module the names are kept, but none may hold a `/`.
    pub(super) fn qualify_definitions(&self, expr: &Expr) -> Result<Expr, Diagnostic> {
        let mut expr = expr.clone();
        let module = self.module.borrow().clone();
        let span = expr.span;
        let rename = |name: &mut String| -> Result<(), Diagnostic> {
            if name.contains('/') && !crate::builtins::is_builtin(name) {
                return Err(slash_error(name, span));
            }
            if let Some(module) = &module {
                *name = format!("{module}/{name}");
            }
            Ok(())
        };
        match &mut expr.kind {
            ExprKind::Contract(contract) => rename(&mut contract.name)?,
            ExprKind::Def { binder, .. } => rename(&mut binder.name)?,
            ExprKind::Trait(trait_expr) => {
                rename(&mut trait_expr.name)?;
                for (contract, _) in &mut trait_expr.contracts {
                    rename(&mut contract.name)?;
                }
            }
            _ => {}
        }
        Ok(expr)
    }

    pub(super) fn in_module<T>(&self, module: Option<String>, check: impl FnOnce() -> T) -> T {
        let outer = self.module.replace(module);
        let result = check();
        self.module.replace(outer);
        result
    }

    pub(super) fn record_owner(&mut self, plan: &Plan) {
        let names: Vec<(String, bool)> = match plan {
            Plan::Contract(name, info, _) => vec![(name.clone(), info.export)],
            Plan::Define { name, .. } => vec![(name.clone(), false)],
            Plan::Trait(def, _, _) => std::iter::once(def.name.clone())
                .chain(def.methods.iter().map(|m| m.name.clone()))
                .map(|name| (name, def.export))
                .collect(),
            _ => Vec::new(),
        };
        for (name, export) in names {
            if export {
                self.exports.insert(name.clone());
            }
            if let Some(module) = self.module.borrow().as_ref() {
                self.owners.insert(name, module.clone());
            }
        }
    }
}
