use std::time::Duration;

use crate::hash::IndexSet;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Controller,
    Signal,
    DomException,
    GetSignal,
    AbortController,
    StaticAbort,
    Timeout,
    Any,
    Aborted,
    Reason,
    ThrowIfAborted,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Subscription {
    pub target: ObjectId,
    pub name: JsString,
    pub callback: ObjectId,
    pub capture: bool,
}

#[derive(Debug, Default)]
pub(super) struct Signal {
    reason: Option<Value>,
    sources: Vec<ObjectId>,
    dependent: bool,
    dependents: IndexSet<ObjectId>,
    pub(super) subscriptions: IndexSet<Subscription>,
}

pub(super) struct Interfaces {
    controller: ObjectId,
    signal: ObjectId,
    exception: ObjectId,
}

impl Signal {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(reason) = &self.reason {
            mark.value(reason);
        }
        for &id in self.sources.iter().chain(self.dependents.iter()) {
            mark.object(id);
        }
        for subscription in &self.subscriptions {
            mark.object(subscription.target);
            mark.object(subscription.callback);
        }
    }
}

impl Interfaces {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.controller);
        mark.object(self.signal);
        mark.object(self.exception);
    }
}

impl Realm {
    fn abort_interfaces(&self) -> Option<&Interfaces> {
        self.dom
            .as_ref()
            .map(|dom| &dom.abort)
            .or(self.workers.abort.as_ref())
    }

    pub(super) fn install_abort(&mut self, event_target: ObjectId) -> Interfaces {
        let controller = self.builtin(ObjectKind::Ordinary);
        let signal = self.builtin(ObjectKind::Ordinary);
        let exception = self.builtin(ObjectKind::Ordinary);
        self.objects[signal.0].prototype = Some(event_target);
        self.objects[signal.0]
            .properties
            .insert("onabort".into(), Value::Null);
        if let Some(error) = self.intrinsics.error_constructors.get("Error")
            && let Some(Value::Object(base)) = self.object_property(*error, &"prototype".into())
        {
            self.objects[exception.0].prototype = Some(base);
        }
        for (name, kind, prototype) in [
            ("AbortController", Method::Controller, controller),
            ("AbortSignal", Method::Signal, signal),
            ("DOMException", Method::DomException, exception),
        ] {
            let id = self.abort_function(name, 0, kind);
            self.link_constructor(id, prototype);
            self.objects[id.0]
                .descriptors
                .insert("prototype".into(), Attributes::data(false, false, false));
            self.define_global(name, id);
            if matches!(kind, Method::Signal) {
                for (name, length, method) in [
                    ("abort", 0, Method::StaticAbort),
                    ("timeout", 1, Method::Timeout),
                    ("any", 1, Method::Any),
                ] {
                    let function = self.abort_function(name, length, method);
                    let object = &mut self.objects[id.0];
                    object
                        .properties
                        .insert(name.into(), Value::Object(function));
                    object
                        .descriptors
                        .insert(name.into(), Attributes::data(true, true, true));
                }
            }
        }
        for (owner, name, method) in [
            (controller, "abort", Method::AbortController),
            (controller, "get signal", Method::GetSignal),
            (signal, "get aborted", Method::Aborted),
            (signal, "get reason", Method::Reason),
            (signal, "throwIfAborted", Method::ThrowIfAborted),
        ] {
            let id = self.abort_function(name, 0, method);
            let object = &mut self.objects[owner.0];
            if let Some(key) = name.strip_prefix("get ") {
                object.properties.insert(key.into(), Value::Undefined);
                object
                    .descriptors
                    .insert(key.into(), Attributes::getter(Value::Object(id)));
            } else {
                object.properties.insert(name.into(), Value::Object(id));
                object
                    .descriptors
                    .insert(name.into(), Attributes::data(true, true, true));
            }
        }
        Interfaces {
            controller,
            signal,
            exception,
        }
    }

    fn abort_function(&mut self, name: &str, length: u32, method: Method) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Abort(method)));
        let function = &mut self.objects[id.0];
        function
            .properties
            .insert("name".into(), Value::String(name.into()));
        function
            .properties
            .insert("length".into(), Value::Number(f64::from(length)));
        for key in ["name", "length"] {
            function
                .descriptors
                .insert(key.into(), Attributes::data(false, false, true));
        }
        id
    }

    pub(super) fn construct_abort(
        &mut self,
        method: Method,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Controller => {
                let signal = self.new_signal()?;
                let controller = self.object(ObjectKind::AbortController(signal))?;
                self.objects[controller.0].prototype = self
                    .abort_interfaces()
                    .map(|interfaces| interfaces.controller);
                Ok(Value::Object(controller))
            }
            Method::DomException => {
                let mut args = args.into_iter();
                let message = self.optional_dom_string(args.next(), "")?;
                let name = self.optional_dom_string(args.next(), "Error")?;
                self.dom_exception(name, message)
            }
            _ => Err(type_error("Illegal constructor").into()),
        }
    }

    fn optional_dom_string(
        &mut self,
        value: Option<Value>,
        default: &str,
    ) -> RuntimeResult<JsString> {
        match value {
            None | Some(Value::Undefined) => Ok(default.into()),
            Some(value) => self.as_string(value),
        }
    }

    pub(super) fn dom_exception(
        &mut self,
        name: JsString,
        message: JsString,
    ) -> RuntimeResult<Value> {
        let code = match name.to_string_lossy().as_str() {
            "IndexSizeError" => 1,
            "HierarchyRequestError" => 3,
            "WrongDocumentError" => 4,
            "InvalidCharacterError" => 5,
            "NoModificationAllowedError" => 7,
            "NotFoundError" => 8,
            "NotSupportedError" => 9,
            "InvalidStateError" => 11,
            "SyntaxError" => 12,
            "InvalidModificationError" => 13,
            "NamespaceError" => 14,
            "InvalidAccessError" => 15,
            "TypeMismatchError" => 17,
            "SecurityError" => 18,
            "NetworkError" => 19,
            "AbortError" => 20,
            "URLMismatchError" => 21,
            "QuotaExceededError" => 22,
            "TimeoutError" => 23,
            "InvalidNodeTypeError" => 24,
            "DataCloneError" => 25,
            _ => 0,
        };
        let id = self.object(ObjectKind::Error(name.clone()))?;
        let prototype = self
            .abort_interfaces()
            .map(|interfaces| interfaces.exception)
            .or_else(|| self.intrinsics.clone_prototypes.get("Error").copied());
        let object = &mut self.objects[id.0];
        object.prototype = prototype;
        for (key, value) in [
            ("code", Value::Number(f64::from(code))),
            ("name", Value::String(name)),
            ("message", Value::String(message)),
        ] {
            object.properties.insert(key.into(), value);
            object
                .descriptors
                .insert(key.into(), Attributes::data(false, true, true));
        }
        Ok(Value::Object(id))
    }

    fn new_signal(&mut self) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::AbortSignal(Box::default()))?;
        self.objects[id.0].prototype = self.abort_interfaces().map(|interfaces| interfaces.signal);
        Ok(id)
    }

    pub(super) fn signal_id(&self, value: Value) -> RuntimeResult<Option<ObjectId>> {
        match value {
            Value::Null | Value::Undefined => Ok(None),
            Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::AbortSignal(_)) => {
                Ok(Some(id))
            }
            _ => Err(type_error("AbortSignal required").into()),
        }
    }

    fn signal(&self, id: ObjectId) -> &Signal {
        let ObjectKind::AbortSignal(signal) = &self.objects[id.0].kind else {
            unreachable!()
        };
        signal
    }

    pub(super) fn signal_mut(&mut self, id: ObjectId) -> &mut Signal {
        let ObjectKind::AbortSignal(signal) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        signal
    }

    pub(super) fn abort_reason(&self, signal: Option<ObjectId>) -> Option<Value> {
        signal.and_then(|id| self.signal(id).reason.clone())
    }

    pub(super) fn abort_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Controller | Method::Signal | Method::DomException => {
                Err(type_error("Illegal invocation without new").into())
            }
            Method::GetSignal | Method::AbortController => {
                let Value::Object(id) = receiver else {
                    return Err(type_error("AbortController receiver required").into());
                };
                let ObjectKind::AbortController(signal) = self.objects[id.0].kind else {
                    return Err(type_error("AbortController receiver required").into());
                };
                if matches!(method, Method::GetSignal) {
                    return Ok(Value::Object(signal));
                }
                if self.signal(signal).reason.is_none() {
                    let reason = self.default_abort_reason(first)?;
                    self.abort_signal(signal, reason, false);
                }
                Ok(Value::Undefined)
            }
            Method::Aborted | Method::Reason | Method::ThrowIfAborted => {
                let signal = self
                    .signal_id(receiver)?
                    .ok_or_else(|| type_error("AbortSignal receiver required"))?;
                let reason = self.abort_reason(Some(signal));
                match method {
                    Method::Aborted => Ok(Value::Boolean(reason.is_some())),
                    Method::Reason => Ok(reason.unwrap_or(Value::Undefined)),
                    _ => reason.map_or(Ok(Value::Undefined), |reason| Err(Fault::Throw(reason))),
                }
            }
            Method::StaticAbort => {
                let id = self.new_signal()?;
                self.signal_mut(id).reason = Some(self.default_abort_reason(first)?);
                Ok(Value::Object(id))
            }
            Method::Any => self.combine_signals(first).map(Value::Object),
            Method::Timeout => {
                let duration = self.as_number(first)?.trunc();
                if !duration.is_finite() || !(0.0..18446744073709551616.0).contains(&duration) {
                    return Err(type_error("Timeout must be an unsigned 64-bit integer").into());
                }
                let id = self.new_signal()?;
                self.schedule_abort_timeout(id, Duration::from_millis(duration as u64))?;
                Ok(Value::Object(id))
            }
        }
    }

    fn default_abort_reason(&mut self, reason: Value) -> RuntimeResult<Value> {
        if matches!(reason, Value::Undefined) {
            self.dom_exception("AbortError".into(), "The operation was aborted".into())
        } else {
            Ok(reason)
        }
    }

    fn combine_signals(&mut self, signals: Value) -> RuntimeResult<ObjectId> {
        let mut items = self.iterate(signals)?;
        let mut signals = Vec::new();
        while let Some(item) = items.next(self)? {
            signals.push(
                self.signal_id(item)?
                    .ok_or_else(|| type_error("AbortSignal required"))?,
            );
        }
        self.dependent_signal(&signals)
    }

    pub(super) fn dependent_signal(&mut self, signals: &[ObjectId]) -> RuntimeResult<ObjectId> {
        let id = self.new_signal()?;
        if let Some(reason) = signals
            .iter()
            .find_map(|signal| self.abort_reason(Some(*signal)))
        {
            self.signal_mut(id).reason = Some(reason);
            return Ok(id);
        }
        let mut sources = IndexSet::default();
        for &signal in signals {
            let parents = &self.signal(signal).sources;
            self.charge(1 + parents.len())?;
            let state = self.signal(signal);
            if state.sources.is_empty() {
                // A dependent signal without sources (AbortSignal.any([])) cannot abort.
                if !state.dependent {
                    sources.insert(signal);
                }
            } else {
                sources.extend(state.sources.iter().copied());
            }
        }
        for _ in &sources {
            self.allocate()?;
        }
        for &source in &sources {
            self.signal_mut(source).dependents.insert(id);
        }
        let state = self.signal_mut(id);
        state.sources = sources.into_iter().collect();
        state.dependent = true;
        Ok(id)
    }

    pub(super) fn abort_timeout(&mut self, signal: ObjectId) -> RuntimeResult<()> {
        let reason = self.dom_exception("TimeoutError".into(), "The operation timed out".into())?;
        self.abort_signal(signal, reason, true);
        Ok(())
    }

    fn abort_signal(&mut self, signal: ObjectId, reason: Value, task: bool) {
        self.signal_mut(signal).reason = Some(reason.clone());
        let dependents = std::mem::take(&mut self.signal_mut(signal).dependents);
        for &dependent in &dependents {
            self.signal_mut(dependent).reason = Some(reason.clone());
            let sources = std::mem::take(&mut self.signal_mut(dependent).sources);
            for source in sources {
                self.signal_mut(source).dependents.shift_remove(&dependent);
            }
        }
        for id in std::iter::once(signal).chain(dependents) {
            for subscription in std::mem::take(&mut self.signal_mut(id).subscriptions) {
                self.remove_abort_listener(&subscription);
            }
            self.abort_fetches(id, &reason);
            // Script-triggered abort is still a trusted event, but has no microtask checkpoint.
            self.dispatch_abort_event(id, task);
        }
    }
}

fn type_error(message: &'static str) -> Error {
    Error::new(ErrorKind::Type, message)
}
