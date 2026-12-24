//! Agent-local state and atomic operations. Only storage, waiter tokens and
//! cancellation signals cross threads. Promises stay on their owning agent.
use super::shared::Shared;
use super::{
    Attributes, Element, Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult,
    Value, View, WellKnown,
};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub(in crate::js::runtime) struct Agent {
    pub(in crate::js::runtime) cluster: Option<Arc<()>>,
    pub(in crate::js::runtime) can_block: bool,
    stop: Option<Arc<AtomicBool>>,
    pending: Vec<(ObjectId, Arc<Waiter>)>,
}

impl Agent {
    pub(in crate::js::runtime) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(in crate::js::runtime) fn standalone() -> Self {
        Self {
            cluster: Some(Arc::new(())),
            ..Self::default()
        }
    }

    /// Whether the owner of this worker asked it to stop.
    pub(in crate::js::runtime) fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|stop| stop.load(Ordering::Acquire))
    }

    pub(in crate::js::runtime) fn worker(&self, stop: Arc<AtomicBool>) -> Self {
        Self {
            cluster: self.cluster.clone(),
            can_block: true,
            stop: Some(stop),
            ..Self::default()
        }
    }

    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        for (id, _) in &self.pending {
            mark.object(*id);
        }
    }
}

#[derive(Debug)]
pub(super) struct Waiter {
    offset: usize,
    deadline: Option<Instant>,
    signalled: Mutex<bool>,
    wake: Condvar,
}

impl Waiter {
    fn result(&self, signalled: bool) -> Option<&'static str> {
        if signalled {
            Some("ok")
        } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
            Some("timed-out")
        } else {
            None
        }
    }

    fn block(&self, agent: &Agent, deadline: Option<Instant>) -> RuntimeResult<Value> {
        let mut signal = self.signalled.lock().unwrap();
        loop {
            if let Some(result) = self.result(*signal) {
                return Ok(Value::String(result.into()));
            }
            let now = Instant::now();
            if agent
                .stop
                .as_ref()
                .is_some_and(|stop| stop.load(Ordering::Acquire))
                || deadline.is_some_and(|d| now >= d)
            {
                return Err(Error::new(ErrorKind::Limit, "atomic wait interrupted").into());
            }
            let delay = self
                .deadline
                .map_or(Duration::MAX, |d| d.saturating_duration_since(now))
                .min(Duration::from_millis(25));
            (signal, _) = self.wake.wait_timeout(signal, delay).unwrap();
        }
    }
}

impl Shared {
    fn notify(&self, offset: usize, mut count: usize) -> usize {
        let requested = count;
        let mut queue = self.waiters.lock().unwrap();
        queue.retain(|weak| {
            let Some(waiter) = weak.upgrade() else {
                return false;
            };
            if count == 0 || waiter.offset != offset {
                return true;
            }
            let mut signal = waiter.signalled.lock().unwrap();
            if waiter.result(*signal).is_none() {
                count -= 1;
                *signal = true;
                waiter.wake.notify_one();
            }
            false
        });
        requested - count
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::js::runtime) enum Method {
    Add,
    And,
    CompareExchange,
    Exchange,
    IsLockFree,
    Load,
    Notify,
    Or,
    Pause,
    Store,
    Sub,
    Wait,
    WaitAsync,
    Xor,
}

fn bits(bytes: &[u8]) -> u64 {
    match bytes.len() {
        1 => u64::from(bytes[0]),
        2 => u64::from(u16::from_ne_bytes(bytes.try_into().unwrap())),
        4 => u64::from(u32::from_ne_bytes(bytes.try_into().unwrap())),
        8 => u64::from_ne_bytes(bytes.try_into().unwrap()),
        _ => unreachable!(),
    }
}

fn update(method: Method, bytes: &mut [u8], operand: u64, replacement: u64) {
    use Method::*;
    let old = bits(bytes);
    let value = match method {
        Add => old.wrapping_add(operand),
        Sub => old.wrapping_sub(operand),
        And => old & operand,
        Or => old | operand,
        Xor => old ^ operand,
        CompareExchange if old == operand => replacement,
        CompareExchange => old,
        Exchange | Store => operand,
        _ => unreachable!(),
    };
    match bytes.len() {
        1 => bytes[0] = value as u8,
        2 => bytes.copy_from_slice(&(value as u16).to_ne_bytes()),
        4 => bytes.copy_from_slice(&(value as u32).to_ne_bytes()),
        8 => bytes.copy_from_slice(&value.to_ne_bytes()),
        _ => unreachable!(),
    }
}

impl Realm {
    pub(in crate::js::runtime) fn install_atomics(&mut self) {
        use Method::*;
        let atomics = self.builtin(ObjectKind::Ordinary);
        self.symbol_property(
            atomics,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Atomics".into()),
            Attributes::data(false, false, true),
        );
        for (name, n, op) in [
            ("add", 3, Add),
            ("and", 3, And),
            ("compareExchange", 4, CompareExchange),
            ("exchange", 3, Exchange),
            ("isLockFree", 1, IsLockFree),
            ("load", 2, Load),
            ("notify", 3, Notify),
            ("or", 3, Or),
            ("pause", 0, Pause),
            ("store", 3, Store),
            ("sub", 3, Sub),
            ("wait", 4, Wait),
            ("waitAsync", 4, WaitAsync),
            ("xor", 3, Xor),
        ] {
            let function = self.function_builtin(name, n, Native::Atomic(op));
            self.install_builtin_method(atomics, name, function);
        }
        self.define_global("Atomics", atomics);
    }

    fn integer_view(&self, value: Value, waitable: bool) -> RuntimeResult<View> {
        if let Value::Object(id) = value
            && let ObjectKind::TypedArray(view) = self.objects[id.0].kind
        {
            let valid = if waitable {
                matches!(view.element, Element::I32 | Element::I64)
            } else {
                view.element.integer() && view.element != Element::U8Clamped
            };
            if valid {
                return self.require_view(view);
            }
        }
        Err(Error::new(ErrorKind::Type, "expected an integer typed array").into())
    }

    pub(in crate::js::runtime) fn atomic_native(
        &mut self,
        method: Method,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Method::*;
        let arg = |i| args.get(i).cloned().unwrap_or(Value::Undefined);
        match method {
            IsLockFree => {
                return Ok(Value::Boolean(matches!(
                    self.as_number(arg(0))?.trunc(),
                    1.0 | 2.0 | 4.0 | 8.0
                )));
            }
            Pause => {
                std::hint::spin_loop();
                return Ok(Value::Undefined);
            }
            _ => {}
        }
        let view = self.integer_view(arg(0), matches!(method, Notify | Wait | WaitAsync))?;
        if !matches!(method, Load | Notify | Wait | WaitAsync) {
            self.require_mutable_buffer(view.buffer)?;
        }
        let shared = match &self.objects[view.buffer.0].kind {
            ObjectKind::SharedArrayBuffer(store) => Some(store.clone()),
            _ => None,
        };
        if matches!(method, Wait | WaitAsync) && shared.is_none() {
            return Err(Error::new(ErrorKind::Type, "wait requires shared storage").into());
        }
        let index = self.buffer_index(arg(1), usize::MAX)?;
        if index >= view.length {
            return Err(Error::new(ErrorKind::Range, "atomic index outside view").into());
        }
        let size = view.element.size();
        let offset = view.offset + index * size;
        if method == Notify {
            let count = if arg(2) == Value::Undefined {
                usize::MAX
            } else {
                self.as_number(arg(2))? as usize
            };
            let woke = shared.map_or(0, |store| store.notify(offset, count));
            return Ok(Value::Number(woke as f64));
        }
        let mut stored = Value::Undefined;
        let operand = if method == Load {
            0
        } else {
            let value = if method == Store {
                stored = if view.element.bigint() {
                    Value::BigInt(self.to_bigint(arg(2))?)
                } else {
                    let n = self.as_number(arg(2))?.trunc();
                    Value::Number(if n == 0.0 || n.is_nan() { 0.0 } else { n })
                };
                stored.clone()
            } else {
                arg(2)
            };
            bits(&view.element.encode(self, value)?[..size])
        };
        if matches!(method, Wait | WaitAsync) {
            let timeout = self.as_number(arg(3))?;
            let timeout = if timeout.is_nan() {
                f64::INFINITY
            } else {
                timeout.max(0.0)
            };
            if method == Wait && !self.agent.can_block {
                return Err(Error::new(ErrorKind::Type, "this agent cannot block").into());
            }
            return self.wait_on_location(
                shared.unwrap(),
                offset,
                size,
                operand,
                timeout,
                method == WaitAsync,
            );
        }
        let replacement = if method == CompareExchange {
            bits(&view.element.encode(self, arg(3))?[..size])
        } else {
            0
        };
        // Conversion may have detached or resized the backing buffer.
        if index >= self.require_view(view)?.length {
            return Err(Error::new(ErrorKind::Range, "atomic index outside resized view").into());
        }
        if method == Load {
            return Ok(self.typed_element(view, index).unwrap());
        }
        let change = |bytes: &mut [u8]| update(method, bytes, operand, replacement);
        let old = if let Some(shared) = shared {
            shared.modify(offset, size, change)
        } else {
            let ObjectKind::ArrayBuffer(bytes) = &mut self.objects[view.buffer.0].kind else {
                unreachable!()
            };
            let slot = &mut bytes[offset..offset + size];
            let mut old = [0; 8];
            old[..size].copy_from_slice(slot);
            change(slot);
            old
        };
        Ok(if method == Store {
            stored
        } else {
            view.element.read(&old[..size])
        })
    }

    fn wait_on_location(
        &mut self,
        store: Arc<Shared>,
        offset: usize,
        size: usize,
        expected: u64,
        timeout: f64,
        asynchronous: bool,
    ) -> RuntimeResult<Value> {
        // Serialize comparison and registration with notify. No JS callback
        // runs with the queue held, and blocking always releases its lock.
        let immediate = {
            let mut queue = store.waiters.lock().unwrap();
            let mut bytes = [0; 8];
            store.read(offset, &mut bytes[..size]);
            if bits(&bytes[..size]) != expected {
                Ok("not-equal")
            } else if timeout == 0.0 {
                Ok("timed-out")
            } else {
                let deadline = Duration::try_from_secs_f64(timeout / 1000.0)
                    .ok()
                    .and_then(|d| Instant::now().checked_add(d));
                let waiter = Arc::new(Waiter {
                    offset,
                    deadline,
                    signalled: Mutex::new(false),
                    wake: Condvar::new(),
                });
                if queue.len() >= 256 {
                    queue.retain(|w| w.strong_count() > 0);
                }
                queue.push_back(Arc::downgrade(&waiter));
                Err(waiter)
            }
        };
        if !asynchronous {
            return match immediate {
                Ok(text) => Ok(Value::String(text.into())),
                Err(waiter) => waiter.block(&self.agent, self.deadline),
            };
        }
        let result = self.object(ObjectKind::Ordinary)?;
        let pending = immediate.is_err();
        let value = match immediate {
            Ok(text) => Value::String(text.into()),
            Err(waiter) => {
                let promise = self.host_promise()?;
                self.agent.pending.push((promise, waiter));
                Value::Object(promise)
            }
        };
        self.create_data_property(result, "async".into(), Value::Boolean(pending))?;
        self.create_data_property(result, "value".into(), value)?;
        Ok(Value::Object(result))
    }

    pub(in crate::js::runtime) fn poll_atomic_waits(&mut self) -> bool {
        if self.agent.pending.is_empty() {
            return false;
        }
        let mut ready = Vec::new();
        self.agent.pending.retain(|(promise, waiter)| {
            if let Some(result) = waiter.result(*waiter.signalled.lock().unwrap()) {
                ready.push((*promise, result));
                false
            } else {
                true
            }
        });
        let changed = !ready.is_empty();
        for (promise, result) in ready {
            self.settle(promise, Value::String(result.into()), false);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Limits, ScriptPage, structured_clone::Graph};
    use super::*;

    #[test]
    fn shared_memory_is_scoped_to_the_agent_cluster() {
        let mut page = ScriptPage::parse("", Limits::default());
        assert_eq!(page.evaluate("typeof SharedArrayBuffer==='undefined' && typeof Atomics==='object' && typeof $262==='undefined'").unwrap(),Value::Boolean(true));
        let mut realm = Realm::default();
        let value = realm.evaluate("new SharedArrayBuffer(8)").unwrap();
        let packet = Graph::capture(&mut realm, value.clone(), 1024).unwrap();
        assert!(packet.restore(&mut page.realm).is_err());
        assert!(packet.restore(&mut Realm::default()).is_err());
        assert!(Graph::capture_for_storage(&mut realm, value, 1024).is_err());
    }

    #[test]
    fn worker_wait_notify_and_concurrent_add_share_the_same_storage() {
        let mut page = ScriptPage::parse("", Limits::default());
        page.realm.agent = Agent::standalone();
        page.realm.install_shared_buffer();
        assert_eq!(page.evaluate(r#"
            let status=0, fail="";
            const data=new Int32Array(new SharedArrayBuffer(16));
            const source='onmessage=({data})=>{Atomics.add(data,0,1);const start=Atomics.wait(data,1,0,3000);for(let i=0;i<1000;i++)Atomics.add(data,2,1);postMessage(start)}';
            const url=URL.createObjectURL(new Blob([source],{type:"text/javascript"}));
            const workers=[new Worker(url),new Worker(url)];
            for(const w of workers){
                w.onmessage=e=>{if(e.data==="ok"||e.data==="not-equal")++status;else fail=e.data};
                w.onerror=e=>{fail=e.message};w.postMessage(data)
            }
            URL.revokeObjectURL(url);
            let blocked=false;
            try{Atomics.wait(data,1,0,0)}catch(e){blocked=e instanceof TypeError}
            blocked
        "#).unwrap(),Value::Boolean(true));
        let deadline = Instant::now() + Duration::from_secs(6);
        for condition in ["Atomics.load(data,0)===2", "status===2"] {
            loop {
                page.poll_timer();
                if page.evaluate(condition).unwrap() == Value::Boolean(true) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "{condition}: {:?}, {:?}",
                    page.evaluate("fail"),
                    page.errors()
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            if condition != "status===2" {
                page.evaluate("Atomics.store(data,1,1);Atomics.notify(data,1);for(let i=0;i<1000;i++)Atomics.add(data,2,1)").unwrap();
            }
        }
        assert_eq!(
            page.evaluate("workers.forEach(w=>w.terminate());Atomics.load(data,2)")
                .unwrap(),
            Value::Number(3000.)
        );
    }

    #[test]
    fn grow_aliases_cross_page_writes_and_async_waiters() {
        let mut realm = Realm::default();
        assert_eq!(
            realm
                .evaluate(
                    r#"
            const b=new SharedArrayBuffer(4096,{maxByteLength:8192});
            const c=structuredClone(b);
            const v=new DataView(c), i=new Int32Array(b);
            b.grow(8192);v.setBigUint64(4093,0x0123456789abcdefn);
            let result="";
            const waiting=Atomics.waitAsync(i,0,0,5000);
            waiting.value.then(value=>result=value);
            let transferRejected=false;
            try{structuredClone(b,{transfer:[b]})}catch(e){transferRejected=true}
            transferRejected && i.length===2048 && c!==b && c.byteLength===8192 &&
                new DataView(b).getBigUint64(4093)===0x0123456789abcdefn &&
                waiting.async && Atomics.notify(new Int32Array(c),0)===1 && result===""
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            realm.evaluate("result").unwrap(),
            Value::String("ok".into())
        );
    }
}
