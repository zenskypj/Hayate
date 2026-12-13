//! ECMAScript test host. Only standalone test runners opt in. A worker owns
//! its entire heap. Messages carry shared backing stores or strings, never
//! ObjectIds or references to mutable interpreter state.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use super::{
    Completion, Error, ErrorKind, Limits, Native, ObjectKind, Realm, RuntimeResult, Value,
    binary::{atomics::Agent, shared::Shared},
    gc::Mark,
    parser,
};

type Broadcast = (Arc<Shared>, i32);
type Report = Result<String, Error>;

#[derive(Debug, Clone, Copy)]
pub(super) enum Method {
    IsHtmlDda,
    EvalScript,
    CreateRealm,
    Detach,
    Gc,
    ClearKept,
    Start,
    Receive,
    Broadcast,
    Report,
    GetReport,
    Leaving,
    Sleep,
    MonotonicNow,
    SetTimeout,
}

enum Role {
    Main {
        workers: Vec<(SyncSender<Broadcast>, thread::JoinHandle<()>)>,
        inbox: Receiver<Report>,
    },
    Worker {
        inbox: Receiver<Broadcast>,
        leaving: bool,
    },
}

pub(super) struct Host {
    role: Role,
    reports: SyncSender<Report>,
    stop: Arc<AtomicBool>,
    epoch: Instant,
    timers: Vec<(Instant, Value)>,
}

impl Host {
    pub(super) fn trace(&self, mark: &mut Mark) {
        for (_, callback) in &self.timers {
            mark.value(callback);
        }
    }

    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Acquire) || matches!(self.role, Role::Worker { leaving: true, .. })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Role::Main { workers, .. } = &mut self.role {
            self.stop.store(true, Ordering::Release);
            for (sender, handle) in workers.drain(..) {
                drop(sender);
                let _ = handle.join();
            }
        }
    }
}

fn mismatch() -> Error {
    Error::new(
        ErrorKind::Type,
        "test agent operation is not available in this context",
    )
}

impl Realm {
    /// Construct a standalone conformance environment. Browsers and ordinary
    /// embedders never expose the privileged host object.
    pub fn for_test262(limits: Limits, can_block: bool) -> Self {
        let mut realm = Self::new(limits);
        realm.agent.can_block = can_block;
        let (reports, inbox) = mpsc::sync_channel(1024);
        realm.test_host = Some(Box::new(Host {
            role: Role::Main {
                workers: Vec::new(),
                inbox,
            },
            reports,
            stop: Arc::new(AtomicBool::new(false)),
            epoch: Instant::now(),
            timers: Vec::new(),
        }));
        realm.install_test_host();
        realm
    }

    pub(super) fn install_test_host(&mut self) -> super::ObjectId {
        // The full Unicode range occupies over 2 Mi UTF-16 units. Preserve
        // smaller caller budgets and leave array and source limits unchanged.
        if self.limits.source_bytes >= Limits::DEFAULT_SOURCE_BYTES {
            self.string_units = 4 * 1024 * 1024;
        }
        self.record_intrinsics();
        use Method::*;
        let obj = self.builtin(ObjectKind::Ordinary);
        self.define_global("$262", obj);
        let agent = self.builtin(ObjectKind::Ordinary);
        self.install_builtin_method(obj, "global", self.intrinsics.global);
        self.install_builtin_method(obj, "agent", agent);
        let dda = self
            .function_builtin("IsHTMLDDA", 0, Native::TestHost(IsHtmlDda))
            .with_html_dda();
        self.install_builtin_method(obj, "IsHTMLDDA", dda);
        self.install_builtin_method(
            obj,
            "AbstractModuleSource",
            self.intrinsics.module_source_constructor.unwrap(),
        );
        self.modules.install_test_source();
        for (name, n, op) in [
            ("evalScript", 1, EvalScript),
            ("createRealm", 0, CreateRealm),
            ("detachArrayBuffer", 1, Detach),
            ("gc", 0, Gc),
            ("clearKeptObjects", 0, ClearKept),
        ] {
            let function = self.function_builtin(name, n, Native::TestHost(op));
            self.install_builtin_method(obj, name, function);
        }
        let main = matches!(self.test_host.as_ref().unwrap().role, Role::Main { .. });
        for (name, n, op) in [
            ("start", 1, Start),
            ("broadcast", 2, Broadcast),
            ("getReport", 0, GetReport),
            ("receiveBroadcast", 1, Receive),
            ("report", 1, Report),
            ("leaving", 0, Leaving),
            ("sleep", 1, Sleep),
            ("monotonicNow", 0, MonotonicNow),
        ] {
            if matches!(op, Start | Broadcast | GetReport) && !main
                || matches!(op, Receive | Report | Leaving) && main
            {
                continue;
            }
            let function = self.function_builtin(name, n, Native::TestHost(op));
            self.install_builtin_method(agent, name, function);
        }
        let function = self.function_builtin("setTimeout", 2, Native::TestHost(SetTimeout));
        self.define_global("setTimeout", function);
        obj
    }

    /// Preserve the original harness identity before test code can rebind it.
    #[doc(hidden)]
    pub fn capture_test262_constructors(&mut self) {
        if self.test_host.is_some()
            && let Value::Object(id) = self.property(
                &Value::Object(self.intrinsics.global),
                &"Test262Error".into(),
            )
        {
            self.intrinsics
                .error_constructors
                .insert("Test262Error", id);
        }
    }

    fn run_agent(limits: Limits, agent: Agent, host: Host, source: String) {
        let mut realm = Self::new_with_agent(limits, agent);
        realm.test_host = Some(Box::new(host));
        realm.install_test_host();
        let result = realm
            .evaluate(&source)
            .and_then(|_| realm.drain_test262_jobs());
        if let Err(err) = result {
            let _ = realm.test_host.as_ref().unwrap().reports.try_send(Err(err));
        }
    }

    /// Run timer and waitAsync continuations on their owning thread. Keep
    /// the original evaluation budget across all tasks.
    pub fn drain_test262_jobs(&mut self) -> Result<(), Error> {
        while let Some(host) = self.test_host.as_mut() {
            if host.cancelled()
                || self
                    .output
                    .iter()
                    .any(|s| s.starts_with("Test262:AsyncTest"))
            {
                break;
            }
            let now = Instant::now();
            if self.deadline.is_some_and(|t| t <= now) {
                return Err(Error::new(
                    ErrorKind::Limit,
                    "test agent exceeded its time budget",
                ));
            }
            let timer = host
                .timers
                .iter()
                .enumerate()
                .min_by_key(|(_, (when, _))| *when)
                .map(|(i, _)| i);
            if let Some(index) = timer
                && host.timers[index].0 <= now
            {
                let (_, callback) = host.timers.remove(index);
                self.call(callback, Value::Undefined, vec![])
                    .map_err(|fault| self.public_error(fault))?;
            } else if !self.poll_atomic_waits() {
                if timer.is_none() && !self.agent.has_pending() {
                    break;
                }
                self.charge(1).map_err(|fault| self.public_error(fault))?;
                thread::sleep(Duration::from_millis(1));
                continue;
            }
            if let Some(err) = self.run_microtask_checkpoint(false).into_iter().next() {
                return Err(err);
            }
        }
        Ok(())
    }

    pub(super) fn test_native(&mut self, method: Method, args: Vec<Value>) -> RuntimeResult<Value> {
        use Method::*;
        let arg = |i| args.get(i).cloned().unwrap_or(Value::Undefined);
        match method {
            IsHtmlDda => return Ok(Value::Null),
            CreateRealm => return self.create_realm(),
            EvalScript => {
                let source = self.as_string(arg(0))?.to_string_lossy();
                if source.len() > self.limits.source_bytes {
                    return Err(
                        Error::new(ErrorKind::Limit, "test script exceeds the byte limit").into(),
                    );
                }
                let stmts = parser::parse(&source)?;
                self.instantiate(self.intrinsics.scope, &stmts, true)?;
                if let Completion::Normal(result) =
                    self.execute_list(self.intrinsics.scope, &stmts)?
                {
                    return Ok(result.unwrap_or(Value::Undefined));
                }
            }
            Detach => {
                let buffer = arg(0);
                if !matches!(buffer,Value::Object(id) if matches!(self.objects[id.0].kind,ObjectKind::DetachedArrayBuffer))
                {
                    self.transfer_array_buffer(buffer, Value::Number(0.0), true)?;
                }
            }
            Gc => {
                // The collector only runs at safe points. Rust locals on the
                // current interpreter stack are not yet traced roots.
                self.next_gc = 0;
            }
            ClearKept => self.weak_refs.clear_kept(),
            Start => {
                let source = self.as_string(arg(0))?.to_string_lossy();
                let host = self.test_host.as_mut().ok_or_else(mismatch)?;
                let Role::Main { workers, .. } = &mut host.role else {
                    return Err(mismatch().into());
                };
                if workers.len() >= 32 {
                    return Err(Error::new(ErrorKind::Limit, "test agent limit exceeded").into());
                }
                let (sender, inbox) = mpsc::sync_channel(64);
                let agent = self.agent.worker(host.stop.clone());
                let worker = Host {
                    role: Role::Worker {
                        inbox,
                        leaving: false,
                    },
                    reports: host.reports.clone(),
                    stop: host.stop.clone(),
                    epoch: host.epoch,
                    timers: Vec::new(),
                };
                let limits = self.limits;
                let handle = thread::Builder::new()
                    .name("test262-agent".into())
                    .stack_size(16 * 1024 * 1024)
                    .spawn(move || Self::run_agent(limits, agent, worker, source))
                    .map_err(|_| Error::new(ErrorKind::Limit, "could not start test agent"))?;
                workers.push((sender, handle));
            }
            Broadcast => {
                let Value::Object(id) = arg(0) else {
                    return Err(mismatch().into());
                };
                let ObjectKind::SharedArrayBuffer(store) = &self.objects[id.0].kind else {
                    return Err(mismatch().into());
                };
                let store = Arc::clone(store);
                let number = super::to_u32(self.as_number(arg(1))?) as i32;
                let Role::Main { workers, .. } = &self.test_host.as_ref().unwrap().role else {
                    return Err(mismatch().into());
                };
                for (sender, _) in workers {
                    if let Err(mpsc::TrySendError::Full(_)) =
                        sender.try_send((store.clone(), number))
                    {
                        return Err(Error::new(ErrorKind::Limit, "test agent inbox is full").into());
                    }
                }
            }
            Receive => {
                if !self.callable(&arg(0)) {
                    return Err(mismatch().into());
                }
                let host = self.test_host.as_ref().unwrap();
                let Role::Worker { inbox, .. } = &host.role else {
                    return Err(mismatch().into());
                };
                let (store, number) = loop {
                    if host.cancelled() || self.deadline.is_some_and(|t| t <= Instant::now()) {
                        return Err(Error::new(ErrorKind::Limit, "agent interrupted").into());
                    }
                    match inbox.recv_timeout(Duration::from_millis(10)) {
                        Ok(packet) => break packet,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Err(mismatch().into()),
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                    }
                };
                let buffer = self.object(ObjectKind::SharedArrayBuffer(store))?;
                self.objects[buffer.0].prototype = self.intrinsics.shared_prototype;
                return self.call(
                    arg(0),
                    Value::Undefined,
                    vec![Value::Object(buffer), Value::Number(number as f64)],
                );
            }
            Report => {
                let message = self.as_string(arg(0))?.to_string_lossy();
                self.test_host
                    .as_ref()
                    .unwrap()
                    .reports
                    .try_send(Ok(message))
                    .map_err(|_| Error::new(ErrorKind::Limit, "test report queue full"))?;
            }
            GetReport => {
                let Role::Main { inbox, .. } = &self.test_host.as_ref().unwrap().role else {
                    return Err(mismatch().into());
                };
                return match inbox.try_recv() {
                    Ok(Ok(s)) => Ok(Value::String(s.as_str().into())),
                    Ok(Err(error)) => Err(error.into()),
                    Err(_) => Ok(Value::Null),
                };
            }
            Leaving => {
                let Role::Worker { leaving, .. } = &mut self.test_host.as_mut().unwrap().role
                else {
                    return Err(mismatch().into());
                };
                *leaving = true;
            }
            Sleep | SetTimeout => {
                let timer = matches!(method, SetTimeout);
                let delay = self.as_number(arg(usize::from(timer)))?.max(0.0);
                if delay > 60_000.0 {
                    return Err(
                        Error::new(ErrorKind::Limit, "test timer exceeds time limit").into(),
                    );
                }
                let end = Instant::now() + Duration::from_secs_f64(delay / 1000.);
                if timer {
                    if !self.callable(&arg(0)) {
                        return Err(mismatch().into());
                    }
                    self.allocate()?;
                    self.test_host.as_mut().unwrap().timers.push((end, arg(0)));
                } else {
                    while let Some(remaining) = end.checked_duration_since(Instant::now()) {
                        if self.test_host.as_ref().unwrap().cancelled()
                            || self.deadline.is_some_and(|d| Instant::now() >= d)
                        {
                            return Err(
                                Error::new(ErrorKind::Limit, "test sleep interrupted").into()
                            );
                        }
                        thread::sleep(remaining.min(Duration::from_millis(10)));
                    }
                }
            }
            MonotonicNow => {
                return Ok(Value::Number(
                    self.test_host
                        .as_ref()
                        .unwrap()
                        .epoch
                        .elapsed()
                        .as_secs_f64()
                        * 1000.,
                ));
            }
        }
        Ok(Value::Undefined)
    }
}
