//! Mark-and-sweep collection for the JavaScript heap.
//!
//! Task boundaries allow full collection. At loop back edges, conservatively
//! retain objects and scopes visible to suspended callers, including Rust
//! locals outside the traced heap. The loop explicitly roots its completion
//! value or operand slots and its current lexical environment.

use super::{
    Native, Object, ObjectId, ObjectKind, PropertyKey, Realm, ScopeId, Value,
    properties::AttributeKind, weak_refs::Target,
};

#[derive(Clone, Copy)]
pub(super) struct LoopBoundary {
    serial: u64,
    scopes: usize,
    next_gc: usize,
}

/// Mark state for one collection cycle.
pub(super) struct Mark {
    objects: Vec<bool>,
    scopes: Vec<bool>,
    pending_objects: Vec<ObjectId>,
    pending_scopes: Vec<ScopeId>,
    keep_symbols: bool,
    symbols: crate::hash::HashSet<u64>,
    ephemerons: crate::hash::HashMap<Target, Vec<Value>>,
    pending_values: Vec<Value>,
    /// target -> [(listener callback, abort signal)] collected once per cycle.
    listeners: crate::hash::HashMap<ObjectId, Vec<(ObjectId, Option<ObjectId>)>>,
    /// Objects with references in a table outside their own slot. Few have
    /// any, so one flag replaces a lookup in every table for each object.
    associated: Vec<bool>,
}

impl Mark {
    fn new(objects: usize, scopes: usize) -> Self {
        Self {
            objects: vec![false; objects],
            scopes: vec![false; scopes],
            pending_objects: Vec::new(),
            pending_scopes: Vec::new(),
            keep_symbols: false,
            symbols: crate::hash::HashSet::default(),
            ephemerons: crate::hash::HashMap::default(),
            pending_values: Vec::new(),
            listeners: crate::hash::HashMap::default(),
            associated: vec![false; objects],
        }
    }

    pub(super) fn associate(&mut self, id: ObjectId) {
        if let Some(slot) = self.associated.get_mut(id.0) {
            *slot = true;
        }
    }

    #[inline]
    pub(super) fn object(&mut self, id: ObjectId) {
        if let Some(slot) = self.objects.get_mut(id.0)
            && !*slot
        {
            *slot = true;
            self.pending_objects.push(id);
            self.activate(Target::Object(id));
        }
    }

    #[inline]
    pub(super) fn value(&mut self, value: &Value) {
        match value {
            Value::Object(id) => self.object(*id),
            Value::Symbol(symbol) => self.symbol(symbol.id()),
            _ => {}
        }
    }

    pub(super) fn symbol(&mut self, id: u64) {
        if self.symbols.insert(id) {
            self.activate(Target::Symbol(id));
        }
    }

    #[inline]
    pub(super) fn property_key(&mut self, key: &PropertyKey) {
        if let PropertyKey::Symbol(symbol) = key {
            self.symbol(symbol.id());
        }
    }

    pub(super) fn live_object(&self, id: ObjectId) -> bool {
        self.objects.get(id.0).copied().unwrap_or(false)
    }

    pub(super) fn live_value(&self, value: &Value) -> bool {
        match Target::from_value(value) {
            Some(Target::Object(id)) => self.live_object(id),
            Some(Target::Symbol(id)) => self.keep_symbols || self.symbols.contains(&id),
            None => false,
        }
    }

    pub(super) fn ephemeron(&mut self, key: &Value, value: &Value) {
        if self.live_value(key) {
            self.value(value);
        } else if let Some(key) = Target::from_value(key) {
            self.ephemerons.entry(key).or_default().push(value.clone());
        }
    }

    #[inline]
    fn activate(&mut self, key: Target) {
        if !self.ephemerons.is_empty()
            && let Some(values) = self.ephemerons.remove(&key)
        {
            self.pending_values.extend(values);
        }
    }

    pub(super) fn scope(&mut self, id: ScopeId) {
        if let Some(slot) = self.scopes.get_mut(id)
            && !*slot
        {
            *slot = true;
            self.pending_scopes.push(id);
        }
    }
}

impl Realm {
    /// Total heap cost of live objects and scopes, in the same units as
    /// `Realm::allocations`.
    pub(super) fn heap_cost(&self) -> usize {
        let mut cost = self.objects.len() - self.free_objects.len();
        let mut free = vec![false; self.scopes.len()];
        for &id in &self.free_scopes {
            free[id] = true;
        }
        for (index, scope) in self.scopes.iter().enumerate() {
            if !free[index] {
                cost += 1 + scope.bindings.len();
            }
        }
        cost += self
            .objects
            .iter()
            .filter_map(|object| {
                if let ObjectKind::Collection(collection) = &object.kind {
                    Some(collection.heap_cost())
                } else {
                    None
                }
            })
            .sum::<usize>();
        cost + self.weak_refs.heap_cost()
    }

    pub(super) fn gc_root_mark(&self) -> usize {
        self.gc_roots.len()
    }

    pub(super) fn gc_protect(&mut self, value: Value) {
        self.gc_roots.push(value);
    }

    pub(super) fn gc_release(&mut self, mark: usize) {
        self.gc_roots.truncate(mark);
    }

    /// Number of object slots currently holding a live object.
    pub fn live_objects(&self) -> usize {
        self.objects.len() - self.free_objects.len()
    }

    /// Number of scopes currently holding a live scope.
    pub fn live_scopes(&self) -> usize {
        self.scopes.len() - self.free_scopes.len()
    }

    /// Collects unreachable objects and scopes. Call only between tasks, when
    /// no `ObjectId` is held in a Rust local outside the rooted state.
    pub fn collect_garbage(&mut self) {
        if self.installing || self.call_depth > 0 {
            return;
        }
        self.collect(None);
    }

    fn loop_gc_interval(&self) -> usize {
        self.gc_trigger
            .unwrap_or((self.limits.allocations / 8).clamp(64, 32_768))
            .max(1)
    }

    /// Allocation count at which a loop starting or continuing now collects.
    ///
    /// A page runs many short loops over a large heap, so collections are
    /// spaced by the heap left by the last one, whichever loop ran it. A loop
    /// starting when a collection is already due still gets one interval:
    /// it can only reclaim what it allocates itself.
    fn next_loop_gc(&self) -> usize {
        let next = self.allocations.saturating_add(self.loop_gc_interval());
        if self.gc_trigger.is_some() {
            return next;
        }
        // A new job counts its allocations from zero.
        let collected = self.collected_allocations.min(self.allocations);
        // Leave space for another collection as the allocation limit approaches.
        let remaining = self.limits.allocations.saturating_sub(collected);
        next.max(collected + (self.gc_survivors / 4).min(remaining / 2))
    }

    pub(super) fn loop_boundary(&self) -> LoopBoundary {
        // Inner collections must not postpone the outer loop's chance to
        // reclaim values that predate the inner loop.
        LoopBoundary {
            serial: self.object_serial,
            scopes: self.scopes.len(),
            next_gc: self.next_loop_gc(),
        }
    }

    pub(super) fn collect_at_back_edge(
        &mut self,
        boundary: &mut LoopBoundary,
        scope: ScopeId,
        values: &[Value],
    ) {
        if self.installing || self.allocations < boundary.next_gc {
            return;
        }
        self.collect(Some((*boundary, scope, values)));
        boundary.next_gc = self.next_loop_gc();
    }

    fn collect(&mut self, active: Option<(LoopBoundary, ScopeId, &[Value])>) {
        let mut mark = Mark::new(self.objects.len(), self.scopes.len());
        if let Some((boundary, scope, values)) = active {
            // Any caller temporary predates this loop. Symbols have no
            // arena slot, so defer clearing weak symbol keys to a full GC.
            mark.keep_symbols = true;
            for (index, object) in self.objects.iter().enumerate() {
                if object.birth <= boundary.serial && !matches!(object.kind, ObjectKind::Dead) {
                    mark.object(ObjectId::new(index));
                }
            }
            // Free scopes have no outer environment. Global environments
            // are already roots. Conservatively retain reused scope slots.
            for (id, entry) in self.scopes.iter().take(boundary.scopes).enumerate() {
                if entry.outer.is_some() {
                    mark.scope(id);
                }
            }
            mark.scope(scope);
            for value in values {
                mark.value(value);
            }
        }
        self.mark_roots(&mut mark);
        loop {
            let mut progress = false;
            while let Some(id) = mark.pending_objects.pop() {
                self.trace_object(id, &mut mark);
                progress = true;
            }
            while let Some(id) = mark.pending_scopes.pop() {
                self.trace_scope(id, &mut mark);
                progress = true;
            }
            while let Some(value) = mark.pending_values.pop() {
                mark.value(&value);
                progress = true;
            }
            if !progress {
                break;
            }
        }
        if std::env::var_os("KAZE_GC_VERIFY").is_some() {
            self.verify_mark(&mark);
        }
        if std::env::var_os("KAZE_GC_DEBUG").is_some() {
            eprintln!(
                "gc: objects {}/{} live, scopes {}/{}, allocations {}",
                mark.objects.iter().filter(|marked| **marked).count(),
                self.objects.len(),
                mark.scopes.iter().filter(|marked| **marked).count(),
                self.scopes.len(),
                self.allocations,
            );
        }
        self.sweep(mark, active.is_some());
        self.gc_survivors = self.live_objects() + self.live_scopes();
        self.collected_allocations = self.allocations;
    }

    /// Whether trimming could return a substantial part of the object arena.
    pub(super) fn has_sparse_heap(&self) -> bool {
        self.objects.len() >= 65_536 && self.free_objects.len() > self.objects.len() / 2
    }

    // At a quiet task boundary the parser's peak capacity is usually no
    // longer needed. Only remove a dead suffix, never renumber a live slot.
    pub(super) fn trim_idle_heap(&mut self) {
        if self.installing || self.call_depth != 0 {
            return;
        }
        self.collect_garbage();
        if let Some(last) = self
            .objects
            .iter()
            .rposition(|o| !matches!(o.kind, ObjectKind::Dead))
        {
            self.objects.truncate(last + 1);
            self.free_objects.retain(|id| id.0 <= last);
        }
        // Empty live closures can have no bindings. Only the free list
        // establishes which scope indices are safe to remove.
        let mut dead = vec![false; self.scopes.len()];
        for &index in &self.free_scopes {
            dead[index] = true;
            self.scopes[index].bindings = Default::default();
        }
        if let Some(last) = dead.iter().rposition(|&free| !free) {
            self.scopes.truncate(last + 1);
            self.free_scopes.retain(|&id| id <= last);
        }
        self.objects.shrink_to_fit();
        self.scopes.shrink_to_fit();
        self.free_objects.shrink_to_fit();
        self.free_scopes.shrink_to_fit();
    }

    /// Collects when the allocation count has reached the next collection
    /// threshold. Called at the end of a microtask checkpoint.
    pub(super) fn maybe_collect(&mut self) {
        if self.installing || self.call_depth > 0 {
            return;
        }
        let trigger = self
            .gc_trigger
            .map_or(self.next_gc, |trigger| trigger.min(self.next_gc));
        if self.allocations < trigger {
            return;
        }
        self.collect_garbage();
    }

    fn mark_roots(&self, mark: &mut Mark) {
        self.intrinsics.trace(mark);
        for realm in self.inactive_realms.iter().flatten() {
            realm.trace(mark);
        }
        for &scope in &self.call_scopes {
            mark.scope(scope);
        }
        for value in &self.gc_roots {
            mark.value(value);
        }

        for id in [
            self.screen_orientation,
            self.clipboard_item_prototype,
            self.path2d_prototype,
            self.animation_prototype,
            self.websocket_prototype,
            self.xml_serializer_prototype,
            self.image_data_prototype,
            self.image_bitmap_prototype,
            self.canvas_gradient,
            self.start_view_transition,
        ]
        .into_iter()
        .flatten()
        {
            mark.object(id);
        }
        if let Some(canvas) = &self.worker_canvas {
            canvas.trace(mark);
        }
        self.agent.trace(mark);
        if let Some(host) = &self.test_host {
            host.trace(mark);
        }
        for id in self.storage_wrappers.into_iter().flatten() {
            mark.object(id);
        }
        if let Some(prototypes) = &self.webgl {
            mark.object(prototypes.webgl);
            mark.object(prototypes.webgl2);
            for id in prototypes.targets.objects {
                mark.object(id);
            }
        }
        for &id in self.message_ports.keys() {
            mark.object(id);
        }
        for &id in self.message_endpoints.values() {
            mark.object(id);
        }
        for &id in &self.wasm_memories {
            mark.object(id);
        }
        for &id in &self.frames {
            mark.object(id);
        }
        for (id, value) in &self.pending_broadcasts {
            mark.object(*id);
            mark.value(value);
        }

        super::extensions_api::trace(&self.extension_events, mark);
        self.symbols.trace(mark);
        self.weak_refs.trace_roots(mark);
        self.promises.trace(mark);
        self.site_permissions.trace(mark);
        self.media_capture.trace(mark);
        #[cfg(any(target_os = "linux", windows))]
        self.rtc_peer.trace(mark);
        self.modules.trace(mark);
        self.timers.trace(mark);
        self.workers.trace(mark);
        self.windows.trace(mark);
        self.audio.trace(mark);
        #[cfg(any(target_os = "linux", windows))]
        self.gpu.trace(mark);
        self.template_sites.trace(mark);
        if let Some(fetch) = &self.fetch {
            fetch.trace(mark);
        }
        if let Some(dom) = &self.dom {
            dom.trace(mark);
            mark.listeners = dom.events.collect_listeners();
        } else if let Some(events) = &self.workers.events {
            mark.listeners = events.collect_listeners();
        }
        for &id in self.method_homes.keys().chain(self.classes.keys()) {
            mark.associate(id);
        }
        self.private_elements.associate(mark);
        self.weak_refs.associate(mark);
        for id in mark.listeners.keys() {
            if let Some(slot) = mark.associated.get_mut(id.0) {
                *slot = true;
            }
        }
    }

    fn trace_associated(&self, id: ObjectId, mark: &mut Mark) {
        if let Some(home) = self.method_homes.get(&id) {
            mark.object(*home);
        }
        if let Some(constructor) = self.classes.get(&id) {
            constructor.trace(mark);
        }
        self.private_elements.trace_object(id, mark);
        self.weak_refs.trace_object(id, mark);
        // Each object is traced once per cycle.
        for (callback, signal) in mark.listeners.remove(&id).unwrap_or_default() {
            mark.object(callback);
            if let Some(signal) = signal {
                mark.object(signal);
            }
        }
    }

    fn trace_object(&self, id: ObjectId, mark: &mut Mark) {
        let Some(object) = self.objects.get(id.0) else {
            return;
        };
        if let Some(prototype) = object.prototype {
            mark.object(prototype);
        }
        for value in object.properties.dense_values() {
            mark.value(value);
        }
        for (key, value) in object.properties.stored_entries() {
            mark.property_key(key);
            mark.value(value);
        }
        for (key, attributes) in object.descriptors.iter() {
            mark.property_key(key);
            if let AttributeKind::Accessor { get, set } = &attributes.kind {
                mark.value(get);
                mark.value(set);
            }
        }
        if mark.associated[id.0] {
            self.trace_associated(id, mark);
        }
        match &object.kind {
            ObjectKind::Function(closure) => mark.scope(closure.scope),
            ObjectKind::BoundFunction(bound) => bound.trace(mark),
            ObjectKind::Boxed(value) => mark.value(value),
            ObjectKind::Proxy { target, handler } => {
                mark.object(*target);
                mark.value(handler);
            }
            ObjectKind::AbortController(id) => mark.object(*id),
            ObjectKind::AbortSignal(signal) => signal.trace(mark),
            ObjectKind::DomEvent(event) => event.trace(mark),
            ObjectKind::MutationObserver(value) | ObjectKind::PerformanceObserver(value) => {
                mark.value(value)
            }
            ObjectKind::PerformanceObserverEntryList(entries) => {
                for entry in entries {
                    mark.object(*entry);
                }
            }
            ObjectKind::MutationRecord(values) => {
                for value in values.iter() {
                    mark.value(value);
                }
            }
            ObjectKind::ResizeObserverEntry(values) => {
                for value in values.iter() {
                    mark.value(value);
                }
            }
            ObjectKind::IntersectionEntry(values) => {
                for value in values.iter() {
                    mark.value(value);
                }
            }
            ObjectKind::Capture(object) => object.trace(mark),
            ObjectKind::ResizeObserver(observer) => observer.trace(mark),
            #[cfg(any(target_os = "linux", windows))]
            ObjectKind::Gpu(object) => object.trace(mark),
            #[cfg(any(target_os = "linux", windows))]
            ObjectKind::WebGlResource(_) => {}
            ObjectKind::IntersectionObserver(observer) => observer.trace(mark),
            ObjectKind::ClipboardItem(items) => {
                for (_, value) in items {
                    mark.value(value);
                }
            }
            ObjectKind::Promise(state) => state.trace(mark),
            ObjectKind::PromiseInternal(internal) => internal.trace(mark),
            ObjectKind::Disposable(stack) => stack.trace(mark),
            ObjectKind::Resumable(state) => state.trace(mark),
            ObjectKind::Codec(_) => (),
            ObjectKind::Stream(stream) => stream.trace(mark),
            ObjectKind::StreamReader(reader) => {
                if let Some(id) = reader.stream {
                    mark.object(id);
                }
                mark.object(reader.closed);
            }
            ObjectKind::StreamController(controller) => mark.object(*controller),
            ObjectKind::Iterator(cursor) => cursor.trace(mark),
            ObjectKind::CollectionIterator(cursor) => cursor.trace(mark),
            ObjectKind::Collection(collection) => collection.trace(mark),
            ObjectKind::IntlCollator(instance) => instance.trace(mark),
            ObjectKind::WebUrl(url) => url.trace(mark),
            ObjectKind::SearchParams(params) => params.trace(mark),
            ObjectKind::FormData(entries) => {
                for (_, entry) in entries {
                    if let super::form::Entry::Blob { file: Some(id), .. } = entry {
                        mark.object(*id);
                    }
                }
            }
            ObjectKind::ParamsIterator(iterator) => iterator.trace(mark),
            ObjectKind::AudioContext(context) => context.trace(mark),
            ObjectKind::AudioBuffer(buffer) => buffer.trace(mark),
            ObjectKind::AudioSource(source) => source.trace(mark),
            ObjectKind::Animation(animation) => {
                mark.object(animation.finished);
                mark.object(animation.ready);
            }
            ObjectKind::WasmInstance(instance) => mark.object(*instance),
            ObjectKind::WasmSharedMemory { buffer, .. } | ObjectKind::WasmMemory { buffer, .. } => {
                mark.object(*buffer)
            }
            ObjectKind::WasmTable { elements, .. } => {
                for value in elements {
                    mark.value(value);
                }
            }
            ObjectKind::WasmGlobal { value, .. } => mark.value(value),
            ObjectKind::DataView(view) | ObjectKind::TypedArray(view) => mark.object(view.buffer),
            ObjectKind::BodyRead(read) => {
                mark.object(read.reader);
                mark.object(read.promise);
            }
            ObjectKind::FetchResponse(response) => {
                if let Some(body) = response.body {
                    mark.object(body);
                }
            }
            ObjectKind::Canvas2d(_, owner) | ObjectKind::OffscreenCanvas(_, owner) => {
                if let Some(owner) = owner {
                    mark.object(*owner);
                }
            }
            ObjectKind::Dead => debug_assert!(false, "traced a collected object"),
            ObjectKind::WebGl(context) => context.targets.trace(mark),
            ObjectKind::WebGlTarget(resource) => resource.trace(mark),
            ObjectKind::Native(native) => native.trace(mark),
            ObjectKind::InlineStyle(super::styles::Owner::Rule(rule))
            | ObjectKind::CssSheet(_, Some(rule))
            | ObjectKind::CssMediaList(rule)
            | ObjectKind::CssRuleList(super::stylesheet::List::Rule(rule)) => mark.object(*rule),
            ObjectKind::CssRule(rule) => rule.trace(mark),
            // Kinds whose references live only in properties or host tables.
            ObjectKind::Temporal(_)
            | ObjectKind::Global
            | ObjectKind::WindowProxy
            | ObjectKind::FrameReference
            | ObjectKind::Math
            | ObjectKind::DomNode(_)
            | ObjectKind::DomCursor(_)
            | ObjectKind::CssSheet(_, None)
            | ObjectKind::CssRuleList(_)
            | ObjectKind::ImageBitmap(_)
            | ObjectKind::Path2D(_)
            | ObjectKind::WebSocket(_)
            | ObjectKind::CanvasTextMetrics(_)
            | ObjectKind::Segmenter(_)
            | ObjectKind::Segments(_)
            | ObjectKind::Blob(_)
            | ObjectKind::CryptoKey(_)
            | ObjectKind::Worker
            | ObjectKind::AudioDestination
            | ObjectKind::DomImplementation
            | ObjectKind::DomTokenList(_)
            | ObjectKind::ComputedStyle(_)
            | ObjectKind::InlineStyle(_)
            | ObjectKind::Dataset(_)
            | ObjectKind::Location
            | ObjectKind::IntlLocale(_)
            | ObjectKind::IntlFormat(_)
            | ObjectKind::MediaList(_)
            | ObjectKind::ResizeObserverSize(_)
            | ObjectKind::EventTarget
            | ObjectKind::DomCollection(_)
            | ObjectKind::DomAttributes(_)
            | ObjectKind::DomAttribute(_)
            | ObjectKind::Ordinary
            | ObjectKind::ModuleNamespace { .. }
            | ObjectKind::RawJson(_)
            | ObjectKind::RegExp(_)
            | ObjectKind::Storage(_)
            | ObjectKind::Performance(_)
            | ObjectKind::Date(_)
            | ObjectKind::DomPoint(_, _)
            | ObjectKind::Error(_)
            | ObjectKind::FetchHeaders(_, _)
            | ObjectKind::Array(_)
            | ObjectKind::TextEncoder
            | ObjectKind::TextDecoder(_)
            | ObjectKind::SharedArrayBuffer(_)
            | ObjectKind::ArrayBuffer(_)
            | ObjectKind::DetachedArrayBuffer
            | ObjectKind::WasmModule(_)
            | ObjectKind::FileReader(_)
            | ObjectKind::FileReaderSync
            | ObjectKind::Notification
            | ObjectKind::BroadcastChannel { .. } => {}
        }
    }

    fn trace_scope(&self, id: ScopeId, mark: &mut Mark) {
        let Some(scope) = self.scopes.get(id) else {
            return;
        };
        if let Some(outer) = scope.outer {
            mark.scope(outer);
        }
        mark.scope(scope.variable_scope);
        for binding in scope.bindings.values() {
            if let Some(value) = &binding.value {
                mark.value(value);
            }
        }
        if let Some(value) = &scope.this {
            mark.value(value);
        }
        if let Some(value) = &scope.new_target {
            mark.value(value);
        }
        if let Some(object) = scope.object {
            mark.object(object);
        }
        if let Some(method) = &scope.method {
            method.trace(mark);
        }
    }

    /// `KAZE_GC_VERIFY=1` walks every live reference and rejects a pointer to a
    /// collected slot, which turns a missed root into a loud failure.
    fn verify_mark(&self, mark: &Mark) {
        let mut dangling = Vec::new();
        for (index, object) in self.objects.iter().enumerate() {
            if !mark.objects[index] {
                continue;
            }
            let mut check = |id: ObjectId| {
                if !mark.objects.get(id.0).copied().unwrap_or(false) {
                    dangling.push((index, id.0));
                }
            };
            if let Some(prototype) = object.prototype {
                check(prototype);
            }
            for value in object.properties.values() {
                if let Value::Object(id) = value {
                    check(*id);
                }
            }
            for attributes in object.descriptors.values() {
                if let AttributeKind::Accessor { get, set } = &attributes.kind {
                    for value in [get, set] {
                        if let Value::Object(id) = value {
                            check(*id);
                        }
                    }
                }
            }
        }
        for (index, scope) in self.scopes.iter().enumerate() {
            if !mark.scopes[index] {
                continue;
            }
            let mut check = |id: ObjectId| {
                if !mark.objects.get(id.0).copied().unwrap_or(false) {
                    dangling.push((usize::MAX, id.0));
                }
            };
            for binding in scope.bindings.values() {
                if let Some(Value::Object(id)) = &binding.value {
                    check(*id);
                }
            }
            for value in [&scope.this, &scope.new_target].into_iter().flatten() {
                if let Value::Object(id) = value {
                    check(*id);
                }
            }
            if let Some(object) = scope.object {
                check(object);
            }
        }
        if let Some((object, id)) = dangling.first() {
            panic!("garbage collector dropped a reachable object: owner {object} -> object {id}");
        }
    }

    fn sweep(&mut self, mark: Mark, in_loop: bool) {
        let mut reclaimed = 0;
        // Clear weak targets before any arena index can become reusable.
        self.weak_refs.sweep(&mark);
        self.windows.sweep(&mark);
        if let Some(dom) = &mut self.dom {
            dom.events.sweep_listeners(&mark.objects);
        } else if let Some(events) = &mut self.workers.events {
            events.sweep_listeners(&mark.objects);
        }
        for (index, object) in self.objects.iter_mut().enumerate() {
            if mark.objects[index]
                && let ObjectKind::Collection(collection) = &mut object.kind
            {
                collection.sweep_weak(&mark);
            }
        }
        let mut free_object = vec![false; self.objects.len()];
        for &id in &self.free_objects {
            free_object[id.0] = true;
        }
        for (index, object) in self.objects.iter_mut().enumerate() {
            if index == 0 || mark.objects[index] || free_object[index] {
                continue;
            }
            if let Some(canvas) = &mut self.worker_canvas
                && let ObjectKind::OffscreenCanvas(node, _) = object.kind
            {
                canvas.release(node);
            }
            reclaimed += object.charges;
            *object = Object::new(ObjectKind::Dead);
            self.buffer_maxima.remove(&index);
            self.free_objects.push(ObjectId::new(index));
        }
        let mut dead_scope = vec![false; self.scopes.len()];
        for &id in &self.free_scopes {
            dead_scope[id] = true;
        }
        for index in 0..self.scopes.len() {
            if index == 0 || dead_scope[index] || mark.scopes[index] {
                continue;
            }
            let scope = &mut self.scopes[index];
            reclaimed += 1 + scope.bindings.len();
            scope.bindings.clear();
            scope.outer = None;
            scope.variable_scope = index;
            scope.this = None;
            scope.new_target = None;
            scope.method = None;
            scope.object = None;
            scope.captured = false;
            self.free_scopes.push(index);
        }
        self.fetch_bodies.collect(&mark.objects);
        self.websocket_tasks.retain(|id| mark.objects[id.0]);
        self.method_homes.retain(|id, _| mark.objects[id.0]);
        self.classes.retain(|id, _| mark.objects[id.0]);
        self.private_elements.retain(&mark.objects, &mark.scopes);
        // During a job the counter also includes bytecode stack slots and
        // host work. Refund only charges belonging to reclaimed slots.
        self.allocations = if in_loop {
            self.allocations.saturating_sub(reclaimed)
        } else {
            self.heap_cost().saturating_sub(self.gc_baseline)
        };
        self.next_gc = (self.allocations + self.allocations / 2 + 4_096)
            .min(self.limits.allocations - self.limits.allocations / 4)
            .max(256);
        if let Some(trigger) = self.gc_trigger {
            self.next_gc = self.next_gc.min(trigger);
        }
    }
}
/// Native functions capture prototypes, receivers and asynchronous state.
/// These embedded ids are references even outside `properties`.
impl Native {
    fn trace(&self, mark: &mut Mark) {
        match self {
            Self::WebGl(super::webgl::Method::Target(
                super::webgl::attachments::Method::DrawExtension(id),
            )) => mark.object(*id),
            Self::Modern(super::modern::Method::MapGroupBy(prototype)) => mark.object(*prototype),
            Self::Proxy(super::proxy::Method::Revoke(id)) => mark.object(*id),
            Self::Fetch(super::fetch::Method::ReadBody(id, _)) => mark.object(*id),
            Self::Stream(
                super::streams::Method::SourceReady(id, _)
                | super::streams::Method::CancelReady(id, _),
            ) => mark.object(*id),
            Self::DomParser(super::dom::parser::Method::Constructor(prototype)) => {
                mark.object(*prototype);
            }
            Self::MutationObserver(super::dom::mutation_observer::Method::Constructor(
                prototype,
            )) => {
                mark.object(*prototype);
            }
            Self::ResizeObserver(super::dom::resize_observer::Method::Constructor(prototype)) => {
                mark.object(*prototype);
            }
            Self::IntersectionObserver(super::dom::intersection_observer::Method::Constructor(
                prototype,
            )) => {
                mark.object(*prototype);
            }
            Self::IntlCollator(
                super::intl::collator::Method::Constructor(id)
                | super::intl::collator::Method::Compare(id),
            ) => mark.object(*id),
            Self::Animation(
                super::dom::animation::Method::GetKeyframes(id)
                | super::dom::animation::Method::GetTiming(id)
                | super::dom::animation::Method::FinishTimer(id)
                | super::dom::animation::Method::PlaybackEvent(id, _),
            ) => mark.object(*id),
            Self::Promise(method) => method.trace(mark),
            Self::Disposable(_, method) => method.trace(mark),
            Self::Resumable(super::resumable::Method::Resume(id, _)) => mark.object(*id),
            Self::Resumable(_) => {}
            Self::DialogCloseEvent(id) => mark.object(*id),
            _ => {}
        }
    }
}

#[test]
fn idle_trim_keeps_live_closures_accessors_and_regexp_state() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
        var obj = { get answer() { return 42 } };
        var read = (function(x) { return function() { return x.answer; } })(obj);
        var re = /a/g;
        re.exec("aa");
        for (var i = 0; i < 1000; i++) { ({ unused: i }); }
    "#,
        )
        .unwrap();
    let before = realm.objects.len();
    realm.trim_idle_heap();
    assert!(realm.objects.len() < before);
    assert!(realm.free_scopes.iter().all(|&i| i < realm.scopes.len()));
    assert!(realm.free_objects.iter().all(|i| i.0 < realm.objects.len()));
    assert_eq!(
        realm
            .evaluate("read() === 42 && re.exec('aa').index === 1")
            .unwrap(),
        Value::Boolean(true)
    );
    realm.trim_idle_heap();
    assert_eq!(
        realm.evaluate("new Array(16).length + read()").unwrap(),
        Value::Number(58.0)
    );
}
