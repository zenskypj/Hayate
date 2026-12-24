mod evaluation;

use crate::hash::{HashMap, HashSet};
use std::{
    collections::{BTreeSet, VecDeque},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::browser::script_policy::{ScriptAttributes, ScriptDigests};
use url::Url;

use super::{
    BindingKind, Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, Reference,
    RuntimeResult, ScopeId, Value,
    dom::ParserResources,
    parser::{
        ImportPhase, Stmt,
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

const TEST_MODULE_URL: &str = "test262:module-source";

impl LocalModules<'_> {
    fn read(&self, url: &Url) -> Result<Vec<u8>, String> {
        let path = url
            .to_file_path()
            .map_err(|()| "module URL is not a local file")?;
        let path = path.canonicalize().map_err(|error| error.to_string())?;
        if !path.starts_with(&self.root) || !path.is_file() {
            return Err("module file is outside the conformance checkout".into());
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|error| error.to_string())?
            .take(self.max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > self.max_bytes {
            return Err("module file exceeds the byte limit".into());
        }
        Ok(bytes)
    }
}

impl ParserResources for LocalModules<'_> {
    fn can_prefetch_modules(&self) -> bool {
        true
    }

    fn styles(&mut self, _: &crate::html::Document) -> crate::resources::Resources {
        crate::resources::Resources::default()
    }

    fn module_data(
        &mut self,
        url: &Url,
        _policy: &crate::browser::script_policy::ScriptPolicy,
        _attributes: &ScriptAttributes,
        kind: &str,
    ) -> Result<(Url, Vec<u8>, ScriptDigests), String> {
        if kind == "json" && !url.path().ends_with(".json") {
            return Err("expected a JSON file".into());
        }
        let bytes = self.read(url)?;
        let digests = ScriptDigests::new(&bytes);
        Ok((url.clone(), bytes, digests))
    }

    fn module_source(
        &mut self,
        url: &Url,
        _: &crate::browser::script_policy::ScriptPolicy,
        _: &ScriptAttributes,
    ) -> Result<Option<Vec<u8>>, String> {
        // Test262 specifies a host-provided module for "<module source>".
        // Compile an empty, valid WebAssembly binary through the regular path.
        if url.as_str() == TEST_MODULE_URL {
            return Ok(Some(b"\0asm\x01\0\0\0".to_vec()));
        }
        let bytes = self.read(url)?;
        Ok(url.path().ends_with(".wasm").then_some(bytes))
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
            String::from_utf8(self.read(url)?).map_err(|error| error.to_string())?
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
    nonce: Option<Arc<str>>,
}

fn dependency_attributes(nonce: Option<Arc<str>>) -> ScriptAttributes {
    ScriptAttributes {
        nonce,
        runtime_created: true,
        ..Default::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Binding {
    Source(ObjectId),
    Local(ScopeId, String),
    Namespace(ModuleId, bool),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum DataKind {
    Json,
    Text,
    Bytes,
}

impl DataKind {
    fn parse(attributes: &[(super::JsString, super::JsString)]) -> RuntimeResult<Option<Self>> {
        match attributes {
            [] => Ok(None),
            [(key, value)] if key.units().iter().copied().eq("type".encode_utf16()) => {
                match value.to_string_lossy().as_str() {
                    "json" => Ok(Some(Self::Json)),
                    "text" => Ok(Some(Self::Text)),
                    "bytes" => Ok(Some(Self::Bytes)),
                    _ => Err(Error::new(ErrorKind::Type, "unsupported module type").into()),
                }
            }
            _ => Err(Error::new(ErrorKind::Type, "unsupported module import attribute").into()),
        }
    }
}

struct Unit {
    scope: ScopeId,
    resource: Option<(Url, ScriptDigests)>,
    body: Arc<[Stmt]>,
    dependencies: Vec<(ModuleId, bool)>,
    has_await: bool,
    parents: Vec<ModuleId>,
    order: usize,
    cycle_root: ModuleId,
    imports: Vec<(ModuleId, ImportName, String)>,
    exports: HashMap<String, Binding>,
    indirect: HashMap<String, (ModuleId, String)>,
    stars: Vec<ModuleId>,
    namespaces: [Option<ObjectId>; 2],
    linked: bool,
    state: State,
}

#[derive(Clone)]
enum State {
    Ready,
    Evaluating,
    Waiting(usize),
    Awaiting,
    Evaluated,
    Failed(Fault),
}

struct PendingImport {
    phase: ImportPhase,
    kind: Option<DataKind>,
    url: Url,
    promise: ObjectId,
    nonce: Option<Arc<str>>,
}

struct ModuleOrigin {
    url: Url,
    nonce: Option<Arc<str>>,
}

#[derive(Default)]
pub(super) struct Modules {
    units: Vec<Unit>,
    urls: HashMap<Url, ModuleId>,
    aliases: HashMap<ScopeId, HashMap<String, Binding>>,
    getters: Vec<Binding>,
    maps: HashMap<String, Option<Url>>,
    scopes: HashMap<ScopeId, ModuleOrigin>,
    meta: HashMap<ScopeId, ObjectId>,
    sources: HashMap<Url, ObjectId>,
    data: HashMap<(Url, DataKind), ModuleId>,
    pending: VecDeque<PendingImport>,
    waiting: Vec<evaluation::Import>,
    next_order: usize,
    script_url: Option<Url>,
}

impl Modules {
    pub(super) fn install_test_source(&mut self) {
        self.maps.insert(
            "<module source>".into(),
            Some(Url::parse(TEST_MODULE_URL).unwrap()),
        );
    }

    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for unit in &self.units {
            mark.scope(unit.scope);
            for binding in unit.exports.values() {
                self.trace_binding(binding, mark);
            }
            for namespace in unit.namespaces.into_iter().flatten() {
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
        for id in self.sources.values() {
            mark.object(*id);
        }
        for import in &self.waiting {
            mark.object(import.promise);
        }
        for import in &self.pending {
            mark.object(import.promise);
        }
    }

    fn trace_binding(&self, binding: &Binding, mark: &mut super::gc::Mark) {
        match binding {
            Binding::Source(id) => mark.object(*id),
            Binding::Local(scope, _) => mark.scope(*scope),
            Binding::Namespace(module, deferred) => {
                if let Some(unit) = self.units.get(*module)
                    && let Some(namespace) = unit.namespaces[usize::from(*deferred)]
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
        let url = Value::String(self.modules.scopes[&scope].url.as_str().into());
        let meta = self.object(ObjectKind::Ordinary)?;
        self.objects[meta.0].prototype = None;
        self.create_data_property(meta, "url".into(), url)?;
        let resolve = self.function_builtin("resolve", 1, Native::ModuleMetaResolve(scope));
        self.create_data_property(meta, "resolve".into(), Value::Object(resolve))?;
        self.modules.meta.insert(scope, meta);
        Ok(Value::Object(meta))
    }

    /// `import.meta.resolve`: the import map and base URL of the calling
    /// module, without fetching anything.
    pub(super) fn module_meta_resolve(
        &mut self,
        scope: ScopeId,
        specifier: Value,
    ) -> RuntimeResult<Value> {
        let specifier = self.as_string(specifier)?.to_string_lossy();
        self.modules
            .scopes
            .get(&scope)
            .and_then(|origin| resolve_specifier(&self.modules.maps, &origin.url, &specifier))
            .map(|url| Value::String(url.as_str().into()))
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Type,
                    format!("cannot resolve module specifier {specifier:?}"),
                )
                .into()
            })
    }

    /// Bytes and media type of a `data:` URL, or of a blob URL created by this
    /// page (or by the page that owns this worker). None means a network URL.
    fn local_module(&self, url: &Url) -> Option<Result<(std::sync::Arc<[u8]>, String), String>> {
        let mut key = url.clone();
        key.set_fragment(None);
        match url.scheme() {
            "blob" => Some(
                self.object_url(key.as_str())
                    .ok_or_else(|| "unknown object URL".into()),
            ),
            "data" => Some(
                data_url::DataUrl::process(key.as_str())
                    .ok()
                    .and_then(|data| {
                        let (bytes, _) = data.decode_to_vec().ok()?;
                        Some((bytes.into(), data.mime_type().to_string()))
                    })
                    .ok_or_else(|| "invalid data URL".into()),
            ),
            _ => None,
        }
    }

    fn local_script_module(&self, url: &Url) -> Option<Result<PrefetchedModule, String>> {
        Some(self.local_module(url)?.and_then(|(bytes, mime)| {
            if !super::worker::javascript_mime(&mime) {
                return Err(format!("expected a JavaScript module, received {mime:?}"));
            }
            let source = String::from_utf8_lossy(&bytes);
            Ok(PrefetchedModule::from((
                url.clone(),
                source.trim_start_matches('\u{feff}').to_owned(),
                ScriptDigests::new(&bytes),
            )))
        }))
    }

    pub(super) fn set_module_referrer(&mut self, url: Url) {
        self.modules.script_url = Some(url);
    }

    pub(super) fn install_module_source(&mut self, wasm_prototype: ObjectId) {
        let constructor =
            self.function_builtin("AbstractModuleSource", 0, Native::AbstractModuleSource);
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(constructor, prototype);
        self.intrinsics.module_source_constructor = Some(constructor);
        self.objects[wasm_prototype.0].prototype = Some(prototype);
        let getter = self.function_builtin("get [Symbol.toStringTag]", 0, Native::ModuleSourceTag);
        let key = self.symbol_key(WellKnown::ToStringTag);
        let mut attributes = Attributes::accessor(Value::Object(getter), Value::Undefined);
        attributes.enumerable = false;
        self.objects[prototype.0]
            .descriptors
            .insert(key, attributes);
    }

    fn source_module(
        &mut self,
        url: Url,
        nonce: Option<Arc<str>>,
        loader: &mut impl ParserResources,
    ) -> RuntimeResult<Value> {
        let attributes = dependency_attributes(nonce);
        if !loader.module_allowed(&url, &self.script_policy, &attributes) {
            return Err(Error::new(ErrorKind::Type, "module source blocked by policy").into());
        }
        if let Some(&id) = self.modules.sources.get(&url) {
            return Ok(Value::Object(id));
        }
        let bytes = loader
            .module_source(&url, &self.script_policy, &attributes)
            .map_err(|message| Error::new(ErrorKind::Type, message))?
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Syntax,
                    "module has no source-phase representation",
                )
            })?;
        if bytes.len() > self.limits.source_bytes {
            return Err(
                Error::new(ErrorKind::Limit, "module source exceeds the byte limit").into(),
            );
        }
        self.charge(1 + bytes.len() / 8)?;
        let constructor = self.intrinsics.wasm_constructors.unwrap()[0];
        let module = self.wasm_compile(constructor, &bytes)?;
        if let Value::Object(id) = module {
            self.modules.sources.insert(url, id);
        }
        Ok(module)
    }

    /// JSON, text and bytes are synthetic modules. Keep their module-map entries
    /// separate from scripts and one another, even for the same URL.
    fn data_module(
        &mut self,
        url: Url,
        kind: DataKind,
        nonce: Option<Arc<str>>,
        loader: &mut impl ParserResources,
    ) -> RuntimeResult<ModuleId> {
        let attributes = dependency_attributes(nonce);
        if !loader.module_allowed(&url, &self.script_policy, &attributes) {
            return Err(Error::new(ErrorKind::Type, "module blocked by policy").into());
        }
        if let Some(&id) = self.modules.data.get(&(url.clone(), kind)) {
            let (response_url, _) = self.modules.units[id].resource.as_ref().unwrap();
            if !loader.module_allowed(response_url, &self.script_policy, &attributes) {
                return Err(Error::new(ErrorKind::Type, "cached module blocked by policy").into());
            }
            return Ok(id);
        }
        let media = match kind {
            DataKind::Json => "json",
            DataKind::Text => "text",
            DataKind::Bytes => "bytes",
        };
        let (response_url, bytes, digests) = if let Some(local) = self.local_module(&url) {
            let (bytes, mime) = local.map_err(|message| Error::new(ErrorKind::Type, message))?;
            let essence = mime.split(';').next().unwrap_or_default().trim();
            if kind == DataKind::Json
                && !matches!(essence, "application/json" | "text/json")
                && !essence.ends_with("+json")
            {
                return Err(Error::new(ErrorKind::Type, "expected a JSON module").into());
            }
            (url.clone(), bytes.to_vec(), ScriptDigests::new(&bytes))
        } else {
            loader
                .module_data(&url, &self.script_policy, &attributes, media)
                .map_err(|message| Error::new(ErrorKind::Type, message))?
        };
        if bytes.len() > self.limits.source_bytes {
            return Err(
                Error::new(ErrorKind::Limit, "module source exceeds the byte limit").into(),
            );
        }
        self.charge(1 + bytes.len() / 8)?;
        let value = match kind {
            DataKind::Bytes => {
                let view = self.byte_array(bytes)?;
                if let Value::Object(id) = view
                    && let ObjectKind::TypedArray(array) = &self.objects[id.0].kind
                {
                    let buffer = array.buffer;
                    self.objects[buffer.0].immutable_buffer = true;
                }
                view
            }
            DataKind::Json | DataKind::Text => {
                let text = String::from_utf8_lossy(&bytes);
                let text = super::JsString::from(text.strip_prefix('\u{feff}').unwrap_or(&text));
                if kind == DataKind::Json {
                    self.parse_json(&text)?
                } else {
                    Value::String(text)
                }
            }
        };
        let scope = self.scope(self.intrinsics.scope, Some(Value::Undefined))?;
        self.capture_scope(scope);
        self.scopes[scope].variable_scope = scope;
        self.bind(scope, "default", BindingKind::Const, Some(value))?;
        let id = self.modules.units.len();
        self.modules.units.push(Unit {
            scope,
            resource: Some((response_url, digests)),
            body: Arc::from([]),
            has_await: false,
            dependencies: Vec::new(),
            parents: Vec::new(),
            order: 0,
            cycle_root: id,
            imports: Vec::new(),
            exports: HashMap::from_iter([(
                "default".into(),
                Binding::Local(scope, "default".into()),
            )]),
            indirect: HashMap::default(),
            stars: Vec::new(),
            namespaces: [None; 2],
            linked: true,
            state: State::Evaluated,
        });
        self.modules.data.insert((url, kind), id);
        Ok(id)
    }

    fn import_options(&mut self, options: Value) -> RuntimeResult<Option<DataKind>> {
        if options == Value::Undefined {
            return Ok(None);
        }
        if !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "import options must be an object").into());
        }
        let attributes = self.read_property(&options, &"with".into())?;
        if attributes == Value::Undefined {
            return Ok(None);
        }
        let Value::Object(id) = attributes else {
            return Err(Error::new(ErrorKind::Type, "import attributes must be an object").into());
        };
        // Visit enumerable string keys in order before rejecting unsupported
        // attributes. A later getter can throw and its exception takes priority.
        let mut entries = Vec::new();
        let mut non_string = false;
        for key in self.own_keys(id, false)? {
            if key.as_string().is_some() && self.own_property_enumerability(id, &key)? == Some(true)
            {
                let value = self.read_property(&attributes, &key)?;
                if let Value::String(value) = value {
                    entries.push((key.as_string().unwrap().clone(), value));
                } else {
                    non_string = true;
                }
            }
        }
        if non_string {
            return Err(
                Error::new(ErrorKind::Type, "import attribute values must be strings").into(),
            );
        }
        DataKind::parse(&entries)
    }

    pub(super) fn dynamic_module_import(
        &mut self,
        scope: ScopeId,
        phase: ImportPhase,
        specifier: Value,
        options: Value,
    ) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let request = (|| {
            let specifier = self.as_string(specifier)?.to_string_lossy();
            let kind = self.import_options(options)?;
            let (base, nonce) = if let Some(scope) = self.module_scope(scope) {
                let origin = &self.modules.scopes[&scope];
                (origin.url.clone(), origin.nonce.clone())
            } else if let Some(url) = &self.modules.script_url {
                (url.clone(), None)
            } else if let Some(dom) = &self.dom {
                (
                    crate::browser::document_base(&dom.document, &dom.location),
                    None,
                )
            } else {
                return Err(Error::new(
                    ErrorKind::Type,
                    "dynamic import requires a document loader",
                )
                .into());
            };
            resolve_specifier(&self.modules.maps, &base, &specifier)
                .map(|url| (url, kind, nonce))
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::Type,
                        format!("cannot resolve module specifier {specifier:?}"),
                    )
                    .into()
                })
        })();
        match request {
            Ok((url, kind, nonce)) => self.modules.pending.push_back(PendingImport {
                kind,
                phase,
                url,
                promise,
                nonce,
            }),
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
        let PendingImport {
            kind,
            phase,
            url,
            promise,
            nonce,
        } = self.modules.pending.pop_front()?;
        let request = (|| {
            let module = if let Some(kind) = kind {
                let module = self.data_module(url, kind, nonce, loader)?;
                if phase == ImportPhase::Source {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        "module has no source-phase representation",
                    )
                    .into());
                }
                module
            } else if phase == ImportPhase::Source {
                return self.source_module(url, nonce, loader).map(Ok);
            } else {
                let attributes = dependency_attributes(nonce);
                self.link_module_graph(url.clone(), Some(url), None, Some(&attributes), loader)?
            };
            let deferred = phase == ImportPhase::Deferred;
            let dependencies = self.modules.evaluation_targets(module, deferred);
            for &dep in &dependencies {
                self.evaluate_module(dep)?;
            }
            Ok(Err(evaluation::Import {
                module,
                promise,
                deferred,
                dependencies,
            }))
        })();
        let result = match request {
            Ok(Ok(source)) => self.settle_host_promise(promise, Ok(source)),
            Ok(Err(import)) => self.resolve_import(import),
            Err(fault) => self.settle_host_promise(promise, Err(fault)),
        }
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
        self.evaluate_local_source(root, entry, source, true)
    }

    /// Classic scripts have a referrer URL for import() but retain a script
    /// global environment, including sloppy assignment and top-level this.
    #[doc(hidden)]
    pub fn evaluate_local_script(
        &mut self,
        root: &Path,
        entry: &Path,
        source: &str,
    ) -> Result<Value, (LocalModulePhase, Error)> {
        self.evaluate_local_source(root, entry, source, false)
    }

    fn evaluate_local_source(
        &mut self,
        root: &Path,
        entry: &Path,
        source: &str,
        module: bool,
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
        let previous = self.modules.script_url.take();
        let result = (|| {
            let mut top_level = None;
            let value = if module {
                self.reset_budget();
                let entry = self
                    .link_module_graph(url.clone(), Some(url), None, None, &mut loader)
                    .map_err(|fault| (LocalModulePhase::Resolution, self.public_error(fault)))?;
                top_level = Some(entry);
                let value = self
                    .evaluate_module(entry)
                    .map(|()| Value::Undefined)
                    .map_err(|fault| self.public_error(fault));
                self.complete_evaluation(value)
            } else {
                self.modules.script_url = Some(url);
                self.evaluate(source)
            }
            .map_err(|error| (LocalModulePhase::Runtime, error))?;
            loop {
                while self.has_pending_module_imports() {
                    self.charge(1)
                        .map_err(|fault| (LocalModulePhase::Runtime, self.public_error(fault)))?;
                    if let Some(result) = self.evaluate_pending_import(&mut loader) {
                        result.map_err(|error| (LocalModulePhase::Runtime, error))?;
                    }
                }
                if self.test_host.is_none() {
                    break;
                }
                self.drain_test262_jobs()
                    .map_err(|error| (LocalModulePhase::Runtime, error))?;
                if !self.has_pending_module_imports() {
                    break;
                }
            }
            if let Some(id) = top_level {
                match self.modules.completed(id) {
                    Ok(true) => {}
                    Ok(false) => {
                        return Err((
                            LocalModulePhase::Runtime,
                            Error::new(
                                ErrorKind::Limit,
                                "module evaluation still pending after the job queue drained",
                            ),
                        ));
                    }
                    Err(fault) => {
                        return Err((LocalModulePhase::Runtime, self.public_error(fault)));
                    }
                }
            }
            Ok(value)
        })();
        self.modules.script_url = previous;
        result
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
        let mut graph = ModuleGraph {
            nonce: attributes.and_then(|attributes| attributes.nonce.clone()),
            ..Default::default()
        };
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
        let defaults = dependency_attributes(graph.nonce.clone());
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
            if !self.modules.units[id].linked
                && let State::Failed(fault) = &self.modules.units[id].state
            {
                return Err(fault.clone());
            }
            return Ok(id);
        }
        if depth >= MAX_MODULE_DEPTH {
            return Err(Error::new(ErrorKind::Limit, "module dependency depth exceeded").into());
        }
        let fetched = prefetched
            .or_else(|| self.local_script_module(&url))
            .unwrap_or_else(|| {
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
            if !self.modules.units[id].linked
                && let State::Failed(fault) = &self.modules.units[id].state
            {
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
        let scope = self.scope(self.intrinsics.scope, Some(Value::Undefined))?;
        self.capture_scope(scope);
        self.scopes[scope].variable_scope = scope;
        self.modules.scopes.insert(
            scope,
            ModuleOrigin {
                url: base.clone(),
                nonce: graph.nonce.clone(),
            },
        );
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
            has_await: module.body.iter().any(super::resumable::statement_suspends),
            body: module.body,
            dependencies: Vec::new(),
            parents: Vec::new(),
            order: 0,
            cycle_root: id,
            imports: Vec::new(),
            exports: HashMap::default(),
            indirect: HashMap::default(),
            stars: Vec::new(),
            namespaces: [None; 2],
            linked: false,
            state: State::Ready,
        });
        if let Some(requested) = requested {
            self.modules.urls.insert(requested, id);
            self.modules.urls.insert(base.clone(), id);
        }
        let result: RuntimeResult<()> = (|| {
            for (index, request) in module.requests.iter().enumerate() {
                if request.phase == ImportPhase::Source {
                    if DataKind::parse(&request.attributes)?.is_some() {
                        return Err(Error::new(
                            ErrorKind::Syntax,
                            "module has no source-phase representation",
                        )
                        .into());
                    }
                    let url = resolve_specifier(&self.modules.maps, &base, &request.specifier)
                        .ok_or_else(|| {
                            Error::new(ErrorKind::Type, "cannot resolve module source")
                        })?;
                    self.source_module(url, graph.nonce.clone(), loader)?;
                    continue;
                }
                if depth + 1 < MAX_MODULE_DEPTH {
                    self.prefetch_sibling_modules(&base, &module.requests[index..], loader, graph);
                }
                self.module_dependency(id, &base, request, loader, graph, depth)?;
            }
            let mut source_bindings = HashMap::default();
            for request in module.imports {
                if request.request.phase == ImportPhase::Source {
                    let url =
                        resolve_specifier(&self.modules.maps, &base, &request.request.specifier)
                            .ok_or_else(|| {
                                Error::new(ErrorKind::Type, "cannot resolve module source")
                            })?;
                    let source = self.source_module(url, graph.nonce.clone(), loader)?;
                    for (_, local) in request.bindings {
                        if let Value::Object(object) = source {
                            source_bindings.insert(local.clone(), Binding::Source(object));
                        }
                        if let Some(binding) = self.scopes[scope].bindings.get_mut(&local) {
                            binding.value = Some(source.clone());
                        }
                    }
                    continue;
                }
                let dependency =
                    self.module_dependency(id, &base, &request.request, loader, graph, depth)?;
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
                        self.modules.units[id].exports.insert(
                            name,
                            source_bindings
                                .get(&local)
                                .cloned()
                                .unwrap_or(Binding::Local(scope, local)),
                        );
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
                            ImportName::Namespace | ImportName::DeferredNamespace => {
                                self.modules.units[id].exports.insert(
                                    name,
                                    Binding::Namespace(
                                        dependency,
                                        matches!(import, ImportName::DeferredNamespace),
                                    ),
                                );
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
        let attributes = dependency_attributes(graph.nonce.clone());
        let resolve = |request: &ModuleRequest| {
            if !request.attributes.is_empty() || request.phase == ImportPhase::Source {
                return None;
            }
            resolve_specifier(&self.modules.maps, base, &request.specifier)
                .filter(|url| !matches!(url.scheme(), "blob" | "data"))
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
        request: &ModuleRequest,
        loader: &mut impl ParserResources,
        graph: &mut ModuleGraph,
        depth: usize,
    ) -> RuntimeResult<ModuleId> {
        let specifier = &request.specifier;
        let url = resolve_specifier(&self.modules.maps, base, specifier).ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                format!("cannot resolve module specifier {specifier:?}"),
            )
        })?;
        let kind = DataKind::parse(&request.attributes)
            .map_err(|_| Error::new(ErrorKind::Syntax, "unsupported static module attribute"))?;
        let id = match kind {
            Some(kind) => self.data_module(url, kind, graph.nonce.clone(), loader)?,
            None => self.load_script_module(url, loader, graph, depth + 1, None)?,
        };
        let edge = (id, request.phase == ImportPhase::Deferred);
        if !self.modules.units[owner].dependencies.contains(&edge) {
            self.modules.units[owner].dependencies.push(edge);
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
            let mut aliases = HashMap::default();
            for (module, name, local) in imports {
                let binding = match name {
                    ImportName::Named(name) => self.require_export(module, &name)?,
                    ImportName::Namespace => Binding::Namespace(module, false),
                    ImportName::DeferredNamespace => Binding::Namespace(module, true),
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
            .resolve_export(module, name, &mut HashSet::default())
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
        let mut seen = HashSet::default();
        loop {
            match binding {
                Binding::Source(id) => return Ok(Value::Object(id)),
                Binding::Namespace(module, deferred) => {
                    return self
                        .module_namespace_for(module, deferred)
                        .map(Value::Object);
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

    /// Symbols and the promise assimilation key on a deferred namespace
    /// use ordinary lookup. All other reads (including missing exports)
    /// and own-key enumeration require synchronous evaluation.
    pub(super) fn ensure_namespace(
        &mut self,
        object: ObjectId,
        key: Option<&super::PropertyKey>,
    ) -> RuntimeResult<()> {
        let ObjectKind::ModuleNamespace {
            module,
            deferred: true,
        } = self.objects[object.0].kind
        else {
            return Ok(());
        };
        if key.is_some_and(|key| key.as_string().is_none() || super::is_ascii(key.units(), "then"))
        {
            return Ok(());
        }
        if !self.modules.ready_for_sync(module, &mut HashSet::default()) {
            return Err(
                Error::new(ErrorKind::Type, "deferred module is already evaluating").into(),
            );
        }
        self.evaluate_module(module)
    }

    fn module_namespace_for(
        &mut self,
        module: ModuleId,
        deferred: bool,
    ) -> RuntimeResult<ObjectId> {
        let phase = usize::from(deferred);
        if let Some(object) = self.modules.units[module].namespaces[phase] {
            return Ok(object);
        }
        let mut names = BTreeSet::new();
        self.modules
            .export_names(module, true, &mut HashSet::default(), &mut names);
        let object = self.object(ObjectKind::ModuleNamespace { module, deferred })?;
        self.objects[object.0].prototype = None;
        self.objects[object.0].extensible = false;
        self.symbol_property(
            object,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String(
                if deferred {
                    "Deferred Module"
                } else {
                    "Module"
                }
                .into(),
            ),
            Attributes::data(false, false, false),
        );
        for name in names {
            if deferred && name == "then" {
                continue;
            }
            if let Ok(Some(binding)) =
                self.modules
                    .resolve_export(module, &name, &mut HashSet::default())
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
        self.modules.units[module].namespaces[phase] = Some(object);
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
                    ImportName::Namespace => Ok(Some(Binding::Namespace(*module, false))),
                    ImportName::DeferredNamespace => Ok(Some(Binding::Namespace(*module, true))),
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

impl super::dom::ScriptPage {
    /// Whether `import()` is waiting for its host to call back with a loader.
    pub fn has_pending_module_imports(&self) -> bool {
        self.realm.has_pending_module_imports()
    }
}
