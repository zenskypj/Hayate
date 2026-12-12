use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::browser::script_policy::{ScriptAttributes, ScriptDigests};
use url::Url;

use super::{
    BindingKind, Completion, Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm,
    Reference, RuntimeResult, ScopeId, Value,
    dom::ParserResources,
    parser::{
        Stmt,
        modules::{self, Export, ImportName, Module, ModuleRequest},
    },
    properties::Attributes,
    scripts::ParseTask,
    symbols::WellKnown,
};

#[derive(Clone, Copy, Debug)]
pub enum LocalModulePhase {
    Host,
    Resolution,
    Runtime,
}

struct LocalModules<'a> {
    root: PathBuf,
    entry: Url,
    source: &'a str,
    max_bytes: usize,
}

impl ParserResources for LocalModules<'_> {
    fn can_prefetch_modules(&self) -> bool {
        true
    }

    fn styles(&mut self, _: &crate::html::Document) -> crate::resources::Resources {
        crate::resources::Resources::default()
    }

    fn module(
        &mut self,
        url: &Url,
        _: &crate::browser::script_policy::ScriptPolicy,
        _: &ScriptAttributes,
    ) -> Result<(Url, String, ScriptDigests), String> {
        let source = if *url == self.entry {
            self.source.to_owned()
        } else {
            let path = url
                .to_file_path()
                .map_err(|()| "module URL is not a local file")?;
            let path = path.canonicalize().map_err(|error| error.to_string())?;
            if !path.starts_with(&self.root) || !path.is_file() {
                return Err("module file is outside the conformance checkout".into());
            }
            let mut text = String::new();
            std::fs::File::open(path)
                .map_err(|error| error.to_string())?
                .take(self.max_bytes as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|error| error.to_string())?;
            if text.len() > self.max_bytes {
                return Err("module file exceeds the byte limit".into());
            }
            text
        };
        let digests = ScriptDigests::new(source.as_bytes());
        Ok((url.clone(), source, digests))
    }
}

type ModuleId = usize;
const MAX_MODULE_DEPTH: usize = 128;

type ModuleResponse = (Url, String, ScriptDigests);

struct PrefetchedModule {
    url: Url,
    source: Arc<String>,
    digests: ScriptDigests,
    parse: Option<ParseTask<Module>>,
}

impl From<ModuleResponse> for PrefetchedModule {
    fn from((url, source, digests): ModuleResponse) -> Self {
        Self {
            url,
            source: Arc::new(source),
            digests,
            parse: None,
        }
    }
}

#[derive(Default)]
struct ModuleGraph {
    loaded: Vec<ModuleId>,
    prefetched: HashMap<Url, Result<PrefetchedModule, String>>,
}

fn dependency_attributes() -> ScriptAttributes {
    ScriptAttributes {
        runtime_created: true,
        ..Default::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Binding {
    Local(ScopeId, String),
    Namespace(ModuleId),
}

struct Unit {
    scope: ScopeId,
    resource: Option<(Url, ScriptDigests)>,
    body: Arc<[Stmt]>,
    dependencies: Vec<ModuleId>,
    imports: Vec<(ModuleId, ImportName, String)>,
    exports: HashMap<String, Binding>,
    indirect: HashMap<String, (ModuleId, String)>,
    stars: Vec<ModuleId>,
    namespace: Option<ObjectId>,
    linked: bool,
    state: State,
}

#[derive(Clone)]
enum State {
    Ready,
    Evaluating,
    Evaluated,
    Failed(Fault),
}

struct PendingImport {
    url: Url,
    promise: ObjectId,
}

#[derive(Default)]
pub(super) struct Modules {
    units: Vec<Unit>,
    urls: HashMap<Url, ModuleId>,
    aliases: HashMap<ScopeId, HashMap<String, Binding>>,
    getters: Vec<Binding>,
    maps: HashMap<String, Option<Url>>,
    scopes: HashMap<ScopeId, Url>,
    meta: HashMap<ScopeId, ObjectId>,
    pending: VecDeque<PendingImport>,
}

impl Modules {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for unit in &self.units {
            mark.scope(unit.scope);
            for binding in unit.exports.values() {
                self.trace_binding(binding, mark);
            }
            if let Some(namespace) = unit.namespace {
                mark.object(namespace);
            }
            if let State::Failed(Fault::Throw(value)) = &unit.state {
                mark.value(value);
            }
        }
        for (scope, bindings) in &self.aliases {
            mark.scope(*scope);
            for binding in bindings.values() {
                self.trace_binding(binding, mark);
            }
        }
        for binding in &self.getters {
            self.trace_binding(binding, mark);
        }
        for &scope in self.scopes.keys() {
            mark.scope(scope);
        }
        for (&scope, &object) in &self.meta {
            mark.scope(scope);
            mark.object(object);
        }
        for import in &self.pending {
            mark.object(import.promise);
        }
    }

    fn trace_binding(&self, binding: &Binding, mark: &mut super::gc::Mark) {
        match binding {
            Binding::Local(scope, _) => mark.scope(*scope),
            Binding::Namespace(module) => {
                if let Some(unit) = self.units.get(*module)
                    && let Some(namespace) = unit.namespace
                {
                    mark.object(namespace);
                }
            }
        }
    }
}

impl Realm {
    pub(super) fn module_scope(&self, scope: ScopeId) -> Option<ScopeId> {
        std::iter::successors(Some(scope), |&scope| self.scopes[scope].outer)
            .find(|scope| self.modules.scopes.contains_key(scope))
    }

    pub(super) fn module_meta(&mut self, scope: ScopeId) -> RuntimeResult<Value> {
        let scope = self
            .module_scope(scope)
            .ok_or_else(|| Error::new(ErrorKind::Syntax, "import.meta outside a module"))?;
        if let Some(&meta) = self.modules.meta.get(&scope) {
            return Ok(Value::Object(meta));
        }
        let url = Value::String(self.modules.scopes[&scope].as_str().into());
        let meta = self.object(ObjectKind::Ordinary)?;
        self.objects[meta.0].prototype = None;
        self.create_data_property(meta, "url".into(), url)?;
        self.modules.meta.insert(scope, meta);
        Ok(Value::Object(meta))
    }

    pub(super) fn dynamic_module_import(
        &mut self,
        scope: ScopeId,
        specifier: Value,
    ) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let request = (|| {
            let specifier = self.as_string(specifier)?.to_string_lossy();
            let base = if let Some(scope) = self.module_scope(scope) {
                self.modules.scopes[&scope].clone()
            } else if let Some(dom) = &self.dom {
                crate::browser::document_base(&dom.document, &dom.location)
            } else {
                return Err(Error::new(
                    ErrorKind::Type,
                    "dynamic import requires a document loader",
                )
                .into());
            };
            resolve_specifier(&self.modules.maps, &base, &specifier).ok_or_else(|| {
                Error::new(
                    ErrorKind::Type,
                    format!("cannot resolve module specifier {specifier:?}"),
                )
                .into()
            })
        })();
        match request {
            Ok(url) => self
                .modules
                .pending
                .push_back(PendingImport { url, promise }),
            Err(fault) => self.settle_host_promise(promise, Err(fault))?,
        }
        Ok(Value::Object(promise))
    }

    pub(super) fn has_pending_module_imports(&self) -> bool {
        !self.modules.pending.is_empty()
    }

    pub(super) fn run_pending_module_import(&mut self, loader: &mut impl ParserResources) -> bool {
        let Some(result) = self.evaluate_pending_import(loader) else {
            return false;
        };
        if let Err(error) = result
            && let Some(dom) = &mut self.dom
        {
            dom.errors.push(error);
        }
        true
    }

    fn evaluate_pending_import(
        &mut self,
        loader: &mut impl ParserResources,
    ) -> Option<Result<Value, Error>> {
        let PendingImport { url, promise } = self.modules.pending.pop_front()?;
        let result = self
            .execute_module_graph(url.clone(), Some(url), None, None, loader)
            .and_then(|id| self.module_namespace(id).map(Value::Object));
        let result = self
            .settle_host_promise(promise, result)
            .map(|()| Value::Undefined)
            .map_err(|fault| self.public_error(fault));
        Some(self.complete_evaluation(result))
    }

    pub(super) fn register_import_map(&mut self, base: &Url, source: &str) -> RuntimeResult<()> {
        let value = serde_json::from_str::<serde_json::Value>(source).map_err(|error| {
            Error::new(ErrorKind::Syntax, format!("invalid import map: {error}"))
        })?;
        if !value.is_object() {
            return Err(Error::new(ErrorKind::Type, "import map must be an object").into());
        }
        if let Some(imports) = value.get("imports") {
            let imports = imports.as_object().ok_or_else(|| {
                Error::new(ErrorKind::Type, "import map imports must be an object")
            })?;
            for (key, target) in imports {
                if key.is_empty() {
                    continue;
                }
                let key = url_like(base, key).map_or_else(|| key.clone(), |url| url.into());
                let target = target
                    .as_str()
                    .and_then(|target| url_like(base, target))
                    .filter(|target| !key.ends_with('/') || target.path().ends_with('/'));
                if !self.modules.maps.contains_key(&key) {
                    self.allocate()?;
                    self.modules.maps.insert(key, target);
                }
            }
        }
        Ok(())
    }

    pub(super) fn run_module_script(
        &mut self,
        base: Url,
        url: Option<Url>,
        source: Option<&str>,
        attributes: Option<&ScriptAttributes>,
        loader: &mut impl ParserResources,
    ) -> Result<Value, Error> {
        let result = self
            .execute_module_graph(base, url, source, attributes, loader)
            .map(|_| Value::Undefined)
            .map_err(|fault| self.public_error(fault));
        self.complete_evaluation(result)
    }

    /// Evaluate a module using only files beneath a local conformance checkout.
    /// The caller checks the entry source separately to report the parse phase.
    #[doc(hidden)]
    pub fn evaluate_local_module(
        &mut self,
        root: &Path,
        entry: &Path,
        source: &str,
    ) -> Result<Value, (LocalModulePhase, Error)> {
        let host_error =
            |message: &str| (LocalModulePhase::Host, Error::new(ErrorKind::Type, message));
        let root = root
            .canonicalize()
            .map_err(|_| host_error("invalid Test262 checkout path"))?;
        let entry = entry
            .canonicalize()
            .map_err(|_| host_error("invalid Test262 entry path"))?;
        if !entry.starts_with(&root) || !entry.is_file() {
            return Err(host_error("Test262 entry is outside the checkout"));
        }
        let url = Url::from_file_path(entry).map_err(|_| host_error("invalid local module URL"))?;
        let mut loader = LocalModules {
            root,
            entry: url.clone(),
            source,
            max_bytes: self.limits.source_bytes,
        };
        self.reset_budget();
        let entry = self
            .link_module_graph(url.clone(), Some(url), None, None, &mut loader)
            .map_err(|fault| (LocalModulePhase::Resolution, self.public_error(fault)))?;
        let value = self
            .evaluate_module(entry)
            .map(|()| Value::Undefined)
            .map_err(|fault| self.public_error(fault));
        let value = self
            .complete_evaluation(value)
            .map_err(|error| (LocalModulePhase::Runtime, error))?;
        while self.has_pending_module_imports() {
            self.charge(1)
                .map_err(|fault| (LocalModulePhase::Runtime, self.public_error(fault)))?;
            if let Some(result) = self.evaluate_pending_import(&mut loader) {
                result.map_err(|error| (LocalModulePhase::Runtime, error))?;
            }
        }
        Ok(value)
    }

    fn execute_module_graph(
        &mut self,
        base: Url,
        url: Option<Url>,
        source: Option<&str>,
        attributes: Option<&ScriptAttributes>,
        loader: &mut impl ParserResources,
    ) -> RuntimeResult<ModuleId> {
        let entry = self.link_module_graph(base, url, source, attributes, loader)?;
        self.evaluate_module(entry)?;
        Ok(entry)
    }

    fn link_module_graph(
        &mut self,
        base: Url,
        url: Option<Url>,
        source: Option<&str>,
        attributes: Option<&ScriptAttributes>,
        loader: &mut impl ParserResources,
    ) -> RuntimeResult<ModuleId> {
        let mut graph = ModuleGraph::default();
        let entry = if let Some(url) = url {
            self.load_script_module(url, loader, &mut graph, 0, attributes)
        } else {
            self.prepare_script_module(
                base,
                None,
                source.unwrap_or_default(),
                None,
                None,
                loader,
                &mut graph,
                0,
            )
        };
        let entry = match entry {
            Ok(entry) => entry,
            Err(fault) => {
                // A sibling that loaded successfully can still be used by another entry.
                self.modules.urls.retain(|_, &mut id| {
                    matches!(self.modules.units[id].state, State::Failed(_))
                        || !graph.loaded.contains(&id)
                });
                return Err(fault);
            }
        };
        if let Err(fault) = self.link_modules(&graph.loaded) {
            for id in graph.loaded {
                self.modules.units[id].state = State::Failed(fault.clone());
            }
            return Err(fault);
        }
        Ok(entry)
    }

    fn load_script_module(
        &mut self,
        url: Url,
        loader: &mut impl ParserResources,
        graph: &mut ModuleGraph,
        depth: usize,
        attributes: Option<&ScriptAttributes>,
    ) -> RuntimeResult<ModuleId> {
        let prefetched = graph.prefetched.remove(&url);
        let defaults = dependency_attributes();
        let attributes = attributes.unwrap_or(&defaults);
        if !loader.module_allowed(&url, &self.script_policy, attributes) {
            return Err(
                Error::new(ErrorKind::Type, "module blocked by Content Security Policy").into(),
            );
        }
        if let Some(&id) = self.modules.urls.get(&url) {
            let (final_url, digests) = self.modules.units[id].resource.as_ref().unwrap();
            if !loader.module_allowed(final_url, &self.script_policy, attributes)
                || attributes
                    .integrity
                    .as_deref()
                    .is_some_and(|metadata| !digests.matches(metadata))
            {
                return Err(Error::new(
                    ErrorKind::Type,
                    "cached module failed security validation",
                )
                .into());
            }
            if let State::Failed(fault) = &self.modules.units[id].state {
                return Err(fault.clone());
            }
            return Ok(id);
        }
        if depth >= MAX_MODULE_DEPTH {
            return Err(Error::new(ErrorKind::Limit, "module dependency depth exceeded").into());
        }
        let fetched = prefetched.unwrap_or_else(|| {
            loader
                .module(&url, &self.script_policy, attributes)
                .map(PrefetchedModule::from)
        });
        let PrefetchedModule {
            url: final_url,
            source,
            digests,
            parse,
        } = fetched
            .map_err(|error| Error::new(ErrorKind::Type, format!("module {url}: {error}")))?;
        let digests = if let Some(&id) = self.modules.urls.get(&final_url) {
            let (_, cached) = self.modules.units[id].resource.as_ref().unwrap();
            if attributes
                .integrity
                .as_deref()
                .is_some_and(|metadata| !cached.matches(metadata))
            {
                return Err(Error::new(ErrorKind::Type, "cached module integrity mismatch").into());
            }
            self.modules.urls.insert(url, id);
            if let State::Failed(fault) = &self.modules.units[id].state {
                return Err(fault.clone());
            }
            return Ok(id);
        } else {
            digests
        };
        if attributes
            .integrity
            .as_deref()
            .is_some_and(|metadata| !digests.matches(metadata))
        {
            return Err(Error::new(ErrorKind::Type, "module integrity mismatch").into());
        }
        self.prepare_script_module(
            final_url,
            Some(url),
            &source,
            Some(digests),
            parse,
            loader,
            graph,
            depth,
        )
    }

    fn prepare_script_module(
        &mut self,
        base: Url,
        requested: Option<Url>,
        source: &str,
        digests: Option<ScriptDigests>,
        parse: Option<ParseTask<Module>>,
        loader: &mut impl ParserResources,
        graph: &mut ModuleGraph,
        depth: usize,
    ) -> RuntimeResult<ModuleId> {
        self.charge(1 + source.len() / 16)?;
        if self.trace_enabled {
            let path = format!("/tmp/hayate-script-{}.js", source.len());
            if std::fs::write(&path, source).is_ok() {
                eprintln!("KAZE_SCRIPT {} {} module {}", source.len(), path, base);
            }
        }
        if source.len() > self.limits.source_bytes {
            return Err(
                Error::new(ErrorKind::Limit, "module source exceeds the byte limit").into(),
            );
        }
        let module = parse
            .and_then(ParseTask::finish)
            .unwrap_or_else(|| modules::parse(source))
            .map_err(|mut error| {
                error.message.push_str(&format!(" ({base})"));
                error
            })?;
        let scope = self.scope(0, Some(Value::Undefined))?;
        self.scopes[scope].captured = true;
        self.scopes[scope].variable_scope = scope;
        self.modules.scopes.insert(scope, base.clone());
        for request in &module.imports {
            for (_, name) in &request.bindings {
                self.bind(scope, name, BindingKind::Const, Some(Value::Undefined))?;
            }
        }
        self.instantiate(scope, &module.body, true)?;
        let id = self.modules.units.len();
        graph.loaded.push(id);
        self.modules.units.push(Unit {
            scope,
            resource: digests.map(|digests| (base.clone(), digests)),
            body: module.body,
            dependencies: Vec::new(),
            imports: Vec::new(),
            exports: HashMap::new(),
            indirect: HashMap::new(),
            stars: Vec::new(),
            namespace: None,
            linked: false,
            state: State::Ready,
        });
        if let Some(requested) = requested {
            self.modules.urls.insert(requested, id);
            self.modules.urls.insert(base.clone(), id);
        }
        let result: RuntimeResult<()> = (|| {
            for (index, request) in module.requests.iter().enumerate() {
                if let Some((key, _)) = request.attributes.first() {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        format!(
                            "unsupported module import attribute {:?}",
                            key.to_string_lossy()
                        ),
                    )
                    .into());
                }
                if depth + 1 < MAX_MODULE_DEPTH {
                    self.prefetch_sibling_modules(&base, &module.requests[index..], loader, graph);
                }
                self.module_dependency(id, &base, &request.specifier, loader, graph, depth)?;
            }
            for request in module.imports {
                let dependency = self.module_dependency(
                    id,
                    &base,
                    &request.request.specifier,
                    loader,
                    graph,
                    depth,
                )?;
                self.modules.units[id].imports.extend(
                    request
                        .bindings
                        .into_iter()
                        .map(|(name, local)| (dependency, name, local)),
                );
            }
            for export in module.exports {
                match export {
                    Export::Local { name, local } => {
                        if !self.scopes[scope].bindings.contains_key(&local) {
                            return Err(Error::new(
                                ErrorKind::Syntax,
                                format!("export of undeclared binding {local}"),
                            )
                            .into());
                        }
                        self.duplicate_export(id, &name)?;
                        self.modules.units[id]
                            .exports
                            .insert(name, Binding::Local(scope, local));
                    }
                    Export::Indirect {
                        name,
                        source,
                        import,
                    } => {
                        self.duplicate_export(id, &name)?;
                        let dependency =
                            self.module_dependency(id, &base, &source, loader, graph, depth)?;
                        match import {
                            ImportName::Named(imported) => {
                                self.modules.units[id]
                                    .indirect
                                    .insert(name, (dependency, imported));
                            }
                            ImportName::Namespace => {
                                self.modules.units[id]
                                    .exports
                                    .insert(name, Binding::Namespace(dependency));
                            }
                        }
                    }
                    Export::Star(source) => {
                        let dependency =
                            self.module_dependency(id, &base, &source, loader, graph, depth)?;
                        self.modules.units[id].stars.push(dependency);
                    }
                }
            }
            Ok(())
        })();
        if let Err(fault) = &result {
            self.modules.units[id].state = State::Failed(fault.clone());
        }
        result.map(|()| id)
    }

    fn prefetch_sibling_modules(
        &self,
        base: &Url,
        requests: &[ModuleRequest],
        loader: &mut impl ParserResources,
        graph: &mut ModuleGraph,
    ) {
        if requests.len() < 2
            || !graph.prefetched.is_empty()
            || !loader.can_prefetch_modules()
            || crate::diagnostics::enabled()
        {
            return;
        }
        let attributes = dependency_attributes();
        let resolve = |request: &ModuleRequest| {
            if !request.attributes.is_empty() {
                return None;
            }
            resolve_specifier(&self.modules.maps, base, &request.specifier)
                .filter(|url| loader.module_allowed(url, &self.script_policy, &attributes))
        };
        let Some(first) = resolve(&requests[0]) else {
            return;
        };
        if self.modules.urls.contains_key(&first) {
            return;
        }
        let Some(second) = requests[1..]
            .iter()
            .map_while(resolve)
            .find(|url| *url != first && !self.modules.urls.contains_key(url))
        else {
            return;
        };

        // Stage only two siblings. Consume their results through the ordinary
        // depth-first traversal so fetch and parse failures surface in graph order.
        for url in [first, second] {
            if graph
                .prefetched
                .values()
                .any(|entry| entry.as_ref().is_ok_and(|resource| resource.url == url))
            {
                break;
            }
            let resource = loader
                .module(&url, &self.script_policy, &attributes)
                .map(|response| {
                    let mut resource = PrefetchedModule::from(response);
                    let staged = graph
                        .prefetched
                        .values()
                        .any(|entry| entry.as_ref().is_ok_and(|other| other.url == resource.url));
                    if !staged && !self.modules.urls.contains_key(&resource.url) {
                        resource.parse = ParseTask::with_parser(
                            Arc::clone(&resource.source),
                            self.limits.source_bytes,
                            modules::parse,
                        );
                    }
                    resource
                });
            let parsing = resource
                .as_ref()
                .is_ok_and(|resource| resource.parse.is_some());
            graph.prefetched.insert(url, resource);
            if !parsing {
                break;
            }
        }
    }

    fn module_dependency(
        &mut self,
        owner: ModuleId,
        base: &Url,
        specifier: &str,
        loader: &mut impl ParserResources,
        graph: &mut ModuleGraph,
        depth: usize,
    ) -> RuntimeResult<ModuleId> {
        let url = resolve_specifier(&self.modules.maps, base, specifier).ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                format!("cannot resolve module specifier {specifier:?}"),
            )
        })?;
        let id = self.load_script_module(url, loader, graph, depth + 1, None)?;
        if !self.modules.units[owner].dependencies.contains(&id) {
            self.modules.units[owner].dependencies.push(id);
        }
        Ok(id)
    }

    fn duplicate_export(&self, id: ModuleId, name: &str) -> RuntimeResult<()> {
        let unit = &self.modules.units[id];
        if unit.exports.contains_key(name) || unit.indirect.contains_key(name) {
            return Err(Error::new(ErrorKind::Syntax, format!("duplicate export {name}")).into());
        }
        Ok(())
    }

    fn link_modules(&mut self, units: &[ModuleId]) -> RuntimeResult<()> {
        for &id in units {
            if self.modules.units[id].linked {
                continue;
            }
            let unit = &self.modules.units[id];
            let scope = unit.scope;
            let imports = unit.imports.clone();
            let mut aliases = HashMap::new();
            for (module, name, local) in imports {
                let binding = match name {
                    ImportName::Named(name) => self.require_export(module, &name)?,
                    ImportName::Namespace => Binding::Namespace(module),
                };
                aliases.insert(local, binding);
            }
            for (module, name) in unit.indirect.values() {
                self.require_export(*module, name)?;
            }
            if !aliases.is_empty() {
                self.modules.aliases.insert(scope, aliases);
            }
            self.modules.units[id].linked = true;
        }
        Ok(())
    }

    fn require_export(&self, module: ModuleId, name: &str) -> RuntimeResult<Binding> {
        self.modules
            .resolve_export(module, name, &mut HashSet::new())
            .ok()
            .flatten()
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Syntax,
                    format!("module does not unambiguously export {name:?}"),
                )
                .into()
            })
    }

    fn evaluate_module(&mut self, id: ModuleId) -> RuntimeResult<()> {
        match &self.modules.units[id].state {
            State::Evaluated | State::Evaluating => return Ok(()),
            State::Failed(fault) => return Err(fault.clone()),
            State::Ready => {}
        }
        if !self.modules.units[id].linked {
            return Err(Error::new(ErrorKind::Type, "module graph did not finish linking").into());
        }
        self.modules.units[id].state = State::Evaluating;
        let result: RuntimeResult<()> = (|| {
            let dependencies = self.modules.units[id].dependencies.clone();
            for dependency in dependencies {
                self.evaluate_module(dependency)?;
            }
            let unit = &self.modules.units[id];
            let body = Arc::clone(&unit.body);
            match self.execute_list(unit.scope, &body)? {
                Completion::Normal(_) => Ok(()),
                _ => unreachable!("module body completed with an invalid control flow"),
            }
        })();
        self.modules.units[id].state = match &result {
            Ok(()) => State::Evaluated,
            Err(fault) => State::Failed(fault.clone()),
        };
        result
    }

    /// True when this scope imports bindings from another module.
    pub(super) fn has_module_aliases(&self, scope: ScopeId) -> bool {
        self.modules.aliases.contains_key(&scope)
    }

    pub(super) fn linked_module_binding(
        &mut self,
        scope: ScopeId,
        name: &str,
    ) -> Option<RuntimeResult<Value>> {
        let binding = self.modules.aliases.get(&scope)?.get(name)?.clone();
        Some(self.read_export(binding))
    }

    pub(super) fn module_getter(&mut self, index: usize) -> RuntimeResult<Value> {
        self.read_export(self.modules.getters[index].clone())
    }

    fn read_export(&mut self, mut binding: Binding) -> RuntimeResult<Value> {
        let mut seen = HashSet::new();
        loop {
            match binding {
                Binding::Namespace(module) => {
                    return self.module_namespace(module).map(Value::Object);
                }
                Binding::Local(scope, name) => {
                    if let Some(alias) = self
                        .modules
                        .aliases
                        .get(&scope)
                        .and_then(|bindings| bindings.get(&name))
                    {
                        if !seen.insert((scope, name)) {
                            return Err(
                                Error::new(ErrorKind::Reference, "cyclic module binding").into()
                            );
                        }
                        binding = alias.clone();
                    } else {
                        let index =
                            self.scopes[scope]
                                .bindings
                                .get_index_of(&name)
                                .ok_or_else(|| {
                                    Error::new(ErrorKind::Reference, "invalid module binding")
                                })?;
                        return self.get(&Reference::Binding(scope, index));
                    }
                }
            }
        }
    }

    fn module_namespace(&mut self, module: ModuleId) -> RuntimeResult<ObjectId> {
        if let Some(object) = self.modules.units[module].namespace {
            return Ok(object);
        }
        let mut names = BTreeSet::new();
        self.modules
            .export_names(module, true, &mut HashSet::new(), &mut names);
        let object = self.object(ObjectKind::Ordinary)?;
        self.objects[object.0].prototype = None;
        self.objects[object.0].extensible = false;
        self.symbol_property(
            object,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Module".into()),
            Attributes::data(false, false, false),
        );
        for name in names {
            if let Ok(Some(binding)) =
                self.modules
                    .resolve_export(module, &name, &mut HashSet::new())
            {
                let index = self.modules.getters.len();
                self.modules.getters.push(binding);
                let function =
                    self.function_builtin(&format!("get {name}"), 0, Native::ModuleBinding(index));
                let mut attributes =
                    Attributes::accessor(Value::Object(function), Value::Undefined);
                attributes.configurable = false;
                self.objects[object.0]
                    .descriptors
                    .insert(name.as_str().into(), attributes);
            }
        }
        self.modules.units[module].namespace = Some(object);
        Ok(object)
    }
}

impl Modules {
    fn resolve_export(
        &self,
        id: ModuleId,
        name: &str,
        visited: &mut HashSet<(ModuleId, String)>,
    ) -> Result<Option<Binding>, ()> {
        if !visited.insert((id, name.to_string())) {
            return Ok(None);
        }
        let unit = &self.units[id];
        if let Some(binding) = unit.exports.get(name) {
            if let Binding::Local(_, name) = binding
                && let Some((module, import, _)) =
                    unit.imports.iter().find(|(_, _, local)| local == name)
            {
                return match import {
                    ImportName::Named(name) => self.resolve_export(*module, name, visited),
                    ImportName::Namespace => Ok(Some(Binding::Namespace(*module))),
                };
            }
            return Ok(Some(binding.clone()));
        }
        if let Some((target, imported)) = unit.indirect.get(name) {
            return self.resolve_export(*target, imported, visited);
        }
        if name == "default" {
            return Ok(None);
        }
        let mut matched = None;
        for &target in &unit.stars {
            if let Some(binding) = self.resolve_export(target, name, visited)? {
                if matched
                    .as_ref()
                    .is_some_and(|previous| previous != &binding)
                {
                    return Err(());
                }
                matched = Some(binding);
            }
        }
        Ok(matched)
    }

    fn export_names(
        &self,
        id: ModuleId,
        include_default: bool,
        visited: &mut HashSet<ModuleId>,
        result: &mut BTreeSet<String>,
    ) {
        if !visited.insert(id) {
            return;
        }
        let unit = &self.units[id];
        result.extend(
            unit.exports
                .keys()
                .chain(unit.indirect.keys())
                .filter(|name| include_default || *name != "default")
                .cloned(),
        );
        for &target in &unit.stars {
            self.export_names(target, false, visited, result);
        }
    }
}

fn url_like(base: &Url, specifier: &str) -> Option<Url> {
    if ["/", "./", "../"]
        .iter()
        .any(|prefix| specifier.starts_with(prefix))
    {
        base.join(specifier).ok()
    } else {
        Url::parse(specifier).ok()
    }
}

fn resolve_specifier(
    maps: &HashMap<String, Option<Url>>,
    base: &Url,
    specifier: &str,
) -> Option<Url> {
    let url = url_like(base, specifier);
    let key = url.as_ref().map_or(specifier, Url::as_str);
    if let Some(target) = maps.get(key) {
        return target.clone();
    }
    if let Some((prefix, target)) = maps
        .iter()
        .filter(|(prefix, _)| prefix.ends_with('/') && key.starts_with(prefix.as_str()))
        .max_by_key(|(prefix, _)| prefix.len())
    {
        let target = target.as_ref()?;
        let joined = target.join(&key[prefix.len()..]).ok()?;
        return joined
            .as_str()
            .starts_with(target.as_str())
            .then_some(joined);
    }
    url
}
