//! Shared backing stores. An aligned element never spans two atomic words.
//! Atomic operations on narrower, overlapping views replace only their own
//! bytes in a word. No reference to shared storage is ever cast to &[u8].
use super::{
    Attributes, Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, View,
    WellKnown, relative,
};
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
    },
};

const PAGE: usize = 4096;
type Page = OnceLock<Box<[AtomicU64]>>;

#[derive(Debug)]
pub(in crate::js::runtime) struct Shared {
    pub(in crate::js::runtime) cluster: Arc<()>,
    length: AtomicUsize,
    maximum: Option<usize>,
    pages: Arc<[Page]>,
    pub(super) waiters: Arc<Mutex<VecDeque<Weak<super::atomics::Waiter>>>>,
}

impl Shared {
    fn new(cluster: Arc<()>, length: usize, maximum: Option<usize>, limit: usize) -> Self {
        let capacity = maximum.unwrap_or(length).min(limit).max(length);
        Self {
            cluster,
            length: AtomicUsize::new(length),
            maximum,
            pages: (0..capacity.div_ceil(PAGE)).map(|_| Page::new()).collect(),
            waiters: Arc::default(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.length.load(SeqCst)
    }

    pub(super) fn growable(&self) -> bool {
        self.maximum.is_some()
    }

    fn word(&self, offset: usize) -> &AtomicU64 {
        let page = self.pages[offset / PAGE]
            .get_or_init(|| (0..PAGE / 8).map(|_| AtomicU64::new(0)).collect());
        &page[offset % PAGE / 8]
    }

    // The change callback must be pure. Argument coercion and all other
    // JavaScript execution take place before entering this retry loop.
    pub(super) fn modify(&self, offset: usize, size: usize, change: impl Fn(&mut [u8])) -> [u8; 8] {
        debug_assert!(offset + size <= self.len() && offset % size == 0);
        let cell = self.word(offset);
        let start = offset % 8;
        let mut previous = cell.load(SeqCst);
        loop {
            let mut bytes = previous.to_ne_bytes();
            let element = &mut bytes[start..start + size];
            let mut result = [0; 8];
            result[..size].copy_from_slice(element);
            change(element);
            match cell.compare_exchange_weak(previous, u64::from_ne_bytes(bytes), SeqCst, SeqCst) {
                Ok(_) => return result,
                Err(new) => previous = new,
            }
        }
    }

    pub(super) fn read(&self, offset: usize, out: &mut [u8]) {
        debug_assert!(offset + out.len() <= self.len());
        let mut copied = 0;
        while copied < out.len() {
            let at = offset + copied;
            let start = at % 8;
            let n = (8 - start).min(out.len() - copied);
            let bytes = self.word(at).load(SeqCst).to_ne_bytes();
            out[copied..copied + n].copy_from_slice(&bytes[start..start + n]);
            copied += n;
        }
    }

    pub(super) fn write(&self, offset: usize, data: &[u8]) {
        debug_assert!(offset + data.len() <= self.len());
        // Unaligned DataView writes may span atomic words. Preserve every
        // neighbouring byte even if another agent writes a different lane.
        let mut copied = 0;
        while copied < data.len() {
            let at = offset + copied;
            let alignment = 1usize << at.trailing_zeros().min(3);
            let n = alignment.min(1 << (data.len() - copied).ilog2());
            let chunk = &data[copied..copied + n];
            if n == 8 {
                self.word(at)
                    .store(u64::from_ne_bytes(chunk.try_into().unwrap()), SeqCst);
            } else {
                self.modify(at, n, |bytes| bytes.copy_from_slice(chunk));
            }
            copied += n;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    ByteLength,
    MaxByteLength,
    Growable,
    Grow,
    Slice,
}

impl Realm {
    pub(in crate::js::runtime) fn install_shared_buffer(&mut self) {
        // The intrinsic is also used by WebAssembly.Memory. Only expose
        // the global binding when this agent belongs to a sharing cluster.

        let prototype = self.builtin(ObjectKind::Ordinary);
        let ctor =
            self.function_builtin("SharedArrayBuffer", 1, Native::Shared(Method::Constructor));
        self.link_constructor(ctor, prototype);
        if self.agent.cluster.is_some() {
            self.define_global("SharedArrayBuffer", ctor);
        }
        self.intrinsics.shared_prototype = Some(prototype);
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("SharedArrayBuffer".into()),
            Attributes::data(false, false, true),
        );
        let species = self.function_builtin(
            "get [Symbol.species]",
            0,
            Native::TypedArray(super::Method::Species),
        );
        let mut attr = Attributes::getter(Value::Object(species));
        attr.enumerable = false;
        let key = self.symbol_key(WellKnown::Species);
        self.objects[ctor.0].descriptors.insert(key, attr);
        for (name, method) in [
            ("byteLength", Method::ByteLength),
            ("maxByteLength", Method::MaxByteLength),
            ("growable", Method::Growable),
        ] {
            let getter = self.function_builtin(&format!("get {name}"), 0, Native::Shared(method));
            let mut attr = Attributes::getter(Value::Object(getter));
            attr.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attr);
        }
        for (name, length, method) in [("grow", 1, Method::Grow), ("slice", 2, Method::Slice)] {
            let function = self.function_builtin(name, length, Native::Shared(method));
            self.install_builtin_method(prototype, name, function);
        }
    }

    // Growth returns a new fixed-length view of the same pages. Old
    // buffer references retain their length and alias the prefix.
    pub(in crate::js::runtime) fn wasm_shared_buffer(
        &mut self,
        previous: Option<ObjectId>,
        length: usize,
        maximum: usize,
    ) -> RuntimeResult<ObjectId> {
        if length > maximum || length > self.limits.buffer_limit() {
            return Err(
                Error::new(ErrorKind::Range, "Shared memory exceeds allocation limit").into(),
            );
        }
        let mut store = if let Some(id) = previous {
            let ObjectKind::SharedArrayBuffer(old) = &self.objects[id.0].kind else {
                unreachable!()
            };
            Shared {
                cluster: old.cluster.clone(),
                length: AtomicUsize::new(length),
                maximum: None,
                pages: old.pages.clone(),
                waiters: old.waiters.clone(),
            }
        } else {
            Shared::new(
                self.agent.cluster.clone().unwrap_or_default(),
                length,
                Some(maximum),
                self.limits.buffer_limit(),
            )
        };
        store.maximum = None;
        let id = self.object(ObjectKind::SharedArrayBuffer(Arc::new(store)))?;
        self.objects[id.0].prototype = self.intrinsics.shared_prototype;
        Ok(id)
    }

    pub(in crate::js::runtime) fn shared_memory_len(&self, id: ObjectId) -> usize {
        self.buffer_len(id).expect("memory buffer")
    }

    pub(in crate::js::runtime) fn decoder_bytes(&self, id: ObjectId) -> Vec<u8> {
        match &self.objects[id.0].kind {
            ObjectKind::SharedArrayBuffer(store) => {
                let mut snapshot = vec![0; store.len()];
                store.read(0, &mut snapshot);
                snapshot
            }
            ObjectKind::TypedArray(v) | ObjectKind::DataView(v) => self
                .current_view(*v)
                .map(|view| self.view_bytes(view).into_owned())
                .unwrap_or_default(),
            _ => self.buffer_source(id).unwrap_or_default().to_vec(),
        }
    }

    fn shared_buffer(
        &mut self,
        length: usize,
        maximum: Option<usize>,
        prototype: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        // A local store receives a private token. Structured clone continues
        // to require a matching agent cluster before crossing realm boundaries.
        let cluster = self.agent.cluster.clone().unwrap_or_default();
        if length > self.limits.buffer_limit()
            || maximum.is_some_and(|max| max > self.limits.buffer_limit())
        {
            return Err(
                Error::new(ErrorKind::Range, "shared buffer exceeds allocation limit").into(),
            );
        }
        self.charge(1 + length / 8)?;
        let store = Shared::new(cluster, length, maximum, self.limits.buffer_limit());
        let id = self.object(ObjectKind::SharedArrayBuffer(Arc::new(store)))?;
        self.objects[id.0].prototype = prototype;
        Ok(Value::Object(id))
    }

    pub(in crate::js::runtime) fn construct_shared(
        &mut self,
        new_target: ObjectId,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let length = self.buffer_index(args.next().unwrap_or(Value::Undefined), usize::MAX)?;
        let maximum = if let Some(options @ Value::Object(_)) = args.next() {
            let max = self.read_property(&options, &"maxByteLength".into())?;
            if max == Value::Undefined {
                None
            } else {
                Some(self.buffer_index(max, usize::MAX)?)
            }
        } else {
            None
        };
        if maximum.is_some_and(|m| m < length) {
            return Err(Error::new(ErrorKind::Range, "length exceeds maxByteLength").into());
        }
        let prototype =
            self.prototype_with_default(new_target, self.intrinsics.shared_prototype)?;
        self.shared_buffer(length, maximum, prototype)
    }

    pub(in crate::js::runtime) fn shared_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor) {
            return Err(Error::new(ErrorKind::Type, "SharedArrayBuffer requires new").into());
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "shared buffer required").into());
        };
        let ObjectKind::SharedArrayBuffer(store) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "shared buffer required").into());
        };
        let store = Arc::clone(store);
        let length = store.len();
        let mut args = args.into_iter();
        match method {
            Method::Constructor => unreachable!(),
            Method::ByteLength => Ok(Value::Number(length as f64)),
            Method::MaxByteLength => Ok(Value::Number(store.maximum.unwrap_or(length) as f64)),
            Method::Growable => Ok(Value::Boolean(store.growable())),
            Method::Grow => {
                let max = store
                    .maximum
                    .ok_or_else(|| Error::new(ErrorKind::Type, "shared buffer is fixed length"))?;
                let n = self.buffer_index(
                    args.next().unwrap_or(Value::Undefined),
                    max.min(self.limits.buffer_limit()),
                )?;
                if n > store.pages.len() * PAGE || store.length.fetch_max(n, SeqCst) > n {
                    return Err(Error::new(ErrorKind::Range, "invalid shared buffer growth").into());
                }
                Ok(Value::Undefined)
            }
            Method::Slice => {
                let start = relative(
                    self.as_number(args.next().unwrap_or(Value::Undefined))?,
                    length,
                );
                let end = match args.next() {
                    None | Some(Value::Undefined) => length,
                    Some(value) => relative(self.as_number(value)?, length),
                };
                let size = end.saturating_sub(start);
                let species = self.binary_species(id)?;
                let result = if species.nullish() {
                    self.shared_buffer(size, None, self.intrinsics.shared_prototype)?
                } else {
                    self.construct(species, vec![Value::Number(size as f64)])?
                };
                if let Value::Object(dest) = result
                    && let ObjectKind::SharedArrayBuffer(out) = &self.objects[dest.0].kind
                    && out.len() >= size
                    && !Arc::ptr_eq(out, &store)
                {
                    let mut bytes = vec![0; size];
                    store.read(start, &mut bytes);
                    out.write(0, &bytes);
                    return Ok(result);
                }
                Err(Error::new(ErrorKind::Type, "invalid shared buffer result").into())
            }
        }
    }

    pub(super) fn buffer_len(&self, buffer: ObjectId) -> Option<usize> {
        match &self.objects[buffer.0].kind {
            ObjectKind::ArrayBuffer(bytes) => Some(bytes.len()),
            ObjectKind::SharedArrayBuffer(store) => Some(store.len()),
            _ => None,
        }
    }

    // A snapshot of the caller's already-validated view. Shared stores grow
    // monotonically; retain the length captured by the calling algorithm.
    pub(super) fn view_bytes(&self, view: View) -> Cow<'_, [u8]> {
        match &self.objects[view.buffer.0].kind {
            ObjectKind::ArrayBuffer(bytes) => {
                Cow::Borrowed(&bytes[view.offset..view.offset + view.byte_length()])
            }
            ObjectKind::SharedArrayBuffer(store) => {
                let mut bytes = vec![0; view.byte_length()];
                store.read(view.offset, &mut bytes);
                Cow::Owned(bytes)
            }
            _ => unreachable!("view validated before use"),
        }
    }

    pub(in crate::js::runtime) fn write_view_bytes(
        &mut self,
        view: View,
        offset: usize,
        bytes: &[u8],
    ) {
        debug_assert!(!self.objects[view.buffer.0].immutable_buffer);
        let start = view.offset + offset;
        match &mut self.objects[view.buffer.0].kind {
            ObjectKind::ArrayBuffer(data) => {
                data[start..start + bytes.len()].copy_from_slice(bytes)
            }
            ObjectKind::SharedArrayBuffer(store) => store.write(start, bytes),
            _ => unreachable!("view validated before use"),
        }
    }
}
