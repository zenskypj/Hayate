//! Resumable function bodies share ordinary scopes and support generators and async functions.
use std::{collections::VecDeque, sync::Arc};

use super::{
    Completion, Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Operand, Realm, Reference,
    RuntimeResult, ScopeId, Value, error_name,
    iterators::Iterator as JsIterator,
    parser::{
        BindingKind, Expr, Function, FunctionKind, IterationTarget, ParameterPattern, Stmt,
        Suspension,
    },
    symbols::WellKnown,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Next,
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
    Sequence(ScopeId, std::vec::IntoIter<Expr>),
    Assignment(Reference),
    AssignmentPattern(ScopeId, Box<Expr>),
    Unary(&'static str),
    Import(ScopeId),
    PrivateIn(ScopeId, String),
    Callee(ScopeId, Vec<Expr>, usize),
    MemberBase(ScopeId, Box<Expr>, usize, Option<(Vec<Expr>, usize)>),
    MemberKey(ScopeId, Value, usize, Option<(Vec<Expr>, usize)>),
    Argument(Call, bool),
    Right(ScopeId, &'static str, Box<Expr>),
    Binary(&'static str, Value),
    Branch(ScopeId, Box<Expr>, Box<Expr>),
}

#[derive(Debug)]
struct Call {
    scope: ScopeId,
    callee: Operand,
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
    catch: Option<(Option<String>, Arc<[Stmt]>)>,
    finally: Option<Arc<[Stmt]>>,
    pending: Option<RuntimeResult<Option<Value>>>,
}

#[derive(Debug)]
pub(super) struct State {
    task: Option<Task>,
    pending: VecDeque<(ObjectId, Value)>,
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
        for (object, value) in &self.pending {
            mark.object(*object);
            mark.value(value);
        }
    }
}

impl Task {
    fn trace(&self, mark: &mut super::gc::Mark) {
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
            | Self::Import(scope)
            | Self::PrivateIn(scope, _)
            | Self::Callee(scope, _, _)
            | Self::MemberBase(scope, _, _, _)
            | Self::Right(scope, _, _)
            | Self::Branch(scope, _, _) => mark.scope(*scope),
            Self::Assignment(reference) => reference.trace(mark),
            Self::MemberKey(_, value, _, _) | Self::Binary(_, value) => mark.value(value),
            Self::Argument(call, _) => call.trace(mark),
            Self::Suspend(_) | Self::Unary(_) => {}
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
                body: Arc::clone(&function.body),
                statement: 0,
                binding: 0,
            }],
            resume: Resume::Ignore,
            phase: None,
            handlers: Vec::new(),
            expressions: Vec::new(),
            loops: Vec::new(),
            delegate: None,
            kind: function.kind,
        };
        let id = self.object(ObjectKind::Resumable(Box::new(State {
            task: Some(task),
            pending: promise
                .into_iter()
                .map(|id| (id, Value::Undefined))
                .collect(),
            kind: function.kind,
            active: function.kind == FunctionKind::Async,
            started: false,
            complete: false,
        })))?;
        if function.kind == FunctionKind::AsyncGenerator {
            let next = self.function_builtin("next", 1, Native::Resumable(Method::Next));
            self.install_builtin_method(id, "next", next);
            let identity = self.function_builtin(
                "[Symbol.asyncIterator]",
                0,
                Native::Iterator(super::iterators::Method::Identity),
            );
            let key = self.symbol_key(WellKnown::AsyncIterator);
            self.objects[id.0]
                .properties
                .insert(key, Value::Object(identity));
        } else if function.kind == FunctionKind::Generator {
            let prototype = self.sync_generator_prototype();
            self.objects[id.0].prototype = Some(prototype);
        } else {
            self.advance_resumable(id, Ok(Value::Undefined))?;
        }
        Ok(Value::Object(id))
    }

    pub(super) fn sync_generator_prototype(&mut self) -> ObjectId {
        if let Some(prototype) = self.generator_prototype {
            return prototype;
        }
        use GeneratorOperation::{Next, Return, Throw};
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = self.iterator_prototype;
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
        self.generator_prototype = Some(prototype);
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

    fn return_from_generator(&mut self, task: &mut Task, value: Value) -> RuntimeResult<Step> {
        task.expressions.clear();
        task.resume = Resume::Ignore;
        self.continue_resumable(task, Ok(Some(value)))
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
            Method::Next => {
                let Value::Object(id) = receiver else {
                    return Err(resumable_receiver());
                };
                if !matches!(&self.objects[id.0].kind, ObjectKind::Resumable(state) if state.kind == FunctionKind::AsyncGenerator)
                {
                    return Err(resumable_receiver());
                }
                let promise = self.host_promise()?;
                self.state(id).pending.push_back((promise, value));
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
        while let Some((promise, value)) = self.state(id).pending.front().cloned() {
            if self.state(id).complete {
                self.state(id).pending.pop_front();
                let result = self.iterator_result(Value::Undefined, true);
                self.settle_host_promise(promise, result)?;
                continue;
            }
            self.state(id).active = true;
            self.advance_resumable(id, Ok(value))?;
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
        let (output, _) = state.pending.pop_front().unwrap();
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
                task.expressions.clear();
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
                    task.expressions.clear();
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
            } => {
                let (iterator, async_iterator) = if awaiting {
                    self.async_iterate(value)?
                } else {
                    (self.iterate(value)?, false)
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
                    iteration: Some((target, iterator)),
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
                if let Some(parameter) = parameter {
                    self.bind(scope, &parameter, BindingKind::Let, Some(reason))?;
                }
                self.instantiate(scope, &body, false)?;
                task.stack.push(List {
                    scope,
                    body,
                    statement: 0,
                    binding: 0,
                });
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
                Stmt::ForOf(..) if statement_suspends(statement) => {
                    list.statement += 1;
                    if let Some(step) = self.begin_resumable_for_of(task, scope, statement, &[])? {
                        return Ok(step);
                    }
                    continue;
                }
                Stmt::Label(labels, body)
                    if matches!(body.as_ref(), Stmt::ForOf(..)) && statement_suspends(body) =>
                {
                    list.statement += 1;
                    if let Some(step) = self.begin_resumable_for_of(task, scope, body, labels)? {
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
                    let catch = catch.clone();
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

    fn begin_resumable_for_of(
        &mut self,
        task: &mut Task,
        outer: ScopeId,
        statement: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<Option<Step>> {
        let Stmt::ForOf(target, input, body, awaiting) = statement else {
            unreachable!()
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
                awaiting: *awaiting,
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
                condition.clone(),
                update.clone(),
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
            let value = self.read_property(&result, &"value".into())?;
            task.resume = Resume::AsyncIterationItem;
            return Ok(Some(Step::Await(value)));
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
        if let Some((target, iterator)) = &mut entry.iteration {
            let value = match iterator.next(self) {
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
                Expr::Import(inner) if expression_suspends(inner) => {
                    task.expressions.push(ExpressionFrame::Import(scope));
                    inner
                }
                Expr::Suspend(operation, value) => {
                    task.expressions.push(ExpressionFrame::Suspend(*operation));
                    value
                }
                Expr::Sequence(items) if items.iter().any(expression_suspends) => {
                    return self.resume_sequence(task, scope, items.clone().into_iter());
                }
                Expr::Assignment("=", target, inner) if expression_suspends(inner) => {
                    let frame = if matches!(target.as_ref(), Expr::Array(_) | Expr::Object(_)) {
                        ExpressionFrame::AssignmentPattern(scope, target.clone())
                    } else {
                        ExpressionFrame::Assignment(self.reference(scope, target)?)
                    };
                    task.expressions.push(frame);
                    inner
                }
                Expr::Unary(operator, inner) if expression_suspends(inner) => {
                    task.expressions.push(ExpressionFrame::Unary(operator));
                    inner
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
                ExpressionFrame::Import(scope) => {
                    value = self.dynamic_module_import(scope, value)?
                }
                ExpressionFrame::Suspend(Suspension::Await) => {
                    return Ok(ExpressionProgress::Paused(Step::Await(value)));
                }
                ExpressionFrame::Suspend(Suspension::YieldStar) => {
                    if task.kind != FunctionKind::Generator {
                        return Err(
                            Error::new(ErrorKind::Type, "async yield* is not supported").into()
                        );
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
                ExpressionFrame::Sequence(scope, remaining) => {
                    return self.resume_sequence(task, scope, remaining);
                }
                ExpressionFrame::Assignment(reference) => self.set(reference, value.clone())?,
                ExpressionFrame::AssignmentPattern(scope, target) => {
                    self.assign_pattern(scope, &target, value.clone())?;
                }
                ExpressionFrame::PrivateIn(scope, name) => {
                    value = self.has_private_element(scope, &name, value)?
                }
                ExpressionFrame::Unary(operator) => value = self.unary_value(operator, value)?,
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
        let value =
            self.call_expression(scope, call.callee, call.function, call.values, call.offset)?;
        self.resume_value(task, value)
    }
}

fn expression_suspends(expression: &Expr) -> bool {
    match expression {
        Expr::Group(inner) | Expr::Unary(_, inner) | Expr::Spread(inner) | Expr::Import(inner) => {
            expression_suspends(inner)
        }
        Expr::Call(callee, arguments, _) => {
            expression_suspends(callee) || arguments.iter().any(expression_suspends)
        }
        Expr::Member(base, key, _) => expression_suspends(base) || expression_suspends(key),
        Expr::Suspend(..) => true,
        Expr::PrivateIn(_, inner) => expression_suspends(inner),
        Expr::Sequence(items) => items.iter().any(expression_suspends),
        Expr::Assignment("=", _, value) => expression_suspends(value),
        Expr::Binary(_, left, right) => expression_suspends(left) || expression_suspends(right),
        Expr::Conditional(test, yes, no) => {
            expression_suspends(test) || expression_suspends(yes) || expression_suspends(no)
        }
        _ => false,
    }
}

fn statement_suspends(statement: &Stmt) -> bool {
    match statement {
        Stmt::Expression(expr) | Stmt::Throw(expr) => expression_suspends(expr),
        Stmt::Return(expr) => expr.as_ref().is_some_and(expression_suspends),
        Stmt::Bindings(_, declarations) => declarations
            .iter()
            .any(|declaration| declaration.init.as_ref().is_some_and(expression_suspends)),
        Stmt::Block(body) => body.iter().any(statement_suspends),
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
                || condition.as_ref().is_some_and(expression_suspends)
                || update.as_ref().is_some_and(expression_suspends)
                || statement_suspends(body)
        }
        Stmt::Try {
            body,
            catch,
            finally,
        } => {
            body.iter().any(statement_suspends)
                || catch
                    .as_ref()
                    .is_some_and(|(_, body)| body.iter().any(statement_suspends))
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
