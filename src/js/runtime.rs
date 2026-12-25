mod abort;
mod array_methods;
mod audio;
mod bigint;
mod binary;
mod bytecode;
mod callback_clock;
mod classes;
mod collections;
mod crypto;
mod date;
mod descriptors;
mod disposal;
pub(crate) mod dom;
mod errors;
mod events;
mod execution_plan;
mod extensions_api;
mod fetch;
mod for_in;
mod form;
mod functions;
mod gc;
pub(crate) mod history;
mod intl;
mod iterators;
mod json;
mod math;
mod media;
pub(crate) use media::VisualViewport;
mod media_capture;
mod messaging;
mod misc;
mod modern;
mod modules;
mod own_properties;
mod scripts;
pub use modules::LocalModulePhase;
pub(crate) use scripts::ScriptDownload;
mod navigator_ext;
mod numbers;
mod point;
mod promises;
mod properties;
mod proxy;
mod realms;
pub(super) mod regexp;
mod resumable;
pub(super) use resumable::parameters_suspend;
#[cfg(any(target_os = "linux", windows))]
mod rtc_peer;
mod screen;
mod sequence_methods;
mod site_permissions;
mod storage;
mod streams;
mod structured_clone;
mod styles;
mod stylesheet;
mod symbols;
mod templates;
mod temporal;
mod test_host;
mod text_encoding;
mod timers;
mod tokens;
mod uri;
mod url_api;
mod wasm;
mod weak_refs;
mod webgl;
#[cfg(any(target_os = "linux", windows))]
mod webgpu;
mod websocket;
pub(crate) mod windows;
mod worker;

use crate::hash::IndexMap;
use crate::html::NodeId;
pub use dom::ScriptPage;
pub(crate) use dom::{EnterKey, KeyboardInput, ParserResources, PointerClick};
pub(crate) use timers::NavigationTiming;

use crate::hash::{HashMap, HashSet};
use std::sync::Arc;

use super::{
    BigInt, Error, ErrorKind, JsString, Value,
    parser::{
        self, BindingKind, ChainPart, Declarator, Expr, Function, Parameter, ParameterPattern,
        Property, Stmt,
    },
    value::{ObjectId, PropertyKey, number_text, string_number, to_u32},
};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub source_bytes: usize,
    pub steps: usize,
    pub call_depth: usize,
    pub allocations: usize,
    /// ArrayBuffer bytes or typed array elements per allocation. None keeps
    /// the allocation budget as the fallback for custom embedders.
    pub buffer_limit: Option<usize>,
    /// Wall-clock ceiling for one task, mirroring a browser's unresponsive
    /// script watchdog. `None` keeps only the step budget.
    pub wall_clock: Option<std::time::Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: Self::DEFAULT_SOURCE_BYTES,
            steps: 1_000_000,
            call_depth: 8192,
            allocations: 160_000,
            buffer_limit: None,
            wall_clock: None,
        }
    }
}

impl Limits {
    const DEFAULT_SOURCE_BYTES: usize = 2 * 1024 * 1024;

    pub(crate) fn for_browsing() -> Self {
        Self {
            source_bytes: usize::MAX,
            // Real applications run long synchronous stretches (large tables,
            // editors, benchmark loops), so the wall clock is the real
            // interruption and steps stay unbounded.
            steps: usize::MAX,
            allocations: 8_000_000,
            buffer_limit: Some(8_000_000),
            wall_clock: Some(std::time::Duration::from_secs(10)),
            ..Self::default()
        }
    }

    fn buffer_limit(self) -> usize {
        self.buffer_limit.unwrap_or(self.allocations)
    }

    fn value_units(self) -> usize {
        self.source_bytes.min(Self::DEFAULT_SOURCE_BYTES)
    }
}

type ScopeId = usize;
type RuntimeResult<T> = Result<T, Fault>;

#[derive(Clone, Debug)]
enum Fault {
    Error(Error),
    Throw(Value),
}

impl From<Error> for Fault {
    fn from(value: Error) -> Self {
        Self::Error(value)
    }
}

impl Fault {
    fn at_call(mut self, offset: usize) -> Self {
        if let Self::Error(error) = &mut self
            && error.kind == ErrorKind::Type
            && error.message.ends_with("is not callable")
        {
            error.offset.get_or_insert(offset);
        }
        self
    }
}

#[derive(Debug, Clone)]
struct Binding {
    value: Option<Value>,
    kind: BindingKind,
    deletable: bool,
    enumerable: bool,
}

#[derive(Debug)]
struct Scope {
    outer: Option<ScopeId>,
    variable_scope: ScopeId,
    bindings: IndexMap<String, Binding>,
    this: Option<Value>,
    new_target: Option<Value>,
    method: Option<classes::MethodScope>,
    /// The binding object of a `with` statement, consulted before declarations.
    object: Option<ObjectId>,
    captured: bool,
}

#[derive(Clone, Debug)]
struct Closure {
    function: Arc<Function>,
    scope: ScopeId,
}

#[derive(Clone, Copy, Debug)]
enum Native {
    Dom(dom::DomMethod),
    Instruction(dom::DomMethod),
    NamedNodeMap(dom::DomMethod),
    NodeFirstChild,
    Platform(&'static str, &'static str, Option<bool>),
    TreeProperty(&'static str, bool),
    Reflected(&'static dom::reflection::Field, bool),
    Hyperlink(&'static str, bool),
    DocumentReferrer,
    DocumentImages,
    DocumentAll,
    Proxy(proxy::Method),
    Reflect(proxy::ReflectMethod),
    Modern(modern::Method),
    DomParser(dom::parser::Method),
    CustomElements(dom::custom_elements::Method),
    Tokens(tokens::Method),
    Abort(abort::Method),
    Event(events::Method),
    CssSupports,
    CssStyle(styles::Method),
    CssSheet(stylesheet::Method),
    Location(dom::LocationMethod),
    Media(media::Method),
    Fetch(fetch::Method),
    Json(json::Method),
    Math(math::Method),
    Number(numbers::Method),
    Url(url_api::Method),
    Storage(storage::Method),
    Timer(timers::Method),
    DialogCloseEvent(ObjectId),
    Promise(promises::Method),
    Disposable(disposal::Kind, disposal::Method),
    Resumable(resumable::Method),
    ObjectProperty(properties::Method),
    RegExp(regexp::Method),
    Log(&'static str),
    WebstoreInstall,
    Noop,
    Base64Encode,
    Base64Decode,
    TypedArray(binary::Method),
    DataView(binary::DataViewMethod),
    IsBufferView,
    ToNumber,
    ToString,
    StringRaw,
    ToBoolean,
    IsNaN,
    IsFinite,
    SameValue,
    Object,
    Array,
    ObjectToString,
    ObjectToLocaleString,
    ObjectValueOf,
    BoxedToString,
    ArrayToString,
    FunctionToString,
    ErrorToString,
    IsError,
    ErrorStack(bool),
    FunctionCall,
    FunctionApply,
    FunctionBind,
    FunctionConstructor,
    FunctionPrototype,
    FunctionCaller,
    Screen(screen::Method),
    IsArray,
    ArrayOf,
    ArraySpecies,
    ArrayFrom,
    ArrayFromAsync,
    PrepareArrayFromAsync,
    ArrayPush,
    ArrayPop,
    ArrayJoin,
    Sequence(sequence_methods::Method),
    ArrayMethod(array_methods::Method),
    Collection(collections::Kind, collections::Method),
    CollectionNext,
    TextEncoding(text_encoding::Method),
    Stream(streams::Method),
    Crypto(crypto::Method),
    ExtensionRuntime(extensions_api::Method),
    ExtensionEvent(extensions_api::EventKind, extensions_api::EventOperation),
    ExtensionApi(extensions_api::ApiMethod),
    ExtensionStorage(crate::extensions::storage::Operation),
    WebAssemblyValidate,
    WasmReflect(wasm::Reflection),
    Eval,
    Symbol(symbols::Method),
    Iterator(iterators::Method),
    PerformanceNow,
    Performance(timers::PerformanceMethod),
    ModuleBinding(usize),
    ModuleComplete(usize, bool),
    AbstractModuleSource,
    ModuleSourceTag,
    ModuleMetaResolve(ScopeId),
    History(history::Method),
    IntlLocale(intl::Method),
    IntlFormat(intl::FormatMethod),
    IntlCollator(intl::collator::Method),
    IntlSegmenter(intl::segmenter::Method),
    Path2D(dom::path2d::Method),
    Animation(dom::animation::Method),
    #[cfg(any(target_os = "linux", windows))]
    RtcCaptureKind,
    WebSocket(websocket::Method),
    MutationObserver(dom::mutation_observer::Method),
    ResizeObserver(dom::resize_observer::Method),
    IntersectionObserver(dom::intersection_observer::Method),
    Uri(uri::Method),
    BigInt(bigint::Method),
    Message(messaging::Method),
    Temporal(temporal::Method),
    Image(dom::image::Method),
    Canvas(dom::canvas::Method),
    WebGl(webgl::Method),
    #[cfg(any(target_os = "linux", windows))]
    Gpu(webgpu::Method),
    Navigator(navigator_ext::Method),
    Form(form::Method),
    Misc(misc::Method),
    Capture(media_capture::Method),
    MiscDeliver(usize),
    IdleTimeRemaining,
    Worker(worker::Method),
    Window(windows::Method),
    Table(dom::table::Method),
    Audio(audio::Method),
    InputSizeGet,
    InputSizeSet,
    InputProperty(dom::InputField, bool),
    ScriptProperty(dom::ScriptField, bool),
    Date(date::Method),
    Point(point::Method),
    WebAssemblyCompile,
    WebAssemblyInstantiate,
    WebAssemblyStreaming(bool),
    WasmStreamResponse(bool),
    WebAssemblyModule,
    WebAssemblyInstance,
    WebAssemblyMemory,
    WebAssemblyTable,
    WebAssemblyGlobal,
    WasmMemoryBuffer,
    WasmMemoryGrow,
    WasmTableGet,
    WasmTableSet,
    WasmTableGrow,
    WasmTableLength,
    WasmGlobalValue(bool),
    WasmGlobalValueOf,
    WasmFunction(wasmi::Func),
    ArrayBuffer,
    TransferArrayBuffer(bool),
    Shared(binary::shared::Method),
    Atomic(binary::atomics::Method),
    TestHost(test_host::Method),
    FrameFunction(ObjectId),
    DataViewConstructor,
    TypedArrayConstructor(binary::Element),
    Error(&'static str),
}

#[derive(Debug)]
enum ObjectKind {
    Temporal(Box<temporal::TemporalValue>),
    Global,
    WindowProxy,
    FrameReference,
    Math,
    WebUrl(Box<url_api::WebUrl>),
    SearchParams(Box<url_api::SearchParams>),
    ParamsIterator(url_api::ParamsIterator),
    DomNode(NodeId),
    DomCursor(std::sync::Arc<std::sync::Mutex<crate::html::LiveCursor>>),
    CssSheet(NodeId, Option<ObjectId>),
    CssMediaList(ObjectId),
    CssRuleList(stylesheet::List),
    CssRule(Box<stylesheet::LiveRule>),
    Canvas2d(NodeId, Option<ObjectId>),
    OffscreenCanvas(NodeId, Option<ObjectId>),
    ImageBitmap(Box<dom::canvas::Bitmap>),
    Path2D(Box<Vec<crate::html::canvas::PathPart>>),
    Animation(Box<dom::animation::State>),
    WebSocket(Box<websocket::Socket>),
    WebGl(Box<webgl::Context>),
    WebGlTarget(Box<webgl::attachments::Resource>),
    #[cfg(any(target_os = "linux", windows))]
    WebGlResource(webgl::gpu::Resource),
    #[cfg(any(target_os = "linux", windows))]
    Gpu(Box<webgpu::Object>),
    CanvasTextMetrics(Box<[f64; 12]>),
    Segmenter(Box<intl::segmenter::Segmenter>),
    Segments(Box<intl::segmenter::Segments>),
    ClipboardItem(Vec<(String, Value)>),
    Blob(worker::Blob),
    CryptoKey(Box<crypto::CryptoKey>),
    Worker,
    AudioContext(Box<audio::Context>),
    AudioBuffer(Box<audio::Buffer>),
    AudioSource(Box<audio::Source>),
    AudioDestination,
    DomImplementation(NodeId),
    DomTokenList(tokens::TokenSource),
    ComputedStyle(Option<(NodeId, Option<crate::css::PseudoElement>)>),
    InlineStyle(styles::Owner),
    Dataset(NodeId),
    Location,
    IntlLocale(Box<icu_locale::Locale>),
    IntlFormat(intl::Formatter),
    IntlCollator(Box<intl::collator::Instance>),
    MediaList(Box<media::MediaList>),
    DomEvent(Box<events::Event>),
    MutationObserver(Value),
    MutationRecord(Box<[Value; 9]>),
    ResizeObserver(Box<dom::resize_observer::Observer>),
    ResizeObserverEntry(Box<[Value; 5]>),
    ResizeObserverSize([f64; 2]),
    IntersectionObserver(Box<dom::intersection_observer::Observer>),
    IntersectionEntry(Box<[Value; 8]>),
    EventTarget,
    AbortController(ObjectId),
    AbortSignal(Box<abort::Signal>),
    DomCollection(dom::Collection),
    DomAttributes(NodeId),
    DomAttribute(dom::AttributeNode),
    Ordinary,
    ModuleNamespace {
        module: usize,
        deferred: bool,
    },
    Proxy {
        target: ObjectId,
        handler: Value,
    },
    RawJson(JsString),
    RegExp {
        pattern: Arc<regexp::Pattern>,
        legacy: bool,
    },
    Storage(crate::browser::storage::Area),
    Boxed(Value),
    Iterator(iterators::Cursor),
    Performance(std::time::Instant),
    Date(f64),
    DomPoint([f64; 4], bool),
    Error(JsString),
    DomException(Box<abort::Exception>),
    Promise(promises::State),
    Resumable(Box<resumable::State>),
    Codec(Box<streams::Codec>),
    Stream(Box<streams::Stream>),
    StreamReader(streams::Reader),
    StreamController(ObjectId),
    FetchResponse(fetch::Response),
    BodyRead(Box<fetch::BodyRead>),
    FetchHeaders(ureq::http::HeaderMap, fetch::Guard),
    PromiseInternal(promises::Internal),
    Disposable(Box<disposal::Stack>),
    Array(u32),
    Collection(Box<collections::Collection>),
    CollectionIterator(collections::Cursor),
    TextEncoder,
    TextDecoder(text_encoding::Decoder),
    ArrayBuffer(Vec<u8>),
    SharedArrayBuffer(std::sync::Arc<binary::shared::Shared>),
    DetachedArrayBuffer,
    DataView(binary::View),
    TypedArray(binary::View),
    WasmModule(std::rc::Rc<wasm::Compiled>),
    WasmInstance(ObjectId),
    FormData(Vec<(String, form::Entry)>),
    FileReader(form::FileReader),
    FileReaderSync,
    PerformanceObserver(Value),
    PerformanceObserverEntryList(Vec<ObjectId>),
    Notification,
    Capture(Box<media_capture::Object>),
    BroadcastChannel {
        name: String,
    },
    WasmSharedMemory {
        buffer: ObjectId,
        maximum: usize,
    },
    WasmMemory {
        memory: wasmi::Memory,
        buffer: ObjectId,
    },
    WasmTable {
        elements: Vec<Value>,
        maximum: Option<u32>,
    },
    WasmGlobal {
        value: Value,
        mutable: bool,
    },
    Function(Closure),
    BoundFunction(Box<functions::Bound>),
    Native(Native),
    /// A collected slot. Reaching one means the collector root set was wrong.
    Dead,
}

#[derive(Debug)]
struct Object {
    /// Distinguishes new occupants of reused slots at loop GC boundaries.
    birth: u64,
    /// Object and own-property allocations charged during this job.
    charges: usize,
    kind: ObjectKind,
    properties: own_properties::OwnProperties,
    descriptors: descriptors::Descriptors,
    prototype: Option<ObjectId>,
    extensible: bool,
    immutable_buffer: bool,
    // Function metadata is synthesized lazily until deleted.
    deleted_name: bool,
    deleted_length: bool,
    realm: u32,
}

impl Object {
    fn new(kind: ObjectKind) -> Self {
        let extensible = !matches!(kind, ObjectKind::RawJson(_));
        let properties = if matches!(kind, ObjectKind::Array(_)) {
            own_properties::OwnProperties::dense_array()
        } else {
            own_properties::OwnProperties::default()
        };
        Self {
            birth: 0,
            charges: 0,
            kind,
            properties,
            descriptors: descriptors::Descriptors::default(),
            prototype: None,
            extensible,
            immutable_buffer: false,
            deleted_name: false,
            deleted_length: false,
            realm: 0,
        }
    }
}

#[derive(Clone, Debug)]
enum Reference {
    Binding(ScopeId, usize),
    Unresolved(String, ScopeId),
    Property(Value, PropertyKey),
    Super(Value, ObjectId, PropertyKey),
    Private(Value, classes::PrivateName),
}

#[derive(Debug)]
enum Operand {
    Reference(Reference),
    Value(Value),
}

impl Operand {
    fn value(&self, realm: &mut Realm) -> RuntimeResult<Value> {
        match self {
            Self::Reference(reference) => realm.get(reference),
            Self::Value(value) => Ok(value.clone()),
        }
    }

    fn receiver(self) -> Value {
        match self {
            Self::Reference(
                Reference::Property(base, _)
                | Reference::Super(base, _, _)
                | Reference::Private(base, _),
            ) => base,
            _ => Value::Undefined,
        }
    }

    fn callable_name(&self, realm: &Realm) -> Option<String> {
        match self {
            Self::Reference(Reference::Binding(scope, index)) => realm.scopes[*scope]
                .bindings
                .get_index(*index)
                .map(|(name, _)| name.clone()),
            Self::Reference(Reference::Property(_, name) | Reference::Super(_, _, name)) => {
                match name {
                    PropertyKey::String(name) => Some(name.to_string_lossy()),
                    PropertyKey::Symbol(symbol) => {
                        Some(symbol.descriptive_string().to_string_lossy())
                    }
                }
            }
            _ => None,
        }
    }
}

enum Completion {
    Normal(Option<Value>),
    Return(Value),
    Break(Option<Value>, Option<u32>),
    Continue(Option<Value>, Option<u32>),
}

pub struct Realm {
    intrinsics: Box<realms::Intrinsics>,
    inactive_realms: Vec<Option<Box<realms::Intrinsics>>>,
    limits: Limits,
    string_units: usize,
    callback_budget: std::time::Duration,
    callback_clock: Option<callback_clock::CallbackClock>,
    dom: Option<dom::DomState>,
    steps: usize,
    charge_ticks: u32,
    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
    numeric_kernel: Option<bytecode::Kernel>,
    canvas_gradient: Option<ObjectId>,
    webgl: Option<webgl::Prototypes>,
    #[cfg(any(target_os = "linux", windows))]
    gpu: webgpu::State,
    image_data_prototype: Option<ObjectId>,
    image_bitmap_prototype: Option<ObjectId>,
    worker_canvas: Option<Box<dom::canvas::WorkerCanvas>>,
    pub(super) window_scroll: [f64; 2],
    pub(super) wasm_memories: Vec<ObjectId>,
    pub(super) pending_wasm_memory: bool,
    pub(super) pending_broadcasts: Vec<(ObjectId, Value)>,
    pub(super) start_view_transition: Option<ObjectId>,
    deadline: Option<std::time::Instant>,
    allocations: usize,
    installing: bool,
    allocation_profile: Option<HashMap<(&'static str, u32), usize>>,
    call_depth: usize,
    stack: Vec<(Option<String>, usize)>,
    /// `KAZE_PROFILE=1` sampling histogram: (function, offset) -> samples.
    profile: Option<crate::hash::HashMap<(String, usize), u32>>,
    last_sample: Option<std::time::Instant>,
    frames: Vec<ObjectId>,
    script_policy: crate::browser::script_policy::ScriptPolicy,
    trace_enabled: bool,
    expression_depth: usize,
    function_plans: execution_plan::FunctionPlans,
    scopes: Vec<Scope>,
    free_scopes: Vec<ScopeId>,
    call_scopes: Vec<ScopeId>,
    scope_frame_depth: usize,
    classes: HashMap<ObjectId, classes::Constructor>,
    private_elements: classes::PrivateElements,
    method_homes: HashMap<ObjectId, ObjectId>,
    objects: Vec<Object>,
    /// Collected slots available to the next allocation.
    free_objects: Vec<ObjectId>,
    /// Values that must survive a collection at the current safe point.
    gc_roots: Vec<Value>,
    weak_refs: weak_refs::State,
    /// Allocation count at which the next collection runs.
    next_gc: usize,
    object_serial: u64,
    /// `KAZE_GC_TRIGGER` test hook: forces a collection at this allocation
    /// count even when the limit is far away.
    gc_trigger: Option<usize>,
    /// Objects and scopes left by the last collection.
    gc_survivors: usize,
    /// `allocations` when the last collection finished.
    collected_allocations: usize,
    /// Heap cost of the installed standard library, excluded from limits.
    gc_baseline: usize,
    output: Vec<String>,
    symbols: symbols::Registry,
    message_ports: HashMap<ObjectId, messaging::Port>,
    message_endpoints: HashMap<u64, ObjectId>,
    screen_orientation: Option<ObjectId>,
    clipboard_item_prototype: Option<ObjectId>,
    path2d_prototype: Option<ObjectId>,
    animation_prototype: Option<ObjectId>,
    animation_counter: usize,
    websocket_prototype: Option<ObjectId>,
    // Weak handles. Sweeping removes dead entries before slot reuse.
    websocket_tasks: Vec<ObjectId>,
    xml_serializer_prototype: Option<ObjectId>,
    joining_arrays: HashSet<usize>,
    promises: promises::Host,
    site_permissions: site_permissions::State,
    media_capture: media_capture::State,
    #[cfg(any(target_os = "linux", windows))]
    rtc_peer: rtc_peer::State,
    modules: modules::Modules,
    fetch: Option<fetch::Host>,
    fetch_bodies: fetch::RetainedBodies,
    storage_wrappers: Option<[ObjectId; 2]>,
    indexed_area: Option<crate::browser::storage::Area>,
    timers: timers::Timers,
    workers: worker::Workers,
    windows: windows::Windows,
    web_preferences: std::sync::Arc<crate::browser::settings::Settings>,
    web_time_zone: Option<jiff::tz::TimeZone>,
    web_user_agent: String,
    audio: audio::Audio,
    template_sites: templates::Sites,
    wasm: Option<wasmi::Store<wasmi::StoreLimits>>,
    test_host: Option<Box<test_host::Host>>,
    agent: binary::atomics::Agent,
    buffer_maxima: std::collections::BTreeMap<usize, usize>,
    extension: Option<(JsString, JsString)>,
    extension_storage: Option<crate::extensions::storage::Local>,
    extension_events:
        crate::hash::HashMap<extensions_api::EventKind, Vec<extensions_api::Listener>>,
    extension_messages: Option<std::sync::Arc<str>>,
    extension_action: crate::hash::HashMap<String, String>,
}

impl Default for Realm {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}

impl Realm {
    pub fn new(limits: Limits) -> Self {
        Self::new_with_agent(limits, binary::atomics::Agent::standalone())
    }

    // A web document must not inherit the standalone agent's shared-memory
    // capability. Non-isolated window and extension globals use this path.
    fn new_web(limits: Limits) -> Self {
        Self::new_with_agent(limits, binary::atomics::Agent::default())
    }

    fn new_with_agent(limits: Limits, agent: binary::atomics::Agent) -> Self {
        let mut realm = Self {
            intrinsics: Box::new(realms::Intrinsics::new(0, ObjectId::GLOBAL, 0)),
            inactive_realms: Vec::new(),
            agent,
            test_host: None,
            limits,
            string_units: limits.value_units(),
            callback_budget: std::time::Duration::from_secs(6),
            callback_clock: None,
            dom: None,
            steps: limits.steps,
            charge_ticks: 0,
            #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
            numeric_kernel: None,
            canvas_gradient: None,
            webgl: None,
            #[cfg(any(target_os = "linux", windows))]
            gpu: webgpu::State::default(),
            image_data_prototype: None,
            image_bitmap_prototype: None,
            worker_canvas: None,
            window_scroll: [0.0, 0.0],
            wasm_memories: Vec::new(),
            pending_wasm_memory: false,
            pending_broadcasts: Vec::new(),
            start_view_transition: None,
            deadline: limits
                .wall_clock
                .map(|limit| std::time::Instant::now() + limit),
            allocations: 0,
            installing: true,
            allocation_profile: std::env::var_os("KAZE_PROFILE_ALLOCATIONS")
                .map(|_| HashMap::default()),
            call_depth: 0,
            stack: Vec::new(),
            profile: std::env::var_os("KAZE_PROFILE").map(|_| crate::hash::HashMap::default()),
            last_sample: None,
            frames: Vec::new(),
            script_policy: Default::default(),
            trace_enabled: std::env::var_os("KAZE_TRACE").is_some(),
            expression_depth: 0,
            function_plans: execution_plan::FunctionPlans::default(),
            scopes: vec![Scope {
                outer: None,
                variable_scope: 0,
                bindings: IndexMap::default(),
                this: Some(Value::Object(ObjectId::GLOBAL)),
                new_target: Some(Value::Undefined),
                method: None,
                object: None,
                captured: true,
            }],
            free_scopes: Vec::new(),
            call_scopes: Vec::new(),
            scope_frame_depth: 0,
            classes: HashMap::default(),
            private_elements: classes::PrivateElements::default(),
            method_homes: HashMap::default(),
            objects: vec![Object::new(ObjectKind::Global)],
            free_objects: Vec::new(),
            gc_roots: Vec::new(),
            weak_refs: weak_refs::State::default(),
            object_serial: 0,
            // Limit transient objects retained across short jobs before the
            // first sweep. Later thresholds adapt to the measured live heap.
            next_gc: (limits.allocations / 8).clamp(256, 8_192),
            gc_survivors: 0,
            collected_allocations: 0,
            gc_trigger: std::env::var("KAZE_GC_TRIGGER")
                .ok()
                .and_then(|v| v.parse().ok()),
            gc_baseline: 0,
            output: Vec::new(),
            symbols: symbols::Registry::default(),
            message_ports: HashMap::default(),
            message_endpoints: HashMap::default(),
            screen_orientation: None,
            clipboard_item_prototype: None,
            path2d_prototype: None,
            animation_prototype: None,
            animation_counter: 0,
            websocket_prototype: None,
            websocket_tasks: Vec::new(),
            xml_serializer_prototype: None,
            joining_arrays: HashSet::default(),
            site_permissions: site_permissions::State::default(),
            media_capture: media_capture::State::default(),
            #[cfg(any(target_os = "linux", windows))]
            rtc_peer: rtc_peer::State::default(),
            promises: promises::Host::default(),
            modules: modules::Modules::default(),
            fetch: None,
            fetch_bodies: Default::default(),
            storage_wrappers: None,
            indexed_area: None,
            timers: timers::Timers::default(),
            workers: Default::default(),
            windows: Default::default(),
            web_preferences: Default::default(),
            web_time_zone: None,
            web_user_agent: crate::browser::USER_AGENT.into(),
            audio: Default::default(),
            template_sites: templates::Sites::default(),
            wasm: None,
            buffer_maxima: Default::default(),
            extension: None,
            extension_storage: None,
            extension_events: Default::default(),
            extension_messages: None,
            extension_action: Default::default(),
        };
        realm.install_intrinsics();
        realm.installing = false;
        realm.allocations = 0;
        // The limit describes page allocations, so the installed standard
        // library is not charged against it.
        realm.gc_baseline = realm.heap_cost();
        realm
    }

    fn install_intrinsics(&mut self) {
        let realm = self;
        let object_prototype = realm.builtin(ObjectKind::Ordinary);
        realm.intrinsics.object_prototype = Some(object_prototype);
        realm.objects[realm.intrinsics.global.0].prototype = Some(object_prototype);
        let function_prototype = realm.builtin(ObjectKind::Native(Native::FunctionPrototype));
        realm.intrinsics.function_prototype = Some(function_prototype);
        let call = realm.builtin(ObjectKind::Native(Native::FunctionCall));
        realm.install_builtin_method(function_prototype, "call", call);
        realm.install_function_methods(function_prototype);
        let to_string = realm.builtin(ObjectKind::Native(Native::ObjectToString));
        realm.install_builtin_method(object_prototype, "toString", to_string);
        let locale = realm.function_builtin("toLocaleString", 0, Native::ObjectToLocaleString);
        realm.install_builtin_method(object_prototype, "toLocaleString", locale);
        let value_of = realm.builtin(ObjectKind::Native(Native::ObjectValueOf));
        realm.install_builtin_method(object_prototype, "valueOf", value_of);
        let function_to_string = realm.function_builtin("toString", 0, Native::FunctionToString);
        realm.install_builtin_method(function_prototype, "toString", function_to_string);
        for name in ["caller", "arguments"] {
            let getter = realm.function_builtin(name, 0, Native::FunctionCaller);
            realm.define_accessor(function_prototype, name, Value::Object(getter), None, false);
        }
        let array_prototype = realm.builtin(ObjectKind::Array(0));
        realm.intrinsics.array_prototype = Some(array_prototype);
        let array_to_string = realm.function_builtin("toString", 0, Native::ArrayToString);
        realm.install_builtin_method(array_prototype, "toString", array_to_string);
        let boxed_to_string = realm.builtin(ObjectKind::Native(Native::BoxedToString));
        let error_to_string = realm.function_builtin("toString", 0, Native::ErrorToString);
        for (name, value) in [
            ("undefined", Value::Undefined),
            ("NaN", Value::Number(f64::NAN)),
            ("Infinity", Value::Number(f64::INFINITY)),
            ("globalThis", Value::Object(realm.intrinsics.global)),
        ] {
            realm.scopes[realm.intrinsics.scope].bindings.insert(
                name.to_string(),
                Binding {
                    value: Some(value),
                    kind: BindingKind::Const,
                    deletable: false,
                    enumerable: true,
                },
            );
        }
        for (name, native) in [
            ("Number", Native::ToNumber),
            ("String", Native::ToString),
            ("Boolean", Native::ToBoolean),
            ("isNaN", Native::IsNaN),
            ("isFinite", Native::IsFinite),
            ("Error", Native::Error("Error")),
            ("AggregateError", Native::Error("AggregateError")),
            ("SuppressedError", Native::Error("SuppressedError")),
            ("TypeError", Native::Error("TypeError")),
            ("ReferenceError", Native::Error("ReferenceError")),
            ("RangeError", Native::Error("RangeError")),
            ("SyntaxError", Native::Error("SyntaxError")),
            ("URIError", Native::Error("URIError")),
            ("EvalError", Native::Error("EvalError")),
        ] {
            let length = match name {
                "AggregateError" => 2,
                "SuppressedError" => 3,
                _ => 1,
            };
            let object = realm.function_builtin(name, length, native);
            realm.define_global(name, object);
            if matches!(native, Native::ToString) {
                realm.install_string_raw(object);
            }
            if let Native::Error(name) = native {
                realm.intrinsics.error_constructors.insert(name, object);
                let prototype = realm.builtin(ObjectKind::Ordinary);
                realm.link_constructor(object, prototype);
                for (key, value) in [("name", name), ("message", "")] {
                    realm.objects[prototype.0]
                        .properties
                        .insert(key.into(), Value::String(value.into()));
                    realm.objects[prototype.0]
                        .descriptors
                        .insert(key.into(), properties::Attributes::data(true, false, true));
                }
                if name == "Error" {
                    realm.install_builtin_method(prototype, "toString", error_to_string);
                    let is_error = realm.function_builtin("isError", 1, Native::IsError);
                    realm.install_builtin_method(object, "isError", is_error);
                    let getter = realm.function_builtin("get stack", 0, Native::ErrorStack(false));
                    let setter = realm.function_builtin("set stack", 1, Native::ErrorStack(true));
                    realm.define_accessor(
                        prototype,
                        "stack",
                        Value::Object(getter),
                        Some(Value::Object(setter)),
                        false,
                    );
                } else {
                    let base = realm.intrinsics.error_constructors["Error"];
                    realm.objects[object.0].prototype = Some(base);
                    if let Some(Value::Object(base_prototype)) =
                        realm.object_property(base, &"prototype".into())
                    {
                        realm.objects[prototype.0].prototype = Some(base_prototype);
                    }
                }
            }
            let value = match native {
                Native::ToNumber => Some(Value::Number(0.0)),
                Native::ToString => Some(Value::String("".into())),
                Native::ToBoolean => Some(Value::Boolean(false)),
                _ => None,
            };
            if let Some(value) = value {
                let index = primitive_kind(&value).unwrap();
                let prototype = realm.builtin(ObjectKind::Boxed(value));
                realm.intrinsics.primitive_prototypes[index] = Some(prototype);
                realm.link_constructor(object, prototype);
                if matches!(native, Native::ToNumber) {
                    realm.install_number_methods(object, prototype);
                } else {
                    realm.install_builtin_method(prototype, "toString", boxed_to_string);
                }
            }
        }
        realm.install_proxy();
        let console = realm.builtin(ObjectKind::Ordinary);
        for name in ["log", "info", "debug", "warn", "error", "assert", "trace"] {
            let log = realm.builtin(ObjectKind::Native(Native::Log(name)));
            realm.objects[log.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
            realm.install_builtin_method(console, name, log);
        }
        realm.define_global("console", console);
        let btoa = realm.builtin(ObjectKind::Native(Native::Base64Encode));
        let atob = realm.builtin(ObjectKind::Native(Native::Base64Decode));
        realm.define_global("btoa", btoa);
        realm.define_global("atob", atob);
        let xhr = realm.builtin(ObjectKind::Native(Native::Noop));
        let xhr_prototype = realm.builtin(ObjectKind::Ordinary);
        realm.link_constructor(xhr, xhr_prototype);
        for name in ["open", "send", "abort", "setRequestHeader"] {
            let method = realm.builtin(ObjectKind::Native(Native::Noop));
            realm.install_builtin_method(xhr_prototype, name, method);
        }
        realm.define_global("XMLHttpRequest", xhr);
        let events = realm.builtin(ObjectKind::Ordinary);
        for name in ["trigger", "bind", "fire"] {
            let method = realm.builtin(ObjectKind::Native(Native::Noop));
            realm.install_builtin_method(events, name, method);
        }
        realm.define_global("sj_evt", events);
        let object = realm.function_builtin("Object", 1, Native::Object);
        realm.link_constructor(object, object_prototype);
        let same_value = realm.builtin(ObjectKind::Native(Native::SameValue));
        realm.install_builtin_method(object, "is", same_value);
        realm.define_global("Object", object);
        realm.install_object_methods(object, object_prototype);
        let array = realm.function_builtin("Array", 1, Native::Array);
        realm.link_constructor(array, array_prototype);
        for (name, length, native) in [
            ("isArray", 1, Native::IsArray),
            ("of", 0, Native::ArrayOf),
            ("from", 1, Native::ArrayFrom),
        ] {
            let function = realm.function_builtin(name, length, native);
            realm.install_builtin_method(array, name, function);
        }
        let from_async = realm.function_builtin("fromAsync", 1, Native::ArrayFromAsync);
        realm.install_builtin_method(array, "fromAsync", from_async);
        realm.define_global("Array", array);
        for (name, length, native) in [
            ("push", 1, Native::ArrayPush),
            ("pop", 0, Native::ArrayPop),
            ("join", 1, Native::ArrayJoin),
        ] {
            let id = realm.function_builtin(name, length, native);
            realm.install_builtin_method(array_prototype, name, id);
        }
        realm.install_sequence_methods();
        realm.install_array_methods(array_prototype);
        realm.install_symbols();
        realm.install_array_symbols(array, array_prototype);
        realm.install_iterators(array_prototype);
        realm.install_collections();
        realm.install_regexp();
        realm.install_promises();
        realm.install_disposable_stacks();
        realm.install_json();
        realm.install_math();
        realm.install_bigint();
        realm.install_temporal();
        realm.install_fetch_objects();
        realm.install_messaging();
        realm.install_date();
        realm.install_points();
        realm.install_url_api();
        realm.install_intl();
        realm.install_uri();
        let eval = realm.builtin(ObjectKind::Native(Native::Eval));
        for (name, value) in [
            ("name", Value::String("eval".into())),
            ("length", Value::Number(1.0)),
        ] {
            realm.objects[eval.0].properties.insert(name.into(), value);
            realm.objects[eval.0].descriptors.insert(
                name.into(),
                properties::Attributes::data(false, false, true),
            );
        }
        realm.define_global("eval", eval);
        let webassembly = realm.builtin(ObjectKind::Ordinary);
        for (name, length, native) in [
            ("validate", 1.0, Native::WebAssemblyValidate),
            ("compile", 1.0, Native::WebAssemblyCompile),
            ("instantiate", 1.0, Native::WebAssemblyInstantiate),
            ("compileStreaming", 1.0, Native::WebAssemblyStreaming(false)),
            (
                "instantiateStreaming",
                1.0,
                Native::WebAssemblyStreaming(true),
            ),
        ] {
            let function = realm.builtin(ObjectKind::Native(native));
            realm.install_builtin_method(webassembly, name, function);
            realm.objects[function.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
            realm.objects[function.0]
                .properties
                .insert("length".into(), Value::Number(length));
        }
        realm.define_global("WebAssembly", webassembly);
        let wasm_constructors = [
            ("Module", Native::WebAssemblyModule),
            ("Instance", Native::WebAssemblyInstance),
            ("Memory", Native::WebAssemblyMemory),
            ("Table", Native::WebAssemblyTable),
            ("Global", Native::WebAssemblyGlobal),
        ]
        .map(|(name, native)| {
            let constructor = realm.builtin(ObjectKind::Native(native));
            let prototype = realm.builtin(ObjectKind::Ordinary);
            realm.link_constructor(constructor, prototype);
            realm.install_builtin_method(webassembly, name, constructor);
            (constructor, prototype)
        });
        realm.install_module_source(wasm_constructors[0].1);
        realm.intrinsics.wasm_constructors =
            Some(wasm_constructors.map(|(constructor, _)| constructor));
        for (name, arity, method) in [
            ("exports", 1, wasm::Reflection::Exports),
            ("imports", 1, wasm::Reflection::Imports),
            ("customSections", 2, wasm::Reflection::CustomSections),
        ] {
            let function = realm.function_builtin(name, arity, Native::WasmReflect(method));
            realm.install_builtin_method(wasm_constructors[0].0, name, function);
        }
        for (prototype, name) in [
            (wasm_constructors[0].1, "WebAssembly.Module"),
            (wasm_constructors[1].1, "WebAssembly.Instance"),
            (wasm_constructors[2].1, "WebAssembly.Memory"),
            (wasm_constructors[3].1, "WebAssembly.Table"),
            (wasm_constructors[4].1, "WebAssembly.Global"),
        ] {
            let tag = realm.symbol_key(super::runtime::symbols::WellKnown::ToStringTag);
            realm.objects[prototype.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            realm.objects[prototype.0]
                .descriptors
                .insert(tag, properties::Attributes::data(false, false, true));
        }
        let memory_prototype = wasm_constructors[2].1;
        let table_prototype = wasm_constructors[3].1;
        let global_prototype = wasm_constructors[4].1;
        for (owner, name, native, write) in [
            (memory_prototype, "buffer", Native::WasmMemoryBuffer, false),
            (table_prototype, "length", Native::WasmTableLength, false),
            (
                global_prototype,
                "value",
                Native::WasmGlobalValue(false),
                true,
            ),
        ] {
            let get = realm.builtin(ObjectKind::Native(native));
            let setter =
                write.then(|| realm.builtin(ObjectKind::Native(Native::WasmGlobalValue(true))));
            let attributes = match setter {
                Some(set) => {
                    properties::Attributes::accessor(Value::Object(get), Value::Object(set))
                }
                None => properties::Attributes::getter(Value::Object(get)),
            };
            realm.objects[owner.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        for (owner, name, native) in [
            (memory_prototype, "grow", Native::WasmMemoryGrow),
            (table_prototype, "get", Native::WasmTableGet),
            (table_prototype, "set", Native::WasmTableSet),
            (table_prototype, "grow", Native::WasmTableGrow),
            (global_prototype, "valueOf", Native::WasmGlobalValueOf),
        ] {
            let function = realm.builtin(ObjectKind::Native(native));
            realm.install_builtin_method(owner, name, function);
        }
        for name in ["CompileError", "LinkError", "RuntimeError"] {
            let constructor = realm.function_builtin(name, 1, Native::Error(name));
            let prototype = realm.builtin(ObjectKind::Ordinary);
            let error_constructor = realm.intrinsics.error_constructors["Error"];
            if let Some(Value::Object(error_prototype)) =
                realm.object_property(error_constructor, &"prototype".into())
            {
                realm.objects[prototype.0].prototype = Some(error_prototype);
            }
            realm.link_constructor(constructor, prototype);
            realm.objects[constructor.0].prototype = Some(error_constructor);
            realm.error_field(prototype, "name", Value::String(name.into()));
            realm.error_field(prototype, "message", Value::String("".into()));
            realm.install_builtin_method(webassembly, name, constructor);
            realm
                .intrinsics
                .error_constructors
                .insert(name, constructor);
        }
        realm.install_typed_array();
        realm.install_shared_buffer();
        realm.install_atomics();
        realm.install_text_encoding();
        realm.install_streams();
        realm.install_crypto();
        realm
            .install_modern()
            .expect("the standard library installs cleanly");
    }

    fn builtin(&mut self, kind: ObjectKind) -> ObjectId {
        let prototype = match &kind {
            ObjectKind::Function(_) | ObjectKind::BoundFunction(_) | ObjectKind::Native(_) => self
                .intrinsics
                .function_prototype
                .or(self.intrinsics.object_prototype),
            ObjectKind::Array(_) => self
                .intrinsics
                .array_prototype
                .or(self.intrinsics.object_prototype),
            _ => self.intrinsics.object_prototype,
        };
        let mut object = Object::new(kind);
        self.object_serial += 1;
        object.birth = self.object_serial;
        object.realm = self.intrinsics.id;
        object.prototype = prototype;
        if let Some(id) = self.free_objects.pop() {
            self.objects[id.0] = object;
            id
        } else {
            let id = ObjectId::new(self.objects.len());
            self.objects.push(object);
            id
        }
    }

    fn install_builtin_method(&mut self, owner: ObjectId, name: &str, method: ObjectId) {
        let object = &mut self.objects[owner.0];
        object.properties.insert(name.into(), Value::Object(method));
        object
            .descriptors
            .insert(name.into(), properties::Attributes::data(true, false, true));
    }

    fn link_constructor(&mut self, constructor: ObjectId, prototype: ObjectId) {
        self.objects[constructor.0]
            .properties
            .insert("prototype".into(), Value::Object(prototype));
        self.objects[prototype.0]
            .properties
            .insert("constructor".into(), Value::Object(constructor));
        self.objects[constructor.0].descriptors.insert(
            "prototype".into(),
            properties::Attributes::data(false, false, false),
        );
        self.objects[prototype.0].descriptors.constructor();
    }

    // Captured scopes must keep their entire outer chain alive. A later
    // closure (including a class constructor) stops at the first such scope.
    fn capture_scope(&mut self, scope: ScopeId) {
        let mut next = Some(scope);
        while let Some(id) = next {
            let entry = &mut self.scopes[id];
            if entry.captured {
                break;
            }
            entry.captured = true;
            next = entry.outer;
        }
    }

    fn function_object(&mut self, closure: Closure) -> RuntimeResult<Value> {
        let constructor = closure.function.constructible;
        let generator = closure.function.kind == parser::FunctionKind::Generator;
        let scope = closure.scope;
        let id = self.object(ObjectKind::Function(closure))?;
        self.capture_scope(scope);
        if constructor {
            let prototype = self.object(ObjectKind::Ordinary)?;
            self.objects[id.0]
                .properties
                .insert("prototype".into(), Value::Object(prototype));
            self.objects[prototype.0]
                .properties
                .insert("constructor".into(), Value::Object(id));
            self.objects[prototype.0].descriptors.constructor();
            self.objects[id.0].descriptors.writable_prototype();
        } else if generator {
            let prototype = self.object(ObjectKind::Ordinary)?;
            self.objects[prototype.0].prototype = Some(self.sync_generator_prototype());
            self.objects[id.0]
                .properties
                .insert("prototype".into(), Value::Object(prototype));
            self.objects[id.0].descriptors.writable_prototype();
        }
        Ok(Value::Object(id))
    }

    fn install_arguments_callee(
        &mut self,
        arguments: &Value,
        callee: ObjectId,
    ) -> RuntimeResult<()> {
        let Value::Object(id) = arguments else {
            return Ok(());
        };
        let id = *id;
        self.objects[id.0]
            .properties
            .insert("callee".into(), Value::Object(callee));
        self.objects[id.0].descriptors.insert(
            "callee".into(),
            properties::Attributes::data(true, false, true),
        );
        Ok(())
    }

    fn define_global(&mut self, name: &str, id: ObjectId) {
        self.scopes[self.intrinsics.scope].bindings.insert(
            name.to_string(),
            Binding {
                value: Some(Value::Object(id)),
                kind: BindingKind::Var,
                deletable: true,
                enumerable: false,
            },
        );
    }

    pub fn evaluate(&mut self, source: &str) -> Result<Value, Error> {
        self.begin_evaluation();
        self.evaluate_with_budget(source)
    }

    fn evaluate_builtin(&mut self, script: &scripts::Builtin) -> Result<Value, Error> {
        self.begin_evaluation();
        let result = self.evaluate_parsed(script.source, || script.parse());
        self.complete_evaluation(result)
    }

    fn begin_evaluation(&mut self) {
        if crate::diagnostics::enabled()
            && let Some(dom) = &self.dom
        {
            crate::diagnostics::set_page_url(&dom.location);
        }
        self.reset_budget();
    }

    fn evaluate_with_budget(&mut self, source: &str) -> Result<Value, Error> {
        let result = self.evaluate_parsed(source, || parser::parse_once(source));
        self.complete_evaluation(result)
    }

    fn evaluate_parsed<S: AsRef<[Stmt]>>(
        &mut self,
        source: &str,
        parse: impl FnOnce() -> Result<S, Error>,
    ) -> Result<Value, Error> {
        self.execute_parsed(source, parse)
            .map_err(|fault| self.public_error(fault))
    }

    fn execute_parsed<S: AsRef<[Stmt]>>(
        &mut self,
        source: &str,
        parse: impl FnOnce() -> Result<S, Error>,
    ) -> RuntimeResult<Value> {
        if source.len() > self.limits.source_bytes {
            return Err(Error::new(ErrorKind::Limit, "source exceeds the byte limit").into());
        }
        let statements = parse()?;
        self.schedule_mutation_observers()?;
        let statements = statements.as_ref();
        // Expression statements cannot introduce declarations in this scope.
        if !statements
            .iter()
            .all(|stmt| matches!(stmt, Stmt::Expression(_)))
        {
            self.instantiate(self.intrinsics.scope, statements, true)?;
        }
        match self.execute_list(self.intrinsics.scope, statements)? {
            Completion::Normal(value) => Ok(value.unwrap_or(Value::Undefined)),
            _ => unreachable!("non-locally completed top-level statement"),
        }
    }

    fn complete_evaluation(&mut self, result: Result<Value, Error>) -> Result<Value, Error> {
        if result
            .as_ref()
            .is_err_and(|error| error.kind == ErrorKind::Limit)
        {
            self.discard_microtasks();
            return result;
        }
        let root = self.gc_root_mark();
        if let Ok(value) = &result {
            self.gc_protect(value.clone());
        }
        // The script and its initial microtasks share the same deadline.
        // Input, timer and networking callbacks keep their shorter deadline.
        let mut errors = self.run_microtask_checkpoint(false).into_iter();
        let outcome = if let Some(dom) = &mut self.dom {
            dom.errors.extend(errors);
            result
        } else {
            result.and_then(|value| errors.next().map_or(Ok(value), Err))
        };
        self.gc_release(root);
        outcome
    }

    fn public_error(&self, fault: Fault) -> Error {
        match fault {
            Fault::Error(error) => error,
            Fault::Throw(value) => {
                let message = match self.property(&value, &"message".into()) {
                    Value::String(message)
                        if !message.units().is_empty()
                            && matches!(value, Value::Object(id) if !matches!(self.objects[id.0].kind, ObjectKind::Error(_) | ObjectKind::DomException(_))) =>
                    {
                        message.to_string_lossy()
                    }
                    _ => self.describe(&value),
                };
                let mut message = message;
                if (self.trace_enabled || self.profile.is_some())
                    && let Value::Object(id) = &value
                    && let ObjectKind::Error(stack) = &self.objects[id.0].kind
                {
                    let stack = stack.to_string_lossy();
                    if !stack.is_empty() && !message.contains(&stack) {
                        message.push_str("\n  ");
                        message.push_str(&stack);
                    }
                }
                let mut error = Error::new(ErrorKind::Thrown, message);
                // Don't run getters while reporting an uncaught exception.
                // A display name, message or string value is not type evidence.
                if matches!(value, Value::Object(_))
                    && let Value::Object(constructor) = self.property(&value, &"constructor".into())
                {
                    error.thrown_constructor = self
                        .intrinsics
                        .error_constructors
                        .iter()
                        .find_map(|(&name, &id)| (constructor == id).then_some(name));
                }
                error
            }
        }
    }

    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

    pub fn describe(&self, value: &Value) -> String {
        self.primitive(value.clone(), &mut HashSet::default(), 0)
            .map(|value| self.primitive_string(value).to_string_lossy())
            .unwrap_or_else(|_| "[object]".to_string())
    }

    /// Starts a fresh watchdog window for one task. Every script execution is
    /// its own task, so the wall clock must restart with the step budget;
    /// otherwise a slow page load leaves the deadline in the past and every
    /// later script fails before it runs.
    pub(super) fn reset_budget(&mut self) {
        #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
        {
            self.numeric_kernel = None;
        }
        super::input::end_job();
        // Animated styles are stable within one task, but a new task must
        // resample both the animation and any animated container sizes.
        if let Some(dom) = &mut self.dom
            && dom.animation_start.is_some()
        {
            dom.style_snapshot.get_mut().take();
            dom.query_containers.get_mut().take();
            dom.forget_moving_geometry();
        }
        self.callback_clock = None;
        self.steps = self.limits.steps;
        self.deadline = self
            .limits
            .wall_clock
            .map(|limit| std::time::Instant::now() + limit);
        // A directly activated frame already uses the full browsing window.
        // Account for descheduling here too, but only once and for at most
        // five extra seconds of wall time. Custom shorter limits still win.
        if self.dom.is_some()
            && self.extension.is_none()
            && self.callback_budget == std::time::Duration::from_secs(10)
            && self.limits.wall_clock == Some(self.callback_budget)
            && let Some(deadline) = self.deadline
        {
            self.callback_clock = callback_clock::CallbackClock::start(
                deadline,
                deadline + std::time::Duration::from_secs(5),
                self.callback_budget,
            );
        }
    }

    /// Shortens the wall-clock window for a single non-loading task (timer,
    /// animation frame, promise job, event listener). Page scripts keep the
    /// full budget, but a runaway callback must not freeze input for that
    /// long.
    pub(super) fn cap_task_budget(&mut self) {
        // Worker jobs run beside the page and cannot hold up its input.
        if self.extension.is_some() || self.workers.inside_worker() {
            return;
        }
        if let Some(deadline) = self.deadline.as_mut() {
            let limit = std::time::Instant::now() + self.callback_budget;
            if *deadline > limit {
                self.callback_clock =
                    callback_clock::CallbackClock::start(limit, *deadline, self.callback_budget);
                *deadline = limit;
            }
        }
    }

    #[inline]
    fn charge(&mut self, cost: usize) -> RuntimeResult<()> {
        self.charge_ticks = self.charge_ticks.wrapping_add(1);
        if self.charge_ticks % 128 == 0 && (self.profile.is_some() || self.charge_ticks % 4096 == 0)
        {
            self.check_time_budget()?;
        }
        let Some(remaining) = self.steps.checked_sub(cost) else {
            self.steps = 0;
            return Err(Error::new(ErrorKind::Limit, "execution step limit exceeded").into());
        };
        self.steps = remaining;
        Ok(())
    }

    /// Charge a side-effect-free sequence of unit-cost instructions.
    /// Keep the same poll points and first failing instruction as charge(1).
    #[inline]
    fn charge_instructions(&mut self, mut count: u32) -> RuntimeResult<()> {
        let period = if self.profile.is_some() { 128 } else { 4096 };
        while count != 0 {
            // Advance to just before the next observable poll. Keep the
            // actual poll and first failing instruction on the normal path.
            let safe = if self.profile.is_none() && self.deadline.is_none() {
                count
            } else {
                count.min(period - 1 - self.charge_ticks % period)
            };
            let batch = self.steps.min(safe as usize) as u32;
            self.charge_ticks = self.charge_ticks.wrapping_add(batch);
            self.steps -= batch as usize;
            count -= batch;
            if count != 0 {
                self.charge(1)?;
                count -= 1;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn check_time_budget(&mut self) -> RuntimeResult<()> {
        if self.profile.is_some() {
            let now = std::time::Instant::now();
            if self
                .last_sample
                .is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_millis(2))
            {
                self.last_sample = Some(now);
                let (name, offset) = self
                    .stack
                    .last()
                    .map(|(name, offset)| {
                        (name.clone().unwrap_or_else(|| "<anon>".into()), *offset)
                    })
                    .unwrap_or_else(|| ("<top>".into(), 0));
                *self
                    .profile
                    .as_mut()
                    .unwrap()
                    .entry((name, offset))
                    .or_insert(0) += 1;
            }
        }
        if self.charge_ticks % 4096 != 0 {
            return Ok(());
        }
        let Some(deadline) = self.deadline else {
            return Ok(());
        };
        if self.agent.stopped() {
            self.steps = 0;
            return Err(Error::new(ErrorKind::Limit, "worker terminated").into());
        }
        let now = std::time::Instant::now();
        if super::input::interrupt(now) {
            self.steps = 0;
            return Err(
                Error::new(ErrorKind::Limit, "script cancelled by navigation or stop").into(),
            );
        }
        if now >= deadline {
            if let Some(clock) = self.callback_clock.take()
                && let Some(until) = clock.resume_until(deadline, now)
            {
                self.deadline = Some(until);
                return Ok(());
            }
            if super::input::stoppable(now) {
                self.deadline = Some(now + std::time::Duration::from_secs(1));
                return Ok(());
            }
            self.steps = 0;
            let mut message = String::from("script exceeded its time budget");
            if self.trace_enabled || self.profile.is_some() {
                for (frame, offset) in self.stack.iter().rev().take(12) {
                    message.push_str(&format!(
                        "\n    at {} @{}",
                        frame.as_deref().unwrap_or("<anon>"),
                        offset
                    ));
                }
            }
            return Err(Error::new(ErrorKind::Limit, message).into());
        }
        Ok(())
    }

    #[track_caller]
    fn allocate(&mut self) -> RuntimeResult<()> {
        if !self.installing && self.allocations >= self.limits.allocations {
            if let Some(profile) = self.allocation_profile.take() {
                let mut sites: Vec<_> = profile.into_iter().collect();
                sites.sort_unstable_by_key(|(_, count)| std::cmp::Reverse(*count));
                eprintln!(
                    "allocation limit: {} scopes, {} objects, {} steps remaining",
                    self.scopes.len(),
                    self.objects.len(),
                    self.steps
                );
                for ((file, line), count) in sites.into_iter().take(18) {
                    eprintln!("{count:>7} {file}:{line}");
                }
            }
            return Err(Error::new(ErrorKind::Limit, "realm allocation limit exceeded").into());
        }
        if let Some(profile) = &mut self.allocation_profile {
            let caller = std::panic::Location::caller();
            *profile.entry((caller.file(), caller.line())).or_default() += 1;
        }
        self.allocations += 1;
        Ok(())
    }

    #[track_caller]
    fn object(&mut self, kind: ObjectKind) -> RuntimeResult<ObjectId> {
        self.allocate()?;
        let id = self.builtin(kind);
        self.objects[id.0].charges = 1;
        Ok(id)
    }

    #[track_caller]
    fn scope(&mut self, outer: ScopeId, function_this: Option<Value>) -> RuntimeResult<ScopeId> {
        self.allocate()?;
        let id = self.free_scopes.pop().unwrap_or(self.scopes.len());
        let variable_scope = if function_this.is_some() {
            id
        } else {
            self.scopes[outer].variable_scope
        };
        let mut entry = Scope {
            outer: Some(outer),
            variable_scope,
            bindings: IndexMap::default(),
            this: function_this,
            new_target: None,
            method: None,
            object: None,
            captured: false,
        };
        if id == self.scopes.len() {
            self.scopes.push(entry);
        } else {
            let slot = &mut self.scopes[id];
            std::mem::swap(&mut entry.bindings, &mut slot.bindings);
            *slot = entry;
        }
        if self.scope_frame_depth != 0 {
            self.call_scopes.push(id);
        }
        Ok(id)
    }

    fn release_call_scopes(&mut self, checkpoint: usize) {
        while self.call_scopes.len() > checkpoint {
            let id = self.call_scopes.pop().unwrap();
            let scope = &mut self.scopes[id];
            if !scope.captured {
                self.allocations -= 1 + scope.bindings.len();
                scope.bindings.clear();
                scope.outer = None;
                scope.this = None;
                scope.method = None;
                scope.object = None;
                self.free_scopes.push(id);
            }
        }
    }

    fn resolve(&mut self, mut scope: ScopeId, name: &str) -> RuntimeResult<Option<Reference>> {
        loop {
            if let Some(object) = self.scopes[scope].object {
                let key: PropertyKey = name.into();
                if self.has_property(object, &key)? {
                    let blocked = self.read_property(
                        &Value::Object(object),
                        &self.symbol_key(symbols::WellKnown::Unscopables),
                    )?;
                    if !matches!(blocked, Value::Object(_))
                        || !self.read_property(&blocked, &key)?.truthy()
                    {
                        return Ok(Some(Reference::Property(Value::Object(object), key)));
                    }
                }
            }
            // Most loop scopes have zero to four slots. Compare their names
            // directly, keeping the same indices for module aliases and writes.
            let bindings = &self.scopes[scope].bindings;
            let slot = if bindings.len() <= 4 {
                bindings.keys().position(|key| key == name)
            } else {
                bindings.get_index_of(name)
            };
            if let Some(index) = slot {
                return Ok(Some(Reference::Binding(scope, index)));
            }
            match self.scopes[scope].outer {
                Some(outer) => scope = outer,
                None => return Ok(None),
            }
        }
    }

    fn this(&self, mut scope: ScopeId) -> RuntimeResult<Value> {
        loop {
            if let Some(value) = &self.scopes[scope].this {
                if value == &Value::Undefined
                    && self.scopes[scope]
                        .method
                        .is_some_and(|method| method.derived.is_some())
                {
                    return Err(Error::new(
                        ErrorKind::Reference,
                        "super() must initialize this first",
                    )
                    .into());
                }
                return Ok(value.clone());
            }
            scope = self.scopes[scope].outer.expect("global this");
        }
    }

    #[track_caller]
    fn bind(
        &mut self,
        scope: ScopeId,
        name: &str,
        kind: BindingKind,
        value: Option<Value>,
    ) -> RuntimeResult<()> {
        // Host-defined globals (`window.frames`, `document`, ...) are object
        // properties, not declarative bindings: a script may shadow them.
        if self.scopes[scope]
            .bindings
            .get(name)
            .is_some_and(|binding| !binding.deletable)
        {
            return Err(Error::new(
                ErrorKind::Syntax,
                format!("duplicate declaration of {name}"),
            )
            .into());
        }
        self.allocate()?;
        self.scopes[scope].bindings.insert(
            name.to_string(),
            Binding {
                value,
                kind,
                deletable: false,
                enumerable: true,
            },
        );
        Ok(())
    }

    fn instantiate(
        &mut self,
        scope: ScopeId,
        statements: &[Stmt],
        variable: bool,
    ) -> RuntimeResult<()> {
        self.instantiate_in(scope, variable.then_some(scope), statements)
    }

    fn instantiate_in(
        &mut self,
        scope: ScopeId,
        variable: Option<ScopeId>,
        statements: &[Stmt],
    ) -> RuntimeResult<()> {
        let mut lexical = HashSet::default();
        let mut declared_variables = Vec::new();
        parser::collect_var_names(statements, &mut declared_variables);
        if variable.is_none() {
            // A block's own function declarations are bound lexically here,
            // not as variables of this scope.
            for statement in statements {
                if let Stmt::Function(function) = statement
                    && let Some(name) = function.name.as_deref()
                {
                    declared_variables.retain(|value| *value != name);
                }
            }
        }
        for statement in statements {
            if let Stmt::Bindings(BindingKind::Let | BindingKind::Const, declarations) = statement {
                for name in declarations
                    .iter()
                    .flat_map(|declaration| declaration.pattern.names())
                {
                    if !lexical.insert(name)
                        || declared_variables.contains(&name)
                        || self.scopes[scope]
                            .bindings
                            .get(name)
                            .is_some_and(|binding| !binding.deletable)
                    {
                        return Err(Error::new(
                            ErrorKind::Syntax,
                            format!("duplicate declaration of {name}"),
                        )
                        .into());
                    }
                }
            } else if let Stmt::Function(function) = statement
                && variable.is_none()
            {
                let name = function.name.as_deref().unwrap();
                if !lexical.insert(name)
                    || declared_variables.contains(&name)
                    || self.scopes[scope].bindings.contains_key(name)
                {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        format!("duplicate declaration of {name}"),
                    )
                    .into());
                }
            }
        }
        if let Some(target) = variable {
            for name in declared_variables
                .iter()
                .copied()
                .chain(statements.iter().filter_map(|stmt| match stmt {
                    Stmt::Function(function) => function.name.as_deref(),
                    _ => None,
                }))
            {
                let mut current = scope;
                let mut conflict = lexical.contains(name);
                loop {
                    conflict |= self.scopes[current]
                        .bindings
                        .get(name)
                        .is_some_and(|binding| binding.kind != BindingKind::Var);
                    if current == target || conflict {
                        break;
                    }
                    current = self.scopes[current]
                        .outer
                        .expect("variable scope is an ancestor");
                }
                if conflict {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        format!("duplicate declaration of {name}"),
                    )
                    .into());
                }
            }
            for name in declared_variables {
                if !self.scopes[target].bindings.contains_key(name) {
                    self.bind(target, name, BindingKind::Var, Some(Value::Undefined))?;
                    self.scopes[target].bindings[name].deletable = target != scope;
                }
            }
        }
        for statement in statements {
            if let Stmt::Bindings(kind @ (BindingKind::Let | BindingKind::Const), declarations) =
                statement
            {
                for name in declarations
                    .iter()
                    .flat_map(|declaration| declaration.pattern.names())
                {
                    self.bind(scope, name, *kind, None)?;
                }
            } else if let Stmt::Function(function) = statement {
                let name = function.name.as_deref().unwrap();
                let closure = self.function_object(Closure {
                    function: Arc::clone(function),
                    scope,
                })?;
                let target = variable.unwrap_or(scope);
                if let Some(binding) = self.scopes[target].bindings.get_mut(name) {
                    binding.value = Some(closure);
                } else {
                    let kind = if variable.is_some() {
                        BindingKind::Var
                    } else {
                        BindingKind::Let
                    };
                    self.bind(target, name, kind, Some(closure))?;
                    self.scopes[target].bindings[name].deletable = target != scope;
                }
            }
        }
        Ok(())
    }

    fn bind_catch_pattern(
        &mut self,
        scope: ScopeId,
        pattern: &ParameterPattern,
        reason: Value,
    ) -> RuntimeResult<()> {
        for name in pattern.names() {
            self.bind(scope, name, BindingKind::Let, None)?;
        }
        self.bind_pattern(scope, scope, BindingKind::Let, pattern, reason)
    }

    fn scoped_list(
        &mut self,
        outer: ScopeId,
        statements: &[Stmt],
        parameter: Option<(&ParameterPattern, Value)>,
    ) -> RuntimeResult<Completion> {
        if parameter.is_none()
            && !statements.iter().any(|statement| {
                matches!(
                    statement,
                    Stmt::Bindings(BindingKind::Let | BindingKind::Const, _) | Stmt::Function(_)
                )
            })
        {
            return self.execute_list(outer, statements);
        }
        let scope = self.scope(outer, None)?;
        if let Some((pattern, value)) = parameter {
            self.bind_catch_pattern(scope, pattern, value)?;
        }
        self.instantiate(scope, statements, false)?;
        // Annex B: entering the block also assigns its function declarations to
        // the enclosing variable scope.
        let variable_scope = self.scopes[scope].variable_scope;
        if variable_scope != scope {
            for statement in statements {
                if let Stmt::Function(function) = statement
                    && !function.strict
                    && let Some(name) = function.name.as_deref()
                    && let Some(value) = self.scopes[scope]
                        .bindings
                        .get(name)
                        .and_then(|binding| binding.value.clone())
                    && let Some(binding) = self.scopes[variable_scope].bindings.get_mut(name)
                {
                    binding.value = Some(value);
                }
            }
        }
        self.execute_list(scope, statements)
    }

    fn execute_list(&mut self, scope: ScopeId, statements: &[Stmt]) -> RuntimeResult<Completion> {
        let mut last = None;
        for statement in statements {
            match self.execute(scope, statement)? {
                Completion::Normal(value) => {
                    if value.is_some() {
                        last = value;
                    }
                }
                Completion::Break(value, label) => {
                    return Ok(Completion::Break(value.or(last), label));
                }
                Completion::Continue(value, label) => {
                    return Ok(Completion::Continue(value.or(last), label));
                }
                completion => return Ok(completion),
            }
        }
        Ok(Completion::Normal(last))
    }

    fn execute(&mut self, scope: ScopeId, statement: &Stmt) -> RuntimeResult<Completion> {
        self.execute_labelled(scope, statement, &[])
    }

    fn execute_labelled(
        &mut self,
        scope: ScopeId,
        statement: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<Completion> {
        super::with_js_stack(|| self.execute_statement(scope, statement, labels))
    }

    fn execute_statement(
        &mut self,
        scope: ScopeId,
        statement: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<Completion> {
        self.charge(1)?;
        match statement {
            Stmt::Empty | Stmt::Function(_) => Ok(Completion::Normal(None)),
            Stmt::Expression(expr) => Ok(Completion::Normal(Some(self.eval(scope, expr)?))),
            Stmt::Bindings(kind, declarations) => {
                self.initialize(scope, *kind, declarations)?;
                Ok(Completion::Normal(None))
            }
            Stmt::Block(statements) => self.scoped_list(scope, statements, None),
            Stmt::With(object, body) => {
                let object = match self.eval(scope, object)? {
                    Value::Object(id) => id,
                    Value::Undefined | Value::Null => {
                        return Err(Error::new(ErrorKind::Type, "with requires an object").into());
                    }
                    value => self.to_object(value)?,
                };
                let inner = self.scope(scope, None)?;
                self.scopes[inner].object = Some(object);
                let completion = self.execute(inner, body)?;
                Ok(with_default(completion, Value::Undefined))
            }
            Stmt::If(test, yes, no) => {
                let completion = if self.eval(scope, test)?.truthy() {
                    self.execute(scope, yes)?
                } else if let Some(no) = no {
                    self.execute(scope, no)?
                } else {
                    Completion::Normal(None)
                };
                Ok(with_default(completion, Value::Undefined))
            }
            Stmt::While(test, body) => {
                self.loop_statement(scope, None, Some(test), None, body, labels, false)
            }
            Stmt::DoWhile(test, body) => {
                self.loop_statement(scope, None, Some(test), None, body, labels, true)
            }
            Stmt::Switch(input, cases, body) => {
                let value = self.eval(scope, input)?;
                let scope = self.scope(scope, None)?;
                self.instantiate(scope, body, false)?;
                let mut matched = None;
                let mut fallback = None;
                for (test, index) in cases {
                    if let Some(test) = test {
                        if self.eval(scope, test)? == value {
                            matched = Some(*index);
                            break;
                        }
                    } else {
                        fallback = Some(*index);
                    }
                }
                let result = if let Some(index) = matched.or(fallback) {
                    self.execute_list(scope, &body[index..])?
                } else {
                    Completion::Normal(None)
                };
                Ok(match result {
                    Completion::Break(value, None) => {
                        Completion::Normal(Some(value.unwrap_or(Value::Undefined)))
                    }
                    completion => with_default(completion, Value::Undefined),
                })
            }
            Stmt::ForOf(target, input, body, _) => {
                self.for_of_statement(scope, target, input, body, labels)
            }
            Stmt::ForIn(target, input, body) => {
                self.for_in_statement(scope, target, input, body, labels)
            }
            Stmt::For {
                initializer,
                condition,
                update,
                body,
            } => self.loop_statement(
                scope,
                initializer.as_deref(),
                condition.as_deref(),
                update.as_deref(),
                body,
                labels,
                false,
            ),
            Stmt::Return(value) => Ok(Completion::Return(match value {
                Some(expr) => self.eval(scope, expr)?,
                None => Value::Undefined,
            })),
            Stmt::Label(labels, body) => {
                let result = self.execute_labelled(scope, body, labels)?;
                match result {
                    Completion::Break(value, Some(id)) if labels.contains(&id) => {
                        Ok(Completion::Normal(value))
                    }
                    other => Ok(other),
                }
            }
            Stmt::Break(label) => Ok(Completion::Break(None, *label)),
            Stmt::Continue(label) => Ok(Completion::Continue(None, *label)),
            Stmt::Throw(expr) => Err(Fault::Throw(self.eval(scope, expr)?)),
            Stmt::Try {
                body,
                catch,
                finally,
            } => {
                let mut result = self.scoped_list(scope, body, None);
                if let (Err(_), Some((parameter, handler))) = (&result, catch) {
                    let error = match result.err().unwrap() {
                        Fault::Throw(value) => value,
                        Fault::Error(error) if error.kind == ErrorKind::Limit => {
                            return Err(error.into());
                        }
                        Fault::Error(error) => {
                            self.error_object(error_name(error.kind), &error.message)?
                        }
                    };
                    result = self.scoped_list(
                        scope,
                        handler,
                        parameter.as_deref().map(|name| (name, error)),
                    );
                }
                if matches!(&result, Err(Fault::Error(error)) if error.kind == ErrorKind::Limit) {
                    return result;
                }
                if let Some(finally) = finally {
                    let completion = self.scoped_list(scope, finally, None)?;
                    if !matches!(completion, Completion::Normal(_)) {
                        return Ok(with_default(completion, Value::Undefined));
                    }
                }
                result.map(|completion| with_default(completion, Value::Undefined))
            }
        }
    }

    fn binding_initializer(
        &mut self,
        scope: ScopeId,
        pattern: &ParameterPattern,
        expr: &Expr,
    ) -> RuntimeResult<Value> {
        match pattern {
            ParameterPattern::Name(name) => self.named_initializer(scope, name, expr),
            _ => self.eval(scope, expr),
        }
    }

    fn assignment_initializer(
        &mut self,
        scope: ScopeId,
        target: &Expr,
        expr: &Expr,
    ) -> RuntimeResult<Value> {
        match target {
            Expr::Name(name) => self.named_initializer(scope, name, expr),
            _ => self.eval(scope, expr),
        }
    }

    fn named_initializer(
        &mut self,
        scope: ScopeId,
        name: &str,
        expr: &Expr,
    ) -> RuntimeResult<Value> {
        let mut candidate = expr;
        while let Expr::Group(inner) = candidate {
            candidate = inner;
        }
        if let Expr::Class(class) = candidate
            && class.name.is_none()
        {
            // Static initializers must see the inferred name.
            self.charge(1)?;
            return self.evaluate_class(scope, class, name);
        }
        let value = self.eval(scope, expr)?;
        if let Expr::Function(function) = candidate
            && function.name.is_none()
            && let Value::Object(id) = value
        {
            // Do not introduce the immutable inner binding of a named expression.
            self.objects[id.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
        }
        Ok(value)
    }

    fn initialize(
        &mut self,
        scope: ScopeId,
        kind: BindingKind,
        declarations: &[Declarator],
    ) -> RuntimeResult<()> {
        for declaration in declarations {
            let target = if kind == BindingKind::Var {
                self.scopes[scope].variable_scope
            } else {
                scope
            };
            let value = if let Some(expr) = &declaration.init {
                self.binding_initializer(scope, &declaration.pattern, expr)?
            } else if kind == BindingKind::Var {
                continue;
            } else {
                Value::Undefined
            };
            self.bind_pattern(scope, target, kind, &declaration.pattern, value)?;
        }
        Ok(())
    }

    fn loop_statement(
        &mut self,
        outer: ScopeId,
        initializer: Option<&Stmt>,
        condition: Option<&Expr>,
        update: Option<&Expr>,
        body: &Stmt,
        labels: &[u32],
        mut skip_first_test: bool,
    ) -> RuntimeResult<Completion> {
        let mut scope = outer;
        let mut per_iteration = Vec::new();
        if let Some(initializer) = initializer {
            if let Stmt::Bindings(kind @ (BindingKind::Let | BindingKind::Const), declarations) =
                initializer
            {
                scope = self.scope(outer, None)?;
                for name in declarations
                    .iter()
                    .flat_map(|declaration| declaration.pattern.names())
                {
                    self.bind(scope, name, *kind, None)?;
                    if *kind == BindingKind::Let {
                        per_iteration.push(name);
                    }
                }
            }
            self.execute(scope, initializer)?;
            scope = self.iteration_scope(outer, scope, &per_iteration)?;
        }
        let mut boundary = self.loop_boundary();
        let mut last = Value::Undefined;
        loop {
            self.charge(1)?;
            if !std::mem::take(&mut skip_first_test)
                && let Some(condition) = condition
                && !self.eval(scope, condition)?.truthy()
            {
                break;
            }
            let checkpoint = self.call_scopes.len();
            let completion = self.execute(scope, body)?;
            self.release_call_scopes(checkpoint);
            match completion {
                Completion::Normal(value) => last = value.unwrap_or(last),
                Completion::Continue(value, label)
                    if label.is_none_or(|label| labels.contains(&label)) =>
                {
                    last = value.unwrap_or(last);
                }
                Completion::Break(value, None) => {
                    return Ok(Completion::Normal(Some(value.unwrap_or(last))));
                }
                completion => return Ok(with_default(completion, last)),
            }
            // A fresh per-iteration environment is only observable through a
            // closure that captured the loop binding. Copying it every
            // iteration made `for (let i...)` loops several times slower.
            if !per_iteration.is_empty() && self.scopes[scope].captured {
                scope = self.iteration_scope(outer, scope, &per_iteration)?;
            }
            if let Some(update) = update {
                self.eval(scope, update)?;
            }
            self.collect_at_back_edge(&mut boundary, scope, std::slice::from_ref(&last));
        }
        Ok(Completion::Normal(Some(last)))
    }

    fn iteration_scope(
        &mut self,
        outer: ScopeId,
        previous: ScopeId,
        bindings: &[&str],
    ) -> RuntimeResult<ScopeId> {
        if bindings.is_empty() {
            return Ok(previous);
        }
        let next = self.scope(outer, None)?;
        for &name in bindings {
            let binding = self.scopes[previous].bindings[name].clone();
            self.bind(next, name, binding.kind, binding.value)?;
        }
        Ok(next)
    }

    fn name_reference(&mut self, scope: ScopeId, name: &str) -> RuntimeResult<Reference> {
        if let Some(reference) = self.resolve(scope, name)? {
            return Ok(reference);
        }
        let key = name.into();
        if self.property_owner(self.intrinsics.global, &key)?.is_some() {
            Ok(Reference::Property(
                Value::Object(self.intrinsics.global),
                key,
            ))
        } else {
            Ok(Reference::Unresolved(name.to_owned(), scope))
        }
    }

    fn reference(&mut self, scope: ScopeId, expr: &Expr) -> RuntimeResult<Reference> {
        match expr {
            Expr::Name(name) => self.name_reference(scope, name),
            Expr::Group(expr) => self.reference(scope, expr),
            Expr::SuperMember(key) => self.super_reference(scope, key),
            Expr::Member(base, key, offset) => {
                let base = self.eval(scope, base)?;
                self.member_reference(scope, base, key, *offset)
            }
            _ => unreachable!("the parser validates assignment targets"),
        }
    }

    fn member_reference(
        &mut self,
        scope: ScopeId,
        base: Value,
        key: &Expr,
        offset: usize,
    ) -> RuntimeResult<Reference> {
        if let Expr::PrivateName(name) = key {
            let name = self.private_name(scope, name)?;
            return Ok(Reference::Private(base, name));
        }
        let key = self.eval(scope, key)?;
        self.member_reference_with_key(base, key, offset)
    }

    fn member_reference_with_key(
        &mut self,
        base: Value,
        key: Value,
        offset: usize,
    ) -> RuntimeResult<Reference> {
        if base.nullish() {
            let name = match key {
                Value::String(text) => format!(
                    " {}",
                    format_args!(
                        "{:?}",
                        text.to_string_lossy().chars().take(120).collect::<String>()
                    )
                ),
                _ => String::new(),
            };
            let receiver = if base == Value::Null {
                "null"
            } else {
                "undefined"
            };
            return Err(Error {
                kind: ErrorKind::Type,
                message: format!("cannot access property{name} of {receiver}"),
                thrown_constructor: None,
                offset: Some(offset),
            }
            .into());
        }
        Ok(Reference::Property(base, self.to_property_key(key)?))
    }

    fn operand(&mut self, scope: ScopeId, expr: &Expr) -> RuntimeResult<Operand> {
        match expr {
            Expr::Group(inner) => {
                self.charge(1)?;
                self.operand(scope, inner)
            }
            Expr::OptionalChain(base, parts) => {
                self.charge(1)?;
                self.chain(scope, base, parts)
            }
            Expr::Name(_) | Expr::Member(..) | Expr::SuperMember(_) => {
                self.reference(scope, expr).map(Operand::Reference)
            }
            _ => self.eval(scope, expr).map(Operand::Value),
        }
    }

    fn chain(
        &mut self,
        scope: ScopeId,
        base: &Expr,
        parts: &[ChainPart],
    ) -> RuntimeResult<Operand> {
        let mut operand = self.operand(scope, base)?;
        for part in parts {
            self.charge(1)?;
            let value = operand.value(self)?;
            let optional = match part {
                ChainPart::Member { optional, .. } | ChainPart::Call { optional, .. } => *optional,
            };
            if optional && value.nullish() {
                return Ok(Operand::Value(Value::Undefined));
            }
            operand = match part {
                ChainPart::Member { key, offset, .. } => {
                    Operand::Reference(self.member_reference(scope, value, key, *offset)?)
                }
                ChainPart::Call {
                    arguments, offset, ..
                } => {
                    let arguments = self.arguments(scope, arguments)?;
                    self.check_callable_operand(&operand, &value)
                        .map_err(|fault| fault.at_call(*offset))?;
                    let result = self
                        .call(value, operand.receiver(), arguments)
                        .map_err(|fault| fault.at_call(*offset))?;
                    Operand::Value(result)
                }
            };
        }
        Ok(operand)
    }

    // Keep property reads made by bytecode and AST references identical,
    // including the virtual IDL attributes that have no stored property.
    #[inline]
    fn get_member_value(&mut self, base: &Value, key: &PropertyKey) -> RuntimeResult<Value> {
        if let Value::Object(id) = *base
            && let Some(name) = key.as_string()
        {
            match self.objects[id.0].kind {
                ObjectKind::DomAttribute(..) => return self.dom_attribute_get(id, name),
                ObjectKind::DomNode(node) => return self.dom_get(id, node, name),
                _ => {}
            }
        }
        self.read_property(base, key)
    }

    fn get(&mut self, reference: &Reference) -> RuntimeResult<Value> {
        match reference {
            Reference::Binding(scope, index) => {
                // Module bindings alias another module's slot; check that map
                // before reading the slot so a hoisted `import` reads the
                // exporter's value.
                if self.has_module_aliases(*scope) {
                    let name = self.scopes[*scope]
                        .bindings
                        .get_index(*index)
                        .map(|(name, _)| name.clone())
                        .unwrap_or_default();
                    if let Some(value) = self.linked_module_binding(*scope, &name) {
                        return value;
                    }
                }
                let Some((name, binding)) = self.scopes[*scope].bindings.get_index(*index) else {
                    return Err(Error::new(ErrorKind::Reference, "invalid binding").into());
                };
                binding.value.clone().ok_or_else(|| {
                    Error::new(
                        ErrorKind::Reference,
                        format!("{name} accessed before initialization"),
                    )
                    .into()
                })
            }
            Reference::Unresolved(name, _) => {
                Err(Error::new(ErrorKind::Reference, format!("{name} is not defined")).into())
            }
            Reference::Property(base, name) => self.get_member_value(base, name),
            Reference::Private(receiver, key) => self.get_private_element(receiver, *key),
            Reference::Super(receiver, base, name) => {
                self.read_super_property(receiver, *base, name)
            }
        }
    }

    fn set_assignment(
        &mut self,
        reference: Reference,
        value: Value,
        mode: parser::AssignmentMode,
    ) -> RuntimeResult<()> {
        use parser::AssignmentMode;
        if mode == AssignmentMode::StrictProperty {
            match reference {
                Reference::Property(Value::Object(id), key) => {
                    return self.assign_property_checked(id, key, value, true);
                }
                Reference::Property(_, _) => {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "cannot assign property on a primitive",
                    )
                    .into());
                }
                _ => {}
            }
        }
        if mode == AssignmentMode::StrictBinding
            && let Reference::Unresolved(name, _) = &reference
        {
            return Err(Error::new(ErrorKind::Reference, format!("{name} is not defined")).into());
        }
        // A getter, coercion or the right-hand side may delete the binding.
        if mode == AssignmentMode::StrictBinding
            && let Reference::Property(Value::Object(id), key) = &reference
            && self.property_owner(*id, key)?.is_none()
        {
            return Err(Error::new(ErrorKind::Reference, "binding deleted during update").into());
        }
        self.set(reference, value)
    }

    fn set(&mut self, reference: Reference, value: Value) -> RuntimeResult<()> {
        match reference {
            Reference::Binding(scope, index) => {
                let (name, binding) = self.scopes[scope]
                    .bindings
                    .get_index_mut(index)
                    .ok_or_else(|| Error::new(ErrorKind::Reference, "invalid binding"))?;
                if scope == 0 && name == "location" && self.dom.is_some() {
                    return self.navigate_location(value);
                }
                if binding.value.is_none() {
                    return Err(Error::new(
                        ErrorKind::Reference,
                        format!("{name} accessed before initialization"),
                    )
                    .into());
                }
                if binding.kind == BindingKind::Const {
                    return Err(Error::new(
                        ErrorKind::Type,
                        format!("{name} is a constant binding"),
                    )
                    .into());
                }
                binding.value = Some(value);
            }
            Reference::Unresolved(name, scope) => {
                if self.module_scope(scope).is_some() {
                    return Err(
                        Error::new(ErrorKind::Reference, format!("{name} is not defined")).into(),
                    );
                }
                self.allocate()?;
                self.scopes[self.intrinsics.scope].bindings.insert(
                    name,
                    Binding {
                        value: Some(value),
                        kind: BindingKind::Var,
                        deletable: true,
                        enumerable: true,
                    },
                );
            }
            Reference::Property(Value::Object(id), name) => {
                self.assign_property(id, name, value)?
            }
            Reference::Property(_, _) => {}
            Reference::Private(receiver, key) => self.set_private_element(receiver, key, value)?,
            Reference::Super(receiver, base, name) => {
                self.assign_super_property(receiver, base, name, value)?
            }
        }
        Ok(())
    }

    fn property(&self, base: &Value, name: &PropertyKey) -> Value {
        let property = name.units();
        match base {
            Value::Object(id) => {
                let object = &self.objects[id.0];
                if let ObjectKind::Global = object.kind
                    && let Some(value) = self
                        .global_binding(*id, name)
                        .and_then(|(_, binding)| binding.value.clone())
                {
                    return value;
                }
                self.object_property(*id, name).unwrap_or(Value::Undefined)
            }
            Value::String(text) if is_ascii(property, "length") => {
                Value::Number(text.units().len() as f64)
            }
            Value::String(text) => {
                if let Some(&unit) =
                    array_index(property).and_then(|index| text.units().get(index as usize))
                {
                    Value::String(JsString::from_code_unit(unit))
                } else {
                    self.primitive_property(base, name)
                }
            }
            _ => self.primitive_property(base, name),
        }
    }

    fn primitive_property(&self, value: &Value, name: &PropertyKey) -> Value {
        primitive_kind(value)
            .and_then(|kind| self.intrinsics.primitive_prototypes[kind])
            .and_then(|prototype| self.object_property(prototype, name))
            .unwrap_or(Value::Undefined)
    }

    fn object_property(&self, mut id: ObjectId, name: &PropertyKey) -> Option<Value> {
        loop {
            let object = &self.objects[id.0];
            if let Some(value) = self.own_property(id, name) {
                return Some(value);
            }
            if matches!(object.kind, ObjectKind::TypedArray(_))
                && properties::typed_index(name).is_some()
            {
                return None;
            }
            id = object.prototype?;
        }
    }

    fn own_property(&self, id: ObjectId, name: &PropertyKey) -> Option<Value> {
        let property = name.units();
        let object = &self.objects[id.0];
        if object
            .descriptors
            .get(name)
            .is_some_and(|descriptor| descriptor.is_accessor())
        {
            return Some(Value::Undefined);
        }
        if let Some(value) = object.properties.get(name) {
            return Some(value.clone());
        }
        match &object.kind {
            ObjectKind::Storage(_) => return self.storage_own(id, name.as_string()?),
            ObjectKind::DomTokenList(node) => {
                return self.token_at(*node, array_index(property)? as usize);
            }

            ObjectKind::Boxed(Value::String(text)) if is_ascii(property, "length") => {
                return Some(Value::Number(text.units().len() as f64));
            }
            ObjectKind::Boxed(Value::String(text)) => {
                return array_index(property)
                    .and_then(|index| text.units().get(index as usize))
                    .map(|unit| Value::String(JsString::from_code_unit(*unit)));
            }
            ObjectKind::Array(length) if is_ascii(property, "length") => {
                return Some(Value::Number(f64::from(*length)));
            }
            ObjectKind::FetchResponse(response) if is_ascii(property, "bodyUsed") => {
                return Some(Value::Boolean(
                    response
                        .body
                        .is_some_and(|body| self.stream_disturbed(body)),
                ));
            }
            ObjectKind::TypedArray(view) => {
                if let Some(index) = array_index(property) {
                    return self.typed_element(*view, index as usize);
                }
            }
            ObjectKind::WasmModule(_) if is_ascii(property, "exports") => {
                return Some(Value::Undefined);
            }
            ObjectKind::WasmInstance(exports) if is_ascii(property, "exports") => {
                return Some(Value::Object(*exports));
            }
            ObjectKind::Function(closure)
                if !object.deleted_length && is_ascii(property, "length") =>
            {
                let length = closure
                    .function
                    .parameters
                    .iter()
                    .take_while(|parameter| parameter.default.is_none())
                    .count();
                return Some(Value::Number(length as f64));
            }
            ObjectKind::Function(closure) if !object.deleted_name && is_ascii(property, "name") => {
                return Some(Value::String(
                    closure.function.name.as_deref().unwrap_or("").into(),
                ));
            }
            _ => {}
        }
        None
    }

    fn global_binding(&self, id: ObjectId, property: &PropertyKey) -> Option<(String, &Binding)> {
        let scope = self.global_scope_of(id)?;
        let name = String::from_utf16(property.as_string()?.units()).ok()?;
        let binding = self.scopes[scope].bindings.get(&name)?;
        (binding.kind == BindingKind::Var
            || matches!(
                name.as_str(),
                "Infinity" | "NaN" | "undefined" | "globalThis"
            ))
        .then_some((name, binding))
    }

    fn set_property(&mut self, id: ObjectId, name: PropertyKey, value: Value) -> RuntimeResult<()> {
        if self.is_proxy(id) {
            if self.internal_set(id, name, value, Value::Object(id))? {
                return Ok(());
            }
            return Err(Error::new(ErrorKind::Type, "proxy set trap returned false").into());
        }
        if matches!(self.objects[id.0].kind, ObjectKind::DomAttribute(_))
            && let Some(key) = name.as_string()
            && matches!(
                key.to_string_lossy().as_str(),
                "value" | "nodeValue" | "textContent"
            )
        {
            return self.dom_attribute_set(id, key, value);
        }
        if let ObjectKind::DomNode(node) = self.objects[id.0].kind
            && let Some(name) = name.as_string()
        {
            let result = self.dom_set(id, node, name.clone(), value);
            self.run_custom_element_reactions()?;
            return result;
        }
        if let Some(scope) = self.global_scope_of(id) {
            if let Some((key, binding)) = self.global_binding(id, &name) {
                if binding.kind != BindingKind::Const {
                    self.scopes[scope].bindings.get_mut(&key).unwrap().value = Some(value);
                }
                return Ok(());
            }
            if let Some(name) = name.as_string()
                && let Ok(key) = String::from_utf16(name.units())
                && !self.scopes[scope].bindings.contains_key(&key)
            {
                self.allocate()?;
                self.scopes[scope].bindings.insert(
                    key,
                    Binding {
                        value: Some(value),
                        kind: BindingKind::Var,
                        deletable: true,
                        enumerable: true,
                    },
                );
                return Ok(());
            }
        }
        if let ObjectKind::TypedArray(view) = self.objects[id.0].kind
            && let Some(index) = array_index(name.units())
        {
            self.write_typed_element(view, index as usize, value)?;
            return Ok(());
        }
        if matches!(self.objects[id.0].kind, ObjectKind::Array(_))
            && is_ascii(name.units(), "length")
        {
            let length = self.array_length(value)?;
            self.resize_array(id, length)?;
            return Ok(());
        }
        if !self.objects[id.0].properties.contains_key(&name) {
            self.allocate()?;
            self.objects[id.0].charges += 1;
        }
        let adopted_sheet = array_index(name.units()).is_some() && self.is_adopted_styles_array(id);
        if adopted_sheet {
            self.validate_adopted_sheet(&value)?;
        }
        let object = &mut self.objects[id.0];
        if let ObjectKind::Array(length) = &mut object.kind
            && let Some(index) = array_index(name.units())
        {
            *length = (*length).max(index + 1);
        }
        object.properties.insert(name, value);
        if adopted_sheet {
            self.update_adopted_styles_array(id);
        }
        Ok(())
    }

    fn array_length(&mut self, value: Value) -> RuntimeResult<u32> {
        let number = self.as_number(value)?;
        let length = to_u32(number);
        if f64::from(length) != number {
            return Err(Error::new(ErrorKind::Range, "invalid array length").into());
        }
        Ok(length)
    }

    fn resize_array(&mut self, id: ObjectId, requested: u32) -> RuntimeResult<bool> {
        let ObjectKind::Array(previous) = self.objects[id.0].kind else {
            unreachable!()
        };
        if requested >= previous {
            self.objects[id.0].kind = ObjectKind::Array(requested);
            return Ok(true);
        }
        let object = &self.objects[id.0];
        self.charge(object.properties.len() + object.descriptors.len())?;
        let object = &mut self.objects[id.0];
        let length = object
            .descriptors
            .iter()
            .filter_map(|(key, descriptor)| {
                if descriptor.configurable {
                    None
                } else {
                    array_index(key.units()).map(|index| index + 1)
                }
            })
            .fold(requested, u32::max);
        object.properties.truncate_array(length);
        object
            .descriptors
            .retain(|key, _| array_index(key.units()).is_none_or(|index| index < length));
        object.kind = ObjectKind::Array(length);
        self.update_adopted_styles_array(id);
        Ok(length == requested)
    }

    fn delete(&mut self, reference: Reference) -> bool {
        match reference {
            Reference::Private(..) => false,
            Reference::Binding(scope, index) => {
                let deletable = self.scopes[scope]
                    .bindings
                    .get_index(index)
                    .is_some_and(|(_, binding)| binding.deletable);
                if deletable {
                    self.scopes[scope].bindings.shift_remove_index(index);
                    if self.scopes[scope].outer.is_some() {
                        self.allocations -= 1;
                    }
                    true
                } else {
                    false
                }
            }
            Reference::Property(Value::Object(id), name) => self.delete_key(id, &name),
            Reference::Property(Value::String(text), name) => {
                !is_ascii(name.units(), "length")
                    && array_index(name.units())
                        .is_none_or(|index| index as usize >= text.units().len())
            }
            _ => true,
        }
    }

    fn delete_key(&mut self, id: ObjectId, name: &PropertyKey) -> bool {
        if self.is_proxy(id) {
            return self.internal_delete(id, name).unwrap_or(false);
        }
        if self.objects[id.0]
            .descriptors
            .get(name)
            .is_some_and(|descriptor| !descriptor.configurable)
        {
            return false;
        }
        if matches!(self.objects[id.0].kind, ObjectKind::DomCollection(_)) {
            let protected = if array_index(name.units()).is_some() {
                self.dom_collection_has_property(id, name)
            } else {
                self.collection_named_node(id, name).map(|v| v.is_some())
            };
            if protected.unwrap_or(true) {
                return false;
            }
        }
        if let ObjectKind::Dataset(node) = self.objects[id.0].kind
            && let Some(key) = name.as_string()
        {
            if self.attribute_keys(id, false).contains(name) {
                let attr = dom::dataset_attribute(&key.to_string_lossy());
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .set_attribute(node, attr, None);
            }
            return true;
        }
        match &self.objects[id.0].kind {
            ObjectKind::Global => {
                let scope = self.global_scope_of(id).unwrap();
                if let Some((name, _)) = self.global_binding(id, name)
                    && let Some(index) = self.scopes[scope].bindings.get_index_of(&name)
                {
                    return self.delete(Reference::Binding(scope, index));
                }
            }
            ObjectKind::Array(_) if is_ascii(name.units(), "length") => return false,
            ObjectKind::DomTokenList(node)
                if array_index(name.units())
                    .is_some_and(|index| self.token_at(*node, index as usize).is_some()) =>
            {
                return false;
            }
            ObjectKind::TypedArray(view)
                if array_index(name.units())
                    .is_some_and(|index| (index as usize) < self.view_length(*view)) =>
            {
                return false;
            }
            ObjectKind::Storage(area) => {
                if let Some(name) = name.as_string() {
                    return !self.storage_name_visible(id, name)
                        || area.remove(name.units()).is_ok();
                }
            }
            _ => {}
        }
        let object = &mut self.objects[id.0];
        if matches!(object.kind, ObjectKind::Function(_)) {
            object.deleted_name |= is_ascii(name.units(), "name");
            object.deleted_length |= is_ascii(name.units(), "length");
        }
        object.properties.shift_remove(name);
        object.descriptors.remove(name);
        if array_index(name.units()).is_some() {
            self.update_adopted_styles_array(id);
        }
        true
    }

    /// Reads of lexical bindings need no reference object. Stop before a
    /// dynamic lookup, module aliases or an uninitialized binding and let the
    /// full evaluator handle those cases.
    fn lexical_value(&self, mut scope: ScopeId, name: &str) -> Option<&Value> {
        loop {
            let env = &self.scopes[scope];
            if env.object.is_some() || self.has_module_aliases(scope) {
                return None;
            }
            let binding = if env.bindings.len() <= 4 {
                env.bindings
                    .iter()
                    .find(|(key, _)| key.as_str() == name)
                    .map(|(_, value)| value)
            } else {
                env.bindings.get(name)
            };
            if let Some(binding) = binding {
                return binding.value.as_ref();
            }
            scope = env.outer?;
        }
    }

    fn eval(&mut self, scope: ScopeId, expr: &Expr) -> RuntimeResult<Value> {
        if self.expression_depth >= 32768 {
            return Err(Error::new(ErrorKind::Limit, "expression depth limit exceeded").into());
        }
        self.charge(1)?;
        // Literals cannot recurse or invoke user code. Keep them outside
        // the stack-growth check, but still count them against both limits.
        match expr {
            Expr::Number(n) => return Ok(Value::Number(*n)),
            Expr::String(s) => return Ok(Value::String(s.clone())),
            Expr::Boolean(b) => return Ok(Value::Boolean(*b)),
            Expr::Null => return Ok(Value::Null),
            Expr::Name(name) => {
                if let Some(value) = self.lexical_value(scope, name) {
                    return Ok(value.clone());
                }
            }
            _ => {}
        }
        self.expression_depth += 1;
        let result = super::with_js_stack(|| self.eval_expression(scope, expr));
        self.expression_depth -= 1;
        result
    }

    fn eval_expression(&mut self, scope: ScopeId, expr: &Expr) -> RuntimeResult<Value> {
        match expr {
            Expr::Number(_) | Expr::String(_) | Expr::Boolean(_) | Expr::Null => {
                unreachable!("literal handled by eval")
            }
            Expr::BigInt(value) => Ok(Value::BigInt(value.clone())),
            Expr::RegExp(pattern) => self.regexp_value(pattern.clone()),
            Expr::Template(template) => self.evaluate_template(scope, template),
            Expr::TaggedTemplate(tag, template) => {
                self.evaluate_tagged_template(scope, tag, template)
            }
            Expr::This => self.this(scope),
            Expr::NewTarget => Ok(
                std::iter::successors(Some(scope), |&id| self.scopes[id].outer)
                    .find_map(|id| self.scopes[id].new_target.clone())
                    .unwrap_or(Value::Undefined),
            ),
            Expr::ImportMeta => self.module_meta(scope),
            Expr::Import(phase, specifier, options) => {
                let specifier = self.eval(scope, specifier)?;
                let options = options
                    .as_ref()
                    .map(|expr| self.eval(scope, expr))
                    .transpose()?
                    .unwrap_or(Value::Undefined);
                self.dynamic_module_import(scope, *phase, specifier, options)
            }
            Expr::Class(class) => self.evaluate_class(scope, class, ""),
            Expr::SuperCall(arguments) => self.call_super(scope, arguments),
            Expr::Member(base, key, offset) if !matches!(key.as_ref(), Expr::PrivateName(_)) => {
                let base = self.eval(scope, base)?;
                let key = self.eval(scope, key)?;
                self.indexed_read(&base, key, *offset)
            }
            Expr::Name(_) | Expr::Member(..) | Expr::SuperMember(_) => {
                let reference = self.reference(scope, expr)?;
                self.get(&reference)
            }
            Expr::Group(expr) => self.eval(scope, expr),
            Expr::Spread(_) => unreachable!("spread is evaluated inside a list"),
            Expr::Array(values) => self.eval_array_literal(scope, values),
            Expr::Object(entries) => self.eval_object_literal(scope, entries),
            Expr::Function(function) => self.function_expression(scope, function),
            Expr::Call(callee, arguments, site) => {
                let operand = self.operand(scope, callee)?;
                let function = operand.value(self)?;
                let arguments = self.arguments(scope, arguments)?;
                self.call_expression(scope, operand, function, arguments, *site)
            }
            Expr::OptionalChain(base, parts) => self.chain(scope, base, parts)?.value(self),
            Expr::Construct(constructor, arguments, offset) => {
                let function = self.eval(scope, constructor)?;
                let arguments = self.arguments(scope, arguments)?;
                self.construct(function, arguments)
                    .map_err(|fault| match fault {
                        Fault::Error(mut error) => {
                            if self.trace_enabled && error.message == "value is not a constructor" {
                                let text = format!("{constructor:?}");
                                let text = text.chars().take(240).collect::<String>();
                                eprintln!("KAZE_CONSTRUCT_EXPR offset={offset} {text}");
                            }
                            if error.offset.is_none() {
                                error.offset = Some(*offset);
                            }
                            Fault::Error(error)
                        }
                        other => other,
                    })
            }
            Expr::Unary(op, inner) => self.unary(scope, op, inner),
            Expr::Suspend(..) => Err(Error::new(
                ErrorKind::Type,
                "suspension in this expression is not supported",
            )
            .into()),
            Expr::PrivateName(_) => unreachable!("the parser validates private name use"),
            Expr::PrivateIn(name, value) => {
                let value = self.eval(scope, value)?;
                self.has_private_element(scope, name, value)
            }
            Expr::Binary(op, left, right) => {
                let left = self.eval(scope, left)?;
                if let Some(right_needed) = logical_needs_right(op, &left) {
                    return if right_needed {
                        self.eval(scope, right)
                    } else {
                        Ok(left)
                    };
                }
                let right = self.eval(scope, right)?;
                self.binary(op, left, right)
            }
            Expr::Assignment(op, strict_binding, target, right) => {
                if *op == "=" && matches!(target.as_ref(), Expr::Array(_) | Expr::Object(_)) {
                    let value = self.eval(scope, right)?;
                    self.assign_pattern(scope, target, value.clone())?;
                    return Ok(value);
                }
                let reference = self.reference(scope, target)?;
                let value = if *op == "=" {
                    self.assignment_initializer(scope, target, right)?
                } else {
                    let left = self.get(&reference)?;
                    let operator = op.strip_suffix('=').unwrap();
                    if let Some(right_needed) = logical_needs_right(operator, &left) {
                        if !right_needed {
                            return Ok(left);
                        }
                        self.assignment_initializer(scope, target, right)?
                    } else {
                        let right = self.eval(scope, right)?;
                        self.binary(operator, left, right)?
                    }
                };
                self.set_assignment(reference, value.clone(), *strict_binding)?;
                Ok(value)
            }
            Expr::Update(op, prefix, strict_binding, target) => {
                let reference = self.reference(scope, target)?;
                let before = self.get(&reference)?;
                match before {
                    Value::BigInt(big) => {
                        let one = BigInt::from_i64(1);
                        let after = if *op == "++" {
                            big.add(&one)
                        } else {
                            big.sub(&one)
                        };
                        self.set_assignment(
                            reference,
                            Value::BigInt(after.clone()),
                            *strict_binding,
                        )?;
                        Ok(Value::BigInt(if *prefix { after } else { big }))
                    }
                    other => {
                        let before = self.as_number(other)?;
                        let after = before + if *op == "++" { 1.0 } else { -1.0 };
                        self.set_assignment(reference, Value::Number(after), *strict_binding)?;
                        Ok(Value::Number(if *prefix { after } else { before }))
                    }
                }
            }
            Expr::Conditional(condition, yes, no) => {
                if self.eval(scope, condition)?.truthy() {
                    self.eval(scope, yes)
                } else {
                    self.eval(scope, no)
                }
            }
            Expr::Sequence(items) => {
                let mut value = Value::Undefined;
                for item in items {
                    value = self.eval(scope, item)?;
                }
                Ok(value)
            }
        }
    }

    fn function_expression(
        &mut self,
        scope: ScopeId,
        function: &Arc<Function>,
    ) -> RuntimeResult<Value> {
        let captured = if function.name.is_some() {
            self.scope(scope, None)?
        } else {
            scope
        };
        let value = self.function_object(Closure {
            function: Arc::clone(function),
            scope: captured,
        })?;
        if let Some(name) = &function.name {
            self.bind(captured, name, BindingKind::Const, Some(value.clone()))?;
        }
        Ok(value)
    }

    fn eval_array_literal(
        &mut self,
        scope: ScopeId,
        values: &[Option<Expr>],
    ) -> RuntimeResult<Value> {
        let array = self.object(ObjectKind::Array(0))?;
        let mut index = 0;
        for item in values {
            if let Some(expr) = item {
                let (value, spread) = match expr {
                    Expr::Spread(inner) => (self.eval(scope, inner)?, true),
                    _ => (self.eval(scope, expr)?, false),
                };
                self.append_literal_value(array, &mut index, value, spread)?;
            } else {
                index += 1
            }
        }
        self.objects[array.0].kind = ObjectKind::Array(index);
        Ok(Value::Object(array))
    }

    fn append_literal_value(
        &mut self,
        array: ObjectId,
        index: &mut u32,
        value: Value,
        spread: bool,
    ) -> RuntimeResult<()> {
        if spread {
            let mut items = self.iterate(value)?;
            while let Some(value) = items.next(self)? {
                self.set_property(array, index.to_string().as_str().into(), value)?;
                *index += 1;
            }
        } else {
            self.set_property(array, index.to_string().as_str().into(), value)?;
            *index += 1;
        }
        Ok(())
    }

    fn eval_object_literal(
        &mut self,
        scope: ScopeId,
        entries: &[(Expr, Property)],
    ) -> RuntimeResult<Value> {
        let object = self.object(ObjectKind::Ordinary)?;
        for (key, property) in entries {
            let key = self.eval(scope, key)?;
            if matches!(property, Property::Spread) {
                self.copy_data_properties(object, key, &HashSet::default())?;
                continue;
            }
            let key = if matches!(property, Property::Proto(_)) {
                None
            } else {
                Some(self.to_property_key(key)?)
            };
            if let Property::Data(value) | Property::Proto(value) = property {
                let value = self.eval(scope, value)?;
                self.literal_value(object, key, value)?;
            } else {
                self.literal_method(scope, object, key.unwrap(), property)?;
            }
        }
        Ok(Value::Object(object))
    }

    fn literal_value(
        &mut self,
        object: ObjectId,
        key: Option<PropertyKey>,
        value: Value,
    ) -> RuntimeResult<()> {
        if let Some(key) = key {
            self.objects[object.0].descriptors.remove(&key);
            self.set_property(object, key, value)?;
        } else {
            match value {
                Value::Object(prototype) => self.objects[object.0].prototype = Some(prototype),
                Value::Null => self.objects[object.0].prototype = None,
                _ => {}
            }
        }
        Ok(())
    }

    fn literal_method(
        &mut self,
        scope: ScopeId,
        object: ObjectId,
        key: PropertyKey,
        property: &Property,
    ) -> RuntimeResult<()> {
        match property {
            Property::Method(function) | Property::Accessor { function, .. } => {
                let prefix = match property {
                    Property::Accessor { get: true, .. } => "get ",
                    Property::Accessor { get: false, .. } => "set ",
                    _ => "",
                };
                let display_name = match &key {
                    PropertyKey::String(name) => name.to_string_lossy(),
                    PropertyKey::Symbol(symbol) => symbol
                        .description()
                        .map_or_else(String::new, |name| format!("[{}]", name.to_string_lossy())),
                };
                let name = format!("{prefix}{display_name}");
                let closure = Closure {
                    scope,
                    function: Arc::new(Function {
                        source: function.source.clone(),
                        offset: 0,
                        name: Some(name),
                        parameters: function.parameters.clone(),
                        rest: function.rest.clone(),
                        body: Arc::clone(&function.body),
                        arrow: false,
                        strict: function.strict,
                        constructible: false,
                        needs_arguments: function.needs_arguments,
                        kind: function.kind,
                    }),
                };
                let value = self.function_object(closure)?;
                if let Value::Object(id) = value {
                    self.method_homes.insert(id, object);
                }
                if let Property::Accessor { get, .. } = property {
                    self.literal_accessor(object, key, *get, value)?;
                } else {
                    self.objects[object.0].descriptors.remove(&key);
                    self.set_property(object, key, value)?;
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn delete_operand(&mut self, operand: Operand, strict: bool) -> RuntimeResult<Value> {
        let result = match operand {
            Operand::Reference(Reference::Super(..)) => {
                return Err(
                    Error::new(ErrorKind::Reference, "cannot delete a super property").into(),
                );
            }
            Operand::Reference(Reference::Property(Value::Object(id), name))
                if self.is_proxy(id)
                    || matches!(self.objects[id.0].kind, ObjectKind::ModuleNamespace { .. }) =>
            {
                self.internal_delete(id, &name)?
            }
            Operand::Reference(reference) => self.delete(reference),
            Operand::Value(_) => true,
        };
        if !result && strict {
            return Err(
                Error::new(ErrorKind::Type, "cannot delete non-configurable property").into(),
            );
        }
        Ok(Value::Boolean(result))
    }

    fn unary(&mut self, scope: ScopeId, op: &str, expr: &Expr) -> RuntimeResult<Value> {
        if matches!(op, "delete" | "delete.strict") {
            let operand = self.operand(scope, expr)?;
            return self.delete_operand(operand, op == "delete.strict");
        }
        let value = if op == "typeof" && referencable(expr) {
            let reference = self.reference(scope, expr)?;
            if matches!(reference, Reference::Unresolved(..)) {
                Value::Undefined
            } else {
                self.get(&reference)?
            }
        } else {
            self.eval(scope, expr)?
        };
        self.unary_value(op, value)
    }

    fn unary_value(&mut self, op: &str, value: Value) -> RuntimeResult<Value> {
        Ok(match op {
            "+" => Value::Number(self.as_number(value)?),
            "-" => match &value {
                Value::BigInt(big) => Value::BigInt(big.neg()),
                _ => Value::Number(-self.as_number(value)?),
            },
            "~" => match &value {
                Value::BigInt(big) => Value::BigInt(big.bit_not()),
                _ => Value::Number(f64::from(!(to_u32(self.as_number(value)?) as i32))),
            },
            "!" => Value::Boolean(!value.truthy()),
            "void" => Value::Undefined,
            "delete" | "delete.strict" => Value::Boolean(true),
            "typeof" => {
                // The result set is fixed. Share immutable UTF-16 strings
                // instead of encoding the type on each evaluation.
                macro_rules! type_name {
                    ($name:literal) => {{
                        static NAME: std::sync::LazyLock<JsString> =
                            std::sync::LazyLock::new(|| $name.into());
                        Value::String(NAME.clone())
                    }};
                }
                match value {
                    Value::Undefined => type_name!("undefined"),
                    Value::Object(id) if id.is_html_dda() => type_name!("undefined"),
                    Value::Null => type_name!("object"),
                    Value::Boolean(_) => type_name!("boolean"),
                    Value::Number(_) => type_name!("number"),
                    Value::BigInt(_) => type_name!("bigint"),
                    Value::String(_) => type_name!("string"),
                    Value::Symbol(_) => type_name!("symbol"),
                    Value::Object(id)
                        if matches!(
                            self.target_kind(id),
                            ObjectKind::Function(_)
                                | ObjectKind::DomCollection(dom::Collection::All(_))
                                | ObjectKind::BoundFunction(_)
                                | ObjectKind::Native(_)
                        ) =>
                    {
                        type_name!("function")
                    }
                    Value::Object(_) => type_name!("object"),
                }
            }
            _ => unreachable!(),
        })
    }

    fn normalized(&mut self, value: Value, prefer_string: bool) -> RuntimeResult<Value> {
        self.to_primitive(value, if prefer_string { "string" } else { "number" })
    }

    fn to_primitive(&mut self, value: Value, hint: &'static str) -> RuntimeResult<Value> {
        if !matches!(value, Value::Object(_)) {
            return Ok(value);
        }
        let exotic =
            self.read_property(&value, &self.symbol_key(symbols::WellKnown::ToPrimitive))?;
        if !exotic.nullish() {
            let primitive = self.call(exotic, value, vec![Value::String(hint.into())])?;
            return if matches!(primitive, Value::Object(_)) {
                Err(Error::new(
                    ErrorKind::Type,
                    "Symbol.toPrimitive must return a primitive",
                )
                .into())
            } else {
                Ok(primitive)
            };
        }
        self.ordinary_primitive(value, hint == "string")
    }

    fn ordinary_primitive(&mut self, value: Value, prefer_string: bool) -> RuntimeResult<Value> {
        let methods = if prefer_string {
            ["toString", "valueOf"]
        } else {
            ["valueOf", "toString"]
        };
        for method in methods {
            let function = self.get(&Reference::Property(value.clone(), method.into()))?;
            if self.callable(&function) {
                let result = self.call(function, value.clone(), Vec::new())?;
                if !matches!(result, Value::Object(_)) {
                    return Ok(result);
                }
            }
        }
        Err(Error::new(
            ErrorKind::Type,
            "cannot convert object to a primitive value",
        )
        .into())
    }

    fn primitive(
        &self,
        value: Value,
        seen: &mut HashSet<usize>,
        depth: usize,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = value else {
            return Ok(value);
        };
        let object = &self.objects[id.0];
        let value = match &object.kind {
            ObjectKind::Array(length) => {
                if depth >= 64 || *length as usize > self.limits.value_units() {
                    return Err(Error::new(
                        ErrorKind::Limit,
                        "array string conversion exceeds the limit",
                    )
                    .into());
                }
                if !seen.insert(id.0) {
                    return Ok(Value::String("".into()));
                }
                let mut units = Vec::new();
                for index in 0..*length {
                    if index > 0 {
                        units.push(b',' as u16);
                    }
                    let key = PropertyKey::from(index.to_string().as_str());
                    if let Some(value) = object.properties.get(&key)
                        && !value.nullish()
                    {
                        let text = self.primitive_string(self.primitive(
                            value.clone(),
                            seen,
                            depth + 1,
                        )?);
                        if units.len().saturating_add(text.units().len()) > self.string_units {
                            return Err(Error::new(
                                ErrorKind::Limit,
                                "array string conversion exceeds the limit",
                            )
                            .into());
                        }
                        units.extend_from_slice(text.units());
                    }
                }
                seen.remove(&id.0);
                JsString::from_units(units)
            }
            ObjectKind::Boxed(value) => self.primitive_string(value.clone()),
            ObjectKind::Function(_) if self.classes.contains_key(&id) => {
                let (script, range) = &self.classes[&id].source;
                script[range.clone()].into()
            }
            ObjectKind::Function(closure) => {
                let (script, range) = &closure.function.source;
                script[range.clone()].into()
            }
            ObjectKind::Native(native) => {
                // The original built-in name survives redefinition of .name.
                let name = match native {
                    Native::Object => "Object",
                    Native::Array => "Array",
                    Native::FunctionConstructor => "Function",
                    Native::ToNumber => "Number",
                    Native::ToString => "String",
                    Native::ToBoolean => "Boolean",
                    Native::IsNaN => "isNaN",
                    Native::IsFinite => "isFinite",
                    Native::Error(name) => *name,
                    _ => "",
                };
                format!("function {name}() {{ [native code] }}")
                    .as_str()
                    .into()
            }
            ObjectKind::BoundFunction(_) => "function () { [native code] }".into(),
            ObjectKind::DomException(data) => {
                if data.message.units().is_empty() {
                    data.name.clone()
                } else if data.name.units().is_empty() {
                    data.message.clone()
                } else {
                    format!(
                        "{}: {}",
                        data.name.to_string_lossy(),
                        data.message.to_string_lossy()
                    )
                    .as_str()
                    .into()
                }
            }
            ObjectKind::Error(_) => {
                let text = |name: &str| match self.property(&Value::Object(id), &name.into()) {
                    Value::String(text) => text.to_string_lossy(),
                    _ => String::new(),
                };
                let name = text("name");
                let message = text("message");
                if message.is_empty() {
                    name.as_str().into()
                } else {
                    format!("{name}: {message}").as_str().into()
                }
            }
            _ => "[object Object]".into(),
        };
        Ok(Value::String(value))
    }

    fn primitive_string(&self, value: Value) -> JsString {
        match value {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Boolean(true) => "true".into(),
            Value::Boolean(false) => "false".into(),
            Value::Number(number) => number_text(number).as_str().into(),
            Value::BigInt(big) => big.to_string_radix(10).as_str().into(),
            Value::String(text) => text,
            Value::Symbol(symbol) => symbol.descriptive_string(),
            Value::Object(_) => unreachable!(),
        }
    }

    fn as_string(&mut self, value: Value) -> RuntimeResult<JsString> {
        let value = self.normalized(value, true)?;
        if matches!(value, Value::Symbol(_)) {
            return Err(Error::new(ErrorKind::Type, "cannot convert a symbol to a string").into());
        }
        Ok(self.primitive_string(value))
    }

    fn to_object(&mut self, value: Value) -> RuntimeResult<ObjectId> {
        if let Value::Object(id) = value {
            return Ok(id);
        }
        let kind = primitive_kind(&value).ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                "cannot convert null or undefined to object",
            )
        })?;
        let id = self.object(ObjectKind::Boxed(value))?;
        self.objects[id.0].prototype = self.intrinsics.primitive_prototypes[kind];
        Ok(id)
    }

    fn to_property_key(&mut self, value: Value) -> RuntimeResult<PropertyKey> {
        match value {
            Value::String(key) => return Ok(PropertyKey::String(key)),
            Value::Number(n) if f64::from(n as u32) == n => {
                return Ok(PropertyKey::index(n as usize));
            }
            _ => {}
        }
        let value = self.normalized(value, true)?;
        Ok(match value {
            Value::Symbol(symbol) => PropertyKey::Symbol(symbol),
            other => self.primitive_string(other).into(),
        })
    }

    fn as_number(&mut self, value: Value) -> RuntimeResult<f64> {
        Ok(match self.normalized(value, false)? {
            Value::Undefined => f64::NAN,
            Value::Null | Value::Boolean(false) => 0.0,
            Value::Boolean(true) => 1.0,
            Value::Number(value) => value,
            Value::BigInt(_) => {
                return Err(
                    Error::new(ErrorKind::Type, "cannot convert a BigInt to a number").into(),
                );
            }
            Value::String(value) => string_number(&value),
            Value::Symbol(_) => {
                return Err(
                    Error::new(ErrorKind::Type, "cannot convert a symbol to a number").into(),
                );
            }
            Value::Object(_) => unreachable!(),
        })
    }

    fn loose_equal(&mut self, mut left: Value, mut right: Value) -> RuntimeResult<bool> {
        loop {
            if std::mem::discriminant(&left) == std::mem::discriminant(&right) {
                return Ok(left == right);
            }
            if left.nullish() || right.nullish() {
                return Ok(left.nullish() && right.nullish()
                    || matches!(left, Value::Object(id) if id.is_html_dda())
                    || matches!(right, Value::Object(id) if id.is_html_dda()));
            }
            if matches!(left, Value::Boolean(_)) {
                left = Value::Number(self.as_number(left)?);
            } else if matches!(right, Value::Boolean(_)) {
                right = Value::Number(self.as_number(right)?);
            } else if matches!(left, Value::Object(_)) {
                left = self.to_primitive(left, "default")?;
            } else if matches!(right, Value::Object(_)) {
                right = self.to_primitive(right, "default")?;
            } else if matches!(left, Value::Symbol(_)) || matches!(right, Value::Symbol(_)) {
                return Ok(false);
            } else if matches!(left, Value::BigInt(_)) || matches!(right, Value::BigInt(_)) {
                return self.bigint_equal(left, right);
            } else {
                return Ok(self.as_number(left)? == self.as_number(right)?);
            }
        }
    }

    fn to_numeric_operand(&mut self, value: Value) -> RuntimeResult<Value> {
        let primitive = self.to_primitive(value, "number")?;
        if matches!(primitive, Value::BigInt(_)) {
            Ok(primitive)
        } else {
            self.as_number(primitive).map(Value::Number)
        }
    }

    fn binary(&mut self, op: &str, left: Value, right: Value) -> RuntimeResult<Value> {
        match op {
            "===" => return Ok(Value::Boolean(left == right)),
            "!==" => return Ok(Value::Boolean(left != right)),
            "==" => return Ok(Value::Boolean(self.loose_equal(left, right)?)),
            "!=" => return Ok(Value::Boolean(!self.loose_equal(left, right)?)),
            "in" => {
                let Value::Object(id) = right else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "right operand of in is not an object",
                    )
                    .into());
                };
                let key = self.to_property_key(left)?;
                let found = self.has_property(id, &key)?;
                return Ok(Value::Boolean(found));
            }
            "instanceof" => return self.instance_of(left, right).map(Value::Boolean),
            _ => {}
        }
        if let (Value::Number(a), Value::Number(b)) = (&left, &right) {
            return Ok(Self::number_binary(op, *a, *b));
        }
        let (left, right) = if op == "+" || matches!(op, "<" | "<=" | ">" | ">=") {
            let hint = if op == "+" { "default" } else { "number" };
            (
                self.to_primitive(left, hint)?,
                self.to_primitive(right, hint)?,
            )
        } else {
            (
                self.to_numeric_operand(left)?,
                self.to_numeric_operand(right)?,
            )
        };
        if op == "+" && (matches!(left, Value::String(_)) || matches!(right, Value::String(_))) {
            let left = self.as_string(left)?;
            let right = self.as_string(right)?;
            let len = left.units().len().saturating_add(right.units().len());
            if len > self.string_units {
                return Err(
                    Error::new(ErrorKind::Limit, "string exceeds the code unit limit").into(),
                );
            }
            self.charge(len / 32)?;
            let mut result = left.units().to_vec();
            result.extend_from_slice(right.units());
            return Ok(Value::String(JsString::from_units(result)));
        }
        if matches!(left, Value::BigInt(_)) || matches!(right, Value::BigInt(_)) {
            return self.bigint_binary(op, left, right);
        }
        if let (Value::String(a), Value::String(b)) = (&left, &right) {
            return Ok(Value::Boolean(match op {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                ">=" => a >= b,
                _ => unreachable!(),
            }));
        }
        Ok(Self::number_binary(
            op,
            self.as_number(left)?,
            self.as_number(right)?,
        ))
    }

    fn number_binary(op: &str, left: f64, right: f64) -> Value {
        let shift = || to_u32(right) & 31;
        Value::Number(match op {
            "<" => return Value::Boolean(left < right),
            "<=" => return Value::Boolean(left <= right),
            ">" => return Value::Boolean(left > right),
            ">=" => return Value::Boolean(left >= right),
            "+" => left + right,
            "-" => left - right,
            "*" => left * right,
            "/" => left / right,
            "%" => left % right,
            "**" if right.is_nan() || (left.abs() == 1.0 && right.is_infinite()) => f64::NAN,
            "**" => math::power(left, right),
            "|" => f64::from((to_u32(left) | to_u32(right)) as i32),
            "&" => f64::from((to_u32(left) & to_u32(right)) as i32),
            "^" => f64::from((to_u32(left) ^ to_u32(right)) as i32),
            "<<" => f64::from((to_u32(left) << shift()) as i32),
            ">>" => f64::from((to_u32(left) as i32) >> shift()),
            ">>>" => f64::from(to_u32(left) >> shift()),
            _ => unreachable!(),
        })
    }

    fn call(
        &mut self,
        function: Value,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        self.call_in_scope(function, receiver, arguments, None)
    }

    fn call_expression(
        &mut self,
        scope: ScopeId,
        operand: Operand,
        function: Value,
        arguments: Vec<Value>,
        site: parser::CallSite,
    ) -> RuntimeResult<Value> {
        self.check_callable_operand(&operand, &function)
            .map_err(|fault| fault.at_call(site.offset))?;
        let direct_eval = match &operand {
            Operand::Reference(Reference::Binding(scope, index)) => self.scopes[*scope]
                .bindings
                .get_index(*index)
                .is_some_and(|(name, _)| name == "eval"),
            _ => false,
        };
        self.call_in_scope(
            function,
            operand.receiver(),
            arguments,
            direct_eval.then_some((scope, site.strict)),
        )
        .map_err(|fault| fault.at_call(site.offset))
    }

    fn check_callable_operand(&self, operand: &Operand, function: &Value) -> RuntimeResult<()> {
        if !self.callable(function)
            && let Some(name) = operand.callable_name(self)
        {
            let name = name.chars().take(120).collect::<String>();
            return Err(Error::new(
                ErrorKind::Type,
                if self.trace_enabled {
                    let mut message = format!("property or binding {name:?} is not callable");
                    for (frame, offset) in self.stack.iter().rev().take(16) {
                        message.push_str(&format!(
                            "\n  at {} @{}",
                            frame.as_deref().unwrap_or("<anon>"),
                            offset
                        ));
                    }
                    message.push_str(&self.callable_diagnostic(operand, &name));
                    message
                } else {
                    format!("property or binding {name:?} is not callable")
                },
            )
            .into());
        }
        Ok(())
    }

    fn callable_diagnostic(&self, operand: &Operand, name: &str) -> String {
        let key: PropertyKey = name.into();
        let mut message = String::new();
        let receiver = match operand {
            Operand::Reference(
                Reference::Property(base, _)
                | Reference::Super(base, _, _)
                | Reference::Private(base, _),
            ) => base.clone(),
            _ => Value::Undefined,
        };
        let Value::Object(root) = receiver else {
            message.push_str(&format!(
                "\n  receiver {receiver:?} has no object prototype chain"
            ));
            return message;
        };
        let own: Vec<String> = self.objects[root.0]
            .properties
            .keys()
            .filter_map(|key| key.as_string().map(|name| name.to_string_lossy()))
            .take(24)
            .collect();
        message.push_str(&format!(
            "\n  receiver #{:?} kind {} chain {}",
            root,
            Self::object_kind_label(&self.objects[root.0].kind),
            {
                let mut depth = 0;
                let mut node = Some(root);
                while let Some(current) = node {
                    depth += 1;
                    node = self.objects[current.0].prototype;
                    if depth > 64 {
                        break;
                    }
                }
                depth
            }
        ));
        message.push_str(&format!("\n  receiver own keys {own:?}"));
        let mut node = Some(root);
        let mut depth = 0;
        while let Some(current) = node {
            let object = &self.objects[current.0];
            let found = object.properties.get(&key);
            let label = match found {
                None => format!("no {name} of {} keys", object.properties.len()),
                Some(value) if self.callable(value) => format!("{name} is callable"),
                Some(value) => format!("{name} holds {:?}", self.describe(value)),
            };
            message.push_str(&format!("\n  #{} #{:?} {label}", depth, current));
            node = object.prototype;
            depth += 1;
            if depth > 8 {
                message.push_str("\n  ...");
                break;
            }
        }
        message
    }

    fn object_kind_label(kind: &ObjectKind) -> &'static str {
        match kind {
            ObjectKind::Ordinary => "Ordinary",
            ObjectKind::ModuleNamespace { .. } => "ModuleNamespace",
            ObjectKind::Native(_) => "Native",
            ObjectKind::Function(_) => "Function",
            ObjectKind::BoundFunction(_) => "BoundFunction",
            ObjectKind::Array(_) => "Array",
            ObjectKind::Promise(_) => "Promise",
            ObjectKind::Iterator(_) => "Iterator",
            ObjectKind::Proxy { .. } => "Proxy",
            _ => "other",
        }
    }

    fn call_in_scope(
        &mut self,
        function: Value,
        receiver: Value,
        arguments: Vec<Value>,
        direct_eval: Option<(ScopeId, bool)>,
    ) -> RuntimeResult<Value> {
        self.schedule_mutation_observers()?;
        let (function, receiver, arguments) =
            self.unbind(function, Some(receiver), arguments, None)?;
        let receiver = receiver.expect("call always has a receiver");
        if let Value::Object(id) = function
            && self.objects[id.0].realm != self.intrinsics.id
        {
            return self.in_realm(self.objects[id.0].realm, |realm| {
                realm.call(function, receiver, arguments)
            });
        }
        self.charge(1)?;
        if self.call_depth >= self.limits.call_depth {
            return Err(Error::new(ErrorKind::Limit, "call depth limit exceeded").into());
        }
        let Value::Object(id) = function else {
            return Err(Error::new(ErrorKind::Type, "value is not callable").into());
        };
        if let Some((target, handler)) = self.proxy_parts(id) {
            return self.proxy_apply(target, handler, receiver, arguments);
        }
        if self.classes.contains_key(&id) {
            return Err(Error::new(ErrorKind::Type, "class constructor requires new").into());
        }
        let closure = match &self.objects[id.0].kind {
            ObjectKind::DomCollection(dom::Collection::All(_)) => {
                self.call_depth += 1;
                let result = self.all_item(id, arguments.into_iter().next(), false);
                self.call_depth -= 1;
                return result;
            }
            ObjectKind::Native(function) => {
                let function = *function;
                self.call_depth += 1;
                let result = if matches!(function, Native::Eval) {
                    let (caller, strict) = direct_eval.unwrap_or((self.intrinsics.scope, false));
                    self.eval_source(caller, strict, arguments)
                } else {
                    self.native(function, receiver, arguments)
                };
                let reactions = if matches!(
                    function,
                    Native::Dom(_)
                        | Native::Table(_)
                        | Native::Tokens(_)
                        | Native::CssStyle(_)
                        | Native::ScriptProperty(_, true)
                        | Native::InputSizeSet
                        | Native::InputProperty(_, true)
                        | Native::Window(windows::Method::Attribute(_, true))
                        | Native::Image(dom::image::Method::Write(_))
                ) {
                    self.run_custom_element_reactions()
                } else {
                    Ok(())
                };
                self.call_depth -= 1;
                reactions?;
                self.schedule_mutation_observers()?;
                return result;
            }
            ObjectKind::Function(closure) => closure.clone(),
            _ => return Err(Error::new(ErrorKind::Type, "value is not callable").into()),
        };
        self.call_depth += 1;
        let home = self.method_homes.get(&id).copied();
        let method = home.map(|home| classes::MethodScope {
            home,
            derived: None,
        });
        let result = self.call_closure(&closure, id, receiver, arguments, method, None);
        self.call_depth -= 1;
        if closure.function.kind == parser::FunctionKind::Generator
            && let Ok(Value::Object(generator)) = result.as_ref()
            && let Value::Object(prototype) = self.property(&Value::Object(id), &"prototype".into())
        {
            self.objects[generator.0].prototype = Some(prototype);
        }
        result
    }

    fn check_string_compilation(&self) -> RuntimeResult<()> {
        if self.script_policy.allows_eval() {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::Type,
                "string compilation blocked by Content Security Policy",
            )
            .into())
        }
    }

    fn eval_source(
        &mut self,
        caller: ScopeId,
        strict: bool,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let input = arguments.into_iter().next().unwrap_or(Value::Undefined);
        let Value::String(source) = input else {
            return Ok(input);
        };
        self.check_string_compilation()?;
        let source = source.to_string_lossy();
        if source.len() > self.limits.source_bytes {
            return Err(Error::new(ErrorKind::Limit, "eval source exceeds the byte limit").into());
        }
        self.charge(1 + source.len() / 16)?;
        let (statements, strict) = parser::parse_eval(&source, strict)?;
        let scope = self.scope(caller, None)?;
        if strict {
            self.scopes[scope].variable_scope = scope;
        }
        self.instantiate_in(scope, Some(self.scopes[scope].variable_scope), &statements)?;
        match self.execute_list(scope, &statements)? {
            Completion::Normal(value) => Ok(value.unwrap_or(Value::Undefined)),
            _ => unreachable!("non-locally completed eval statement"),
        }
    }

    fn instance_of(&mut self, value: Value, constructor: Value) -> RuntimeResult<bool> {
        let mut constructor = constructor;
        let function = loop {
            let Value::Object(function) = constructor else {
                return Err(Error::new(
                    ErrorKind::Type,
                    "right operand of instanceof is not callable",
                )
                .into());
            };
            let method = self.read_property(
                &constructor,
                &self.symbol_key(symbols::WellKnown::HasInstance),
            )?;
            if !method.nullish() {
                return self
                    .call(method, constructor, vec![value])
                    .map(|result| result.truthy());
            }
            if let ObjectKind::BoundFunction(bound) = &self.objects[function.0].kind {
                let target = bound.target.clone();
                self.charge(1)?;
                constructor = target;
                continue;
            }
            break function;
        };
        if !matches!(
            self.objects[function.0].kind,
            ObjectKind::Native(_) | ObjectKind::Function(_)
        ) {
            return Err(Error::new(
                ErrorKind::Type,
                "right operand of instanceof is not callable",
            )
            .into());
        }
        let Value::Object(object) = value else {
            return Ok(false);
        };
        let Value::Object(prototype) =
            self.read_property(&Value::Object(function), &"prototype".into())?
        else {
            return Err(
                Error::new(ErrorKind::Type, "constructor prototype is not an object").into(),
            );
        };
        self.prototype_chain_contains(object, prototype)
    }

    fn prototype_chain_contains(
        &mut self,
        mut object: ObjectId,
        prototype: ObjectId,
    ) -> RuntimeResult<bool> {
        while let Some(parent) = self.get_prototype_of(object)? {
            self.charge(1)?;
            if parent == prototype {
                return Ok(true);
            }
            object = parent;
        }
        Ok(false)
    }

    fn construct(&mut self, function: Value, arguments: Vec<Value>) -> RuntimeResult<Value> {
        self.construct_as(function, arguments, None)
    }

    fn is_constructible(&mut self, id: ObjectId) -> RuntimeResult<bool> {
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::Native(Native::FrameFunction(_))
        ) {
            return self.frame_constructor(id);
        }
        if self.classes.contains_key(&id) {
            return Ok(true);
        }
        // Proxy [[Construct]] capability comes from its target, including on a
        // revoked proxy. Inspecting it must not observe a handler getter.
        if let ObjectKind::Proxy { target, .. } = &self.objects[id.0].kind {
            let target = *target;
            return self.is_constructible(target);
        }
        enum Shape {
            Function(bool),
            Bound(Value),
            Native { constructible: bool },
            Other,
        }
        let has_prototype = self.objects[id.0]
            .properties
            .contains_key(&PropertyKey::from("prototype"));
        let shape = match &self.objects[id.0].kind {
            ObjectKind::Function(closure) => Shape::Function(closure.function.constructible),
            ObjectKind::BoundFunction(bound) => Shape::Bound(bound.target.clone()),
            ObjectKind::Native(native) => Shape::Native {
                // Proxy is constructible without an own prototype. Symbol
                // and BigInt are constructors too, although their bodies
                // throw when invoked with a non-undefined NewTarget.
                constructible: match native {
                    Native::TestHost(test_host::Method::IsHtmlDda) => false,
                    Native::Proxy(proxy::Method::Construct) => true,
                    _ => has_prototype,
                },
            },
            _ => Shape::Other,
        };
        Ok(match shape {
            Shape::Function(constructible) => constructible,
            Shape::Bound(Value::Object(target)) => self.is_constructible(target)?,
            Shape::Bound(_) => false,
            Shape::Native { constructible } => constructible,
            Shape::Other => false,
        })
    }

    fn construct_as(
        &mut self,
        function: Value,
        arguments: Vec<Value>,
        mut new_target: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let (function, _, arguments) =
            self.unbind(function, None, arguments, new_target.as_mut())?;
        let Value::Object(id) = function else {
            if self.trace_enabled {
                eprintln!("KAZE_CONSTRUCT primitive={function:?}");
            }
            return Err(Error::new(ErrorKind::Type, "value is not a constructor").into());
        };
        if self.objects[id.0].realm != self.intrinsics.id {
            return self.in_realm(self.objects[id.0].realm, |realm| {
                realm.construct_as(function, arguments, new_target)
            });
        }
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::Native(Native::FrameFunction(_))
        ) {
            return self.frame_call(id, None, arguments);
        }
        if let Some(target) = new_target
            && target != id
            && !self.is_constructible(target)?
        {
            return Err(Error::new(ErrorKind::Type, "new target is not a constructor").into());
        }
        // `Iterator` is abstract: subclasses may call `super()`, direct
        // construction throws.
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::Native(Native::Iterator(iterators::Method::Iterator))
        ) && new_target.is_none()
        {
            return Err(Error::new(ErrorKind::Type, "Iterator is not a constructor").into());
        }
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::Native(Native::Iterator(iterators::Method::Iterator))
        ) {
            let prototype = match new_target {
                Some(target) => {
                    self.prototype_with_default(target, self.intrinsics.iterator_prototype)?
                }
                None => None,
            };
            let receiver = self.object(ObjectKind::Ordinary)?;
            if let Some(prototype) = prototype {
                self.objects[receiver.0].prototype = Some(prototype);
            }
            return Ok(Value::Object(receiver));
        }
        if let Some((target, handler)) = self.proxy_parts(id) {
            if !self.is_constructible(target)? {
                return Err(
                    Error::new(ErrorKind::Type, "proxy target is not a constructor").into(),
                );
            }
            return self.proxy_construct(target, handler, arguments, new_target.or(Some(id)));
        }
        if self.classes.contains_key(&id) {
            return self.construct_class(id, new_target.unwrap_or(id), arguments);
        }
        if let Some(target) = new_target
            && matches!(
                self.objects[id.0].kind,
                ObjectKind::Native(Native::Dom(dom::DomMethod::HtmlElement))
            )
        {
            return self.construct_custom_html_element(id, target);
        }
        if let ObjectKind::Native(Native::Modern(
            method @ (modern::Method::WeakRef | modern::Method::FinalizationRegistry),
        )) = &self.objects[id.0].kind
        {
            return self.construct_weak_reference(*method, new_target.unwrap_or(id), arguments);
        }
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::Native(Native::Shared(binary::shared::Method::Constructor))
        ) {
            return self.construct_shared(new_target.unwrap_or(id), arguments);
        }
        if let ObjectKind::Native(
            native @ (Native::ArrayBuffer
            | Native::DataViewConstructor
            | Native::TypedArrayConstructor(_)),
        ) = self.objects[id.0].kind
        {
            return self.construct_binary(native, new_target, arguments);
        }
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::Native(Native::RegExp(regexp::Method::Constructor))
        ) {
            return self.construct_regexp(arguments, Some(new_target.unwrap_or(id)));
        }
        if let Some(target) = new_target
            && matches!(self.objects[id.0].kind, ObjectKind::Native(_))
        {
            let default = self
                .intrinsics
                .by_constructor
                .get(&id)
                .copied()
                .or_else(|| {
                    self.objects[id.0]
                        .properties
                        .get(&crate::js::value::PropertyKey::from("prototype"))
                        .and_then(|v| {
                            if let Value::Object(p) = v {
                                Some(*p)
                            } else {
                                None
                            }
                        })
                })
                .or(self.intrinsics.object_prototype);
            let prototype = self.prototype_with_default(target, default)?;
            if matches!(self.objects[id.0].kind, ObjectKind::Native(Native::Object)) {
                let object = self.object(ObjectKind::Ordinary)?;
                self.objects[object.0].prototype = prototype;
                return Ok(Value::Object(object));
            }
            let result = self.construct_as(Value::Object(id), arguments, None)?;
            if let Value::Object(object) = result {
                self.objects[object.0].prototype = prototype;
            }
            return Ok(result);
        }
        match &self.objects[id.0].kind {
            ObjectKind::Native(Native::FunctionConstructor) => {
                return self.dynamic_function(arguments);
            }
            ObjectKind::Native(Native::CssSheet(stylesheet::Method::Constructor)) => {
                return self
                    .construct_stylesheet(arguments.first().cloned().unwrap_or(Value::Undefined));
            }
            ObjectKind::Native(Native::Temporal(temporal::Method::Constructor(kind))) => {
                return self.construct_temporal(*kind, arguments);
            }
            ObjectKind::Native(Native::Date(date::Method::Constructor)) => {
                return self.construct_date(id, arguments);
            }
            ObjectKind::Native(Native::Point(point::Method::Constructor(mutable))) => {
                return self.construct_point(*mutable, arguments);
            }
            ObjectKind::Native(Native::WebGl(_)) => {
                return self.webgl_native(webgl::Method::Interface, Value::Object(id), arguments);
            }
            ObjectKind::Native(Native::Canvas(dom::canvas::Method::ImageDataConstructor)) => {
                return self.canvas_native(
                    dom::canvas::Method::ImageDataConstructor,
                    Value::Object(id),
                    arguments,
                );
            }
            ObjectKind::Native(Native::WebSocket(websocket::Method::Constructor)) => {
                return self.construct_websocket(Value::Object(id), arguments);
            }
            ObjectKind::Native(Native::Animation(dom::animation::Method::Interface)) => {
                return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
            }
            ObjectKind::Native(Native::Path2D(dom::path2d::Method::Constructor)) => {
                return self.construct_path2d(Value::Object(id), arguments);
            }
            ObjectKind::Native(Native::Canvas(dom::canvas::Method::OffscreenConstructor)) => {
                return self.canvas_native(
                    dom::canvas::Method::OffscreenConstructor,
                    Value::Object(id),
                    arguments,
                );
            }
            ObjectKind::Native(Native::Image(dom::image::Method::Constructor)) => {
                return self.construct_image(arguments);
            }
            ObjectKind::Native(Native::Navigator(
                navigator_ext::Method::ClipboardItemConstructor,
            )) => {
                return self.navigator_native(
                    navigator_ext::Method::ClipboardItemConstructor,
                    Value::Object(id),
                    arguments,
                );
            }
            ObjectKind::Native(Native::Worker(
                method @ (worker::Method::Blob | worker::Method::File | worker::Method::Worker),
            )) => {
                return self.construct_worker_api(id, *method, arguments);
            }
            ObjectKind::Native(Native::Audio(audio::Method::Context)) => {
                return self.construct_audio(arguments);
            }
            ObjectKind::Native(Native::Url(url_api::Method::Constructor(interface))) => {
                return self.construct_url(*interface, arguments);
            }
            ObjectKind::Native(Native::ResizeObserver(
                dom::resize_observer::Method::Constructor(prototype),
            )) => {
                return self.construct_resize_observer(*prototype, arguments);
            }
            ObjectKind::Native(Native::IntersectionObserver(
                dom::intersection_observer::Method::Constructor(prototype),
            )) => {
                return self.construct_intersection_observer(*prototype, arguments);
            }
            ObjectKind::Native(Native::MutationObserver(
                dom::mutation_observer::Method::Constructor(prototype),
            )) => {
                return self.construct_mutation_observer(*prototype, arguments);
            }
            ObjectKind::Native(Native::Instruction(
                dom::DomMethod::CreateProcessingInstruction,
            )) => {
                return self.create_instruction(crate::html::Document::ROOT, arguments);
            }
            ObjectKind::Native(Native::Dom(dom::DomMethod::OptionConstructor)) => {
                return self.construct_option(arguments);
            }
            ObjectKind::Native(Native::Dom(
                method @ (dom::DomMethod::Text | dom::DomMethod::Comment),
            )) => {
                return self.construct_character_data(*method, id, arguments);
            }
            ObjectKind::Native(Native::Message(messaging::Method::Channel)) => {
                return self.messaging_native(
                    messaging::Method::Channel,
                    Value::Undefined,
                    arguments,
                );
            }
            ObjectKind::Native(Native::Fetch(fetch::Method::HeadersConstructor)) => {
                return self.construct_headers(arguments);
            }
            ObjectKind::Native(Native::Fetch(fetch::Method::ResponseConstructor)) => {
                return self.construct_response(arguments);
            }
            ObjectKind::Native(Native::Fetch(fetch::Method::RequestConstructor)) => {
                return self.construct_request(arguments);
            }
            ObjectKind::Native(Native::IntlLocale(intl::Method::Constructor)) => {
                return self.construct_locale(arguments);
            }
            ObjectKind::Native(Native::IntlCollator(intl::collator::Method::Constructor(
                prototype,
            ))) => {
                return self.construct_collator(*prototype, arguments);
            }
            ObjectKind::Native(Native::IntlSegmenter(intl::segmenter::Method::Constructor)) => {
                return self.construct_segmenter(Value::Object(id), arguments);
            }
            ObjectKind::Native(Native::IntlFormat(method)) => {
                let method = *method;
                let value = self.construct_intl_format(method, arguments)?;
                if matches!(
                    method,
                    intl::FormatMethod::RelativeConstructor | intl::FormatMethod::ListConstructor
                ) && let Value::Object(object) = value
                    && let Value::Object(proto) =
                        self.read_property(&Value::Object(id), &"prototype".into())?
                {
                    self.objects[object.0].prototype = Some(proto);
                }
                return Ok(value);
            }
            ObjectKind::Native(Native::Abort(
                method @ (abort::Method::Controller | abort::Method::DomException),
            )) => {
                return self.construct_abort(*method, arguments);
            }
            ObjectKind::Native(Native::Dom(
                method @ (dom::DomMethod::Document | dom::DomMethod::DocumentFragment),
            )) => {
                return self.construct_dom(*method);
            }
            ObjectKind::Native(Native::DomParser(dom::parser::Method::Constructor(prototype))) => {
                return self.construct_dom_parser(*prototype);
            }
            ObjectKind::Native(Native::Proxy(proxy::Method::Construct)) => {
                return self.construct_proxy(arguments);
            }
            ObjectKind::Native(Native::Event(events::Method::Constructor(kind))) => {
                return self.construct_event(*kind, arguments);
            }
            ObjectKind::Native(Native::TextEncoding(
                method @ (text_encoding::Method::Encoder | text_encoding::Method::Decoder),
            )) => return self.construct_text_encoding(id, *method, arguments),
            ObjectKind::Native(Native::Stream(streams::Method::Constructor)) => {
                let mut arguments = arguments.into_iter();
                return self.construct_stream(
                    arguments.next().unwrap_or(Value::Undefined),
                    arguments.next().unwrap_or(Value::Undefined),
                );
            }
            ObjectKind::Native(Native::Stream(streams::Method::ReaderConstructor)) => {
                return self.stream_native(
                    streams::Method::GetReader,
                    arguments.first().cloned().unwrap_or(Value::Undefined),
                    Value::Undefined,
                );
            }
            ObjectKind::Native(
                native @ (Native::WebAssemblyModule
                | Native::WebAssemblyInstance
                | Native::WebAssemblyMemory
                | Native::WebAssemblyTable
                | Native::WebAssemblyGlobal),
            ) => {
                return self.construct_wasm(id, *native, arguments);
            }
            ObjectKind::Native(Native::Capture(method)) => {
                return self.capture_native(*method, Value::Object(id), arguments);
            }
            ObjectKind::Native(Native::Misc(
                method @ (misc::Method::PerformanceObserver
                | misc::Method::Notification
                | misc::Method::BroadcastChannel),
            )) => return self.misc_native(*method, Value::Object(id), arguments),
            ObjectKind::Native(Native::Form(form::Method::FormData)) => {
                return self.construct_form_data(id, arguments);
            }
            ObjectKind::Native(Native::Form(form::Method::FileReader)) => {
                return self.construct_file_reader(id, false);
            }
            ObjectKind::Native(Native::Form(form::Method::FileReaderSync)) => {
                return self.construct_file_reader(id, true);
            }
            ObjectKind::Native(Native::Collection(kind, collections::Method::Constructor)) => {
                return self.construct_collection(
                    id,
                    *kind,
                    arguments.into_iter().next().unwrap_or(Value::Undefined),
                );
            }
            ObjectKind::Native(Native::Promise(promises::Method::Constructor)) => {
                return self
                    .construct_promise(id, arguments.first().cloned().unwrap_or(Value::Undefined));
            }
            ObjectKind::Native(Native::Disposable(
                kind,
                disposal::Method::Constructor(prototype),
            )) => {
                return self
                    .new_disposable_stack(*kind, *prototype)
                    .map(Value::Object);
            }
            ObjectKind::Native(
                native @ (Native::Object | Native::Array | Native::Noop | Native::Error(_)),
            ) => {
                if matches!(native, Native::Noop) {
                    let receiver = self.object(ObjectKind::Ordinary)?;
                    if let Value::Object(prototype) = self.read_property(
                        &Value::Object(new_target.unwrap_or(id)),
                        &"prototype".into(),
                    )? {
                        self.objects[receiver.0].prototype = Some(prototype);
                    }
                    return Ok(Value::Object(receiver));
                }
                return self.native(*native, Value::Undefined, arguments);
            }
            ObjectKind::Native(
                native @ (Native::ToNumber | Native::ToString | Native::ToBoolean),
            ) => {
                let value = if matches!(native, Native::ToString) && !arguments.is_empty() {
                    Value::String(self.as_string(arguments.into_iter().next().unwrap())?)
                } else {
                    self.native(*native, Value::Undefined, arguments)?
                };
                let prototype =
                    self.intrinsics.primitive_prototypes[primitive_kind(&value).unwrap()];
                let object = self.object(ObjectKind::Boxed(value))?;
                self.objects[object.0].prototype = prototype;
                return Ok(Value::Object(object));
            }
            ObjectKind::Function(closure) if closure.function.constructible => {}
            other => {
                if self.trace_enabled {
                    let name = self.objects[id.0]
                        .properties
                        .get(&PropertyKey::from("name"))
                        .cloned()
                        .unwrap_or(Value::Undefined);
                    eprintln!("KAZE_CONSTRUCT kind={other:?} name={name:?}");
                }
                return Err(Error::new(ErrorKind::Type, "value is not a constructor").into());
            }
        }
        let receiver = self.object(ObjectKind::Ordinary)?;
        if let Value::Object(prototype) = self.read_property(
            &Value::Object(new_target.unwrap_or(id)),
            &"prototype".into(),
        )? {
            self.objects[receiver.0].prototype = Some(prototype);
        }
        let ObjectKind::Function(closure) = &self.objects[id.0].kind else {
            unreachable!()
        };
        let closure = closure.clone();
        if self.call_depth >= self.limits.call_depth {
            return Err(Error::new(ErrorKind::Limit, "call depth limit exceeded").into());
        }
        self.call_depth += 1;
        let result = self.call_closure(
            &closure,
            id,
            Value::Object(receiver),
            arguments,
            None,
            Some(new_target.unwrap_or(id)),
        );
        self.call_depth -= 1;
        let value = result?;
        Ok(if matches!(value, Value::Object(_)) {
            value
        } else {
            Value::Object(receiver)
        })
    }

    fn call_closure(
        &mut self,
        closure: &Closure,
        callee: ObjectId,
        receiver: Value,
        arguments: Vec<Value>,
        method: Option<classes::MethodScope>,
        new_target: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let checkpoint = self.call_scopes.len();
        self.frames.push(callee);
        if self.trace_enabled || self.profile.is_some() {
            self.stack
                .push((closure.function.name.clone(), closure.function.offset));
        }
        self.scope_frame_depth += 1;
        let result = if closure.function.kind == parser::FunctionKind::Async {
            let promise = self.host_promise();
            promise.and_then(|promise| {
                let result = self.execute_closure(
                    closure,
                    callee,
                    receiver,
                    arguments,
                    method,
                    new_target,
                    Some(promise),
                );
                if let Err(fault) = result {
                    self.settle_host_promise(promise, Err(fault))?;
                }
                Ok(Value::Object(promise))
            })
        } else {
            self.execute_closure(
                closure, callee, receiver, arguments, method, new_target, None,
            )
        };
        self.scope_frame_depth -= 1;
        self.release_call_scopes(checkpoint);
        if self.trace_enabled || self.profile.is_some() {
            self.stack.pop();
        }
        self.frames.pop();
        result
    }

    fn execute_closure(
        &mut self,
        closure: &Closure,
        callee: ObjectId,
        receiver: Value,
        arguments: Vec<Value>,
        method: Option<classes::MethodScope>,
        new_target: Option<ObjectId>,
        promise: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let function = &closure.function;
        let plan = self.function_plans.prepare(function);
        let this = if function.arrow {
            None
        } else if function.strict
            || matches!(receiver, Value::Object(_))
            || method.is_some_and(|context| context.derived.is_some())
        {
            Some(receiver)
        } else if receiver.nullish() {
            Some(Value::Object(self.intrinsics.global))
        } else {
            Some(Value::Object(self.to_object(receiver)?))
        };
        let (program, grown) = if method.is_some_and(|context| context.derived.is_some()) {
            (None, false)
        } else {
            plan.program(function)
        };
        if grown {
            self.function_plans.retain(function, plan.clone());
        }
        if let Some(program) = program {
            let call = bytecode::Invocation {
                callee,
                receiver: this,
                method,
                new_target,
            };
            return self.execute_program(program, closure.scope, arguments, call);
        }
        let mut scope = self.scope(closure.scope, this)?;
        self.scopes[scope].variable_scope = scope;
        self.scopes[scope].method = method;
        if !function.arrow {
            self.scopes[scope].new_target =
                Some(new_target.map_or(Value::Undefined, Value::Object));
        }
        let parameter_scope = scope;
        if plan.defaults {
            for name in &plan.parameter_names {
                self.bind(scope, name, BindingKind::Var, None)?;
            }
        }
        if plan.defaults && plan.arguments_object {
            let array = self.array_values(arguments.iter().cloned())?;
            self.install_arguments_callee(&array, callee)?;
            self.bind(scope, "arguments", BindingKind::Var, Some(array))?;
        }
        for (index, parameter) in function.parameters.iter().enumerate() {
            let value = arguments.get(index).cloned().unwrap_or(Value::Undefined);
            self.bind_parameter(scope, parameter, value)?;
        }
        if let Some(pattern) = &function.rest {
            let rest =
                self.array_values(arguments.iter().skip(function.parameters.len()).cloned())?;
            self.bind_pattern(scope, scope, BindingKind::Var, pattern, rest)?;
        }
        if !plan.defaults && plan.arguments_object {
            let array = self.array_values(arguments.into_iter())?;
            self.install_arguments_callee(&array, callee)?;
            self.bind(scope, "arguments", BindingKind::Var, Some(array))?;
        }
        if plan.defaults {
            let parameters = scope;
            scope = self.scope(parameters, None)?;
            self.scopes[scope].variable_scope = scope;
            for name in &plan.variables {
                if let Some(value) = self.scopes[parameters]
                    .bindings
                    .get(name)
                    .and_then(|binding| binding.value.clone())
                    && !self.scopes[scope].bindings.contains_key(name)
                {
                    self.bind(scope, name, BindingKind::Var, Some(value))?;
                }
            }
        }
        self.instantiate_function(scope, function, &plan)?;
        if function.kind != parser::FunctionKind::Ordinary {
            return self.start_resumable(scope, function, promise);
        }
        let value = match self.execute_list(scope, &function.body)? {
            Completion::Normal(_) => Value::Undefined,
            Completion::Return(value) => value,
            _ => unreachable!(),
        };
        if method.is_some_and(|method| method.derived.is_some()) {
            return match value {
                Value::Object(_) => Ok(value),
                Value::Undefined => self.this(parameter_scope),
                _ => Err(
                    Error::new(ErrorKind::Type, "derived constructor returned a primitive").into(),
                ),
            };
        }
        Ok(value)
    }

    fn bind_parameter(
        &mut self,
        scope: ScopeId,
        parameter: &Parameter,
        value: Value,
    ) -> RuntimeResult<()> {
        self.bind_pattern_parameter(scope, scope, BindingKind::Var, parameter, value)
    }

    fn bind_pattern_parameter(
        &mut self,
        scope: ScopeId,
        target: ScopeId,
        kind: BindingKind,
        parameter: &Parameter,
        mut value: Value,
    ) -> RuntimeResult<()> {
        if value == Value::Undefined
            && let Some(default) = &parameter.default
        {
            value = self.binding_initializer(scope, &parameter.pattern, default)?;
        }
        self.bind_pattern(scope, target, kind, &parameter.pattern, value)
    }

    fn bind_pattern(
        &mut self,
        scope: ScopeId,
        target: ScopeId,
        kind: BindingKind,
        pattern: &ParameterPattern,
        value: Value,
    ) -> RuntimeResult<()> {
        match pattern {
            ParameterPattern::Name(name) => self.initialize_name(target, kind, name, value),
            ParameterPattern::Array(elements, rest) => {
                let mut iter = self.iterate(value)?;
                let mut done = false;
                let result = (|| {
                    for element in elements {
                        let value = if done { None } else { iter.next(self)? };
                        done |= value.is_none();
                        if let Some(element) = element {
                            self.bind_pattern_parameter(
                                scope,
                                target,
                                kind,
                                element,
                                value.unwrap_or(Value::Undefined),
                            )?;
                        }
                    }
                    if let Some(rest) = rest {
                        let mut values = Vec::new();
                        while !done {
                            if let Some(value) = iter.next(self)? {
                                values.push(value);
                            } else {
                                done = true;
                            }
                        }
                        let value = self.array_values(values.into_iter())?;
                        self.bind_pattern(scope, target, kind, rest, value)?;
                    }
                    Ok(())
                })();
                if !done {
                    let closed = iter.close(self);
                    if result.is_ok() {
                        closed?;
                    }
                }
                result
            }
            ParameterPattern::Object(properties, rest) => {
                if value.nullish() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "cannot destructure null or undefined",
                    )
                    .into());
                }
                let mut excluded = HashSet::default();
                for (key, property) in properties {
                    let key = self.eval(scope, key)?;
                    let key = self.to_property_key(key)?;
                    let property_value =
                        self.get(&Reference::Property(value.clone(), key.clone()))?;
                    self.bind_pattern_parameter(scope, target, kind, property, property_value)?;
                    if rest.is_some() {
                        excluded.insert(key);
                    }
                }
                if let Some(name) = rest {
                    let result = self.object(ObjectKind::Ordinary)?;
                    self.copy_data_properties(result, value, &excluded)?;
                    self.initialize_name(target, kind, name, Value::Object(result))?;
                }
                Ok(())
            }
        }
    }

    fn assign_pattern(&mut self, scope: ScopeId, target: &Expr, value: Value) -> RuntimeResult<()> {
        match target {
            Expr::Assignment("=", _, target, default) => {
                let value = if value == Value::Undefined {
                    self.assignment_initializer(scope, target, default)?
                } else {
                    value
                };
                self.assign_pattern(scope, target, value)
            }
            Expr::Array(entries) => {
                let mut iter = self.iterate(value)?;
                let mut done = false;
                let result = (|| {
                    for entry in entries {
                        if let Some(Expr::Spread(target)) = entry {
                            let mut values = Vec::new();
                            while !done {
                                if let Some(value) = iter.next(self)? {
                                    values.push(value);
                                } else {
                                    done = true;
                                }
                            }
                            let value = self.array_values(values.into_iter())?;
                            self.assign_pattern(scope, target, value)?;
                        } else {
                            let value = if done { None } else { iter.next(self)? };
                            done |= value.is_none();
                            if let Some(target) = entry {
                                self.assign_pattern(
                                    scope,
                                    target,
                                    value.unwrap_or(Value::Undefined),
                                )?;
                            }
                        }
                    }
                    Ok(())
                })();
                if !done {
                    let closed = iter.close(self);
                    if result.is_ok() {
                        closed?;
                    }
                }
                result
            }
            Expr::Object(properties) => {
                if value.nullish() {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "cannot destructure null or undefined",
                    )
                    .into());
                }
                let mut excluded = HashSet::default();
                for (key, property) in properties {
                    match property {
                        Property::Data(target) => {
                            let key = self.eval(scope, key)?;
                            let key = self.to_property_key(key)?;
                            let item =
                                self.get(&Reference::Property(value.clone(), key.clone()))?;
                            self.assign_pattern(scope, target, item)?;
                            excluded.insert(key);
                        }
                        Property::Spread => {
                            let result = self.object(ObjectKind::Ordinary)?;
                            self.copy_data_properties(result, value.clone(), &excluded)?;
                            self.assign_pattern(scope, key, Value::Object(result))?;
                        }
                        _ => unreachable!(),
                    }
                }
                Ok(())
            }
            _ => {
                let reference = self.reference(scope, target)?;
                self.set(reference, value)
            }
        }
    }

    fn copy_data_properties(
        &mut self,
        target: ObjectId,
        value: Value,
        excluded: &HashSet<PropertyKey>,
    ) -> RuntimeResult<()> {
        if value.nullish() {
            return Ok(());
        }
        let source = self.to_object(value)?;
        for key in self.own_keys(source, false)? {
            self.charge(1)?;
            if !excluded.contains(&key)
                && self.own_property_enumerability(source, &key)? == Some(true)
            {
                let value = self.get(&Reference::Property(Value::Object(source), key.clone()))?;
                self.create_data_property(target, key, value)?;
            }
        }
        Ok(())
    }

    fn initialize_name(
        &mut self,
        scope: ScopeId,
        kind: BindingKind,
        name: &str,
        value: Value,
    ) -> RuntimeResult<()> {
        if let Some(binding) = self.scopes[scope].bindings.get_mut(name) {
            binding.value = Some(value);
            Ok(())
        } else {
            self.bind(scope, name, kind, Some(value))
        }
    }

    fn arguments(&mut self, scope: ScopeId, arguments: &[Expr]) -> RuntimeResult<Vec<Value>> {
        let mut result = Vec::with_capacity(arguments.len());
        for argument in arguments {
            if let Expr::Spread(value) = argument {
                let value = self.eval(scope, value)?;
                let mut items = self.iterate(value)?;
                while let Some(value) = items.next(self)? {
                    result.push(value);
                }
            } else {
                result.push(self.eval(scope, argument)?);
            }
        }
        Ok(result)
    }

    fn array_values(&mut self, values: impl Iterator<Item = Value>) -> RuntimeResult<Value> {
        let array = self.object(ObjectKind::Array(0))?;
        self.populate_array(array, values)?;
        Ok(Value::Object(array))
    }

    fn populate_array(
        &mut self,
        array: ObjectId,
        values: impl Iterator<Item = Value>,
    ) -> RuntimeResult<()> {
        let capacity = values
            .size_hint()
            .0
            .min(self.limits.allocations.saturating_sub(self.allocations));
        self.objects[array.0].properties.reserve(capacity);
        // Nothing observes the fresh array until this operation finishes. Its
        // own numeric data keys are unique and never invoke a prototype setter.
        for (index, value) in values.enumerate() {
            self.allocate()?;
            let object = &mut self.objects[array.0];
            object.charges += 1;
            if let own_properties::OwnProperties::Dense(items) = &mut object.properties {
                items.push(value);
            } else {
                object.properties.insert(PropertyKey::index(index), value);
            }
        }
        let object = &mut self.objects[array.0];
        object.kind = ObjectKind::Array(object.properties.len() as u32);
        Ok(())
    }

    fn native(
        &mut self,
        function: Native,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let first = || arguments.first().cloned().unwrap_or(Value::Undefined);
        match function {
            Native::Timer(method) => self.timer_native(method, receiver, arguments),
            Native::Worker(method) => self.worker_native(method, receiver, arguments),
            Native::Window(method) => self.window_native(method, receiver, arguments),
            Native::Table(method) => self.table_native(method, receiver, arguments),
            Native::Audio(method) => self.audio_native(method, receiver, arguments),
            Native::DialogCloseEvent(target) => {
                self.fire_event(target, "close", false, None, &[], true);
                Ok(Value::Undefined)
            }
            Native::Storage(method) => self.storage_native(method, receiver, arguments),
            Native::Json(method) => self.json_native(method, arguments),
            Native::Fetch(method) => self.fetch_native(method, receiver, arguments),
            Native::Abort(method) => self.abort_native(method, receiver, arguments),
            Native::Event(method) => self.event_native(method, receiver, arguments),
            Native::Dom(method) => self.dom_call(method, receiver, arguments),
            Native::NamedNodeMap(method) => self.attribute_map_call(method, receiver, arguments),
            Native::Instruction(method) => self.instruction_call(method, receiver, arguments),
            Native::CustomElements(method) => {
                self.custom_elements_native(method, receiver, arguments)
            }
            Native::Canvas(method) => self.canvas_native(method, receiver, arguments),
            Native::WebGl(method) => self.webgl_native(method, receiver, arguments),
            #[cfg(any(target_os = "linux", windows))]
            Native::Gpu(method) => self.webgpu_native(method, receiver, arguments),
            Native::Navigator(method) => self.navigator_native(method, receiver, arguments),
            Native::Form(method) => self.form_native(method, receiver, arguments),
            Native::Misc(method) => self.misc_native(method, receiver, arguments),
            Native::Capture(method) => self.capture_native(method, receiver, arguments),
            Native::MiscDeliver(index) => {
                let pending = self.pending_broadcasts.get(index).cloned();
                if let Some((channel, data)) = pending {
                    self.fire_event(channel, "message", false, None, &[("data", data)], true);
                }
                Ok(Value::Undefined)
            }
            Native::IdleTimeRemaining => Ok(Value::Number(50.0)),
            Native::ResizeObserver(method) => {
                self.resize_observer_native(method, receiver, arguments)
            }
            Native::IntersectionObserver(method) => {
                self.intersection_observer_native(method, receiver, arguments)
            }
            Native::MutationObserver(method) => {
                self.mutation_observer_native(method, receiver, arguments)
            }
            Native::Tokens(method) => self.token_native(method, receiver, arguments),
            Native::CssSupports => self.css_supports(arguments),
            Native::Media(method) => self.media_native(method, receiver, arguments),
            Native::CssStyle(method) => self.css_style_native(method, receiver, arguments),
            Native::CssSheet(method) => self.css_sheet_native(method, receiver, arguments),
            Native::Location(method) => self.location_native(method, receiver, arguments),
            Native::Promise(method) => self.promise_native(method, receiver, arguments),
            Native::Disposable(kind, method) => {
                self.disposable_native(kind, method, receiver, arguments)
            }
            Native::Resumable(method) => self.resumable_native(method, receiver, first()),
            Native::ObjectProperty(method) => self.object_native(method, receiver, arguments),
            Native::RegExp(method) => self.regexp_native(method, receiver, arguments),
            Native::TextEncoding(method) => self.text_encoding(method, receiver, arguments),
            Native::Stream(method) => self.stream_native(method, receiver, first()),
            Native::Crypto(method) => self.crypto_native(method, arguments),
            Native::ExtensionRuntime(method) => self.extension_runtime(method, arguments),
            Native::ExtensionEvent(kind, operation) => {
                self.extension_event_native(kind, operation, arguments)
            }
            Native::ExtensionApi(method) => self.extension_api(method, receiver, arguments),
            Native::ExtensionStorage(operation) => self.extension_storage(operation, arguments),
            Native::WasmReflect(method) => self.wasm_reflect(method, arguments),
            Native::WebAssemblyValidate => self.wasm_validate(first()),
            native @ (Native::WasmMemoryBuffer
            | Native::WasmMemoryGrow
            | Native::WasmTableLength
            | Native::WasmTableGet
            | Native::WasmTableSet
            | Native::WasmTableGrow
            | Native::WasmGlobalValue(_)
            | Native::WasmGlobalValueOf) => self.wasm_api_native(native, receiver, arguments),
            Native::Eval => unreachable!("eval is dispatched with its scope"),
            Native::Symbol(method) => self.symbol_native(method, receiver, first()),
            Native::Iterator(method) => self.iterator_native(method, receiver, arguments),
            Native::PerformanceNow => self.performance_now(receiver),
            Native::Performance(method) => self.performance_native(method, receiver, arguments),
            Native::ModuleBinding(index) => self.module_getter(index),
            Native::ModuleComplete(id, rejected) => self.module_completed(id, rejected, first()),
            Native::AbstractModuleSource => Err(Error::new(
                ErrorKind::Type,
                "AbstractModuleSource cannot be constructed",
            )
            .into()),
            Native::ModuleMetaResolve(scope) => self.module_meta_resolve(scope, first()),
            Native::ModuleSourceTag => Ok(
                if matches!(receiver, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::WasmModule(_)))
                {
                    Value::String("WebAssembly.Module".into())
                } else {
                    Value::Undefined
                },
            ),
            Native::History(method) => self.history_native(method, receiver, arguments),
            Native::IntlLocale(method) => self.locale_native(method, receiver),
            Native::IntlFormat(method) => self.intl_format_native(method, receiver, arguments),
            Native::IntlCollator(method) => self.collator_native(method, receiver, arguments),
            Native::IntlSegmenter(method) => self.segmenter_native(method, receiver, arguments),
            Native::Path2D(method) => self.path2d_native(method, receiver, arguments),
            Native::Animation(method) => self.animation_native(method, receiver, arguments),
            #[cfg(any(target_os = "linux", windows))]
            Native::RtcCaptureKind => Ok(self
                .rtc_capture_ref(&first())
                .map_or(Value::Null, |(_, k)| Value::String(k.name().into()))),
            Native::WebSocket(method) => self.websocket_native(method, receiver, arguments),
            Native::Uri(method) => self.uri_native(method, first()),
            Native::BigInt(method) => self.bigint_native(method, receiver, arguments),
            Native::Temporal(method) => self.temporal_native(method, receiver, arguments),
            Native::Message(method) => self.messaging_native(method, receiver, arguments),
            Native::Image(method) => self.image_native(method, receiver, first()),
            Native::InputSizeGet => self.input_size_get(receiver),
            Native::NodeFirstChild => self.node_first_child(receiver),
            Native::Hyperlink(name, write) => {
                self.hyperlink_property(receiver, name, write.then(first))
            }
            Native::Reflected(field, write) => {
                self.reflected_property(receiver, field, write.then(first))
            }
            Native::Platform(interface, name, write) => {
                self.platform_call(interface, name, write, receiver, arguments)
            }
            Native::TreeProperty(name, write) => {
                self.tree_property(receiver, name, write.then(first))
            }
            Native::DocumentReferrer => self.document_referrer(receiver),
            Native::DocumentImages => self.document_images(receiver),
            Native::DocumentAll => self.document_all(receiver),
            Native::ScriptProperty(field, write) => self.script_property(
                receiver,
                field,
                write.then(|| arguments.into_iter().next().unwrap_or(Value::Undefined)),
            ),
            Native::InputSizeSet => self.input_size_set(receiver, first()),
            Native::InputProperty(field, write) => {
                self.input_property(receiver, field, write.then(first))
            }
            Native::Date(method) => self.date_native(method, receiver, arguments),
            Native::Point(method) => self.point_native(method, receiver, first()),
            Native::WebAssemblyMemory | Native::WebAssemblyTable | Native::WebAssemblyGlobal => {
                Err(Error::new(ErrorKind::Type, "WebAssembly interface requires new").into())
            }
            Native::WebAssemblyCompile | Native::WebAssemblyInstantiate => {
                self.wasm_promise(function, first())
            }
            Native::WebAssemblyStreaming(instantiate) => self.wasm_stream(first(), instantiate),
            Native::WasmStreamResponse(instantiate) => {
                self.wasm_stream_response(first(), instantiate)
            }
            Native::WasmFunction(function) => self.call_wasm(function, arguments),
            Native::WebstoreInstall => {
                let requested = match arguments.first().cloned() {
                    Some(Value::Null | Value::Undefined) | None => None,
                    Some(value) => Some(self.as_string(value)?.to_string_lossy()),
                };
                let success = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let failure = arguments.get(2).cloned().unwrap_or(Value::Undefined);
                let document = self.dom.as_ref().map(|dom| dom.location.clone());
                let listing = requested
                    .and_then(|text| url::Url::parse(&text).ok())
                    .or(document)
                    .and_then(|url| crate::browser::store::Listing::parse(&url));
                let message = if let Some(dom) = self.dom.as_mut()
                    && let Some(listing) = listing
                {
                    if dom.extension_install_callbacks.is_none() {
                        dom.extension_install = Some(listing.canonical_address());
                        dom.extension_install_callbacks = Some([success, failure]);
                        return Ok(Value::Undefined);
                    }
                    crate::ui!(
                        "別の拡張機能のインストールを確認中です。",
                        "Another extension installation is awaiting confirmation."
                    )
                } else {
                    crate::ui!(
                        "Hayate はこのサイトの拡張機能をインストールできません。",
                        "Hayate cannot install extensions from this site."
                    )
                };
                if self.callable(&failure) {
                    self.call(
                        failure,
                        Value::Undefined,
                        vec![Value::String(message.into())],
                    )?;
                }
                Ok(Value::Undefined)
            }
            Native::Log(level) => {
                let mut arguments = arguments.into_iter();
                if level == "assert" && arguments.next().is_some_and(|v| v.truthy()) {
                    return Ok(Value::Undefined);
                }
                let mut line = arguments
                    .map(|value| self.as_string(value).map(|text| text.to_string_lossy()))
                    .collect::<RuntimeResult<Vec<_>>>()?
                    .join(" ");
                if level == "assert" {
                    line.insert_str(
                        0,
                        if line.is_empty() {
                            "Assertion failed"
                        } else {
                            "Assertion failed: "
                        },
                    );
                }
                if level == "trace" {
                    // The diagnostic stack is only tracked while profiling or
                    // tracing. Active JS frames are available in every realm.
                    for id in self.frames.iter().rev().take(32) {
                        let ObjectKind::Function(closure) = &self.objects[id.0].kind else {
                            continue;
                        };
                        line.push_str(&format!(
                            "\n    at {} @{}",
                            closure.function.name.as_deref().unwrap_or("<anonymous>"),
                            closure.function.offset
                        ));
                    }
                }
                self.charge(1 + line.len() / 16)?;
                crate::console_log::event(level, &line);
                self.output.push(line);
                Ok(Value::Undefined)
            }
            Native::Noop => Ok(Value::Undefined),
            Native::Base64Encode | Native::Base64Decode => {
                let text = self.as_string(first())?;
                if matches!(function, Native::Base64Encode)
                    && text.units().iter().any(|unit| *unit > 0xff)
                {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "btoa input contains non-Latin-1 data",
                    )
                    .into());
                }
                if matches!(function, Native::Base64Encode) {
                    let bytes = text
                        .units()
                        .iter()
                        .map(|unit| *unit as u8)
                        .collect::<Vec<_>>();
                    Ok(Value::String(
                        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
                            .as_str()
                            .into(),
                    ))
                } else {
                    let bytes = base64::Engine::decode(
                        &base64::engine::general_purpose::STANDARD,
                        text.to_string_lossy(),
                    )
                    .map_err(|_| Error::new(ErrorKind::Type, "atob input is not valid base64"))?;
                    Ok(Value::String(JsString::from_units(
                        bytes.into_iter().map(u16::from).collect(),
                    )))
                }
            }
            Native::TypedArray(method) => self.typed_array_native(method, receiver, arguments),
            Native::DataView(method) => self.data_view_native(method, receiver, arguments),
            Native::Shared(method) => self.shared_native(method, receiver, arguments),
            Native::Atomic(method) => self.atomic_native(method, arguments),
            Native::TestHost(method) => self.test_native(method, arguments),
            Native::FrameFunction(id) => self.frame_call(id, Some(receiver), arguments),
            Native::TransferArrayBuffer(fixed) => {
                self.transfer_array_buffer(receiver, first(), fixed)
            }
            Native::IsBufferView => Ok(Value::Boolean(matches!(
                arguments.first(),
                Some(Value::Object(id)) if matches!(self.objects[id.0].kind, ObjectKind::DataView(_) | ObjectKind::TypedArray(_))
            ))),
            Native::ToNumber => Ok(Value::Number(if arguments.is_empty() {
                0.0
            } else {
                let value = first();
                match value {
                    Value::BigInt(big) => big.to_f64(),
                    _ => self.as_number(value)?,
                }
            })),
            Native::StringRaw => self.string_raw(arguments),
            Native::ToString => Ok(Value::String(if arguments.is_empty() {
                "".into()
            } else if let Value::Symbol(symbol) = first() {
                symbol.descriptive_string()
            } else {
                self.as_string(first())?
            })),
            Native::ToBoolean => Ok(Value::Boolean(first().truthy())),
            Native::IsNaN => Ok(Value::Boolean(self.as_number(first())?.is_nan())),
            Native::IsFinite => Ok(Value::Boolean(self.as_number(first())?.is_finite())),
            Native::SameValue => {
                let left = first();
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                Ok(Value::Boolean(match (&left, &right) {
                    (Value::Number(a), Value::Number(b)) => {
                        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
                    }
                    _ => left == right,
                }))
            }
            Native::Object => {
                let value = first();
                if value.nullish() {
                    self.object(ObjectKind::Ordinary).map(Value::Object)
                } else {
                    self.to_object(value).map(Value::Object)
                }
            }
            Native::Array => {
                if let [Value::Number(value)] = arguments.as_slice() {
                    let length = to_u32(*value);
                    if f64::from(length) != *value {
                        return Err(Error::new(ErrorKind::Range, "invalid array length").into());
                    }
                    return Ok(Value::Object(self.object(ObjectKind::Array(length))?));
                }
                let array = self.object(ObjectKind::Array(arguments.len() as u32))?;
                for (index, value) in arguments.into_iter().enumerate() {
                    self.set_property(array, index.to_string().as_str().into(), value)?;
                }
                Ok(Value::Object(array))
            }
            Native::ObjectToLocaleString => {
                let method = self.read_property(&receiver, &"toString".into())?;
                self.call(method, receiver, Vec::new())
            }
            Native::ObjectToString => {
                if !receiver.nullish()
                    && let Value::String(tag) = self.read_property(
                        &receiver,
                        &self.symbol_key(symbols::WellKnown::ToStringTag),
                    )?
                {
                    let mut units = "[object ".encode_utf16().collect::<Vec<_>>();
                    units.extend_from_slice(tag.units());
                    units.push(u16::from(b']'));
                    return Ok(Value::String(JsString::from_units(units)));
                }
                Ok(Value::String(
                    match receiver {
                        Value::Undefined => "[object Undefined]",
                        Value::Null => "[object Null]",
                        Value::String(_) => "[object String]",
                        Value::Number(_) => "[object Number]",
                        Value::BigInt(_) => "[object BigInt]",
                        Value::Boolean(_) => "[object Boolean]",
                        Value::Symbol(_) => "[object Symbol]",
                        Value::Object(id) => match &self.objects[id.0].kind {
                            ObjectKind::Array(_) => "[object Array]",
                            ObjectKind::Function(closure) => match closure.function.kind {
                                parser::FunctionKind::Async => "[object AsyncFunction]",
                                parser::FunctionKind::Generator => "[object Generator]",
                                parser::FunctionKind::AsyncGenerator => "[object AsyncGenerator]",
                                parser::FunctionKind::Ordinary => "[object Function]",
                            },
                            ObjectKind::BoundFunction(_) | ObjectKind::Native(_) => {
                                "[object Function]"
                            }
                            ObjectKind::Error(_) | ObjectKind::DomException(_) => "[object Error]",
                            ObjectKind::Promise(_) => "[object Promise]",
                            ObjectKind::Math => "[object Math]",
                            ObjectKind::Date(_) => "[object Date]",
                            ObjectKind::RegExp { .. } => "[object RegExp]",
                            ObjectKind::ArrayBuffer(_) | ObjectKind::DetachedArrayBuffer => {
                                "[object ArrayBuffer]"
                            }
                            ObjectKind::DataView(_) => "[object DataView]",
                            ObjectKind::SharedArrayBuffer(_) => "[object SharedArrayBuffer]",
                            ObjectKind::TypedArray(view) => view.element.tag(),
                            ObjectKind::Boxed(Value::Number(_)) => "[object Number]",
                            ObjectKind::Boxed(Value::String(_)) => "[object String]",
                            ObjectKind::Boxed(Value::Boolean(_)) => "[object Boolean]",
                            _ => "[object Object]",
                        },
                    }
                    .into(),
                ))
            }
            Native::ObjectValueOf => {
                if let Value::Object(id) = receiver
                    && let ObjectKind::Boxed(value) = &self.objects[id.0].kind
                {
                    Ok(value.clone())
                } else {
                    Ok(receiver)
                }
            }
            Native::BoxedToString => {
                let value = if let Value::Object(id) = receiver
                    && let ObjectKind::Boxed(value) = &self.objects[id.0].kind
                {
                    value.clone()
                } else {
                    receiver
                };
                if primitive_kind(&value).is_none() {
                    return Err(Error::new(ErrorKind::Type, "primitive receiver required").into());
                }
                Ok(Value::String(self.primitive_string(value)))
            }
            Native::FunctionToString => {
                if let Value::Object(id) = receiver
                    && matches!(
                        self.objects[id.0].kind,
                        ObjectKind::Function(_)
                            | ObjectKind::BoundFunction(_)
                            | ObjectKind::Native(_)
                    )
                {
                    self.primitive(Value::Object(id), &mut HashSet::default(), 0)
                } else if self.callable(&receiver) {
                    Ok(Value::String("function () { [native code] }".into()))
                } else {
                    Err(Error::new(ErrorKind::Type, "function receiver required").into())
                }
            }
            Native::ErrorToString => self.error_to_string(receiver),
            Native::ArrayToString => {
                let receiver = Value::Object(self.to_object(receiver)?);
                let join = self.read_property(&receiver, &"join".into())?;
                if self.callable(&join) {
                    self.call(join, receiver, Vec::new())
                } else {
                    self.native(Native::ObjectToString, receiver, Vec::new())
                }
            }
            Native::Screen(method) => self.screen_native(method, receiver, arguments),
            Native::FunctionCall => {
                self.call(receiver, first(), arguments.into_iter().skip(1).collect())
            }
            Native::FunctionCaller => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "function receiver required").into());
                };
                let mut frames = self.frames.iter().rev();
                let caller = match frames.next() {
                    Some(activation) if *activation == id => frames.next().copied(),
                    _ => None,
                };
                Ok(caller.map_or(Value::Null, Value::Object))
            }
            Native::FunctionApply => self.apply_function(
                receiver,
                first(),
                arguments.get(1).cloned().unwrap_or(Value::Undefined),
            ),
            Native::FunctionBind => self.bind_function(receiver, arguments),
            Native::FunctionConstructor => self.dynamic_function(arguments),
            Native::FunctionPrototype => Ok(Value::Undefined),
            Native::IsArray => Ok(Value::Boolean(self.is_array_value(&first())?)),
            Native::ArrayOf => self.array_of(receiver, arguments),
            Native::ArraySpecies => Ok(receiver),
            Native::ArrayFrom => self.array_from(receiver, arguments),
            Native::ArrayFromAsync => self.array_from_async(receiver, arguments),
            Native::PrepareArrayFromAsync => self.prepare_array_from_async(arguments),
            Native::Sequence(method) => self.sequence_native(method, receiver, arguments),
            Native::ArrayMethod(method) => self.array_method(method, receiver, arguments),
            Native::DomParser(method) => self.dom_parser_native(method, arguments),
            Native::Proxy(method) => self.proxy_native(method, arguments),
            Native::Reflect(method) => self.reflect_native(method, arguments),
            Native::Modern(method) => self.modern_native(method, receiver, arguments, false),
            Native::Collection(kind, method) => {
                self.collection_native(kind, method, receiver, arguments)
            }
            Native::CollectionNext => self.collection_next(receiver),
            Native::Math(method) => self.math_native(method, arguments),
            Native::Url(method) => self.url_native(method, receiver, arguments),
            Native::Number(method) => self.number_native(method, receiver, arguments),
            Native::ArrayPush | Native::ArrayPop | Native::ArrayJoin => {
                self.array_end_method(function, receiver, arguments)
            }
            Native::WebAssemblyModule | Native::WebAssemblyInstance => {
                Err(Error::new(ErrorKind::Type, "constructor requires new").into())
            }
            Native::ArrayBuffer
            | Native::DataViewConstructor
            | Native::TypedArrayConstructor(_) => {
                Err(Error::new(ErrorKind::Type, "constructor requires new").into())
            }
            Native::ErrorStack(set) => self.error_stack(receiver, set.then(first)),
            Native::IsError => Ok(Value::Boolean(matches!(
                first(), Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::Error(_) | ObjectKind::DomException(_))
            ))),
            Native::Error(name) => self.construct_error(name, arguments),
        }
    }

    fn join_array(&mut self, id: ObjectId, length: i64, separator: Value) -> RuntimeResult<Value> {
        self.charge(usize::try_from(length).unwrap_or(usize::MAX))?;
        let separator = if matches!(separator, Value::Undefined) {
            ",".into()
        } else {
            self.as_string(separator)?
        };
        let mut units = Vec::new();
        for index in 0..length {
            let value =
                self.read_property(&Value::Object(id), &index.to_string().as_str().into())?;
            let text = if value.nullish() {
                "".into()
            } else {
                self.as_string(value)?
            };
            let separator = if index == 0 { &[] } else { separator.units() };
            if units
                .len()
                .saturating_add(separator.len())
                .saturating_add(text.units().len())
                > self.string_units
            {
                return Err(Error::new(
                    ErrorKind::Limit,
                    "joined string exceeds the code unit limit",
                )
                .into());
            }
            units.extend_from_slice(separator);
            units.extend_from_slice(text.units());
        }
        Ok(Value::String(JsString::from_units(units)))
    }
}

fn with_default(completion: Completion, value: Value) -> Completion {
    match completion {
        Completion::Normal(None) => Completion::Normal(Some(value)),
        Completion::Break(None, label) => Completion::Break(Some(value), label),
        Completion::Continue(None, label) => Completion::Continue(Some(value), label),
        completion => completion,
    }
}

fn referencable(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Member(..) | Expr::SuperMember(_) => true,
        Expr::Group(inner) => referencable(inner),
        _ => false,
    }
}

fn is_ascii(units: &[u16], text: &str) -> bool {
    units.iter().copied().eq(text.bytes().map(u16::from))
}

fn array_index(units: &[u16]) -> Option<u32> {
    if units.is_empty() || (units.len() > 1 && units[0] == u16::from(b'0')) {
        return None;
    }
    let value = units.iter().try_fold(0u32, |index, &unit| {
        let digit = unit
            .checked_sub(u16::from(b'0'))
            .filter(|&digit| digit < 10)?;
        index.checked_mul(10)?.checked_add(u32::from(digit))
    })?;
    (value != u32::MAX).then_some(value)
}

fn logical_needs_right(operator: &str, left: &Value) -> Option<bool> {
    match operator {
        "&&" => Some(left.truthy()),
        "||" => Some(!left.truthy()),
        "??" => Some(left.nullish()),
        _ => None,
    }
}

fn error_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Syntax => "SyntaxError",
        ErrorKind::Reference => "ReferenceError",
        ErrorKind::Type => "TypeError",
        ErrorKind::Range => "RangeError",
        ErrorKind::Uri => "URIError",
        ErrorKind::WasmCompile => "CompileError",
        ErrorKind::WasmLink => "LinkError",
        ErrorKind::WasmRuntime => "RuntimeError",
        _ => "Error",
    }
}

fn primitive_kind(value: &Value) -> Option<usize> {
    match value {
        Value::Number(_) => Some(0),
        Value::String(_) => Some(1),
        Value::Boolean(_) => Some(2),
        Value::Symbol(_) => Some(3),
        Value::BigInt(_) => Some(4),
        _ => None,
    }
}

pub(super) fn path_polygons(text: &str) -> Option<Vec<Vec<[f64; 2]>>> {
    dom::path2d::parse_path_data(text).map(|parts| dom::canvas::flatten_path(&parts))
}
