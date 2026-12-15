//! Resumable function bodies share ordinary scopes and support generators and async functions.
mod bindings;

use std::{collections::VecDeque, sync::Arc};

use super::{
    Completion, Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Operand, PropertyKey, Realm,
    Reference, RuntimeResult, ScopeId, Value, error_name,
    iterators::Iterator as JsIterator,
    parser::{
        BindingKind, Expr, Function, FunctionKind, IterationTarget, ParameterPattern, Property,
        Stmt, Suspension,
    },
    symbols::WellKnown,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Async(GeneratorOperation),
    Sync(GeneratorOperation),
    Resume(ObjectId, bool),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum GeneratorOperation {
    Next,
    Return,
    Throw,
}

#[derive(Debug)]
enum Resume {
    Ignore,
    Return,
    Binding(ScopeId, BindingKind, ParameterPattern),
    Branch(ScopeId, Box<Stmt>, Option<Box<Stmt>>),
    LoopTest,
    ForOf {
        outer: ScopeId,
        target: IterationTarget,
        body: Arc<[Stmt]>,
        labels: Vec<u32>,
        awaiting: bool,
        enumerate: bool,
    },
    AsyncIteratorResult,
    AsyncIterationItem,
    Throw,
}

#[derive(Debug)]
enum Phase {
    Yield,
    Return,
}

#[derive(Debug)]
struct List {
    scope: ScopeId,
    body: Arc<[Stmt]>,
    statement: usize,
    binding: usize,
    switch_body: bool,
}

#[derive(Debug)]
struct Task {
    stack: Vec<List>,
    resume: Resume,
    phase: Option<Phase>,
    handlers: Vec<Handler>,
    expressions: Vec<ExpressionFrame>,
    loops: Vec<LoopState>,
    delegate: Option<JsIterator>,
    kind: FunctionKind,
}

#[derive(Debug)]
struct LoopState {
    depth: usize,
    outer: ScopeId,
    scope: ScopeId,
    condition: Option<Expr>,
    update: Option<Expr>,
    body: Arc<[Stmt]>,
    bindings: Vec<String>,
    passed_body: bool,
    skip_first_test: bool,
    labels: Vec<u32>,
    resuming_update: bool,
    iteration: Option<(IterationTarget, JsIterator)>,
    enumeration: Option<(IterationTarget, super::for_in::Enumeration)>,
    /// `Some(true)` for an async iterator, `Some(false)` for a synchronous
    /// iterable consumed by `for await`, `None` for a plain `for of`.
    iteration_async: Option<bool>,
    /// The iterator result object waiting to be inspected by `advance_loop`.
    iteration_result: Option<Value>,
    /// The awaited iteration value waiting to be bound by `advance_loop`.
    iteration_pending: Option<Value>,
}

#[derive(Debug)]
enum ExpressionFrame {
    Suspend(Suspension),
    AsyncDelegateNext(JsIterator, bool, GeneratorOperation),
    AsyncDelegateResult(JsIterator, bool, GeneratorOperation),
    MissingDelegateThrow,
    Bind(Box<bindings::Binding>),
    Sequence(ScopeId, std::vec::IntoIter<Expr>),
    ArrayElement(ArrayLiteral, bool),
    PropertyName(ObjectLiteral, Box<Property>),
    PropertyValue(ObjectLiteral, Option<PropertyKey>),
    Assignment(Reference, super::parser::AssignmentMode),
    AssignmentPattern(ScopeId, Box<Expr>),
    Unary(&'static str),
    Import(ScopeId, super::parser::ImportPhase, Option<Box<Expr>>),
    ImportOptions(ScopeId, super::parser::ImportPhase, Value),
    PrivateIn(ScopeId, String),
    Callee(ScopeId, Vec<Expr>, usize),
    Construct(ScopeId, Vec<Expr>, usize),
    Heritage(ScopeId, Box<super::parser::Class>),
    MemberBase(ScopeId, Box<Expr>, usize, Option<(Vec<Expr>, usize)>),
    MemberKey(ScopeId, Value, usize, Option<(Vec<Expr>, usize)>),
    Argument(Call, bool),
    Right(ScopeId, &'static str, Box<Expr>),
    Binary(&'static str, Value),
    Branch(ScopeId, Box<Expr>, Box<Expr>),
}

#[derive(Debug)]
struct ArrayLiteral {
    scope: ScopeId,
    array: ObjectId,
    index: u32,
    remaining: std::vec::IntoIter<Option<Expr>>,
}

#[derive(Debug)]
struct ObjectLiteral {
    scope: ScopeId,
    object: ObjectId,
    remaining: std::vec::IntoIter<(Expr, Property)>,
}

#[derive(Debug)]
struct Call {
    scope: ScopeId,
    callee: Operand,
    construct: bool,
    function: Value,
    remaining: std::vec::IntoIter<Expr>,
    values: Vec<Value>,
    offset: usize,
}

enum ExpressionProgress {
    Ready(Value),
    Paused(Step),
}

#[derive(Debug)]
struct Handler {
    depth: usize,
    scope: ScopeId,
    catch: Option<(Option<ParameterPattern>, Arc<[Stmt]>)>,
    finally: Option<Arc<[Stmt]>>,
    pending: Option<RuntimeResult<Option<Value>>>,
}

#[derive(Debug)]
pub(super) struct State {
    task: Option<Task>,
    pending: VecDeque<(ObjectId, Value, GeneratorOperation)>,
    kind: FunctionKind,
    active: bool,
    started: bool,
    complete: bool,
}

impl State {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(task) = &self.task {
            task.trace(mark);
        }
        for (object, value, _) in &self.pending {
            mark.object(*object);
            mark.value(value);
        }
    }
}

impl Task {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for list in &self.stack {
            mark.scope(list.scope);
        }
        self.resume.trace(mark);
        for handler in &self.handlers {
            handler.trace(mark);
        }
        for frame in &self.expressions {
            frame.trace(mark);
        }
        for state in &self.loops {
            state.trace(mark);
        }
        if let Some(iterator) = &self.delegate {
            mark.object(iterator.object);
            mark.value(&iterator.next);
        }
    }
}

impl Resume {
    fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Binding(scope, _, _) | Self::Branch(scope, _, _) => mark.scope(*scope),
            Self::ForOf { outer, .. } => mark.scope(*outer),
            _ => {}
        }
    }
}

impl LoopState {
    fn trace(&self, mark: &mut super::gc::Mark) {
        mark.scope(self.outer);
        mark.scope(self.scope);
        if let Some((_, keys)) = &self.enumeration
            && let Some(id) = keys.object
        {
            mark.object(id);
        }
        if let Some((_, iterator)) = &self.iteration {
            mark.object(iterator.object);
            mark.value(&iterator.next);
        }
        for value in [&self.iteration_result, &self.iteration_pending]
            .into_iter()
            .flatten()
        {
            mark.value(value);
        }
    }
}

impl ExpressionFrame {
    fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Sequence(scope, _)
            | Self::AssignmentPattern(scope, _)
            | Self::Import(scope, ..)
            | Self::PrivateIn(scope, _)
            | Self::Construct(scope, _, _)
            | Self::Heritage(scope, _)
            | Self::Callee(scope, _, _)
            | Self::MemberBase(scope, _, _, _)
            | Self::Right(scope, _, _)
            | Self::Branch(scope, _, _) => mark.scope(*scope),
            Self::ImportOptions(scope, _, specifier) => {
                mark.scope(*scope);
                mark.value(specifier);
            }
            Self::ArrayElement(literal, _) => {
                mark.scope(literal.scope);
                mark.object(literal.array);
            }
            Self::PropertyName(literal, _) | Self::PropertyValue(literal, _) => {
                mark.scope(literal.scope);
                mark.object(literal.object);
                if let Self::PropertyValue(_, Some(key)) = self {
                    mark.property_key(key)
                }
            }
            Self::AsyncDelegateNext(iterator, ..) | Self::AsyncDelegateResult(iterator, ..) => {
                mark.object(iterator.object);
                mark.value(&iterator.next);
            }
            Self::Bind(state) => state.trace(mark),
            Self::Assignment(reference, _) => reference.trace(mark),
            Self::MemberKey(_, value, _, _) | Self::Binary(_, value) => mark.value(value),
            Self::Argument(call, _) => call.trace(mark),
            Self::MissingDelegateThrow | Self::Suspend(_) | Self::Unary(_) => {}
        }
    }
}

impl Call {
    fn trace(&self, mark: &mut super::gc::Mark) {
        mark.scope(self.scope);
        self.callee.trace(mark);
        mark.value(&self.function);
        for value in &self.values {
            mark.value(value);
        }
    }
}

impl Handler {
    fn trace(&self, mark: &mut super::gc::Mark) {
        mark.scope(self.scope);
        if let Some(pending) = &self.pending {
            match pending {
                Ok(Some(value)) => mark.value(value),
                Err(Fault::Throw(value)) => mark.value(value),
                _ => {}
            }
        }
    }
}

impl Reference {
    fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Binding(scope, _) => mark.scope(*scope),
            Self::Unresolved(_, scope) => mark.scope(*scope),
            Self::Property(value, key) => {
                mark.value(value);
                mark.property_key(key);
            }
            Self::Super(value, base, key) => {
                mark.value(value);
                mark.object(*base);
                mark.property_key(key);
            }
            Self::Private(value, _) => mark.value(value),
        }
    }
}

impl Operand {
    fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Reference(reference) => reference.trace(mark),
            Self::Value(value) => mark.value(value),
        }
    }
}

enum Step {
    Await(Value),
    Yield(Value),
    DelegatedYield(Value),
    Done(Value, bool),
    EndList,
}

enum Delegation {
    Yield(Value),
    Done(Value),
    Return(Value),
}

impl Realm {
    pub(super) fn start_resumable(
        &mut self,
        scope: ScopeId,
        function: &Function,
        promise: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        self.start_resumable_body(scope, Arc::clone(&function.body), function.kind, promise)
    }

    pub(super) fn start_resumable_body(
        &mut self,
        scope: ScopeId,
        body: Arc<[Stmt]>,
        kind: FunctionKind,
        promise: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        // A suspended function's bindings and its lexical parents must survive
        // disposal of the synchronous call frame.
        let mut ancestor = Some(scope);
        while let Some(id) = ancestor {
            let entry = &mut self.scopes[id];
            if entry.captured {
                break;
            }
            entry.captured = true;
            ancestor = entry.outer;
        }
        let task = Task {
            stack: vec![List {
                scope,
                body,
                statement: 0,
                binding: 0,
                switch_body: false,
            }],
            resume: Resume::Ignore,
            phase: None,
            handlers: Vec::new(),
            expressions: Vec::new(),
            loops: Vec::new(),
            delegate: None,
            kind,
        };
        let id = self.object(ObjectKind::Resumable(Box::new(State {
            task: Some(task),
            pending: promise
                .into_iter()
                .map(|id| (id, Value::Undefined, GeneratorOperation::Next))
                .collect(),
            kind,
            active: kind == FunctionKind::Async,
            started: false,
            complete: false,
        })))?;
        if kind == FunctionKind::AsyncGenerator {
            use GeneratorOperation::{Next, Return, Throw};
            for (name, op) in [("next", Next), ("return", Return), ("throw", Throw)] {
                let method = self.function_builtin(name, 1, Native::Resumable(Method::Async(op)));
                self.install_builtin_method(id, name, method);
            }
            let identity = self.function_builtin(
                "[Symbol.asyncIterator]",
                0,
                Native::Iterator(super::iterators::Method::Identity),
            );
            let key = self.symbol_key(WellKnown::AsyncIterator);
            self.objects[id.0]
                .properties
                .insert(key, Value::Object(identity));
        } else if kind == FunctionKind::Generator {
            let prototype = self.sync_generator_prototype();
            self.objects[id.0].prototype = Some(prototype);
        } else {
            self.advance_resumable(id, Ok(Value::Undefined))?;
        }
        Ok(Value::Object(id))
    }

    pub(super) fn sync_generator_prototype(&mut self) -> ObjectId {
        if let Some(prototype) = self.intrinsics.generator_prototype {
            return prototype;
        }
        use GeneratorOperation::{Next, Return, Throw};
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = self.intrinsics.iterator_prototype;
        for (name, operation) in [("next", Next), ("return", Return), ("throw", Throw)] {
            let function =
                self.function_builtin(name, 1, Native::Resumable(Method::Sync(operation)));
            self.install_builtin_method(prototype, name, function);
        }
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Generator".into()),
            super::properties::Attributes::data(false, false, true),
        );
        self.intrinsics.generator_prototype = Some(prototype);
        prototype
    }

    fn resume_sync_generator(
        &mut self,
        receiver: Value,
        operation: GeneratorOperation,
        value: Value,
    ) -> RuntimeResult<Value> {
        use GeneratorOperation::{Next, Return, Throw};
        let Value::Object(id) = receiver else {
            return Err(resumable_receiver());
        };
        let ObjectKind::Resumable(state) = &self.objects[id.0].kind else {
            return Err(resumable_receiver());
        };
        if state.kind != FunctionKind::Generator {
            return Err(resumable_receiver());
        }
        if state.active {
            return Err(Error::new(ErrorKind::Type, "generator is already running").into());
        }
        let started = state.started;
        if state.complete || !started && !matches!(operation, Next) {
            let state = self.state(id);
            state.complete = true;
            state.task = None;
            return match operation {
                Next => self.iterator_result(Value::Undefined, true),
                Return => self.iterator_result(value, true),
                Throw => Err(Fault::Throw(value)),
            };
        }
        let state = self.state(id);
        state.active = true;
        state.started = true;
        let mut task = state.task.take().expect("suspended generator body");
        task.phase = None;
        let result = if let Some(iterator) = task.delegate.take() {
            match self.delegate_generator(&iterator, operation, value) {
                Ok(Delegation::Yield(result)) => {
                    task.delegate = Some(iterator);
                    Ok(Step::DelegatedYield(result))
                }
                Ok(Delegation::Done(value)) => self.run_resumable(&mut task, Ok(value)),
                Ok(Delegation::Return(value)) => self.return_from_generator(&mut task, value),
                Err(fault) => self.run_resumable(&mut task, Err(fault)),
            }
        } else {
            match operation {
                Next => self.run_resumable(
                    &mut task,
                    Ok(if started { value } else { Value::Undefined }),
                ),
                Throw => self.run_resumable(&mut task, Err(Fault::Throw(value))),
                Return => self.return_from_generator(&mut task, value),
            }
        };
        let state = self.state(id);
        state.active = false;
        match result {
            Ok(Step::Yield(value)) => {
                state.task = Some(task);
                self.iterator_result(value, false)
            }
            Ok(Step::DelegatedYield(result)) => {
                state.task = Some(task);
                Ok(result)
            }
            Ok(Step::Done(value, _)) => {
                state.complete = true;
                self.iterator_result(value, true)
            }
            Err(fault) => {
                state.complete = true;
                Err(fault)
            }
            Ok(Step::Await(_) | Step::EndList) => unreachable!("synchronous generator step"),
        }
    }

    fn delegate_generator(
        &mut self,
        iterator: &JsIterator,
        operation: GeneratorOperation,
        argument: Value,
    ) -> RuntimeResult<Delegation> {
        use GeneratorOperation::{Next, Return, Throw};
        let receiver = Value::Object(iterator.object);
        let method = match operation {
            Next => iterator.next.clone(),
            Return => self.read_property(&receiver, &"return".into())?,
            Throw => self.read_property(&receiver, &"throw".into())?,
        };
        if method.nullish() {
            match operation {
                Return => return Ok(Delegation::Return(argument)),
                Throw => {
                    iterator.close(self)?;
                    return Err(Error::new(
                        ErrorKind::Type,
                        "yield* delegate does not have a throw method",
                    )
                    .into());
                }
                Next => {}
            }
        }
        let result = self.call(method, receiver, vec![argument])?;
        if !matches!(result, Value::Object(_)) {
            return Err(Error::new(
                ErrorKind::Type,
                "yield* delegate must return an iterator result object",
            )
            .into());
        }
        if !self.read_property(&result, &"done".into())?.truthy() {
            return Ok(Delegation::Yield(result));
        }
        let value = self.read_property(&result, &"value".into())?;
        Ok(if matches!(operation, Return) {
            Delegation::Return(value)
        } else {
            Delegation::Done(value)
        })
    }

    fn discard_expression_frames(&mut self, task: &mut Task) -> RuntimeResult<()> {
        let mut result = Ok(());
        while let Some(frame) = task.expressions.pop() {
            if let ExpressionFrame::Bind(mut state) = frame {
                result = result.and(state.close(self));
            }
        }
        result
    }

    fn return_from_generator(&mut self, task: &mut Task, value: Value) -> RuntimeResult<Step> {
        let outcome = self.discard_expression_frames(task).map(|()| Some(value));
        task.resume = Resume::Ignore;
        self.continue_resumable(task, outcome)
    }

    pub(super) fn resumable_native(
        &mut self,
        method: Method,
        receiver: Value,
        value: Value,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Resume(id, reject) => {
                self.advance_resumable(
                    id,
                    if reject {
                        Err(Fault::Throw(value))
                    } else {
                        Ok(value)
                    },
                )?;
                Ok(Value::Undefined)
            }
            Method::Sync(operation) => self.resume_sync_generator(receiver, operation, value),
            Method::Async(operation) => {
                let promise = self.host_promise()?;
                let id = match receiver {
                    Value::Object(id)
                        if matches!(&self.objects[id.0].kind,
                            ObjectKind::Resumable(state) if state.kind == FunctionKind::AsyncGenerator
                        ) =>
                    {
                        id
                    }
                    _ => {
                        self.settle_host_promise(promise, Err(resumable_receiver()))?;
                        return Ok(Value::Object(promise));
                    }
                };
                self.state(id)
                    .pending
                    .push_back((promise, value, operation));
                if !self.state(id).active {
                    self.drive_generator(id)?;
                }
                Ok(Value::Object(promise))
            }
        }
    }

    fn state(&mut self, id: ObjectId) -> &mut State {
        let ObjectKind::Resumable(state) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        state
    }

    fn drive_generator(&mut self, id: ObjectId) -> RuntimeResult<()> {
        use GeneratorOperation::{Next, Return, Throw};
        while let Some((promise, value, operation)) = self.state(id).pending.front().cloned() {
            let state = self.state(id);
            if state.complete || (!state.started && !matches!(operation, Next)) {
                state.complete = true;
                state.task = None;
                if matches!(operation, Return) {
                    state.active = true;
                    return self.await_value(value, id);
                }
                state.pending.pop_front();
                let result = match operation {
                    Throw => Err(Fault::Throw(value)),
                    _ => self.iterator_result(Value::Undefined, true),
                };
                self.settle_host_promise(promise, result)?;
                continue;
            }
            let started = state.started;
            state.active = true;
            state.started = true;
            let task = state.task.as_mut().unwrap();
            let delegated = if let Some(ExpressionFrame::AsyncDelegateNext(_, _, op)) =
                task.expressions.last_mut()
            {
                *op = operation;
                true
            } else {
                false
            };
            match operation {
                Return => {
                    if !delegated {
                        let mut task = self.state(id).task.take().unwrap();
                        let result = self.discard_expression_frames(&mut task);
                        task.resume = Resume::Return;
                        self.state(id).task = Some(task);
                        if let Err(fault) = result {
                            return self.advance_resumable(id, Err(fault));
                        }
                    }
                    return self.await_value(value, id);
                }
                Throw if !delegated => self.advance_resumable(id, Err(Fault::Throw(value)))?,
                _ => {
                    self.advance_resumable(id, Ok(if started { value } else { Value::Undefined }))?
                }
            }
            break;
        }
        Ok(())
    }

    pub(super) fn iterator_result(&mut self, value: Value, done: bool) -> RuntimeResult<Value> {
        let result = self.object(ObjectKind::Ordinary)?;
        self.create_data_property(result, "value".into(), value)?;
        self.create_data_property(result, "done".into(), Value::Boolean(done))?;
        Ok(Value::Object(result))
    }

    fn advance_resumable(
        &mut self,
        id: ObjectId,
        value: RuntimeResult<Value>,
    ) -> RuntimeResult<()> {
        if self.state(id).complete {
            // A return request on a completed generator still awaits its argument.
            let result = value.and_then(|value| self.iterator_result(value, true));
            return self.finish_resumable(id, result);
        }
        let mut task = self.state(id).task.take().expect("active resumable body");
        let output = self.state(id).pending.front().unwrap().0;
        let generator = self.state(id).kind == FunctionKind::AsyncGenerator;
        match (task.phase.take(), value) {
            (Some(Phase::Yield), Ok(value)) => {
                self.state(id).task = Some(task);
                self.state(id).pending.pop_front();
                self.state(id).active = false;
                let result = self.iterator_result(value, false);
                self.settle_host_promise(output, result)?;
                return self.drive_generator(id);
            }
            (Some(Phase::Return), Ok(value)) => {
                let result = self.iterator_result(value, true);
                return self.finish_resumable(id, result);
            }
            (Some(Phase::Return), Err(fault)) => return self.finish_resumable(id, Err(fault)),
            (Some(Phase::Yield), value @ Err(_)) | (None, value) => {
                match self.run_resumable(&mut task, value) {
                    Ok(Step::Await(value) | Step::Yield(value)) => {
                        self.state(id).task = Some(task);
                        if let Err(fault) = self.await_value(value, id) {
                            self.finish_resumable(id, Err(fault))?;
                        }
                    }
                    Ok(Step::Done(value, returned)) if generator => {
                        if !returned {
                            let result = self.iterator_result(value, true);
                            self.finish_resumable(id, result)?;
                        } else {
                            task.phase = Some(Phase::Return);
                            self.state(id).task = Some(task);
                            if let Err(fault) = self.await_value(value, id) {
                                self.finish_resumable(id, Err(fault))?;
                            }
                        }
                    }
                    Ok(Step::Done(value, _)) => self.finish_resumable(id, Ok(value))?,
                    Ok(Step::EndList | Step::DelegatedYield(_)) => unreachable!(),
                    Err(fault) => self.finish_resumable(id, Err(fault))?,
                }
            }
        }
        Ok(())
    }

    fn finish_resumable(
        &mut self,
        id: ObjectId,
        result: RuntimeResult<Value>,
    ) -> RuntimeResult<()> {
        let state = self.state(id);
        state.active = false;
        state.complete = true;
        state.task = None;
        let (output, _, _) = state.pending.pop_front().unwrap();
        let generator = state.kind == FunctionKind::AsyncGenerator;
        self.settle_host_promise(output, result)?;
        if generator {
            self.drive_generator(id)?;
        }
        Ok(())
    }

    fn run_resumable(
        &mut self,
        task: &mut Task,
        value: RuntimeResult<Value>,
    ) -> RuntimeResult<Step> {
        let outcome = match value.and_then(|value| self.resume_value(task, value)) {
            Ok(ExpressionProgress::Ready(value)) => self.resume_expression(task, value),
            Ok(ExpressionProgress::Paused(step)) => return Ok(step),
            Err(fault) => {
                let _ = self.discard_expression_frames(task);
                Err(fault)
            }
        };
        self.continue_resumable(task, outcome)
    }

    fn continue_resumable(
        &mut self,
        task: &mut Task,
        mut outcome: RuntimeResult<Option<Value>>,
    ) -> RuntimeResult<Step> {
        loop {
            if let Some(result) = self.unwind_resumable(task, outcome)? {
                return Ok(result);
            }
            outcome = match self.run_resumable_list(task) {
                Ok(Step::Done(value, true)) => Ok(Some(value)),
                Ok(Step::EndList) => Ok(None),
                Ok(step) => return Ok(step),
                Err(fault) => {
                    let _ = self.discard_expression_frames(task);
                    Err(fault)
                }
            };
        }
    }

    fn resume_expression(&mut self, task: &mut Task, value: Value) -> RuntimeResult<Option<Value>> {
        match std::mem::replace(&mut task.resume, Resume::Ignore) {
            Resume::Ignore => {}
            Resume::Return => return Ok(Some(value)),
            Resume::Throw => return Err(Fault::Throw(value)),
            Resume::Branch(scope, yes, no) => {
                if let Some(statement) = if value.truthy() { Some(yes) } else { no } {
                    task.stack.push(List {
                        scope,
                        body: Arc::from([*statement]),
                        statement: 0,
                        binding: 0,
                        switch_body: false,
                    });
                }
            }
            Resume::LoopTest => {
                if value.truthy() {
                    let entry = task.loops.last().unwrap();
                    task.stack.push(List {
                        scope: entry.scope,
                        body: Arc::clone(&entry.body),
                        statement: 0,
                        binding: 0,
                        switch_body: false,
                    });
                } else {
                    task.loops.pop();
                }
            }
            Resume::ForOf {
                outer,
                target,
                body,
                labels,
                awaiting,
                enumerate,
            } => {
                let (iteration, enumeration, async_iterator) = if enumerate {
                    (None, Some((target, self.enumerate(value)?)), false)
                } else if awaiting {
                    let (iterator, asynchronous) = self.async_iterate(value)?;
                    (Some((target, iterator)), None, asynchronous)
                } else {
                    (Some((target, self.iterate(value)?)), None, false)
                };
                task.loops.push(LoopState {
                    depth: task.stack.len(),
                    outer,
                    scope: outer,
                    condition: None,
                    update: None,
                    body,
                    bindings: Vec::new(),
                    passed_body: false,
                    skip_first_test: false,
                    labels,
                    resuming_update: false,
                    iteration,
                    enumeration,
                    iteration_async: awaiting.then_some(async_iterator),
                    iteration_result: None,
                    iteration_pending: None,
                });
            }
            Resume::AsyncIteratorResult => {
                let entry = task.loops.last_mut().unwrap();
                entry.iteration_result = Some(value);
            }
            Resume::AsyncIterationItem => {
                let entry = task.loops.last_mut().unwrap();
                entry.iteration_pending = Some(value);
            }
            Resume::Binding(scope, kind, pattern) => {
                let target = if kind == BindingKind::Var {
                    self.scopes[scope].variable_scope
                } else {
                    scope
                };
                self.bind_pattern(scope, target, kind, &pattern, value)?;
            }
        }
        Ok(None)
    }

    fn unwind_resumable(
        &mut self,
        task: &mut Task,
        mut outcome: RuntimeResult<Option<Value>>,
    ) -> RuntimeResult<Option<Step>> {
        loop {
            if matches!(&outcome, Err(Fault::Error(error)) if error.kind == ErrorKind::Limit) {
                return outcome.map(|_| unreachable!());
            }
            let Some(handler_depth) = task.handlers.last().map(|handler| handler.depth) else {
                if !matches!(outcome, Ok(None)) || task.stack.is_empty() {
                    self.close_resumable_iterators(task, 0, &mut outcome);
                }
                return match outcome {
                    Ok(None) if !task.stack.is_empty() => Ok(None),
                    Ok(result) => {
                        let returned = result.is_some();
                        Ok(Some(Step::Done(
                            result.unwrap_or(Value::Undefined),
                            returned,
                        )))
                    }
                    Err(fault) => Err(fault),
                };
            };
            if matches!(outcome, Ok(None)) && task.stack.len() > handler_depth {
                return Ok(None);
            }
            task.stack.truncate(handler_depth);
            let keep = task
                .loops
                .partition_point(|entry| entry.depth <= handler_depth);
            self.close_resumable_iterators(task, keep, &mut outcome);
            let handler = task.handlers.last_mut().unwrap();
            if let Some(pending) = handler.pending.take() {
                task.handlers.pop();
                if matches!(outcome, Ok(None)) {
                    outcome = pending;
                }
                continue;
            }
            if let (Err(fault), Some((parameter, body))) = (&outcome, handler.catch.take()) {
                let reason = match fault {
                    Fault::Throw(value) => value.clone(),
                    Fault::Error(error) => {
                        self.error_object(error_name(error.kind), &error.message)?
                    }
                };
                let scope = self.scope(handler.scope, None)?;
                self.scopes[scope].captured = true;
                let mut pending = false;
                if let Some(pattern) = parameter {
                    if bindings::suspends(&pattern) {
                        for name in pattern.names() {
                            self.bind(scope, name, BindingKind::Let, None)?;
                        }
                        pending = true;
                        task.expressions.push(ExpressionFrame::Bind(Box::new(
                            bindings::Binding::new(scope, BindingKind::Let, pattern),
                        )));
                    } else if let Err(error) =
                        self.bind_catch_pattern(scope, &pattern, reason.clone())
                    {
                        outcome = Err(error);
                        continue;
                    }
                }
                // The block has its own environment. Defaults in the catch
                // binding must not see declarations in the body.
                self.push_resumable_block(task, scope, Arc::clone(&body))?;
                if pending {
                    task.resume = Resume::Ignore;
                    match self.resume_value(task, reason) {
                        Ok(ExpressionProgress::Paused(step)) => return Ok(Some(step)),
                        Ok(ExpressionProgress::Ready(_)) => {}
                        Err(error) => {
                            let _ = self.discard_expression_frames(task);
                            outcome = Err(error);
                            continue;
                        }
                    }
                }
                return Ok(None);
            }
            if let Some(finally) = handler.finally.take() {
                let outer = handler.scope;
                handler.pending = Some(outcome);
                self.push_resumable_block(task, outer, finally)?;
                return Ok(None);
            }
            task.handlers.pop();
        }
    }

    fn push_resumable_block(
        &mut self,
        task: &mut Task,
        outer: ScopeId,
        body: Arc<[Stmt]>,
    ) -> RuntimeResult<()> {
        let scope = self.scope(outer, None)?;
        self.scopes[scope].captured = true;
        self.instantiate(scope, &body, false)?;
        task.stack.push(List {
            scope,
            body,
            statement: 0,
            binding: 0,
            switch_body: false,
        });
        Ok(())
    }

    fn run_resumable_list(&mut self, task: &mut Task) -> RuntimeResult<Step> {
        while !task.stack.is_empty() {
            if task
                .loops
                .last()
                .is_some_and(|entry| entry.depth == task.stack.len())
            {
                if let Some(step) = self.advance_loop(task)? {
                    return Ok(step);
                }
                continue;
            }
            let list = task.stack.last_mut().unwrap();
            let body = Arc::clone(&list.body);
            let Some(statement) = body.get(list.statement) else {
                task.stack.pop();
                return Ok(Step::EndList);
            };
            self.charge(1)?;
            let scope = list.scope;
            let mut resume = Resume::Ignore;
            let suspend = match statement {
                Stmt::Expression(expr) => expression_suspends(expr).then_some(expr),
                Stmt::If(test, yes, no) => {
                    resume = Resume::Branch(scope, yes.clone(), no.clone());
                    Some(test)
                }
                Stmt::Return(Some(expr)) => {
                    resume = Resume::Return;
                    expression_suspends(expr).then_some(expr)
                }
                Stmt::Throw(expr) if expression_suspends(expr) => {
                    resume = Resume::Throw;
                    Some(expr)
                }
                Stmt::ForIn(..) | Stmt::ForOf(..) if statement_suspends(statement) => {
                    list.statement += 1;
                    if let Some(step) =
                        self.begin_resumable_iteration(task, scope, statement, &[])?
                    {
                        return Ok(step);
                    }
                    continue;
                }
                Stmt::Label(labels, body)
                    if matches!(body.as_ref(), Stmt::ForIn(..) | Stmt::ForOf(..))
                        && statement_suspends(body) =>
                {
                    list.statement += 1;
                    if let Some(step) = self.begin_resumable_iteration(task, scope, body, labels)? {
                        return Ok(step);
                    }
                    continue;
                }
                Stmt::For { .. } | Stmt::While(..) | Stmt::DoWhile(..)
                    if statement_suspends(statement) =>
                {
                    list.statement += 1;
                    self.begin_loop(task, scope, statement, &[])?;
                    continue;
                }
                Stmt::Label(labels, body)
                    if matches!(
                        body.as_ref(),
                        Stmt::For { .. } | Stmt::While(..) | Stmt::DoWhile(..)
                    ) && statement_suspends(body) =>
                {
                    list.statement += 1;
                    self.begin_loop(task, scope, body, labels)?;
                    continue;
                }
                Stmt::Bindings(kind, declarations) => {
                    let Some(declaration) = declarations.get(list.binding) else {
                        list.binding = 0;
                        list.statement += 1;
                        continue;
                    };
                    list.binding += 1;
                    if bindings::suspends(&declaration.pattern)
                        && let Some(expression) = &declaration.init
                    {
                        task.expressions.push(ExpressionFrame::Bind(Box::new(
                            bindings::Binding::new(scope, *kind, declaration.pattern.clone()),
                        )));
                        if let Some(step) =
                            self.start_expression(task, scope, Resume::Ignore, expression)?
                        {
                            return Ok(step);
                        }
                        continue;
                    }
                    if let Some(expression) = declaration
                        .init
                        .as_ref()
                        .filter(|expr| expression_suspends(expr))
                    {
                        resume = Resume::Binding(scope, *kind, declaration.pattern.clone());
                        if let Some(step) =
                            self.start_expression(task, scope, resume, expression)?
                        {
                            return Ok(step);
                        }
                        continue;
                    }
                    self.initialize(scope, *kind, std::slice::from_ref(declaration))?;
                    continue;
                }
                Stmt::Switch(input, cases, body) if body.iter().any(statement_suspends) => {
                    let value = self.eval(scope, input)?;
                    list.statement += 1;
                    self.push_resumable_block(task, scope, Arc::clone(body))?;
                    let branch = task.stack.last_mut().unwrap();
                    branch.switch_body = true;
                    branch.statement = body.len();
                    for (test, index) in cases {
                        if let Some(test) = test {
                            if self.eval(branch.scope, test)? == value {
                                branch.statement = *index;
                                break;
                            }
                        } else {
                            branch.statement = *index;
                        }
                    }
                    continue;
                }
                Stmt::Block(body) => {
                    let body = Arc::clone(body);
                    list.statement += 1;
                    self.push_resumable_block(task, scope, body)?;
                    continue;
                }
                Stmt::Try {
                    body,
                    catch,
                    finally,
                } => {
                    let body = Arc::clone(body);
                    let catch = catch
                        .as_ref()
                        .map(|(parameter, body)| (parameter.as_deref().cloned(), Arc::clone(body)));
                    let finally = finally.clone();
                    list.statement += 1;
                    task.handlers.push(Handler {
                        depth: task.stack.len(),
                        scope,
                        catch,
                        finally,
                        pending: None,
                    });
                    self.push_resumable_block(task, scope, body)?;
                    continue;
                }
                _ => None,
            };
            list.statement += 1;
            if let Some(expr) = suspend {
                if let Some(step) = self.start_expression(task, scope, resume, expr)? {
                    return Ok(step);
                }
                continue;
            }
            match self.execute(scope, statement)? {
                Completion::Normal(_) => {}
                Completion::Return(value) => return Ok(Step::Done(value, true)),
                Completion::Break(_, label) => self.transfer_loop(task, label, false)?,
                Completion::Continue(_, label) => self.transfer_loop(task, label, true)?,
            }
        }
        Ok(Step::EndList)
    }

    fn begin_resumable_iteration(
        &mut self,
        task: &mut Task,
        outer: ScopeId,
        statement: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<Option<Step>> {
        let (target, input, body, awaiting, enumerate) = match statement {
            Stmt::ForOf(target, input, body, awaiting) => (target, input, body, *awaiting, false),
            Stmt::ForIn(target, input, body) => (target, input, body, false, true),
            _ => unreachable!(),
        };
        let scope = self.iteration_input_scope(outer, target)?;
        self.scopes[scope].captured = true;
        self.start_expression(
            task,
            scope,
            Resume::ForOf {
                outer,
                target: target.clone(),
                body: Arc::from([body.as_ref().clone()]),
                labels: labels.to_vec(),
                awaiting,
                enumerate,
            },
            input,
        )
    }

    fn begin_loop(
        &mut self,
        task: &mut Task,
        outer: ScopeId,
        statement: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<()> {
        let (initializer, condition, update, body, skip_first_test) = match statement {
            Stmt::For {
                initializer,
                condition,
                update,
                body,
            } => (
                initializer.as_deref(),
                condition.as_deref().cloned(),
                update.as_deref().cloned(),
                body,
                false,
            ),
            Stmt::While(test, body) | Stmt::DoWhile(test, body) => (
                None,
                Some(test.clone()),
                None,
                body,
                matches!(statement, Stmt::DoWhile(..)),
            ),
            _ => unreachable!(),
        };
        let mut scope = outer;
        let mut bindings = Vec::new();
        if let Some(Stmt::Bindings(kind @ (BindingKind::Let | BindingKind::Const), declarations)) =
            initializer
        {
            scope = self.scope(outer, None)?;
            self.scopes[scope].captured = true;
            for name in declarations
                .iter()
                .flat_map(|declaration| declaration.pattern.names())
            {
                self.bind(scope, name, *kind, None)?;
                if *kind == BindingKind::Let {
                    bindings.push(name.to_owned());
                }
            }
        }
        task.loops.push(LoopState {
            depth: task.stack.len(),
            outer,
            scope,
            condition,
            update,
            body: Arc::from([body.as_ref().clone()]),
            bindings,
            passed_body: false,
            skip_first_test,
            labels: labels.to_vec(),
            resuming_update: false,
            iteration: None,
            enumeration: None,
            iteration_async: None,
            iteration_result: None,
            iteration_pending: None,
        });
        if let Some(initializer) = initializer {
            task.stack.push(List {
                scope,
                body: Arc::from([initializer.clone()]),
                statement: 0,
                binding: 0,
                switch_body: false,
            });
        }
        Ok(())
    }

    fn transfer_loop(
        &mut self,
        task: &mut Task,
        label: Option<u32>,
        continuing: bool,
    ) -> RuntimeResult<()> {
        if !continuing
            && label.is_none()
            && let Some(index) = task.stack.iter().rposition(|list| list.switch_body)
            && task.loops.last().is_none_or(|entry| entry.depth <= index)
        {
            if task
                .handlers
                .iter()
                .any(|handler| handler.depth > index && handler.finally.is_some())
            {
                return Err(Error::new(
                    ErrorKind::Type,
                    "switch break across a suspended finally block is unsupported",
                )
                .into());
            }
            task.handlers.retain(|handler| handler.depth <= index);
            task.stack.truncate(index);
            return Ok(());
        }
        let Some(index) = task
            .loops
            .iter()
            .rposition(|entry| label.is_none_or(|label| entry.labels.contains(&label)))
        else {
            return Err(Error::new(ErrorKind::Syntax, "invalid loop control in async body").into());
        };
        let depth = task.loops[index].depth;
        if task
            .handlers
            .iter()
            .any(|handler| handler.depth >= depth && handler.finally.is_some())
        {
            return Err(Error::new(
                ErrorKind::Type,
                "loop control across a suspended finally block is unsupported",
            )
            .into());
        }
        task.handlers.retain(|handler| handler.depth < depth);
        task.stack.truncate(depth);
        let mut completion = Ok(None);
        self.close_resumable_iterators(task, index + usize::from(continuing), &mut completion);
        completion.map(|_| ())
    }

    fn close_resumable_iterators(
        &mut self,
        task: &mut Task,
        keep: usize,
        completion: &mut RuntimeResult<Option<Value>>,
    ) {
        while task.loops.len() > keep {
            let entry = task.loops.pop().unwrap();
            if let Some((_, iterator)) = entry.iteration
                && let Err(fault) = iterator.close(self)
                && completion.is_ok()
            {
                *completion = Err(fault);
            }
        }
    }

    fn advance_async_loop(&mut self, task: &mut Task) -> RuntimeResult<Option<Step>> {
        let entry = task.loops.last_mut().unwrap();
        if let Some(value) = entry.iteration_pending.take() {
            let target = entry.iteration.as_ref().unwrap().0.clone();
            let outer = entry.outer;
            let scope = self.iteration_binding(outer, &target, value)?;
            self.scopes[scope].captured = true;
            task.stack.push(List {
                scope,
                body: Arc::clone(&entry.body),
                statement: 0,
                binding: 0,
                switch_body: false,
            });
            return Ok(None);
        }
        if let Some(result) = entry.iteration_result.take() {
            if !matches!(result, Value::Object(_)) {
                task.loops.pop();
                return Err(Error::new(ErrorKind::Type, "iterator result is not an object").into());
            }
            if self.read_property(&result, &"done".into())?.truthy() {
                task.loops.pop();
                return Ok(None);
            }
            // Await only the iterator result. A native async iterator can
            // deliberately produce a promise as its value.
            entry.iteration_pending = Some(self.read_property(&result, &"value".into())?);
            return Ok(None);
        }
        let async_iterator = entry.iteration_async == Some(true);
        if async_iterator {
            let (object, next) = {
                let (_, iterator) = entry.iteration.as_ref().unwrap();
                (iterator.object, iterator.next.clone())
            };
            let result = match self.call(next, Value::Object(object), Vec::new()) {
                Ok(result) => result,
                Err(fault) => {
                    task.loops.pop();
                    return Err(fault);
                }
            };
            task.resume = Resume::AsyncIteratorResult;
            return Ok(Some(Step::Await(result)));
        }
        let next = entry.iteration.as_mut().unwrap().1.next(self);
        let value = match next {
            Ok(Some(value)) => value,
            outcome => {
                task.loops.pop();
                return outcome.map(|_| None);
            }
        };
        task.resume = Resume::AsyncIterationItem;
        Ok(Some(Step::Await(value)))
    }

    fn advance_loop(&mut self, task: &mut Task) -> RuntimeResult<Option<Step>> {
        self.charge(1)?;
        if task
            .loops
            .last()
            .is_some_and(|entry| entry.iteration.is_some() && entry.iteration_async.is_some())
        {
            return self.advance_async_loop(task);
        }
        let entry = task.loops.last_mut().unwrap();
        let item = if let Some((target, keys)) = &mut entry.enumeration {
            Some((target, keys.next(self)))
        } else {
            entry
                .iteration
                .as_mut()
                .map(|(target, iterator)| (target, iterator.next(self)))
        };
        if let Some((target, value)) = item {
            let value = match value {
                Ok(Some(value)) => value,
                outcome => {
                    task.loops.pop();
                    return outcome.map(|_| None);
                }
            };
            let scope = self.iteration_binding(entry.outer, target, value)?;
            self.scopes[scope].captured = true;
            task.stack.push(List {
                scope,
                body: Arc::clone(&entry.body),
                statement: 0,
                binding: 0,
                switch_body: false,
            });
            return Ok(None);
        }
        let resuming_update = std::mem::take(&mut entry.resuming_update);
        if !resuming_update && !entry.bindings.is_empty() {
            let names = entry
                .bindings
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            entry.scope = self.iteration_scope(entry.outer, entry.scope, &names)?;
            self.scopes[entry.scope].captured = true;
        }
        let scope = entry.scope;
        let condition = (!std::mem::take(&mut entry.skip_first_test))
            .then(|| entry.condition.clone())
            .flatten();
        let update = (std::mem::replace(&mut entry.passed_body, true) && !resuming_update)
            .then(|| entry.update.clone())
            .flatten();
        if let Some(update) = update {
            if expression_suspends(&update) {
                // Run the update as a statement and leave the condition for the next turn.
                entry.resuming_update = true;
                task.stack.push(List {
                    scope,
                    body: Arc::from([Stmt::Expression(update)]),
                    statement: 0,
                    binding: 0,
                    switch_body: false,
                });
                return Ok(None);
            }
            self.eval(scope, &update)?;
        }
        if let Some(condition) = condition {
            self.start_expression(task, scope, Resume::LoopTest, &condition)
        } else {
            self.resume_loop_without_test(task)
        }
    }

    fn resume_loop_without_test(&mut self, task: &mut Task) -> RuntimeResult<Option<Step>> {
        task.resume = Resume::LoopTest;
        self.resume_expression(task, Value::Boolean(true))?;
        Ok(None)
    }
}

impl Realm {
    fn start_expression(
        &mut self,
        task: &mut Task,
        scope: ScopeId,
        resume: Resume,
        expression: &Expr,
    ) -> RuntimeResult<Option<Step>> {
        task.resume = resume;
        match self.resumable_expression(task, scope, expression)? {
            ExpressionProgress::Paused(step) => Ok(Some(step)),
            ExpressionProgress::Ready(value) => self
                .resume_expression(task, value)
                .map(|value| value.map(|value| Step::Done(value, true))),
        }
    }

    fn resumable_expression(
        &mut self,
        task: &mut Task,
        scope: ScopeId,
        mut expression: &Expr,
    ) -> RuntimeResult<ExpressionProgress> {
        loop {
            self.charge(1)?;
            expression = match expression {
                Expr::Group(inner) => inner,
                Expr::Import(phase, inner, options) if expression_suspends(expression) => {
                    task.expressions
                        .push(ExpressionFrame::Import(scope, *phase, options.clone()));
                    inner
                }
                Expr::Suspend(operation, value) => {
                    task.expressions.push(ExpressionFrame::Suspend(*operation));
                    value
                }
                Expr::Array(elements) if expression_suspends(expression) => {
                    let array = self.object(ObjectKind::Array(0))?;
                    return self.resume_array_literal(
                        task,
                        ArrayLiteral {
                            scope,
                            array,
                            index: 0,
                            remaining: elements.clone().into_iter(),
                        },
                    );
                }
                Expr::Object(entries) if expression_suspends(expression) => {
                    let object = self.object(ObjectKind::Ordinary)?;
                    return self.resume_object_literal(
                        task,
                        ObjectLiteral {
                            scope,
                            object,
                            remaining: entries.clone().into_iter(),
                        },
                        None,
                    );
                }
                Expr::Sequence(items) if items.iter().any(expression_suspends) => {
                    return self.resume_sequence(task, scope, items.clone().into_iter());
                }
                Expr::Assignment("=", strict_binding, target, inner)
                    if expression_suspends(inner) =>
                {
                    let frame = if matches!(target.as_ref(), Expr::Array(_) | Expr::Object(_)) {
                        ExpressionFrame::AssignmentPattern(scope, target.clone())
                    } else {
                        ExpressionFrame::Assignment(self.reference(scope, target)?, *strict_binding)
                    };
                    task.expressions.push(frame);
                    inner
                }
                Expr::Unary(operator, inner) if expression_suspends(inner) => {
                    task.expressions.push(ExpressionFrame::Unary(operator));
                    inner
                }
                Expr::Class(class) if expression_suspends(expression) => {
                    let local = self.class_scope(scope, class)?;
                    self.scopes[local].captured = true;
                    task.expressions
                        .push(ExpressionFrame::Heritage(local, class.clone()));
                    return self.resumable_expression(
                        task,
                        local,
                        class.heritage.as_deref().unwrap(),
                    );
                }
                Expr::Construct(callee, arguments, offset) if expression_suspends(expression) => {
                    task.expressions.push(ExpressionFrame::Construct(
                        scope,
                        arguments.clone(),
                        *offset,
                    ));
                    callee
                }
                Expr::Call(callee, arguments, offset) if expression_suspends(callee) => {
                    let mut target = callee.as_ref();
                    while let Expr::Group(inner) = target {
                        target = inner;
                    }
                    if let Expr::Member(base, key, member_offset) = target {
                        task.expressions.push(ExpressionFrame::MemberBase(
                            scope,
                            key.clone(),
                            *member_offset,
                            Some((arguments.clone(), *offset)),
                        ));
                        base
                    } else {
                        task.expressions.push(ExpressionFrame::Callee(
                            scope,
                            arguments.clone(),
                            *offset,
                        ));
                        target
                    }
                }
                Expr::Call(callee, arguments, offset)
                    if arguments.iter().any(expression_suspends) =>
                {
                    let callee = self.operand(scope, callee)?;
                    return self.resume_call(task, scope, callee, arguments.clone(), *offset);
                }
                Expr::PrivateIn(name, inner) if expression_suspends(inner) => {
                    task.expressions
                        .push(ExpressionFrame::PrivateIn(scope, name.clone()));
                    inner
                }
                Expr::Binary(operator, left, right) => {
                    task.expressions
                        .push(ExpressionFrame::Right(scope, operator, right.clone()));
                    left
                }
                Expr::Conditional(test, yes, no) => {
                    task.expressions
                        .push(ExpressionFrame::Branch(scope, yes.clone(), no.clone()));
                    test
                }
                Expr::Member(base, key, offset)
                    if expression_suspends(base) || expression_suspends(key) =>
                {
                    task.expressions.push(ExpressionFrame::MemberBase(
                        scope,
                        key.clone(),
                        *offset,
                        None,
                    ));
                    base
                }
                _ => break,
            };
        }
        let value = self.eval(scope, expression)?;
        self.resume_value(task, value)
    }

    fn resume_value(
        &mut self,
        task: &mut Task,
        mut value: Value,
    ) -> RuntimeResult<ExpressionProgress> {
        while let Some(frame) = task.expressions.pop() {
            match frame {
                ExpressionFrame::Bind(mut binding) => {
                    let scope = binding.scope;
                    match binding.advance(self, value) {
                        Ok(Some(expression)) => {
                            task.expressions.push(ExpressionFrame::Bind(binding));
                            return self.resumable_expression(task, scope, &expression);
                        }
                        Ok(None) => value = Value::Undefined,
                        Err(error) => {
                            let _ = binding.close(self);
                            return Err(error);
                        }
                    }
                }
                ExpressionFrame::Import(scope, phase, options) => {
                    if let Some(options) = options {
                        task.expressions
                            .push(ExpressionFrame::ImportOptions(scope, phase, value));
                        return self.resumable_expression(task, scope, &options);
                    }
                    value = self.dynamic_module_import(scope, phase, value, Value::Undefined)?;
                }
                ExpressionFrame::ImportOptions(scope, phase, specifier) => {
                    value = self.dynamic_module_import(scope, phase, specifier, value)?;
                }
                ExpressionFrame::Suspend(Suspension::Await) => {
                    return Ok(ExpressionProgress::Paused(Step::Await(value)));
                }
                ExpressionFrame::MissingDelegateThrow => {
                    return Err(Error::new(ErrorKind::Type, "missing iterator throw method").into());
                }
                ExpressionFrame::AsyncDelegateNext(iterator, asynchronous, op) => {
                    use GeneratorOperation::{Next, Return, Throw};
                    let receiver = Value::Object(iterator.object);
                    let method = match op {
                        Next => iterator.next.clone(),
                        Return => self.read_property(&receiver, &"return".into())?,
                        Throw => self.read_property(&receiver, &"throw".into())?,
                    };
                    if method.nullish() && matches!(op, Return) {
                        self.discard_expression_frames(task)?;
                        task.resume = Resume::Return;
                        return Ok(ExpressionProgress::Ready(value));
                    }
                    if method.nullish() && matches!(op, Throw) {
                        let close = self.read_property(&receiver, &"return".into())?;
                        if !close.nullish() {
                            let result = self.call(close, receiver, Vec::new())?;
                            if asynchronous {
                                task.expressions.push(ExpressionFrame::MissingDelegateThrow);
                                return Ok(ExpressionProgress::Paused(Step::Await(result)));
                            }
                        }
                        return Err(
                            Error::new(ErrorKind::Type, "missing iterator throw method").into()
                        );
                    }
                    value = self.call(method, receiver, vec![value])?;
                    task.expressions.push(ExpressionFrame::AsyncDelegateResult(
                        iterator,
                        asynchronous,
                        op,
                    ));
                    if asynchronous {
                        return Ok(ExpressionProgress::Paused(Step::Await(value)));
                    }
                }
                ExpressionFrame::AsyncDelegateResult(iterator, asynchronous, op) => {
                    if !matches!(value, Value::Object(_)) {
                        return Err(Error::new(ErrorKind::Type, "invalid iterator result").into());
                    }
                    let done = self.read_property(&value, &"done".into())?.truthy();
                    value = self.read_property(&value, &"value".into())?;
                    if !done {
                        task.expressions.push(ExpressionFrame::AsyncDelegateNext(
                            iterator,
                            asynchronous,
                            GeneratorOperation::Next,
                        ));
                        task.phase = Some(Phase::Yield);
                        return Ok(ExpressionProgress::Paused(Step::Yield(value)));
                    }
                    if matches!(op, GeneratorOperation::Return) {
                        self.discard_expression_frames(task)?;
                        task.resume = Resume::Return;
                    }
                    // Async-from-sync also unwraps the final iterator value.
                    if !asynchronous {
                        return Ok(ExpressionProgress::Paused(Step::Await(value)));
                    }
                }
                ExpressionFrame::Suspend(Suspension::YieldStar) => {
                    if task.kind == FunctionKind::AsyncGenerator {
                        let (iterator, asynchronous) = self.async_iterate(value)?;
                        task.expressions.push(ExpressionFrame::AsyncDelegateNext(
                            iterator,
                            asynchronous,
                            GeneratorOperation::Next,
                        ));
                        value = Value::Undefined;
                        continue;
                    }
                    let iterator = self.iterate(value)?;
                    match self.delegate_generator(
                        &iterator,
                        GeneratorOperation::Next,
                        Value::Undefined,
                    )? {
                        Delegation::Yield(result) => {
                            task.delegate = Some(iterator);
                            return Ok(ExpressionProgress::Paused(Step::DelegatedYield(result)));
                        }
                        Delegation::Done(result) => value = result,
                        Delegation::Return(_) => {
                            unreachable!("next cannot return from the delegating generator")
                        }
                    }
                }
                ExpressionFrame::Suspend(Suspension::Yield) => {
                    task.phase = Some(Phase::Yield);
                    return Ok(ExpressionProgress::Paused(Step::Yield(value)));
                }
                ExpressionFrame::ArrayElement(mut literal, spread) => {
                    self.append_literal_value(literal.array, &mut literal.index, value, spread)?;
                    return self.resume_array_literal(task, literal);
                }
                ExpressionFrame::PropertyName(literal, property) => {
                    return self.resume_object_literal(task, literal, Some((value, *property)));
                }
                ExpressionFrame::PropertyValue(literal, key) => {
                    self.literal_value(literal.object, key, value)?;
                    return self.resume_object_literal(task, literal, None);
                }
                ExpressionFrame::Sequence(scope, remaining) => {
                    return self.resume_sequence(task, scope, remaining);
                }
                ExpressionFrame::Assignment(reference, strict_binding) => {
                    self.set_assignment(reference, value.clone(), strict_binding)?
                }
                ExpressionFrame::AssignmentPattern(scope, target) => {
                    self.assign_pattern(scope, &target, value.clone())?;
                }
                ExpressionFrame::PrivateIn(scope, name) => {
                    value = self.has_private_element(scope, &name, value)?
                }
                ExpressionFrame::Unary(operator) => value = self.unary_value(operator, value)?,
                ExpressionFrame::Heritage(scope, class) => {
                    value = self.finish_class(scope, &class, "", Some(value))?;
                }
                ExpressionFrame::Construct(scope, arguments, offset) => {
                    return self.resume_arguments(
                        task,
                        Call {
                            scope,
                            callee: Operand::Value(Value::Undefined),
                            construct: true,
                            function: value,
                            remaining: arguments.into_iter(),
                            values: Vec::new(),
                            offset,
                        },
                    );
                }
                ExpressionFrame::Callee(scope, arguments, offset) => {
                    return self.resume_call(task, scope, Operand::Value(value), arguments, offset);
                }
                ExpressionFrame::MemberBase(scope, key, offset, call) => {
                    if matches!(key.as_ref(), Expr::PrivateName(_)) {
                        let reference = self.member_reference(scope, value, &key, offset)?;
                        if let Some((arguments, offset)) = call {
                            return self.resume_call(
                                task,
                                scope,
                                Operand::Reference(reference),
                                arguments,
                                offset,
                            );
                        }
                        value = self.get(&reference)?;
                    } else {
                        task.expressions
                            .push(ExpressionFrame::MemberKey(scope, value, offset, call));
                        return self.resumable_expression(task, scope, &key);
                    }
                }
                ExpressionFrame::MemberKey(scope, base, offset, call) => {
                    let reference = self.member_reference_with_key(base, value, offset)?;
                    if let Some((arguments, offset)) = call {
                        return self.resume_call(
                            task,
                            scope,
                            Operand::Reference(reference),
                            arguments,
                            offset,
                        );
                    }
                    value = self.get(&reference)?;
                }
                ExpressionFrame::Argument(mut call, spread) => {
                    if spread {
                        let mut iterator = self.iterate(value)?;
                        while let Some(value) = iterator.next(self)? {
                            call.values.push(value);
                        }
                    } else {
                        call.values.push(value);
                    }
                    return self.resume_arguments(task, call);
                }
                ExpressionFrame::Right(scope, operator, right) => {
                    let run_right = match operator {
                        "&&" => value.truthy(),
                        "||" => !value.truthy(),
                        "??" => value.nullish(),
                        _ => {
                            task.expressions
                                .push(ExpressionFrame::Binary(operator, value.clone()));
                            true
                        }
                    };
                    if run_right {
                        return self.resumable_expression(task, scope, &right);
                    }
                }
                ExpressionFrame::Binary(operator, left) => {
                    value = self.binary(operator, left, value)?
                }
                ExpressionFrame::Branch(scope, yes, no) => {
                    return self.resumable_expression(
                        task,
                        scope,
                        if value.truthy() { &yes } else { &no },
                    );
                }
            }
        }
        Ok(ExpressionProgress::Ready(value))
    }

    fn resume_array_literal(
        &mut self,
        task: &mut Task,
        mut literal: ArrayLiteral,
    ) -> RuntimeResult<ExpressionProgress> {
        let scope = literal.scope;
        while let Some(entry) = literal.remaining.next() {
            let Some(expr) = entry else {
                literal.index += 1;
                continue;
            };
            let (expr, spread) = match expr {
                Expr::Spread(inner) => (*inner, true),
                other => (other, false),
            };
            if expression_suspends(&expr) {
                task.expressions
                    .push(ExpressionFrame::ArrayElement(literal, spread));
                return self.resumable_expression(task, scope, &expr);
            }
            let value = self.eval(scope, &expr)?;
            self.append_literal_value(literal.array, &mut literal.index, value, spread)?;
        }
        self.objects[literal.array.0].kind = ObjectKind::Array(literal.index);
        self.resume_value(task, Value::Object(literal.array))
    }

    fn resume_object_literal(
        &mut self,
        task: &mut Task,
        mut literal: ObjectLiteral,
        mut pending: Option<(Value, Property)>,
    ) -> RuntimeResult<ExpressionProgress> {
        let scope = literal.scope;
        let object = literal.object;
        loop {
            let (name, property) = if let Some(entry) = pending.take() {
                entry
            } else if let Some((expr, property)) = literal.remaining.next() {
                if expression_suspends(&expr) {
                    task.expressions
                        .push(ExpressionFrame::PropertyName(literal, Box::new(property)));
                    return self.resumable_expression(task, scope, &expr);
                }
                (self.eval(scope, &expr)?, property)
            } else {
                break;
            };
            if matches!(property, Property::Spread) {
                self.copy_data_properties(object, name, &Default::default())?;
                continue;
            }
            let key = if matches!(property, Property::Proto(_)) {
                None
            } else {
                Some(self.to_property_key(name)?)
            };
            match property {
                Property::Data(expr) | Property::Proto(expr) => {
                    if expression_suspends(&expr) {
                        task.expressions
                            .push(ExpressionFrame::PropertyValue(literal, key));
                        return self.resumable_expression(task, scope, &expr);
                    }
                    let value = self.eval(scope, &expr)?;
                    self.literal_value(object, key, value)?;
                }
                _ => self.literal_method(scope, object, key.unwrap(), &property)?,
            }
        }
        self.resume_value(task, Value::Object(object))
    }

    fn resume_sequence(
        &mut self,
        task: &mut Task,
        scope: ScopeId,
        mut remaining: std::vec::IntoIter<Expr>,
    ) -> RuntimeResult<ExpressionProgress> {
        while let Some(expression) = remaining.next() {
            if remaining.len() == 0 {
                return self.resumable_expression(task, scope, &expression);
            }
            if expression_suspends(&expression) {
                task.expressions
                    .push(ExpressionFrame::Sequence(scope, remaining));
                return self.resumable_expression(task, scope, &expression);
            }
            self.eval(scope, &expression)?;
        }
        unreachable!("sequence has at least one expression")
    }

    fn resume_call(
        &mut self,
        task: &mut Task,
        scope: ScopeId,
        callee: Operand,
        arguments: Vec<Expr>,
        offset: usize,
    ) -> RuntimeResult<ExpressionProgress> {
        let function = callee.value(self)?;
        self.resume_arguments(
            task,
            Call {
                scope,
                callee,
                construct: false,
                function,
                remaining: arguments.into_iter(),
                values: Vec::new(),
                offset,
            },
        )
    }

    fn resume_arguments(
        &mut self,
        task: &mut Task,
        mut call: Call,
    ) -> RuntimeResult<ExpressionProgress> {
        let scope = call.scope;
        while let Some(argument) = call.remaining.next() {
            let (argument, spread) = match &argument {
                Expr::Spread(inner) => (inner.as_ref(), true),
                value => (value, false),
            };
            if expression_suspends(argument) {
                task.expressions
                    .push(ExpressionFrame::Argument(call, spread));
                return self.resumable_expression(task, scope, argument);
            }
            let value = self.eval(scope, argument)?;
            if spread {
                let mut iterator = self.iterate(value)?;
                while let Some(value) = iterator.next(self)? {
                    call.values.push(value);
                }
            } else {
                call.values.push(value);
            }
        }
        let value = if call.construct {
            self.construct(call.function, call.values)
                .map_err(|fault| fault.at_call(call.offset))?
        } else {
            self.call_expression(scope, call.callee, call.function, call.values, call.offset)?
        };
        self.resume_value(task, value)
    }
}

pub(in crate::js) fn parameters_suspend(
    parameters: &[super::parser::Parameter],
    rest: Option<&ParameterPattern>,
) -> bool {
    parameters.iter().any(|parameter| {
        parameter
            .default
            .as_deref()
            .is_some_and(expression_suspends)
            || bindings::suspends(&parameter.pattern)
    }) || rest.is_some_and(bindings::suspends)
}

fn expression_suspends(expression: &Expr) -> bool {
    match expression {
        Expr::Import(_, inner, options) => expression_suspends(inner) || options.as_deref().is_some_and(expression_suspends),
        Expr::Group(inner) | Expr::Unary(_, inner) | Expr::Spread(inner) => {
            expression_suspends(inner)
        }
        Expr::Class(class) => class.heritage.as_deref().is_some_and(expression_suspends),
        Expr::Construct(callee, arguments, _) | Expr::Call(callee, arguments, _) => {
            expression_suspends(callee) || arguments.iter().any(expression_suspends)
        }
        Expr::Member(base, key, _) => expression_suspends(base) || expression_suspends(key),
        Expr::Array(elements)=>elements.iter().flatten().any(expression_suspends),
        Expr::Object(entries)=>entries.iter().any(|(key,property)|expression_suspends(key)||matches!(property,Property::Data(expr)|Property::Proto(expr) if expression_suspends(expr))),
        Expr::Suspend(..) => true,
        Expr::PrivateIn(_, inner) => expression_suspends(inner),
        Expr::Sequence(items) => items.iter().any(expression_suspends),
        Expr::Assignment("=", _, _, value) => expression_suspends(value),
        Expr::Binary(_, left, right) => expression_suspends(left) || expression_suspends(right),
        Expr::Conditional(test, yes, no) => {
            expression_suspends(test) || expression_suspends(yes) || expression_suspends(no)
        }
        _ => false,
    }
}

pub(super) fn statement_suspends(statement: &Stmt) -> bool {
    match statement {
        Stmt::Expression(expr) | Stmt::Throw(expr) => expression_suspends(expr),
        Stmt::Return(expr) => expr.as_ref().is_some_and(expression_suspends),
        Stmt::Bindings(_, declarations) => declarations.iter().any(|declaration| {
            bindings::suspends(&declaration.pattern)
                || declaration.init.as_ref().is_some_and(expression_suspends)
        }),
        Stmt::Block(body) | Stmt::Switch(_, _, body) => body.iter().any(statement_suspends),
        Stmt::ForIn(_, input, body) => expression_suspends(input) || statement_suspends(body),
        Stmt::ForOf(_, input, body, awaited) => {
            *awaited || expression_suspends(input) || statement_suspends(body)
        }
        Stmt::Label(_, body) => statement_suspends(body),
        Stmt::If(test, yes, no) => {
            expression_suspends(test)
                || statement_suspends(yes)
                || no.as_deref().is_some_and(statement_suspends)
        }
        Stmt::While(test, body) | Stmt::DoWhile(test, body) => {
            expression_suspends(test) || statement_suspends(body)
        }
        Stmt::For {
            initializer,
            condition,
            update,
            body,
        } => {
            initializer.as_deref().is_some_and(statement_suspends)
                || condition.as_deref().is_some_and(expression_suspends)
                || update.as_deref().is_some_and(expression_suspends)
                || statement_suspends(body)
        }
        Stmt::Try {
            body,
            catch,
            finally,
        } => {
            body.iter().any(statement_suspends)
                || catch.as_ref().is_some_and(|(parameter, body)| {
                    parameter.as_deref().is_some_and(bindings::suspends)
                        || body.iter().any(statement_suspends)
                })
                || finally
                    .as_ref()
                    .is_some_and(|body| body.iter().any(statement_suspends))
        }
        _ => false,
    }
}

fn resumable_receiver() -> Fault {
    Error::new(ErrorKind::Type, "async generator receiver required").into()
}
