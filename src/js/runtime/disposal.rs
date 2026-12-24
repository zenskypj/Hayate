//! Explicit resource management. The pending records and the continuation
//! live on the heap so asynchronous disposal can cross a collection.
use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, gc::Mark,
    properties::Attributes, symbols::WellKnown,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Sync,
    Async,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Declaration,
    Constructor(ObjectId),
    Disposed,
    Use,
    Adopt,
    Defer,
    Move(ObjectId),
    Dispose,
    Resume(ObjectId, bool),
}

impl Method {
    pub(super) fn trace(&self, mark: &mut Mark) {
        match self {
            Self::Constructor(id) | Self::Move(id) | Self::Resume(id, _) => mark.object(*id),
            _ => {}
        }
    }
}

#[derive(Debug)]
struct Resource {
    callback: Value,
    receiver: Value,
    argument: Option<Value>,
    sync_fallback: bool,
}

#[derive(Debug)]
pub(super) struct Stack {
    kind: Kind,
    disposed: bool,
    resources: Vec<Resource>,
    // A nullish asynchronous resource requires at least one Await, even
    // when there are no user-supplied callbacks.
    needs_await: bool,
    promise: Option<ObjectId>,
    error: Option<Value>,
}

impl Stack {
    pub(super) fn trace(&self, mark: &mut Mark) {
        for entry in &self.resources {
            mark.value(&entry.callback);
            mark.value(&entry.receiver);
            if let Some(argument) = &entry.argument {
                mark.value(argument);
            }
        }
        if let Some(promise) = self.promise {
            mark.object(promise);
        }
        if let Some(error) = &self.error {
            mark.value(error);
        }
    }
}

impl Realm {
    pub(super) fn install_disposable_stacks(&mut self) {
        use Method::*;
        let intrinsic =
            self.function_builtin("resource", 1, Native::Disposable(Kind::Sync, Declaration));
        self.scopes[self.intrinsics.scope].bindings.insert(
            "\0resource".to_owned(),
            super::Binding {
                value: Some(Value::Object(intrinsic)),
                kind: super::BindingKind::Const,
                deletable: false,
                enumerable: false,
            },
        );
        for (kind, name, dispose, symbol) in [
            (Kind::Sync, "DisposableStack", "dispose", WellKnown::Dispose),
            (
                Kind::Async,
                "AsyncDisposableStack",
                "disposeAsync",
                WellKnown::AsyncDispose,
            ),
        ] {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let native = |method| Native::Disposable(kind, method);
            let constructor = self.function_builtin(name, 0, native(Constructor(prototype)));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            self.symbol_property(
                prototype,
                self.symbol_key(WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            let getter = self.function_builtin("get disposed", 0, native(Disposed));
            self.define_accessor(prototype, "disposed", Value::Object(getter), None, false);
            for (key, arity, method) in [
                ("use", 1, Use),
                ("adopt", 2, Adopt),
                ("defer", 1, Defer),
                ("move", 0, Move(prototype)),
                (dispose, 0, Dispose),
            ] {
                let function = self.function_builtin(key, arity, native(method));
                self.install_builtin_method(prototype, key, function);
                if matches!(method, Dispose) {
                    self.symbol_property(
                        prototype,
                        self.symbol_key(symbol),
                        Value::Object(function),
                        Attributes::data(true, false, true),
                    );
                }
            }
        }
    }

    pub(super) fn new_disposable_stack(
        &mut self,
        kind: Kind,
        prototype: ObjectId,
    ) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::Disposable(Box::new(Stack {
            kind,
            disposed: false,
            resources: vec![],
            needs_await: false,
            promise: None,
            error: None,
        })))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(id)
    }

    fn disposal_stack(&mut self, id: ObjectId) -> &mut Stack {
        let ObjectKind::Disposable(stack) = &mut self.objects[id.0].kind else {
            unreachable!("the receiver has been checked")
        };
        stack
    }

    fn stack_receiver(&self, receiver: Value, kind: Kind) -> RuntimeResult<ObjectId> {
        if let Value::Object(id) = receiver
            && let ObjectKind::Disposable(stack) = &self.objects[id.0].kind
            && stack.kind == kind
        {
            return Ok(id);
        }
        Err(Error::new(ErrorKind::Type, "invalid disposable stack receiver").into())
    }

    pub(super) fn disposable_native(
        &mut self,
        kind: Kind,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Method::*;
        let first = arguments.first().cloned().unwrap_or(Value::Undefined);
        match method {
            Declaration => {
                if let Value::Boolean(asynchronous) = first {
                    let kind = if asynchronous {
                        Kind::Async
                    } else {
                        Kind::Sync
                    };
                    return self
                        .new_disposable_stack(kind, ObjectId::GLOBAL)
                        .map(Value::Object);
                }
                let Value::Object(id) = first else {
                    return Err(Error::new(ErrorKind::Type, "invalid resource scope").into());
                };
                let ObjectKind::Disposable(stack) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "invalid resource scope").into());
                };
                let kind = stack.kind;
                if arguments.len() == 3 {
                    self.save_disposal_error(id, arguments[1].clone())?;
                    return Ok(Value::Undefined);
                }
                let op = if arguments.len() == 1 { Dispose } else { Use };
                return self.disposable_native(
                    kind,
                    op,
                    first,
                    arguments.into_iter().skip(1).collect(),
                );
            }
            Constructor(_) => {
                return Err(Error::new(ErrorKind::Type, "disposable stacks require new").into());
            }
            Resume(id, rejected) => {
                if rejected {
                    self.save_disposal_error(id, first)?;
                }
                return self.run_disposers(id);
            }
            Dispose if kind == Kind::Async => {
                let promise = self.host_promise()?;
                match self.stack_receiver(receiver, kind) {
                    Err(fault) => self.settle_host_promise(promise, Err(fault))?,
                    Ok(id) if self.disposal_stack(id).disposed => {
                        self.settle(promise, Value::Undefined, false);
                    }
                    Ok(id) => {
                        let stack = self.disposal_stack(id);
                        stack.disposed = true;
                        stack.promise = Some(promise);
                        self.run_disposers(id)?;
                    }
                }
                return Ok(Value::Object(promise));
            }
            _ => {}
        }
        let id = self.stack_receiver(receiver, kind)?;
        let stack = self.disposal_stack(id);
        if matches!(method, Disposed) {
            return Ok(Value::Boolean(stack.disposed));
        }
        if stack.disposed {
            if matches!(method, Dispose) {
                return Ok(Value::Undefined);
            }
            return Err(Error::new(ErrorKind::Reference, "stack is already disposed").into());
        }
        match method {
            Dispose => {
                stack.disposed = true;
                self.run_disposers(id)
            }
            Move(prototype) => {
                let new = self.new_disposable_stack(kind, prototype)?;
                let stack = self.disposal_stack(id);
                stack.disposed = true;
                let resources = std::mem::take(&mut stack.resources);
                let needs_await = stack.needs_await;
                let moved = self.disposal_stack(new);
                moved.resources = resources;
                moved.needs_await = needs_await;
                Ok(Value::Object(new))
            }
            Adopt | Defer => {
                let adopt = matches!(method, Adopt);
                let callback = arguments
                    .get(usize::from(adopt))
                    .cloned()
                    .unwrap_or(Value::Undefined);
                if !self.callable(&callback) {
                    return Err(Error::new(ErrorKind::Type, "disposer must be callable").into());
                }
                self.allocate()?;
                self.disposal_stack(id).resources.push(Resource {
                    callback,
                    receiver: Value::Undefined,
                    argument: adopt.then(|| first.clone()),
                    sync_fallback: false,
                });
                Ok(if adopt { first } else { Value::Undefined })
            }
            Use => {
                if first.nullish() {
                    stack.needs_await = kind == Kind::Async;
                    return Ok(first);
                }
                if !matches!(first, Value::Object(_)) {
                    return Err(Error::new(ErrorKind::Type, "resource must be an object").into());
                }
                let mut callback = Value::Undefined;
                if kind == Kind::Async {
                    callback =
                        self.read_property(&first, &self.symbol_key(WellKnown::AsyncDispose))?;
                }
                let sync_fallback = kind == Kind::Async && callback.nullish();
                if callback.nullish() {
                    callback = self.read_property(&first, &self.symbol_key(WellKnown::Dispose))?;
                }
                if !self.callable(&callback) {
                    return Err(Error::new(ErrorKind::Type, "resource is not disposable").into());
                }
                self.allocate()?;
                self.disposal_stack(id).resources.push(Resource {
                    callback,
                    receiver: first.clone(),
                    argument: None,
                    sync_fallback,
                });
                Ok(first)
            }
            _ => unreachable!(),
        }
    }

    fn save_disposal_error(&mut self, id: ObjectId, error: Value) -> RuntimeResult<()> {
        let error = match self.disposal_stack(id).error.take() {
            None => error,
            Some(previous) => self.construct_error("SuppressedError", vec![error, previous])?,
        };
        self.disposal_stack(id).error = Some(error);
        Ok(())
    }

    fn run_disposers(&mut self, id: ObjectId) -> RuntimeResult<Value> {
        loop {
            self.charge(1)?;
            let stack = self.disposal_stack(id);
            let asynchronous = stack.kind == Kind::Async;
            let result = if let Some(resource) = stack.resources.pop() {
                let called = self.call(
                    resource.callback,
                    resource.receiver,
                    resource.argument.into_iter().collect(),
                );
                if resource.sync_fallback {
                    // The asynchronous wrapper around Symbol.dispose ignores
                    // a successful return value and turns throws into rejections.
                    let promise = self.host_promise()?;
                    self.settle_host_promise(promise, called.map(|_| Value::Undefined))?;
                    Ok(Value::Object(promise))
                } else {
                    called
                }
            } else if stack.needs_await {
                Ok(Value::Undefined)
            } else {
                let error = stack.error.take();
                stack.resources = Vec::new();
                if let Some(promise) = stack.promise.take() {
                    let rejected = error.is_some();
                    self.settle(promise, error.unwrap_or(Value::Undefined), rejected);
                    return Ok(Value::Undefined);
                }
                return error.map_or(Ok(Value::Undefined), |value| Err(Fault::Throw(value)));
            };
            let result = match result {
                Ok(value) if asynchronous => {
                    self.disposal_stack(id).needs_await = false;
                    let resume = |realm: &mut Self, rejected| {
                        realm
                            .object(ObjectKind::Native(Native::Disposable(
                                Kind::Async,
                                Method::Resume(id, rejected),
                            )))
                            .map(Value::Object)
                    };
                    let fulfilled = resume(self, false)?;
                    let rejected = resume(self, true)?;
                    self.react_to_host_value(value, fulfilled, rejected)
                }
                Ok(_) => continue,
                Err(fault) => Err(fault),
            };
            match result {
                Ok(()) => return Ok(Value::Undefined),
                Err(fault) => {
                    let error = self.rejection_reason(fault)?;
                    self.save_disposal_error(id, error)?;
                }
            }
        }
    }
}
