//! Live references into a child browsing context. InlineFrames owns the Page.
//! Every use checks its current document, origin and attachment. A reference
//! for an old document cannot become a reference to a new occupant of the
//! same iframe, even if the heaps happen to reuse the same object index.
use super::super::{PropertyKey, callback_clock::DispatchTime, gc::Mark, structured_clone::Graph};
use super::{
    Fault, MAX_BYTES, Native, ObjectId, ObjectKind, Realm, RuntimeResult, ScriptPage, Value,
    Windows,
};
use crate::hash::HashMap;
use crate::{
    browser::Page,
    html::{Document, NodeId},
};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::Arc,
};
use url::Origin;

#[derive(Default)]
pub(super) struct Binding {
    page: Weak<RefCell<Page>>,
    generation: u64,
    wrappers: HashMap<ObjectId, ObjectId>,
}

#[derive(Clone, Copy)]
struct Reference {
    node: NodeId,
    generation: u64,
    object: ObjectId,
}

#[derive(Default)]
pub(super) struct Access {
    generation: u64,
    handles: HashMap<ObjectId, (Reference, Rc<()>)>,
    roots: HashMap<ObjectId, Weak<()>>,
    parent_activity: bool,
}

impl Windows {
    pub(in crate::js::runtime) fn sweep(&mut self, mark: &Mark) {
        self.access.handles.retain(|&id, _| mark.live_object(id));
        self.access
            .roots
            .retain(|_, token| token.strong_count() > 0);
        for child in self.children.values_mut() {
            child.binding.wrappers.retain(|_, id| mark.live_object(*id));
        }
    }

    pub(super) fn trace_exported(&self, mark: &mut Mark) {
        for (&object, token) in &self.access.roots {
            if token.strong_count() > 0 {
                mark.object(object);
            }
        }
    }
}

impl ScriptPage {
    pub(crate) fn set_frame_page(&mut self, node: NodeId, page: Option<&Rc<RefCell<Page>>>) {
        let windows = &mut self.realm.windows;
        if let Some(child) = windows.children.get_mut(&node) {
            windows.access.generation += 1;
            child.binding = Binding {
                page: page.map(Rc::downgrade).unwrap_or_default(),
                generation: windows.access.generation,
                wrappers: HashMap::default(),
            };
        }
    }

    pub(crate) fn has_parent_activity(&self) -> bool {
        self.realm.windows.access.parent_activity
    }

    /// Flush promise reactions only once the parent has returned to the
    /// event loop. Resource refresh and rendering still use the live Page.
    pub(crate) fn take_parent_activity(&mut self) -> bool {
        let active = std::mem::take(&mut self.realm.windows.access.parent_activity);
        if active {
            let errors = self.realm.microtask_checkpoint();
            self.realm.dom.as_mut().unwrap().errors.extend(errors);
        }
        active
    }
}

impl Realm {
    fn live_frame(&self, reference: Reference) -> Option<Rc<RefCell<Page>>> {
        let dom = self.dom.as_ref()?;
        let node = reference.node;
        let child = self.windows.children.get(&node)?;
        if child.binding.generation != reference.generation
            || dom.tree_root(node, true) != Document::ROOT
            || crate::browser::frame_sandbox::Restrictions::of(dom.document.node(node)).inert
            || dom.document.node(node).attribute("srcdoc").is_some()
        {
            return None;
        }
        let origin = self.windows.own.lock().unwrap().origin.clone();
        if !matches!(origin, Origin::Tuple(..)) || origin != dom.location.origin() {
            return None;
        }
        let endpoint = child.endpoint.lock().unwrap();
        if !endpoint.active || endpoint.origin != origin {
            return None;
        }
        drop(endpoint);
        let page = child.binding.page.upgrade()?;
        if page.try_borrow().ok()?.url().origin() != origin {
            return None;
        }
        Some(page)
    }

    fn frame_global(&self, node: NodeId) -> Option<Reference> {
        let generation = self.windows.children.get(&node)?.binding.generation;
        Some(Reference {
            node,
            generation,
            object: ObjectId::GLOBAL,
        })
    }

    fn reference_for(&self, id: ObjectId) -> Option<Reference> {
        match self.objects[id.0].kind {
            ObjectKind::FrameReference | ObjectKind::Native(Native::FrameFunction(_)) => self
                .windows
                .access
                .handles
                .get(&id)
                .map(|(reference, _)| *reference),
            ObjectKind::WindowProxy => {
                let window = self.windows.references.get(&id)?.upgrade()?;
                let (&node, _) = self
                    .windows
                    .children
                    .iter()
                    .find(|(_, entry)| Arc::ptr_eq(&window, &entry.endpoint))?;
                let reference = self.frame_global(node)?;
                self.live_frame(reference)?;
                Some(reference)
            }
            _ => None,
        }
    }

    fn frame_security_error(&mut self) -> Fault {
        match self.dom_exception(
            "SecurityError".into(),
            "The frame document is inaccessible".into(),
        ) {
            Ok(err) => Fault::Throw(err),
            Err(err) => err,
        }
    }

    fn export_from_frame(
        &mut self,
        child: &mut Realm,
        reference: Reference,
        value: Value,
    ) -> RuntimeResult<Value> {
        let Value::Object(object) = value else {
            return Ok(value);
        };
        let binding = &self.windows.children[&reference.node];
        if object == ObjectId::GLOBAL {
            let window = Arc::downgrade(&binding.endpoint);
            return self.window_proxy(window).map(Value::Object);
        }
        if let Some(&id) = binding.binding.wrappers.get(&object) {
            return Ok(Value::Object(id));
        }
        let id = self.object(ObjectKind::FrameReference)?;
        if child.callable(&value) {
            self.objects[id.0].kind = ObjectKind::Native(Native::FrameFunction(id));
            self.objects[id.0].prototype = self.intrinsics.function_prototype;
        }
        let token = Rc::new(());
        child
            .windows
            .access
            .roots
            .insert(object, Rc::downgrade(&token));
        self.windows
            .children
            .get_mut(&reference.node)
            .unwrap()
            .binding
            .wrappers
            .insert(object, id);
        self.windows.access.handles.insert(
            id,
            (
                Reference {
                    object,
                    ..reference
                },
                token,
            ),
        );
        Ok(Value::Object(id))
    }

    fn import_to_frame(
        &mut self,
        child: &mut Realm,
        reference: Reference,
        value: Value,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = value else {
            return Ok(value);
        };
        // The child is already exclusively borrowed during a call. Resolve
        // its own WindowProxy by endpoint identity without re-borrowing it.
        if matches!(self.objects[id.0].kind, ObjectKind::WindowProxy) {
            if self
                .windows
                .references
                .get(&id)
                .is_some_and(|target| target.ptr_eq(&Arc::downgrade(&child.windows.own)))
            {
                return Ok(Value::Object(ObjectId::GLOBAL));
            }
            return Err(self.frame_security_error());
        }
        if let Some(source) = self.reference_for(id) {
            if source.node == reference.node && source.generation == reference.generation {
                return Ok(Value::Object(source.object));
            }
            return Err(self.frame_security_error());
        }
        if matches!(self.objects[id.0].kind, ObjectKind::DomEvent(_)) {
            return self.copy_event_to(id, child).map(Value::Object);
        }
        // Data dictionaries (for example constructor init records) must not
        // carry raw indices into a different heap.
        let record = Graph::capture(self, value, MAX_BYTES)?;
        record
            .restore(child)
            .map_err(|fault| child.public_error(fault).into())
    }

    fn access_frame(
        &mut self,
        reference: Reference,
        op: impl FnOnce(&mut Self, &mut Self) -> RuntimeResult<Value>,
    ) -> RuntimeResult<Value> {
        let Some(page) = self.live_frame(reference) else {
            return Err(self.frame_security_error());
        };
        let Ok(mut page) = page.try_borrow_mut() else {
            return Err(self.frame_security_error());
        };
        let child = &mut page.scripts().realm;
        if !Arc::ptr_eq(
            &child.windows.own,
            &self.windows.children[&reference.node].endpoint,
        ) {
            return Err(self.frame_security_error());
        }
        if !child.windows.access.parent_activity {
            child.reset_budget();
            child.windows.access.parent_activity = true;
        }
        // Synchronous cross-frame calls execute on the caller's thread.
        // Loan the earlier watchdog (including its single CPU credit) for
        // this call only. A later parent task must not inherit its deadline.
        let original = child.deadline;
        let borrow = self
            .deadline
            .is_some_and(|end| original.is_none_or(|d| end < d));
        let saved = if borrow {
            child.deadline = self.deadline;
            let mut clock = self.callback_clock;
            if let (Some(clock), Some(limit)) = (&mut clock, original) {
                clock.clamp(limit);
            }
            std::mem::replace(&mut child.callback_clock, clock)
        } else {
            None
        };
        let before = child.steps;
        let result = op(self, child);
        if borrow {
            let clock = std::mem::replace(&mut child.callback_clock, saved);
            // A child event may impose a shorter local cap. Do not carry
            // that cap or its clock back into the caller.
            if clock.is_none() && self.callback_clock.is_some() {
                // The child used the caller's single credit or timed out.
                self.callback_clock = None;
                if child.deadline > self.deadline {
                    self.deadline = child.deadline;
                }
            }
            child.deadline = original;
        }
        let charge = self.charge(before.saturating_sub(child.steps));
        // The child watchdog zeros its step counter when it fires. Keep the
        // original diagnostic even if charging that task exhausted our budget.
        let value = result?;
        charge?;
        Ok(value)
    }

    pub(super) fn active_frame_document(&mut self, node: NodeId) -> RuntimeResult<Value> {
        let Some(reference) = self.frame_global(node) else {
            return Ok(Value::Null);
        };
        if self.live_frame(reference).is_none() {
            return Ok(Value::Null);
        }
        self.access_frame(reference, |parent, child| {
            let document = child
                .dom_wrapper(Document::ROOT)
                .map_err(|f| child.public_error(f))?;
            parent.export_from_frame(child, reference, Value::Object(document))
        })
    }

    pub(in crate::js::runtime) fn frame_property(
        &mut self,
        id: ObjectId,
        key: &PropertyKey,
    ) -> Option<RuntimeResult<Value>> {
        if matches!(self.objects[id.0].kind, ObjectKind::WindowProxy)
            && let Some(name) = key.as_string()
            && !self.objects[id.0].properties.contains_key(key)
            && !self.objects[id.0].descriptors.contains_key(key)
            && let Some(endpoint) = self.windows.references.get(&id)?.upgrade()
        {
            let index = super::super::array_index(name.units());
            let name = name.to_string_lossy();
            let child = {
                let window = endpoint.lock().ok()?;
                if name == "length" {
                    return Some(Ok(Value::Number(window.children.len() as f64)));
                }
                if let Some(index) = index {
                    window.children.get(index as usize)
                } else {
                    window
                        .children
                        .iter()
                        .find(|(key, _)| !key.is_empty() && *key == name)
                }
                .map(|(_, reference)| reference.clone())
            };
            if let Some(child) = child
                && let Some(target) = child.upgrade()
            {
                let origin = target.lock().ok()?.origin.clone();
                if index.is_some() || origin == self.windows.own.lock().ok()?.origin {
                    return Some(self.window_proxy(child).map(Value::Object));
                }
            }
        }
        if matches!(self.objects[id.0].kind, ObjectKind::WindowProxy)
            && !self.objects[id.0].properties.contains_key(key)
            && let Some(node) = self.blank_window_node(id)
            && let Some(value) = self.blank_window_property(node, id, key)
        {
            return Some(value);
        }
        let reference = self.reference_for(id)?;
        if reference.object == ObjectId::GLOBAL
            && matches!(
                key.as_string().map(|s| s.to_string_lossy()).as_deref(),
                Some("postMessage" | "closed" | "window" | "self" | "frames" | "document")
            )
        {
            return None;
        }
        Some(self.access_frame(reference, |parent, child| {
            let value = child
                .get(&super::super::Reference::Property(
                    Value::Object(reference.object),
                    key.clone(),
                ))
                .map_err(|f| child.public_error(f))?;
            parent.export_from_frame(child, reference, value)
        }))
    }

    // A wrapper has no local copy of the child's properties or prototype.
    // Use the same live-frame checks as reads, including after navigation.
    pub(in crate::js::runtime) fn frame_has_property(
        &mut self,
        id: ObjectId,
        key: &PropertyKey,
    ) -> Option<RuntimeResult<bool>> {
        let reference = self.wrapper_reference(id)?;
        Some(
            self.access_frame(reference, |_, child| {
                child
                    .has_property(reference.object, key)
                    .map(Value::Boolean)
                    .map_err(|f| child.public_error(f).into())
            })
            .map(|v| v.truthy()),
        )
    }

    fn wrapper_reference(&self, id: ObjectId) -> Option<Reference> {
        match self.objects[id.0].kind {
            ObjectKind::FrameReference | ObjectKind::Native(Native::FrameFunction(_)) => {
                self.reference_for(id)
            }
            _ => None,
        }
    }

    pub(in crate::js::runtime) fn frame_prototype(
        &mut self,
        id: ObjectId,
    ) -> Option<RuntimeResult<Option<ObjectId>>> {
        let reference = self.wrapper_reference(id)?;
        Some(
            self.access_frame(reference, |parent, child| {
                let prototype = child
                    .get_prototype_of(reference.object)
                    .map_err(|f| child.public_error(f))?;
                parent.export_from_frame(
                    child,
                    reference,
                    prototype.map_or(Value::Null, Value::Object),
                )
            })
            .map(|value| match value {
                Value::Object(id) => Some(id),
                _ => None,
            }),
        )
    }

    pub(in crate::js::runtime) fn set_frame_property(
        &mut self,
        id: ObjectId,
        key: &PropertyKey,
        value: &Value,
        strict: bool,
    ) -> Option<RuntimeResult<()>> {
        let reference = self.reference_for(id)?;
        Some(
            self.access_frame(reference, |parent, child| {
                let value = parent.import_to_frame(child, reference, value.clone())?;
                child
                    .assign_property_inner(reference.object, key.clone(), value, strict)
                    .map_err(|f| child.public_error(f))?;
                Ok(Value::Undefined)
            })
            .map(|_| ()),
        )
    }

    pub(in crate::js::runtime) fn frame_call(
        &mut self,
        id: ObjectId,
        receiver: Option<Value>,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Some(reference) = self.reference_for(id) else {
            return Err(self.frame_security_error());
        };
        let mut dispatch = None;
        let value = self.access_frame(reference, |parent, child| {
            let mut args = Vec::with_capacity(arguments.len());
            let mut events = Vec::new();
            for argument in arguments {
                let event = if let Value::Object(id) = argument
                    && matches!(parent.objects[id.0].kind, ObjectKind::DomEvent(_))
                {
                    Some(id)
                } else {
                    None
                };
                let value = parent.import_to_frame(child, reference, argument)?;
                if let (Some(source), Value::Object(target)) = (event, &value) {
                    events.push((source, *target))
                }
                args.push(value)
            }
            let function = Value::Object(reference.object);
            let result = if let Some(receiver) = receiver {
                let receiver = parent.import_to_frame(child, reference, receiver)?;
                // Only a completed native dispatch in a live child counts.
                // Synthetic events in this realm and arbitrary functions
                // accepting an Event argument keep the ordinary budget.
                let started = matches!(
                    child.objects[reference.object.0].kind,
                    ObjectKind::Native(Native::Event(super::super::events::Method::Dispatch))
                )
                .then(DispatchTime::now);
                let result = child.call(function, receiver, args);
                if let Some(start) = started
                    && result.is_ok()
                    && child.steps != 0
                {
                    dispatch = Some((start, DispatchTime::now()));
                }
                result
            } else {
                child.construct(function, args)
            };
            for (source, target) in events {
                parent.sync_frame_event(source, child, target);
            }
            match result {
                Ok(value) => parent.export_from_frame(child, reference, value),
                Err(fault) => {
                    // Native errors must also be created in the callee's realm.
                    let thrown = child.rejection_reason(fault)?;
                    Err(Fault::Throw(
                        parent.export_from_frame(child, reference, thrown)?,
                    ))
                }
            }
        })?;
        if let Some((start, end)) = dispatch
            && let (Some(clock), Some(deadline)) = (&mut self.callback_clock, &mut self.deadline)
        {
            clock.finish_dispatch(deadline, start, end);
        }
        Ok(value)
    }

    pub(in crate::js::runtime) fn frame_constructor(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<bool> {
        let Some(reference) = self.reference_for(id) else {
            return Ok(false);
        };
        self.access_frame(reference, |_, child| {
            Ok(Value::Boolean(
                child
                    .is_constructible(reference.object)
                    .map_err(|f| child.public_error(f))?,
            ))
        })
        .map(|v| v == Value::Boolean(true))
    }
}
