use std::{collections::VecDeque, mem};

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult,
    Value, error_name,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    Species,
    Resolve,
    Reject,
    Then,
    Catch,
    Finally,
    All,
    AllSettled,
    AllKeyed,
    AllSettledKeyed,
    Any,
    Race,
    WithResolvers,
    Try,
    QueueMicrotask,
    Settle(ObjectId, bool),
    Capture(ObjectId),
    FinallyHandler(ObjectId, ObjectId, bool),
    Forward(ObjectId),
    Collect(ObjectId, bool),
}

#[derive(Debug)]
pub(super) enum State {
    Pending(Vec<Reaction>),
    Settled { rejected: bool, value: Value },
}

#[derive(Debug)]
pub(super) enum Internal {
    Resolution(Option<ObjectId>),
    Capture(Option<(Value, Value)>),
    Forward {
        value: Value,
        rejected: bool,
    },
    Collection {
        mode: Method,
        output: ObjectId,
        remaining: usize,
        // Keep this rare triple of Values out of every ObjectKind slot.
        capability: Box<Capability>,
    },
    Item(Option<(ObjectId, PropertyKey)>),
}

#[derive(Clone, Debug)]
pub(super) struct Capability {
    promise: Value,
    resolve: Value,
    reject: Value,
}

#[derive(Debug)]
pub(super) struct Reaction {
    fulfilled: Value,
    rejected: Value,
    next: Capability,
}

#[derive(Debug)]
enum Job {
    MutationObservers,
    Callback(Value),
    Thenable {
        promise: ObjectId,
        thenable: Value,
        then: Value,
    },
    Reaction {
        reaction: Reaction,
        rejected: bool,
        value: Value,
    },
}

#[derive(Default)]
pub(super) struct Host {
    queue: VecDeque<Job>,
    unhandled: Vec<(ObjectId, Value)>,
    running: bool,
}

impl Method {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Settle(id, _) | Self::Capture(id) | Self::Forward(id) | Self::Collect(id, _) => {
                mark.object(*id)
            }
            Self::FinallyHandler(handler, constructor, _) => {
                mark.object(*handler);
                mark.object(*constructor);
            }
            _ => {}
        }
    }
}

impl Capability {
    fn trace(&self, mark: &mut super::gc::Mark) {
        mark.value(&self.promise);
        mark.value(&self.resolve);
        mark.value(&self.reject);
    }
}

impl Reaction {
    fn trace(&self, mark: &mut super::gc::Mark) {
        mark.value(&self.fulfilled);
        mark.value(&self.rejected);
        self.next.trace(mark);
    }
}

impl State {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Pending(reactions) => {
                for reaction in reactions {
                    reaction.trace(mark);
                }
            }
            Self::Settled { value, .. } => mark.value(value),
        }
    }
}

impl Internal {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Resolution(promise) => {
                if let Some(id) = promise {
                    mark.object(*id);
                }
            }
            Self::Capture(values) => {
                if let Some((a, b)) = values {
                    mark.value(a);
                    mark.value(b);
                }
            }
            Self::Forward { value, .. } => mark.value(value),
            Self::Collection {
                output, capability, ..
            } => {
                mark.object(*output);
                capability.trace(mark);
            }
            Self::Item(entry) => {
                if let Some((id, _)) = entry {
                    mark.object(*id);
                }
            }
        }
    }
}

impl Job {
    fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::MutationObservers => {}
            Self::Callback(callback) => mark.value(callback),
            Self::Thenable {
                promise,
                thenable,
                then,
            } => {
                mark.object(*promise);
                mark.value(thenable);
                mark.value(then);
            }
            Self::Reaction {
                reaction, value, ..
            } => {
                reaction.trace(mark);
                mark.value(value);
            }
        }
    }
}

impl Host {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for (id, reason) in &self.unhandled {
            mark.object(*id);
            mark.value(reason);
        }
        for job in &self.queue {
            job.trace(mark);
        }
    }
}

impl Realm {
    pub(super) fn install_promises(&mut self) {
        let constructor = self.promise_builtin(Method::Constructor, "Promise", 1);
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(constructor, prototype);
        self.intrinsics.promise_constructor = Some(constructor);
        self.intrinsics.promise_prototype = Some(prototype);
        self.define_global("Promise", constructor);
        let species = self.promise_builtin(Method::Species, "get [Symbol.species]", 0);
        let key = self.symbol_key(super::symbols::WellKnown::Species);
        let mut getter = super::properties::Attributes::getter(Value::Object(species));
        getter.enumerable = false;
        self.objects[constructor.0]
            .properties
            .insert(key.clone(), Value::Undefined);
        self.objects[constructor.0].descriptors.insert(key, getter);

        for (owner, name, method, length) in [
            (constructor, "resolve", Method::Resolve, 1),
            (constructor, "reject", Method::Reject, 1),
            (constructor, "all", Method::All, 1),
            (constructor, "allSettled", Method::AllSettled, 1),
            (constructor, "allKeyed", Method::AllKeyed, 1),
            (constructor, "allSettledKeyed", Method::AllSettledKeyed, 1),
            (constructor, "any", Method::Any, 1),
            (constructor, "race", Method::Race, 1),
            (constructor, "withResolvers", Method::WithResolvers, 0),
            (constructor, "try", Method::Try, 1),
            (prototype, "then", Method::Then, 2),
            (prototype, "catch", Method::Catch, 1),
            (prototype, "finally", Method::Finally, 1),
        ] {
            let function = self.promise_builtin(method, name, length);
            self.install_builtin_method(owner, name, function);
        }
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("Promise".into()),
            super::properties::Attributes::data(false, false, true),
        );
        let queue_microtask = self.promise_builtin(Method::QueueMicrotask, "queueMicrotask", 1);
        self.define_global("queueMicrotask", queue_microtask);
    }

    fn promise_builtin(&mut self, method: Method, name: &str, length: u8) -> ObjectId {
        self.function_builtin(name, length, Native::Promise(method))
    }

    fn promise_function(&mut self, method: Method) -> RuntimeResult<Value> {
        self.allocate()?;
        let length = if matches!(method, Method::Capture(_)) {
            2
        } else {
            1
        };
        Ok(Value::Object(self.promise_builtin(method, "", length)))
    }

    pub(super) fn callable(&self, value: &Value) -> bool {
        let Value::Object(id) = value else {
            return false;
        };
        match &self.objects[id.0].kind {
            ObjectKind::DomCollection(super::dom::Collection::All(_))
            | ObjectKind::Function(_)
            | ObjectKind::BoundFunction(_)
            | ObjectKind::Native(_) => true,
            ObjectKind::Proxy { target, .. } => self.callable(&Value::Object(*target)),
            _ => false,
        }
    }

    pub(super) fn construct_promise(
        &mut self,
        constructor: ObjectId,
        executor: Value,
    ) -> RuntimeResult<Value> {
        if !self.callable(&executor) {
            return Err(Error::new(ErrorKind::Type, "Promise executor must be callable").into());
        }
        let promise = self.object(ObjectKind::Promise(State::Pending(Vec::new())))?;
        let prototype = self.read_property(&Value::Object(constructor), &"prototype".into())?;
        self.objects[promise.0].prototype = match prototype {
            Value::Object(id) => Some(id),
            _ => self.intrinsics.promise_prototype,
        };
        let (resolve, reject) = self.resolvers(promise)?;
        if let Err(fault) = self.call(executor, Value::Undefined, vec![resolve, reject.clone()]) {
            let reason = self.rejection_reason(fault)?;
            self.call(reject, Value::Undefined, vec![reason])?;
        }
        Ok(Value::Object(promise))
    }

    pub(super) fn resolvers(&mut self, promise: ObjectId) -> RuntimeResult<(Value, Value)> {
        let id = self.object(ObjectKind::PromiseInternal(Internal::Resolution(Some(
            promise,
        ))))?;
        Ok((
            self.promise_function(Method::Settle(id, false))?,
            self.promise_function(Method::Settle(id, true))?,
        ))
    }

    fn capability(&mut self, constructor: Value) -> RuntimeResult<Capability> {
        if constructor == Value::Object(self.intrinsics.promise_constructor.unwrap()) {
            let id = self.object(ObjectKind::Promise(State::Pending(Vec::new())))?;
            self.objects[id.0].prototype = self.intrinsics.promise_prototype;
            let (resolve, reject) = self.resolvers(id)?;
            return Ok(Capability {
                promise: Value::Object(id),
                resolve,
                reject,
            });
        }
        let capture = self.object(ObjectKind::PromiseInternal(Internal::Capture(None)))?;
        let executor = self.promise_function(Method::Capture(capture))?;
        let promise = self.construct(constructor, vec![executor])?;
        let ObjectKind::PromiseInternal(Internal::Capture(Some((resolve, reject)))) =
            &self.objects[capture.0].kind
        else {
            return Err(Error::new(
                ErrorKind::Type,
                "constructor did not provide Promise resolving functions",
            )
            .into());
        };
        if !self.callable(resolve) || !self.callable(reject) {
            return Err(Error::new(
                ErrorKind::Type,
                "Promise resolving functions must be callable",
            )
            .into());
        }
        Ok(Capability {
            promise,
            resolve: resolve.clone(),
            reject: reject.clone(),
        })
    }

    pub(super) fn host_promise(&mut self) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::Promise(State::Pending(Vec::new())))?;
        self.objects[id.0].prototype = self.intrinsics.promise_prototype;
        Ok(id)
    }

    pub(super) fn host_promise_then(
        &mut self,
        value: Value,
        fulfilled: Value,
    ) -> RuntimeResult<Value> {
        let source = self.host_promise()?;
        self.resolve_promise(source, value)?;
        let next = self.capability(Value::Object(self.intrinsics.promise_constructor.unwrap()))?;
        let result = next.promise.clone();
        self.add_reaction(
            source,
            Reaction {
                fulfilled,
                rejected: Value::Undefined,
                next,
            },
        )?;
        Ok(result)
    }

    pub(super) fn await_value(&mut self, value: Value, task: ObjectId) -> RuntimeResult<()> {
        use super::resumable::Method;
        let fulfilled = self.object(ObjectKind::Native(Native::Resumable(Method::Resume(
            task, false,
        ))))?;
        let rejected = self.object(ObjectKind::Native(Native::Resumable(Method::Resume(
            task, true,
        ))))?;
        self.react_to_host_value(value, Value::Object(fulfilled), Value::Object(rejected))
    }

    pub(super) fn react_to_host_value(
        &mut self,
        value: Value,
        fulfilled: Value,
        rejected: Value,
    ) -> RuntimeResult<()> {
        let constructor = Value::Object(self.intrinsics.promise_constructor.unwrap());
        let source = self.promise_resolve(constructor.clone(), value)?;
        let Value::Object(source) = source else {
            unreachable!()
        };
        self.observe_host_promise(source, fulfilled, rejected)
    }

    pub(super) fn observe_host_promise(
        &mut self,
        source: ObjectId,
        fulfilled: Value,
        rejected: Value,
    ) -> RuntimeResult<()> {
        let next = self.capability(Value::Object(self.intrinsics.promise_constructor.unwrap()))?;
        self.add_reaction(
            source,
            Reaction {
                fulfilled,
                rejected,
                next,
            },
        )
    }

    pub(super) fn settle_host_promise(
        &mut self,
        promise: ObjectId,
        result: RuntimeResult<Value>,
    ) -> RuntimeResult<()> {
        match result {
            Ok(value) => self.resolve_promise(promise, value),
            Err(fault) => {
                let reason = self.rejection_reason(fault)?;
                self.settle(promise, reason, true);
                Ok(())
            }
        }
    }

    pub(super) fn rejection_reason(&mut self, fault: Fault) -> RuntimeResult<Value> {
        match fault {
            Fault::Throw(value) => Ok(value),
            Fault::Error(error) if error.kind == ErrorKind::Limit => Err(Fault::Error(error)),
            Fault::Error(error) => self.error_object(error_name(error.kind), &error.message),
        }
    }

    pub(super) fn settle(&mut self, promise: ObjectId, value: Value, rejected: bool) {
        let ObjectKind::Promise(ref mut state) = self.objects[promise.0].kind else {
            unreachable!()
        };
        let State::Pending(reactions) = state else {
            return;
        };
        let reactions = mem::take(reactions);
        if rejected && reactions.is_empty() && self.dom.is_some() {
            self.promises.unhandled.push((promise, value.clone()));
        }
        *state = State::Settled {
            rejected,
            value: value.clone(),
        };
        self.promises
            .queue
            .extend(reactions.into_iter().map(|reaction| Job::Reaction {
                reaction,
                rejected,
                value: value.clone(),
            }));
    }

    fn resolve_promise(&mut self, promise: ObjectId, value: Value) -> RuntimeResult<()> {
        if value == Value::Object(promise) {
            let error = self.error_object("TypeError", "a Promise cannot resolve to itself")?;
            self.settle(promise, error, true);
        } else {
            if matches!(value, Value::Object(_)) {
                match self.read_property(&value, &"then".into()) {
                    Ok(then) if self.callable(&then) => {
                        return self.enqueue(Job::Thenable {
                            promise,
                            thenable: value,
                            then,
                        });
                    }
                    Ok(_) => {}
                    Err(fault) => {
                        let reason = self.rejection_reason(fault)?;
                        self.settle(promise, reason, true);
                        return Ok(());
                    }
                }
            }
            self.settle(promise, value, false);
        }
        Ok(())
    }

    fn enqueue(&mut self, job: Job) -> RuntimeResult<()> {
        self.allocate()?;
        self.promises.queue.push_back(job);
        Ok(())
    }

    fn add_reaction(&mut self, promise: ObjectId, reaction: Reaction) -> RuntimeResult<()> {
        self.promises.unhandled.retain(|(id, _)| *id != promise);
        self.allocate()?;
        let ObjectKind::Promise(state) = &mut self.objects[promise.0].kind else {
            unreachable!()
        };
        match state {
            State::Pending(reactions) => reactions.push(reaction),
            State::Settled { rejected, value } => self.promises.queue.push_back(Job::Reaction {
                reaction,
                rejected: *rejected,
                value: value.clone(),
            }),
        }
        Ok(())
    }

    pub(super) fn enqueue_mutation_observers(&mut self) -> RuntimeResult<()> {
        self.enqueue(Job::MutationObservers)
    }

    pub(super) fn discard_microtasks(&mut self) {
        #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
        {
            self.numeric_kernel = None;
        }
        self.reset_mutation_observer_notification();
        self.promises.queue.clear();
        self.promises.unhandled.clear();
        self.weak_refs.discard_jobs();
    }

    pub(super) fn microtask_checkpoint(&mut self) -> Vec<Error> {
        self.run_microtask_checkpoint(true)
    }

    pub(super) fn run_microtask_checkpoint(&mut self, limit_jobs: bool) -> Vec<Error> {
        if self.call_depth > 0 || self.promises.running {
            return Vec::new();
        }
        if let Err(fault) = self
            .run_custom_element_reactions()
            .and_then(|()| self.schedule_mutation_observers())
        {
            self.discard_microtasks();
            return vec![self.public_error(fault)];
        }
        self.promises.running = true;
        self.poll_atomic_waits();
        let mut errors = Vec::new();
        loop {
            // Cleanup is deferred past collection and behind ordinary promise
            // jobs, including jobs enqueued by another cleanup callback.
            let result = if let Some(job) = self.promises.queue.pop_front() {
                if limit_jobs {
                    self.cap_task_budget();
                }
                self.charge(1).and_then(|()| self.run_job(job))
            } else if self
                .dom
                .as_ref()
                .is_some_and(|d| d.platform_events_pending())
            {
                self.charge(1).and_then(|()| self.flush_platform_events())
            } else if let Some((promise, reason)) = self.promises.unhandled.pop() {
                self.charge(1).map(|()| {
                    self.fire_event(
                        ObjectId::GLOBAL,
                        "unhandledrejection",
                        false,
                        None,
                        &[("promise", Value::Object(promise)), ("reason", reason)],
                        true,
                    );
                })
            } else if let Some(id) = self.weak_refs.pending.pop_front() {
                self.charge(1)
                    .and_then(|()| self.run_finalization_cleanup(id))
            } else {
                break;
            };
            if let Err(fault) = result {
                let error = self.public_error(fault);
                let abort = error.kind == ErrorKind::Limit;
                errors.push(error);
                if abort {
                    self.discard_microtasks();
                    break;
                }
            }
        }
        self.promises.running = false;
        #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
        {
            self.numeric_kernel = None;
        }
        self.weak_refs.clear_kept();
        self.maybe_collect();
        errors
    }

    fn run_job(&mut self, job: Job) -> RuntimeResult<()> {
        match job {
            Job::MutationObservers => self.notify_mutation_observers()?,
            Job::Callback(callback) => {
                self.call(callback, Value::Undefined, vec![])?;
            }
            Job::Thenable {
                promise,
                thenable,
                then,
            } => {
                let (resolve, reject) = self.resolvers(promise)?;
                if let Err(fault) = self.call(then, thenable, vec![resolve, reject.clone()]) {
                    let reason = self.rejection_reason(fault)?;
                    self.call(reject, Value::Undefined, vec![reason])?;
                }
            }
            Job::Reaction {
                reaction,
                rejected,
                value,
            } => {
                let handler = if rejected {
                    reaction.rejected
                } else {
                    reaction.fulfilled
                };
                let (settle, result) = if self.callable(&handler) {
                    match self.call(handler, Value::Undefined, vec![value]) {
                        Ok(value) => (reaction.next.resolve, value),
                        Err(fault) => (reaction.next.reject, self.rejection_reason(fault)?),
                    }
                } else if rejected {
                    (reaction.next.reject, value)
                } else {
                    (reaction.next.resolve, value)
                };
                self.call(settle, Value::Undefined, vec![result])?;
            }
        }
        Ok(())
    }

    fn promise_resolve(&mut self, constructor: Value, value: Value) -> RuntimeResult<Value> {
        if !matches!(constructor, Value::Object(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                "Promise.resolve receiver must be an object",
            )
            .into());
        }
        if matches!(&value, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::Promise(_)))
            && self.read_property(&value, &"constructor".into())? == constructor
        {
            return Ok(value);
        }
        let result = self.capability(constructor)?;
        self.call(result.resolve, Value::Undefined, vec![value])?;
        Ok(result.promise)
    }

    fn invoke_then(&mut self, receiver: Value, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let then = self.read_property(&receiver, &"then".into())?;
        self.call(then, receiver, arguments)
    }

    fn promise_species(&mut self, receiver: &Value) -> RuntimeResult<Value> {
        let constructor = self.read_property(receiver, &"constructor".into())?;
        if !matches!(constructor, Value::Undefined | Value::Object(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                "Promise constructor property must be an object",
            )
            .into());
        }
        if let Value::Object(_) = constructor {
            let species = self.read_property(
                &constructor,
                &self.symbol_key(super::symbols::WellKnown::Species),
            )?;
            if !species.nullish() {
                if let Value::Object(id) = species
                    && self.is_constructible(id)?
                {
                    return Ok(species);
                }
                return Err(
                    Error::new(ErrorKind::Type, "Promise species must be a constructor").into(),
                );
            }
        }
        Ok(Value::Object(self.intrinsics.promise_constructor.unwrap()))
    }

    pub(super) fn promise_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let first = || arguments.first().cloned().unwrap_or(Value::Undefined);
        let second = || arguments.get(1).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Species => Ok(receiver),
            Method::Constructor => Err(Error::new(ErrorKind::Type, "Promise requires new").into()),
            Method::Resolve => self.promise_resolve(receiver, first()),
            Method::Reject => {
                let result = self.capability(receiver)?;
                self.call(result.reject, Value::Undefined, vec![first()])?;
                Ok(result.promise)
            }
            Method::Then => {
                let Value::Object(promise) = receiver else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Promise.then receiver must be a Promise",
                    )
                    .into());
                };
                if !matches!(self.objects[promise.0].kind, ObjectKind::Promise(_)) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Promise.then receiver must be a Promise",
                    )
                    .into());
                }
                let constructor = self.promise_species(&receiver)?;
                let next = self.capability(constructor)?;
                let result = next.promise.clone();
                self.add_reaction(
                    promise,
                    Reaction {
                        fulfilled: first(),
                        rejected: second(),
                        next,
                    },
                )?;
                Ok(result)
            }
            Method::Catch => self.invoke_then(receiver, vec![Value::Undefined, first()]),
            Method::Finally => {
                if !matches!(receiver, Value::Object(_)) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Promise.finally receiver must be an object",
                    )
                    .into());
                }
                let Value::Object(constructor) = self.promise_species(&receiver)? else {
                    unreachable!()
                };
                let handler = first();
                let callbacks = match handler {
                    Value::Object(id) if self.callable(&handler) => vec![
                        self.promise_function(Method::FinallyHandler(id, constructor, false))?,
                        self.promise_function(Method::FinallyHandler(id, constructor, true))?,
                    ],
                    _ => vec![handler.clone(), handler],
                };
                self.invoke_then(receiver, callbacks)
            }
            Method::All
            | Method::AllSettled
            | Method::AllKeyed
            | Method::AllSettledKeyed
            | Method::Any
            | Method::Race => self.combine(method, receiver, first()),
            Method::WithResolvers => {
                let capability = self.capability(receiver)?;
                let result = self.object(ObjectKind::Ordinary)?;
                self.create_data_property(result, "promise".into(), capability.promise)?;
                self.create_data_property(result, "resolve".into(), capability.resolve)?;
                self.create_data_property(result, "reject".into(), capability.reject)?;
                Ok(Value::Object(result))
            }
            Method::Try => {
                let result = self.capability(receiver)?;
                let called = self.call(
                    first(),
                    Value::Undefined,
                    arguments.into_iter().skip(1).collect(),
                );
                match called {
                    Ok(value) => {
                        self.call(result.resolve, Value::Undefined, vec![value])?;
                    }
                    Err(fault) => {
                        let reason = self.rejection_reason(fault)?;
                        self.call(result.reject, Value::Undefined, vec![reason])?;
                    }
                }
                Ok(result.promise)
            }
            Method::QueueMicrotask => {
                let callback = first();
                if !self.callable(&callback) {
                    return Err(
                        Error::new(ErrorKind::Type, "queueMicrotask requires a callback").into(),
                    );
                }
                self.enqueue(Job::Callback(callback))?;
                Ok(Value::Undefined)
            }
            Method::Settle(id, rejected) => {
                let ObjectKind::PromiseInternal(Internal::Resolution(promise)) =
                    &mut self.objects[id.0].kind
                else {
                    unreachable!()
                };
                if let Some(promise) = promise.take() {
                    let value = first();
                    if rejected {
                        self.settle(promise, value, true);
                    } else {
                        self.resolve_promise(promise, value)?;
                    }
                }
                Ok(Value::Undefined)
            }
            Method::Capture(id) => {
                let ObjectKind::PromiseInternal(Internal::Capture(slot)) =
                    &mut self.objects[id.0].kind
                else {
                    unreachable!()
                };
                if slot.as_ref().is_some_and(|(resolve, reject)| {
                    *resolve != Value::Undefined || *reject != Value::Undefined
                }) {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Promise capability executor was called twice",
                    )
                    .into());
                }
                *slot = Some((first(), second()));
                Ok(Value::Undefined)
            }
            Method::FinallyHandler(handler, constructor, rejected) => {
                let value = self.call(Value::Object(handler), Value::Undefined, vec![])?;
                let wait = self.promise_resolve(Value::Object(constructor), value)?;
                let forward = self.object(ObjectKind::PromiseInternal(Internal::Forward {
                    value: first(),
                    rejected,
                }))?;
                let forward = self.promise_function(Method::Forward(forward))?;
                self.invoke_then(wait, vec![forward])
            }
            Method::Forward(id) => {
                let ObjectKind::PromiseInternal(Internal::Forward { value, rejected }) =
                    &self.objects[id.0].kind
                else {
                    unreachable!()
                };
                if *rejected {
                    Err(Fault::Throw(value.clone()))
                } else {
                    Ok(value.clone())
                }
            }
            Method::Collect(id, rejected) => {
                self.collect_result(id, first(), rejected)?;
                Ok(Value::Undefined)
            }
        }
    }

    fn register_collection_item(
        &mut self,
        collection: ObjectId,
        key: PropertyKey,
        promise: Value,
    ) -> RuntimeResult<()> {
        let slot = self.object(ObjectKind::PromiseInternal(Internal::Item(Some((
            collection, key,
        )))))?;
        let ObjectKind::PromiseInternal(Internal::Collection {
            mode,
            remaining,
            capability,
            ..
        }) = &mut self.objects[collection.0].kind
        else {
            unreachable!()
        };
        *remaining += 1;
        let on_fulfilled = matches!(mode, Method::Any).then(|| capability.resolve.clone());
        let on_rejected =
            matches!(mode, Method::All | Method::AllKeyed).then(|| capability.reject.clone());
        let fulfilled = match on_fulfilled {
            Some(callback) => callback,
            None => self.promise_function(Method::Collect(slot, false))?,
        };
        let rejected = match on_rejected {
            Some(callback) => callback,
            None => self.promise_function(Method::Collect(slot, true))?,
        };
        self.invoke_then(promise, vec![fulfilled, rejected])?;
        Ok(())
    }

    fn new_collection(
        &mut self,
        mode: Method,
        output: ObjectId,
        capability: &Capability,
    ) -> RuntimeResult<ObjectId> {
        self.object(ObjectKind::PromiseInternal(Internal::Collection {
            mode,
            output,
            remaining: 1,
            capability: Box::new(capability.clone()),
        }))
    }

    fn combine(
        &mut self,
        method: Method,
        constructor: Value,
        input: Value,
    ) -> RuntimeResult<Value> {
        let capability = self.capability(constructor.clone())?;
        let registered = (|| {
            let resolve = self.read_property(&constructor, &"resolve".into())?;
            if !self.callable(&resolve) {
                return Err(
                    Error::new(ErrorKind::Type, "constructor.resolve must be callable").into(),
                );
            }
            if matches!(method, Method::AllKeyed | Method::AllSettledKeyed) {
                let Value::Object(object) = input else {
                    return Err(
                        Error::new(ErrorKind::Type, "expected an object of promises").into(),
                    );
                };
                let keys = self.own_keys(object, false)?;
                let output = self.object(ObjectKind::Ordinary)?;
                self.objects[output.0].prototype = None;
                let collection = self.new_collection(method, output, &capability)?;
                for key in keys {
                    if self.own_property_enumerability(object, &key)? != Some(true) {
                        continue;
                    }
                    let item = self.read_property(&input, &key)?;
                    // Reserve keys in input order, independent of settlement order.
                    self.create_data_property(output, key.clone(), Value::Undefined)?;
                    let promise = self.call(resolve.clone(), constructor.clone(), vec![item])?;
                    self.register_collection_item(collection, key, promise)?;
                }
                return self.collection_item_finished(collection);
            }
            let mut items = self.iterate(input)?;
            let mut done = false;
            let performed: RuntimeResult<()> = (|| {
                if matches!(method, Method::Race) {
                    while let Some(item) = items.next(self).inspect_err(|_| done = true)? {
                        let promise =
                            self.call(resolve.clone(), constructor.clone(), vec![item])?;
                        self.invoke_then(
                            promise,
                            vec![capability.resolve.clone(), capability.reject.clone()],
                        )?;
                    }
                    done = true;
                    return Ok(());
                }
                let output = self.object(ObjectKind::Array(0))?;
                let collection = self.new_collection(method, output, &capability)?;
                let mut index = 0_usize;
                while let Some(item) = items.next(self).inspect_err(|_| done = true)? {
                    let promise = self.call(resolve.clone(), constructor.clone(), vec![item])?;
                    self.register_collection_item(
                        collection,
                        index.to_string().as_str().into(),
                        promise,
                    )?;
                    index += 1;
                }
                done = true;
                self.collection_item_finished(collection)
            })();
            if performed.is_err() && !done {
                // IteratorClose preserves the original JavaScript exception,
                // even if getting/calling return throws. IteratorStepValue
                // failures have already marked the iterator done above. Host
                // resource limits must still abort execution rather than
                // become an ordinary promise rejection.
                if let Err(Fault::Error(error)) = items.close(self)
                    && error.kind == ErrorKind::Limit
                {
                    return Err(Fault::Error(error));
                }
            }
            performed
        })();
        if let Err(fault) = registered {
            let reason = self.rejection_reason(fault)?;
            self.call(capability.reject, Value::Undefined, vec![reason])?;
        }
        Ok(capability.promise)
    }

    fn collect_result(
        &mut self,
        id: ObjectId,
        mut value: Value,
        rejected: bool,
    ) -> RuntimeResult<()> {
        let ObjectKind::PromiseInternal(Internal::Item(slot)) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        let Some((collection, key)) = slot.take() else {
            return Ok(());
        };
        let ObjectKind::PromiseInternal(Internal::Collection { mode, output, .. }) =
            &self.objects[collection.0].kind
        else {
            unreachable!()
        };
        let (mode, output) = (*mode, *output);
        if matches!(mode, Method::AllSettled | Method::AllSettledKeyed) {
            let record = self.object(ObjectKind::Ordinary)?;
            let status = if rejected { "rejected" } else { "fulfilled" };
            self.create_data_property(record, "status".into(), Value::String(status.into()))?;
            self.create_data_property(
                record,
                if rejected { "reason" } else { "value" }.into(),
                value,
            )?;
            value = Value::Object(record);
        }
        self.create_data_property(output, key, value)?;
        self.collection_item_finished(collection)
    }

    fn collection_item_finished(&mut self, collection: ObjectId) -> RuntimeResult<()> {
        let ObjectKind::PromiseInternal(Internal::Collection {
            mode,
            output,
            remaining,
            capability,
        }) = &mut self.objects[collection.0].kind
        else {
            unreachable!()
        };
        *remaining -= 1;
        if *remaining == 0 {
            let (mode, output, capability) = (*mode, *output, (**capability).clone());
            self.finish_collection(mode, output, capability)?;
        }
        Ok(())
    }

    fn finish_collection(
        &mut self,
        mode: Method,
        output: ObjectId,
        capability: Capability,
    ) -> RuntimeResult<()> {
        let (settle, value) = if matches!(mode, Method::Any) {
            (
                capability.reject,
                self.aggregate_error(output, "All promises were rejected")?,
            )
        } else {
            (capability.resolve, Value::Object(output))
        };
        self.call(settle, Value::Undefined, vec![value])?;
        Ok(())
    }

    fn aggregate_error(&mut self, errors: ObjectId, message: &str) -> RuntimeResult<Value> {
        let value = self.error_object("AggregateError", message)?;
        if let Value::Object(id) = value {
            self.error_field(id, "errors", Value::Object(errors));
        }
        Ok(value)
    }
}
