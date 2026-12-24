use super::{Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

use super::{properties::Attributes, symbols::WellKnown};
use crate::js::BigInt;
pub(super) mod atomics;
mod codecs;
pub(super) mod float16;
mod methods;
pub(super) mod shared;
use codecs::Codec;

#[derive(Clone, Copy, Debug)]
pub(super) struct View {
    pub tracking: bool,
    pub buffer: ObjectId,
    pub offset: usize,
    pub length: usize,
    pub element: Element,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Buffer,
    ByteLength,
    ByteOffset,
    Length,
    BufferSlice,
    BufferLength,
    Immutable,
    SliceToImmutable,
    TransferToImmutable,
    Resize,
    MaxByteLength,
    Resizable,
    Detached,
    Abstract,
    Tag,
    Species,
    CopyWithin,
    Operation(methods::Operation),
    IndexOf,
    Set,
    Subarray,
    Fill,
    From,
    Of,
    Codec(Codec),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DataViewMethod {
    Buffer,
    ByteLength,
    ByteOffset,
    Get(Element),
    Set(Element),
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Element {
    U8,
    I8,
    U8Clamped,
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
    F16,
    I64,
    U64,
}

impl Element {
    pub(super) const COUNT: usize = 12;
    const TYPES: [(&'static str, Self); Self::COUNT] = [
        ("Uint8Array", Self::U8),
        ("Int8Array", Self::I8),
        ("Uint8ClampedArray", Self::U8Clamped),
        ("Uint16Array", Self::U16),
        ("Int16Array", Self::I16),
        ("Uint32Array", Self::U32),
        ("Int32Array", Self::I32),
        ("Float32Array", Self::F32),
        ("Float64Array", Self::F64),
        ("Float16Array", Self::F16),
        ("BigInt64Array", Self::I64),
        ("BigUint64Array", Self::U64),
    ];

    pub(super) fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 | Self::U8Clamped => 1,
            Self::U16 | Self::I16 | Self::F16 => 2,
            Self::U32 | Self::I32 | Self::F32 => 4,
            Self::F64 | Self::I64 | Self::U64 => 8,
        }
    }

    pub(super) fn tag(self) -> &'static str {
        match self {
            Self::U8 => "[object Uint8Array]",
            Self::I8 => "[object Int8Array]",
            Self::U8Clamped => "[object Uint8ClampedArray]",
            Self::U16 => "[object Uint16Array]",
            Self::I16 => "[object Int16Array]",
            Self::U32 => "[object Uint32Array]",
            Self::I32 => "[object Int32Array]",
            Self::F32 => "[object Float32Array]",
            Self::F64 => "[object Float64Array]",
            Self::F16 => "[object Float16Array]",
            Self::I64 => "[object BigInt64Array]",
            Self::U64 => "[object BigUint64Array]",
        }
    }

    pub(super) fn integer(self) -> bool {
        !matches!(self, Self::F32 | Self::F64 | Self::F16)
    }

    fn bigint(self) -> bool {
        matches!(self, Self::I64 | Self::U64)
    }

    fn read(self, bytes: &[u8]) -> Value {
        Value::Number(match self {
            Self::I64 => {
                return Value::BigInt(BigInt::from_i64(i64::from_ne_bytes(
                    bytes.try_into().unwrap(),
                )));
            }
            Self::U64 => {
                return Value::BigInt(BigInt::from_u64(u64::from_ne_bytes(
                    bytes.try_into().unwrap(),
                )));
            }
            Self::U8 | Self::U8Clamped => f64::from(bytes[0]),
            Self::I8 => f64::from(bytes[0] as i8),
            Self::U16 => f64::from(u16::from_ne_bytes(bytes.try_into().unwrap())),
            Self::I16 => f64::from(i16::from_ne_bytes(bytes.try_into().unwrap())),
            Self::U32 => f64::from(u32::from_ne_bytes(bytes.try_into().unwrap())),
            Self::I32 => f64::from(i32::from_ne_bytes(bytes.try_into().unwrap())),
            Self::F32 => f64::from(f32::from_ne_bytes(bytes.try_into().unwrap())),
            Self::F64 => f64::from_ne_bytes(bytes.try_into().unwrap()),
            Self::F16 => float16::decode(u16::from_ne_bytes(bytes.try_into().unwrap())),
        })
    }

    fn encode(self, realm: &mut Realm, value: Value) -> RuntimeResult<[u8; 8]> {
        if self.bigint() {
            return Ok(realm.to_bigint(value)?.wrapping_u64().to_ne_bytes());
        }
        let value = realm.as_number(value)?;
        let mut raw = [0; 8];
        let bytes = &mut raw[..self.size()];
        let wrapped = |modulus: f64| value.trunc().rem_euclid(modulus) as u32;
        match self {
            Self::U8 | Self::I8 => bytes[0] = wrapped(256.0) as u8,
            Self::U8Clamped => bytes[0] = value.clamp(0.0, 255.0).round_ties_even() as u8,
            Self::U16 | Self::I16 => {
                bytes.copy_from_slice(&(wrapped(65_536.0) as u16).to_ne_bytes())
            }
            Self::U32 | Self::I32 => bytes.copy_from_slice(&wrapped(4_294_967_296.0).to_ne_bytes()),
            Self::F32 => bytes.copy_from_slice(&(value as f32).to_ne_bytes()),
            Self::F64 => bytes.copy_from_slice(&value.to_ne_bytes()),
            Self::F16 => bytes.copy_from_slice(&float16::encode(value).to_ne_bytes()),
            Self::I64 | Self::U64 => unreachable!(),
        }
        Ok(raw)
    }
}

impl View {
    pub(super) fn byte_length(self) -> usize {
        self.length * self.element.size()
    }
}

impl Realm {
    pub(super) fn install_typed_array(&mut self) {
        let buffer = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin("ArrayBuffer", 1, Native::ArrayBuffer);
        self.link_constructor(constructor, buffer);
        self.define_global("ArrayBuffer", constructor);
        let tag = self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag);
        self.objects[buffer.0]
            .properties
            .insert(tag.clone(), Value::String("ArrayBuffer".into()));
        self.objects[buffer.0].descriptors.insert(
            tag,
            crate::js::runtime::properties::Attributes::data(false, false, true),
        );
        self.intrinsics.binary_prototypes[0] = Some(buffer);
        let is_view = self.function_builtin("isView", 1, Native::IsBufferView);
        self.install_builtin_method(constructor, "isView", is_view);
        let transfer = self.function_builtin("transfer", 0, Native::TransferArrayBuffer(false));
        self.install_builtin_method(buffer, "transfer", transfer);
        let fixed = self.function_builtin(
            "transferToFixedLength",
            0,
            Native::TransferArrayBuffer(true),
        );
        self.install_builtin_method(buffer, "transferToFixedLength", fixed);
        let slice = self.function_builtin("slice", 2, Native::TypedArray(Method::BufferSlice));
        self.install_builtin_method(buffer, "slice", slice);
        for (name, length, method) in [
            ("sliceToImmutable", 2, Method::SliceToImmutable),
            ("transferToImmutable", 0, Method::TransferToImmutable),
        ] {
            let function = self.function_builtin(name, length, Native::TypedArray(method));
            self.install_builtin_method(buffer, name, function);
        }
        let resize = self.function_builtin("resize", 1, Native::TypedArray(Method::Resize));
        self.install_builtin_method(buffer, "resize", resize);
        for (name, method) in [
            ("byteLength", Method::BufferLength),
            ("immutable", Method::Immutable),
            ("maxByteLength", Method::MaxByteLength),
            ("resizable", Method::Resizable),
            ("detached", Method::Detached),
        ] {
            let getter =
                self.function_builtin(&format!("get {name}"), 0, Native::TypedArray(method));
            let mut attr = Attributes::getter(Value::Object(getter));
            attr.enumerable = false;
            self.objects[buffer.0].descriptors.insert(name.into(), attr);
        }
        self.install_data_view();

        let prototype = self.builtin(ObjectKind::Ordinary);
        for (name, method) in [
            ("buffer", Method::Buffer),
            ("byteLength", Method::ByteLength),
            ("byteOffset", Method::ByteOffset),
            ("length", Method::Length),
        ] {
            let getter =
                self.function_builtin(&format!("get {name}"), 0, Native::TypedArray(method));
            let mut attributes = super::properties::Attributes::getter(Value::Object(getter));
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        let base = self.function_builtin("TypedArray", 0, Native::TypedArray(Method::Abstract));
        self.link_constructor(base, prototype);
        for (owner, symbol, name, method) in [
            (
                constructor,
                WellKnown::Species,
                "get [Symbol.species]",
                Method::Species,
            ),
            (
                prototype,
                WellKnown::ToStringTag,
                "get [Symbol.toStringTag]",
                Method::Tag,
            ),
            (
                base,
                WellKnown::Species,
                "get [Symbol.species]",
                Method::Species,
            ),
        ] {
            let key = self.symbol_key(symbol);
            let getter = self.function_builtin(name, 0, Native::TypedArray(method));
            let mut attributes = Attributes::getter(Value::Object(getter));
            attributes.enumerable = false;
            self.objects[owner.0].descriptors.insert(key, attributes);
        }
        for (name, length, method) in [("from", 1, Method::From), ("of", 0, Method::Of)] {
            let function = self.function_builtin(name, length, Native::TypedArray(method));
            self.install_builtin_method(base, name, function);
        }
        for (name, element) in Element::TYPES {
            let specific = self.builtin(ObjectKind::Ordinary);
            self.objects[specific.0].prototype = Some(prototype);
            let constructor =
                self.function_builtin(name, 3, Native::TypedArrayConstructor(element));
            self.objects[constructor.0].prototype = Some(base);
            self.link_constructor(constructor, specific);
            self.define_global(name, constructor);
            for id in [constructor, specific] {
                self.objects[id.0].properties.insert(
                    "BYTES_PER_ELEMENT".into(),
                    Value::Number(element.size() as f64),
                );
                self.objects[id.0].descriptors.insert(
                    "BYTES_PER_ELEMENT".into(),
                    Attributes::data(false, false, false),
                );
            }
            self.intrinsics.binary_prototypes[1 + element as usize] = Some(specific);
            if element == Element::U8 {
                self.install_uint8_codecs(constructor, specific);
            }
        }
        for (name, length, method) in [
            ("copyWithin", 2, Method::CopyWithin),
            ("indexOf", 1, Method::IndexOf),
            ("set", 1, Method::Set),
            ("subarray", 2, Method::Subarray),
            ("fill", 1, Method::Fill),
        ] {
            let function = self.function_builtin(name, length, Native::TypedArray(method));
            self.install_builtin_method(prototype, name, function);
        }
        self.install_view_methods(prototype);
    }

    pub(super) fn transfer_array_buffer(
        &mut self,
        receiver: Value,
        length: Value,
        fixed: bool,
    ) -> RuntimeResult<Value> {
        let Value::Object(source) = receiver else {
            return Err(Error::new(ErrorKind::Type, "ArrayBuffer receiver required").into());
        };
        let original_length = match &self.objects[source.0].kind {
            ObjectKind::ArrayBuffer(bytes) => bytes.len(),
            ObjectKind::DetachedArrayBuffer => 0,
            _ => return Err(Error::new(ErrorKind::Type, "ArrayBuffer receiver required").into()),
        };
        let length = if length == Value::Undefined {
            original_length
        } else {
            self.buffer_index(length, self.limits.buffer_limit())?
        };
        self.require_attached_buffer(source)?;
        self.require_mutable_buffer(source)?;
        if self.wasm_memories.iter().any(|&id| {
            matches!(self.objects[id.0].kind, ObjectKind::WasmMemory { buffer, .. } if buffer == source)
        }) {
            return Err(Error::new(ErrorKind::Type, "Cannot transfer a WebAssembly memory buffer").into());
        }
        self.charge(1 + length)?;
        let budget = self.fetch_value_budget(&Value::Object(source));
        let max = self
            .buffer_maxima
            .get(&source.0)
            .copied()
            .filter(|_| !fixed);
        if max.is_some_and(|max| length > max) {
            return Err(Error::new(ErrorKind::Range, "transfer exceeds maxByteLength").into());
        }
        let target = self.array_buffer(Vec::new())?;
        if let Some(max) = max {
            self.buffer_maxima.insert(target.0, max);
        }
        let ObjectKind::ArrayBuffer(mut bytes) = std::mem::replace(
            &mut self.objects[source.0].kind,
            ObjectKind::DetachedArrayBuffer,
        ) else {
            unreachable!("buffer attachment was checked before allocation");
        };
        bytes.resize(length, 0);
        if bytes.capacity() / 2 > length {
            bytes.shrink_to_fit();
        }
        self.objects[target.0].kind = ObjectKind::ArrayBuffer(bytes);
        self.forget_buffer_transfers(&[source]);
        let result = Value::Object(target);
        if let Some(budget) = budget {
            self.retain_fetch_value(&result, budget);
        }
        Ok(result)
    }

    fn binary_species(&mut self, id: ObjectId) -> RuntimeResult<Value> {
        let constructor = self.read_property(&Value::Object(id), &"constructor".into())?;
        match constructor {
            Value::Undefined => Ok(Value::Undefined),
            Value::Object(_) => {
                self.read_property(&constructor, &self.symbol_key(WellKnown::Species))
            }
            _ => Err(Error::new(ErrorKind::Type, "invalid buffer or view constructor").into()),
        }
    }

    pub(super) fn require_mutable_buffer(&self, buffer: ObjectId) -> RuntimeResult<()> {
        if self.objects[buffer.0].immutable_buffer {
            return Err(Error::new(ErrorKind::Type, "ArrayBuffer is immutable").into());
        }
        Ok(())
    }

    fn slice_buffer(
        &mut self,
        receiver: Value,
        args: Vec<Value>,
        immutable: bool,
    ) -> RuntimeResult<Value> {
        let Value::Object(source) = receiver else {
            return Err(Error::new(ErrorKind::Type, "expected ArrayBuffer").into());
        };
        self.require_attached_buffer(source)?;
        let len = self.buffer_source(source).unwrap().len();
        let mut args = args.into_iter();
        let start = relative(
            self.as_number(args.next().unwrap_or(Value::Undefined))?,
            len,
        );
        let end = match args.next() {
            None | Some(Value::Undefined) => len,
            Some(value) => relative(self.as_number(value)?, len),
        };
        let count = end.saturating_sub(start);
        self.charge(1 + count / 8)?;
        if immutable {
            self.require_attached_buffer(source)?;
            let bytes = self.buffer_source(source).unwrap();
            if end > bytes.len() {
                return Err(Error::new(ErrorKind::Range, "buffer shrank while slicing").into());
            }
            let target = self.array_buffer(bytes[start.min(end)..end].to_owned())?;
            self.objects[target.0].immutable_buffer = true;
            return Ok(Value::Object(target));
        }
        let species = self.binary_species(source)?;
        let result = if species.nullish() {
            Value::Object(self.array_buffer(vec![0; count])?)
        } else {
            self.construct(species, vec![Value::Number(count as f64)])?
        };
        let Value::Object(target) = result else {
            return Err(Error::new(ErrorKind::Type, "invalid buffer result").into());
        };
        if source == target
            || self.objects[target.0].immutable_buffer
            || !matches!(&self.objects[target.0].kind,ObjectKind::ArrayBuffer(bytes) if bytes.len()>=count)
        {
            return Err(Error::new(ErrorKind::Type, "invalid buffer result").into());
        }
        self.require_attached_buffer(source)?;
        let bytes = self.buffer_source(source).unwrap();
        let count = count.min(bytes.len().saturating_sub(start));
        if count > 0 {
            let data = bytes[start..start + count].to_vec();
            let ObjectKind::ArrayBuffer(out) = &mut self.objects[target.0].kind else {
                unreachable!()
            };
            out[..count].copy_from_slice(&data);
        }
        Ok(result)
    }

    fn buffer_method(
        &mut self,
        method: Method,
        receiver: Value,
        arg: Value,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "expected ArrayBuffer").into());
        };
        let max = self.buffer_maxima.get(&id.0).copied();
        let length = match &self.objects[id.0].kind {
            ObjectKind::ArrayBuffer(bytes) => Some(bytes.len()),
            ObjectKind::DetachedArrayBuffer => None,
            _ => return Err(Error::new(ErrorKind::Type, "expected ArrayBuffer").into()),
        };
        match method {
            Method::Immutable => Ok(Value::Boolean(self.objects[id.0].immutable_buffer)),
            Method::BufferLength => Ok(Value::Number(length.unwrap_or(0) as f64)),
            Method::Detached => Ok(Value::Boolean(length.is_none())),
            Method::Resizable => Ok(Value::Boolean(max.is_some())),
            Method::MaxByteLength => Ok(Value::Number(
                length.map_or(0, |len| max.unwrap_or(len)) as f64
            )),
            Method::Resize => {
                let max = max.ok_or_else(|| Error::new(ErrorKind::Type, "fixed length buffer"))?;
                let len = self.buffer_index(arg, self.limits.buffer_limit())?;
                self.require_attached_buffer(id)?;
                if len > max {
                    return Err(Error::new(ErrorKind::Range, "resize exceeds maxByteLength").into());
                }
                self.charge(1 + len / 8)?;
                let ObjectKind::ArrayBuffer(bytes) = &mut self.objects[id.0].kind else {
                    unreachable!()
                };
                bytes.resize(len, 0);
                Ok(Value::Undefined)
            }
            _ => unreachable!(),
        }
    }

    // Keep the original range in the object so a fixed view can recover
    // after regrowth. Revalidate after every potentially user-defined coercion.
    pub(super) fn current_view(&self, mut view: View) -> Option<View> {
        let available =
            self.buffer_len(view.buffer)?.checked_sub(view.offset)? / view.element.size();
        if view.tracking {
            view.length = available;
        } else if view.length > available {
            return None;
        }
        Some(view)
    }

    pub(super) fn view_length(&self, view: View) -> usize {
        self.current_view(view).map_or(0, |v| v.length)
    }

    pub(super) fn require_view(&self, view: View) -> RuntimeResult<View> {
        self.current_view(view)
            .ok_or_else(|| Error::new(ErrorKind::Type, "detached or out-of-bounds view").into())
    }

    pub(super) fn buffer_source(&self, object: ObjectId) -> Option<&[u8]> {
        match &self.objects[object.0].kind {
            ObjectKind::ArrayBuffer(bytes) => Some(bytes),
            ObjectKind::TypedArray(view) | ObjectKind::DataView(view) => {
                let view = self.current_view(*view)?;
                let ObjectKind::ArrayBuffer(bytes) = &self.objects[view.buffer.0].kind else {
                    return None;
                };
                bytes.get(view.offset..view.offset.checked_add(view.byte_length())?)
            }
            _ => None,
        }
    }

    pub(super) fn byte_view_mut(&mut self, view: View) -> &mut [u8] {
        if self.objects[view.buffer.0].immutable_buffer {
            return &mut [];
        }
        let Some(view) = self.current_view(view) else {
            return &mut [];
        };
        let ObjectKind::ArrayBuffer(bytes) = &mut self.objects[view.buffer.0].kind else {
            return &mut [];
        };
        bytes
            .get_mut(view.offset..view.offset + view.byte_length())
            .unwrap_or(&mut [])
    }

    pub(super) fn buffer_attached(&self, buffer: ObjectId) -> bool {
        matches!(self.objects[buffer.0].kind, ObjectKind::ArrayBuffer(_))
    }

    pub(super) fn require_attached_buffer(&self, buffer: ObjectId) -> RuntimeResult<()> {
        if self.buffer_attached(buffer) {
            Ok(())
        } else {
            Err(Error::new(ErrorKind::Type, "The ArrayBuffer is detached").into())
        }
    }

    pub(super) fn array_buffer(&mut self, bytes: Vec<u8>) -> RuntimeResult<ObjectId> {
        let buffer = self.object(ObjectKind::ArrayBuffer(bytes))?;
        self.objects[buffer.0].prototype = self.intrinsics.binary_prototypes[0];
        Ok(buffer)
    }

    pub(super) fn byte_array(&mut self, bytes: Vec<u8>) -> RuntimeResult<Value> {
        let length = bytes.len();
        let buffer = self.array_buffer(bytes)?;
        self.byte_view(View {
            tracking: false,
            buffer,
            offset: 0,
            length,
            element: Element::U8,
        })
    }

    pub(super) fn byte_view(&mut self, view: View) -> RuntimeResult<Value> {
        let array = self.object(ObjectKind::TypedArray(view))?;
        self.objects[array.0].prototype =
            self.intrinsics.binary_prototypes[1 + view.element as usize];
        Ok(Value::Object(array))
    }

    fn buffer_index(&mut self, value: Value, maximum: usize) -> RuntimeResult<usize> {
        let number = self.as_number(value)?;
        let integer = if number.is_nan() { 0.0 } else { number.trunc() };
        if integer < 0.0 || integer > 9_007_199_254_740_991.0 || integer > maximum as f64 {
            return Err(Error::new(ErrorKind::Range, "invalid buffer index or length").into());
        }
        Ok(integer as usize)
    }

    fn install_data_view(&mut self) {
        use super::properties::Attributes;
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.intrinsics.data_view_prototype = Some(prototype);
        let constructor = self.function_builtin("DataView", 1, Native::DataViewConstructor);
        self.link_constructor(constructor, prototype);
        self.objects[constructor.0]
            .descriptors
            .insert("prototype".into(), Attributes::data(false, false, false));
        self.define_global("DataView", constructor);
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("DataView".into()),
            Attributes::data(false, false, true),
        );
        for (name, method) in [
            ("buffer", DataViewMethod::Buffer),
            ("byteLength", DataViewMethod::ByteLength),
            ("byteOffset", DataViewMethod::ByteOffset),
        ] {
            let function =
                self.function_builtin(&format!("get {name}"), 0, Native::DataView(method));
            let mut attributes = Attributes::getter(Value::Object(function));
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        for (name, element) in [
            ("Uint8", Element::U8),
            ("Int8", Element::I8),
            ("Uint16", Element::U16),
            ("Int16", Element::I16),
            ("Uint32", Element::U32),
            ("Int32", Element::I32),
            ("Float16", Element::F16),
            ("Float32", Element::F32),
            ("Float64", Element::F64),
            ("BigInt64", Element::I64),
            ("BigUint64", Element::U64),
        ] {
            for (prefix, length, method) in [
                ("get", 1, DataViewMethod::Get(element)),
                ("set", 2, DataViewMethod::Set(element)),
            ] {
                let name = format!("{prefix}{name}");
                let function = self.function_builtin(&name, length, Native::DataView(method));
                self.install_builtin_method(prototype, &name, function);
            }
        }
    }

    pub(super) fn data_view_native(
        &mut self,
        method: DataViewMethod,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "DataView receiver required").into());
        };
        let ObjectKind::DataView(view) = self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "DataView receiver required").into());
        };

        let (element, write) = match method {
            DataViewMethod::Buffer => return Ok(Value::Object(view.buffer)),
            DataViewMethod::ByteLength => {
                return Ok(Value::Number(self.view_length(view) as f64));
            }
            DataViewMethod::ByteOffset => {
                return Ok(Value::Number(
                    self.current_view(view).map_or(0, |v| v.offset) as f64,
                ));
            }
            DataViewMethod::Get(element) => (element, false),
            DataViewMethod::Set(element) => (element, true),
        };
        if write {
            self.require_mutable_buffer(view.buffer)?;
        }
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let offset = self.buffer_index(
            arg(0),
            9_007_199_254_740_991u64.min(usize::MAX as u64) as usize,
        )?;
        let value = write.then(|| element.encode(self, arg(1))).transpose()?;
        let little_endian = arg(if write { 2 } else { 1 }).truthy();
        let reverse = little_endian != cfg!(target_endian = "little");
        let size = element.size();
        let view = self.require_view(view)?;
        if offset > view.length || view.length - offset < size {
            return Err(Error::new(ErrorKind::Range, "DataView access is out of bounds").into());
        }
        let mut bytes = [0; 8];
        let bytes = &mut bytes[..size];
        if let Some(value) = value {
            bytes.copy_from_slice(&value[..size]);
            if reverse {
                bytes.reverse();
            }
            self.write_view_bytes(view, offset, bytes);
            Ok(Value::Undefined)
        } else {
            if let ObjectKind::SharedArrayBuffer(store) = &self.objects[view.buffer.0].kind {
                store.read(view.offset + offset, bytes);
            } else {
                bytes.copy_from_slice(&self.view_bytes(view)[offset..offset + size]);
            }
            if reverse {
                bytes.reverse();
            }
            Ok(element.read(bytes))
        }
    }

    pub(super) fn typed_element(&self, view: View, index: usize) -> Option<Value> {
        let size = view.element.size();
        if index >= self.view_length(view) {
            return None;
        }
        let start = view.offset + index * size;
        match &self.objects[view.buffer.0].kind {
            ObjectKind::ArrayBuffer(bytes) => Some(view.element.read(&bytes[start..start + size])),
            ObjectKind::SharedArrayBuffer(store) => {
                let mut bytes = [0; 8];
                store.read(start, &mut bytes[..size]);
                Some(view.element.read(&bytes[..size]))
            }
            _ => None,
        }
    }

    pub(super) fn write_typed_element(
        &mut self,
        view: View,
        index: usize,
        value: Value,
    ) -> RuntimeResult<()> {
        self.require_mutable_buffer(view.buffer)?;
        let raw = view.element.encode(self, value)?;
        if index < self.view_length(view) {
            let size = view.element.size();
            self.write_view_bytes(view, index * size, &raw[..size]);
        }
        Ok(())
    }

    fn typed_iterable(&mut self, input: Value) -> RuntimeResult<Option<Vec<Value>>> {
        let method = self.read_property(&input, &self.symbol_key(WellKnown::Iterator))?;
        if method.nullish() {
            return Ok(None);
        }
        let mut iter = self.iterate_with_method(input, method)?;
        if let Some(dense) = iter.dense_values(self)? {
            return Ok(Some(dense));
        }
        let mut values = Vec::new();
        while let Some(value) = iter.next(self)? {
            self.charge(1)?;
            if values.len() >= self.limits.buffer_limit() {
                return Err(
                    Error::new(ErrorKind::Limit, "typed array exceeds allocation limit").into(),
                );
            }
            values.push(value);
        }
        Ok(Some(values))
    }

    fn typed_factory(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if !matches!(receiver, Value::Object(id) if self.is_constructible(id)?) {
            return Err(Error::new(ErrorKind::Type, "expected a constructor").into());
        }
        let mut map = Value::Undefined;
        let mut this = Value::Undefined;
        let mut source = Value::Undefined;
        let (values, length) = if matches!(method, Method::Of) {
            let length = arguments.len() as i64;
            (Some(arguments), length)
        } else {
            let mut args = arguments.into_iter();
            source = args.next().unwrap_or(Value::Undefined);
            map = args.next().unwrap_or(Value::Undefined);
            this = args.next().unwrap_or(Value::Undefined);
            if map != Value::Undefined && !self.callable(&map) {
                return Err(Error::new(ErrorKind::Type, "map callback is not callable").into());
            }
            let id = self.to_object(source.clone())?;
            let values = self.typed_iterable(source.clone())?;
            let length = match &values {
                Some(v) => v.len() as i64,
                None => self.array_like_length(id)?,
            };
            (values, length)
        };
        let result = self.construct(receiver, vec![Value::Number(length as f64)])?;
        let view = self.validate_typed_result(&result, length as usize)?;
        self.require_mutable_buffer(view.buffer)?;
        for index in 0..length as usize {
            self.charge(1)?;
            let mut value = match &values {
                Some(values) => values[index].clone(),
                None => self.read_property(&source, &index.to_string().as_str().into())?,
            };
            if map != Value::Undefined {
                value = self.call(
                    map.clone(),
                    this.clone(),
                    vec![value, Value::Number(index as f64)],
                )?;
            }
            self.write_typed_element(view, index, value)?;
        }
        Ok(result)
    }

    fn validate_typed_result(&self, result: &Value, length: usize) -> RuntimeResult<View> {
        if let Value::Object(id) = result
            && let ObjectKind::TypedArray(view) = self.objects[id.0].kind
            && let Some(view) = self.current_view(view)
            && view.length >= length
        {
            return Ok(view);
        }
        Err(Error::new(
            ErrorKind::Type,
            "constructor returned an invalid or short typed array",
        )
        .into())
    }

    fn typed_copy_bytes(&mut self, view: View, element: Element) -> RuntimeResult<Vec<u8>> {
        if view.element.bigint() != element.bigint() {
            return Err(
                Error::new(ErrorKind::Type, "incompatible typed array content types").into(),
            );
        }
        self.charge(1 + view.length / 8)?;
        if view.element == element || element.bigint() {
            return Ok(self.view_bytes(view).into_owned());
        }
        let mut out = Vec::with_capacity(view.length * element.size());
        for index in 0..view.length {
            let value = self.typed_element(view, index).unwrap();
            out.extend_from_slice(&element.encode(self, value)?[..element.size()]);
        }
        Ok(out)
    }

    fn binary_prototype(
        &mut self,
        target: Option<ObjectId>,
        default: Option<ObjectId>,
    ) -> RuntimeResult<Option<ObjectId>> {
        let Some(target) = target else {
            return Ok(default);
        };
        self.prototype_with_default(target, default)
    }

    pub(super) fn construct_binary(
        &mut self,
        native: Native,
        new_target: Option<ObjectId>,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(native, Native::ArrayBuffer) {
            let length = self.buffer_index(arg(0), usize::MAX)?;
            let max = if let options @ Value::Object(_) = arg(1) {
                let value = self.read_property(&options, &"maxByteLength".into())?;
                if value == Value::Undefined {
                    None
                } else {
                    Some(self.buffer_index(
                        value,
                        9_007_199_254_740_991u64.min(usize::MAX as u64) as usize,
                    )?)
                }
            } else {
                None
            };
            if max.is_some_and(|m| m < length) {
                return Err(Error::new(ErrorKind::Range, "length exceeds maxByteLength").into());
            }
            let prototype =
                self.binary_prototype(new_target, self.intrinsics.binary_prototypes[0])?;
            if length > self.limits.buffer_limit()
                || max.is_some_and(|n| n > self.limits.buffer_limit())
            {
                return Err(Error::new(
                    ErrorKind::Range,
                    "maximum exceeds buffer allocation limit",
                )
                .into());
            }
            self.charge(1 + length / 8)?;
            let buffer = self.array_buffer(vec![0; length])?;
            self.objects[buffer.0].prototype = prototype;
            if let Some(max) = max {
                self.buffer_maxima.insert(buffer.0, max);
            }
            return Ok(Value::Object(buffer));
        }
        let data = matches!(native, Native::DataViewConstructor);
        let element = if let Native::TypedArrayConstructor(e) = native {
            e
        } else {
            Element::U8
        };
        let size = element.size();
        // A primitive length is converted before AllocateTypedArray. For an
        // object argument, allocating the typed array precedes reading it.
        let length_arg = if !data && !matches!(arg(0), Value::Object(_)) {
            Some(self.buffer_index(arg(0), self.limits.buffer_limit())?)
        } else {
            None
        };
        let prototype = if data {
            None
        } else {
            self.binary_prototype(
                new_target,
                self.intrinsics.binary_prototypes[1 + element as usize],
            )?
        };
        if let Value::Object(buffer) = arg(0)
            && matches!(
                self.objects[buffer.0].kind,
                ObjectKind::ArrayBuffer(_)
                    | ObjectKind::SharedArrayBuffer(_)
                    | ObjectKind::DetachedArrayBuffer
            )
        {
            let offset = self.buffer_index(arg(1), usize::MAX)?;
            if offset % size != 0 {
                return Err(Error::new(ErrorKind::Range, "misaligned offset").into());
            }
            if data {
                let initial = self
                    .buffer_len(buffer)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "detached buffer"))?;
                if offset > initial {
                    return Err(Error::new(ErrorKind::Range, "offset outside buffer").into());
                }
                let explicit = if arg(2) == Value::Undefined {
                    None
                } else {
                    Some(self.buffer_index(arg(2), usize::MAX)?)
                };
                if explicit.is_some_and(|n| n > initial - offset) {
                    return Err(Error::new(ErrorKind::Range, "invalid view length").into());
                }
                let tracking = explicit.is_none()
                    && (self.buffer_maxima.contains_key(&buffer.0)
                        || matches!(&self.objects[buffer.0].kind,ObjectKind::SharedArrayBuffer(b) if b.growable()));
                let prototype =
                    self.binary_prototype(new_target, self.intrinsics.data_view_prototype)?;
                let length = explicit.unwrap_or(initial - offset);
                let current = self
                    .buffer_len(buffer)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "detached buffer"))?;
                if offset > current || (!tracking && length > current - offset) {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "buffer shrank while creating DataView",
                    )
                    .into());
                }
                let id = self.object(ObjectKind::DataView(View {
                    buffer,
                    offset,
                    length,
                    element,
                    tracking,
                }))?;
                self.objects[id.0].prototype = prototype;
                return Ok(Value::Object(id));
            }
            let explicit = if arg(2) == Value::Undefined {
                None
            } else {
                Some(self.buffer_index(arg(2), usize::MAX)?)
            };
            let remaining = self
                .buffer_len(buffer)
                .ok_or_else(|| Error::new(ErrorKind::Type, "detached buffer"))?
                .checked_sub(offset)
                .ok_or_else(|| Error::new(ErrorKind::Range, "offset outside buffer"))?;
            let tracking = explicit.is_none()
                && (self.buffer_maxima.contains_key(&buffer.0)
                    || matches!(&self.objects[buffer.0].kind,ObjectKind::SharedArrayBuffer(b) if b.growable()));
            let length = explicit.unwrap_or(remaining / size);
            if length > remaining / size
                || (explicit.is_none() && !tracking && remaining % size != 0)
            {
                return Err(Error::new(ErrorKind::Range, "invalid view length").into());
            }
            let view = View {
                buffer,
                offset,
                length,
                element,
                tracking,
            };
            let id = self.object(ObjectKind::TypedArray(view))?;
            self.objects[id.0].prototype = prototype;
            return Ok(Value::Object(id));
        }
        if data {
            return Err(Error::new(ErrorKind::Type, "DataView requires an ArrayBuffer").into());
        }
        let bytes = if let Value::Object(id) = arg(0) {
            if let ObjectKind::TypedArray(view) = self.objects[id.0].kind {
                self.typed_copy_bytes(self.require_view(view)?, element)?
            } else {
                let input = Value::Object(id);
                let values = self.typed_iterable(input.clone())?;
                let length = match &values {
                    Some(values) => values.len(),
                    None => self.array_like_length(id)? as usize,
                };
                if length > self.limits.buffer_limit() {
                    return Err(Error::new(ErrorKind::Range, "invalid typed array length").into());
                }
                self.charge(length)?;
                let mut bytes = Vec::with_capacity(length * size);
                for index in 0..length {
                    let value = match &values {
                        Some(values) => values[index].clone(),
                        None => self.read_property(&input, &super::PropertyKey::index(index))?,
                    };
                    bytes.extend_from_slice(&element.encode(self, value)?[..size]);
                }
                bytes
            }
        } else {
            vec![0; length_arg.unwrap() * size]
        };
        let length = bytes.len() / size;
        let buffer = self.array_buffer(bytes)?;
        let id = self.object(ObjectKind::TypedArray(View {
            buffer,
            offset: 0,
            length,
            element,
            tracking: false,
        }))?;
        self.objects[id.0].prototype = prototype;
        Ok(Value::Object(id))
    }

    pub(super) fn typed_array_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if let Method::Codec(codec) = method {
            return self.uint8_codec(codec, receiver, arguments);
        }
        match method {
            Method::BufferSlice | Method::SliceToImmutable => {
                return self.slice_buffer(
                    receiver,
                    arguments,
                    matches!(method, Method::SliceToImmutable),
                );
            }
            Method::TransferToImmutable => {
                let value = self.transfer_array_buffer(
                    receiver,
                    arguments.into_iter().next().unwrap_or(Value::Undefined),
                    true,
                )?;
                let Value::Object(id) = value else {
                    unreachable!()
                };
                self.objects[id.0].immutable_buffer = true;
                return Ok(value);
            }
            Method::Immutable => return self.buffer_method(method, receiver, Value::Undefined),
            Method::BufferLength
            | Method::Resize
            | Method::MaxByteLength
            | Method::Detached
            | Method::Resizable => {
                return self.buffer_method(
                    method,
                    receiver,
                    arguments.first().cloned().unwrap_or(Value::Undefined),
                );
            }
            Method::Abstract => {
                return Err(Error::new(ErrorKind::Type, "abstract TypedArray constructor").into());
            }
            Method::Species => return Ok(receiver),
            Method::Tag => {
                return Ok(match receiver {
                    Value::Object(id) => match self.objects[id.0].kind {
                        ObjectKind::TypedArray(view) => {
                            Value::String(Element::TYPES[view.element as usize].0.into())
                        }
                        _ => Value::Undefined,
                    },
                    _ => Value::Undefined,
                });
            }
            Method::From | Method::Of => return self.typed_factory(method, receiver, arguments),
            _ => {}
        }
        let Value::Object(array) = receiver else {
            return Err(Error::new(ErrorKind::Type, "typed array receiver required").into());
        };
        let ObjectKind::TypedArray(view) = self.objects[array.0].kind else {
            return Err(Error::new(ErrorKind::Type, "typed array receiver required").into());
        };
        if matches!(method, Method::CopyWithin | Method::Set | Method::Fill) {
            self.require_mutable_buffer(view.buffer)?;
        }
        let original_view = view;
        let current = self.current_view(view);
        let attached = current.is_some();
        let view = current.unwrap_or(View { length: 0, ..view });
        let metadata = match method {
            Method::Buffer => Some(Value::Object(view.buffer)),
            Method::ByteLength => Some(Value::Number(if attached {
                view.byte_length() as f64
            } else {
                0.0
            })),
            Method::ByteOffset => Some(Value::Number(if attached {
                view.offset as f64
            } else {
                0.0
            })),
            Method::Length => Some(Value::Number(if attached {
                view.length as f64
            } else {
                0.0
            })),
            _ => None,
        };
        if let Some(value) = metadata {
            return Ok(value);
        }
        if !attached && !matches!(method, Method::Subarray | Method::Set) {
            return Err(Error::new(ErrorKind::Type, "invalid typed array view").into());
        }
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Buffer | Method::ByteLength | Method::ByteOffset | Method::Length => {
                unreachable!("metadata getters are handled before the detached-buffer check")
            }
            Method::CopyWithin => {
                let target = relative(self.as_number(arg(0))?, view.length);
                let start = relative(self.as_number(arg(1))?, view.length);
                let end = if arg(2) == Value::Undefined {
                    view.length
                } else {
                    relative(self.as_number(arg(2))?, view.length)
                };
                let count = end.saturating_sub(start).min(view.length - target);
                if count > 0 {
                    let current = self.require_view(view)?.length;
                    let count = count.min(current.saturating_sub(start.max(target)));
                    if count == 0 {
                        return Ok(receiver);
                    }
                    let size = view.element.size();
                    self.charge(1 + count / 8)?;
                    if let ObjectKind::SharedArrayBuffer(store) = &self.objects[view.buffer.0].kind
                    {
                        let mut tmp = vec![0; count * size];
                        store.read(view.offset + start * size, &mut tmp);
                        store.write(view.offset + target * size, &tmp);
                    } else {
                        self.byte_view_mut(view)
                            .copy_within(start * size..(start + count) * size, target * size);
                    }
                }
                Ok(receiver)
            }
            Method::Operation(op) => self.view_operation(op, array, view, arguments),
            Method::IndexOf => {
                if view.length == 0 {
                    return Ok(Value::Number(-1.0));
                }
                let start = relative(self.as_number(arg(1))?, view.length);
                let Some(current) = self.current_view(view) else {
                    return Ok(Value::Number(-1.0));
                };
                let length = current.length.min(view.length);
                if start >= length {
                    return Ok(Value::Number(-1.0));
                }
                let search = arg(0);
                let size = view.element.size();
                let found = self.view_bytes(current)[start * size..length * size]
                    .chunks_exact(size)
                    .position(|entry| view.element.read(entry) == search);
                self.charge(1 + found.map_or(view.length - start, |index| index + 1) / 8)?;
                Ok(Value::Number(
                    found.map_or(-1.0, |index| (start + index) as f64),
                ))
            }
            Method::BufferSlice
            | Method::SliceToImmutable
            | Method::TransferToImmutable
            | Method::Immutable
            | Method::BufferLength
            | Method::Resize
            | Method::MaxByteLength
            | Method::Detached
            | Method::Resizable
            | Method::Abstract
            | Method::Species
            | Method::Tag
            | Method::From
            | Method::Of
            | Method::Codec(_) => {
                unreachable!("handled before the receiver check")
            }
            Method::Fill => {
                let value = view.element.encode(self, arg(0))?;
                let start = relative(self.as_number(arg(1))?, view.length);
                let end = if arg(2) == Value::Undefined {
                    view.length
                } else {
                    relative(self.as_number(arg(2))?, view.length)
                };
                self.charge(1 + end.saturating_sub(start) / 8)?;
                let end = end.min(self.require_view(view)?.length);
                if start >= end {
                    return Ok(receiver);
                }
                let size = view.element.size();
                if let ObjectKind::SharedArrayBuffer(store) = &self.objects[view.buffer.0].kind {
                    for i in start..end {
                        store.write(view.offset + i * size, &value[..size]);
                    }
                } else {
                    let bytes = &mut self.byte_view_mut(view)[start * size..end * size];
                    for bytes in bytes.chunks_exact_mut(size) {
                        bytes.copy_from_slice(&value[..size]);
                    }
                }
                Ok(Value::Object(array))
            }
            Method::Subarray => {
                let start = relative(self.as_number(arg(0))?, view.length);
                let end = if arg(1) == Value::Undefined {
                    view.length
                } else {
                    relative(self.as_number(arg(1))?, view.length)
                };
                let offset = view.offset + start * view.element.size();
                let length = end.saturating_sub(start);
                self.typed_species(
                    array,
                    View {
                        tracking: view.tracking && arg(1) == Value::Undefined,
                        ..view
                    },
                    length,
                    Some(offset),
                )
                .map(|(result, _)| result)
            }
            Method::Set => {
                let offset = self.as_number(arg(1))?.trunc();
                if offset < 0.0 {
                    return Err(Error::new(ErrorKind::Range, "negative offset").into());
                }
                let view = self.require_view(original_view)?;
                let source = self.to_object(arg(0))?;
                let typed = if let ObjectKind::TypedArray(src) = self.objects[source.0].kind {
                    Some(self.require_view(src)?)
                } else {
                    None
                };
                let length = match typed {
                    Some(src) => src.length,
                    None => self.array_like_length(source)? as usize,
                };
                let offset = offset as usize;
                if offset > view.length || length > view.length - offset {
                    return Err(
                        Error::new(ErrorKind::Range, "source does not fit in typed array").into(),
                    );
                }
                if let Some(src) = typed {
                    let size = view.element.size();
                    let target = offset * size;
                    if src.buffer == view.buffer
                        && src.element == view.element
                        && self.buffer_attached(src.buffer)
                    {
                        self.charge(1 + length / 8)?;
                        let ObjectKind::ArrayBuffer(bytes) = &mut self.objects[view.buffer.0].kind
                        else {
                            unreachable!()
                        };
                        bytes.copy_within(
                            src.offset..src.offset + src.byte_length(),
                            view.offset + target,
                        );
                    } else {
                        let bytes = self.typed_copy_bytes(src, view.element)?;
                        self.write_view_bytes(view, target, &bytes);
                    }
                } else {
                    self.charge(length)?;
                    for index in 0..length {
                        let value = self.read_property(
                            &Value::Object(source),
                            &index.to_string().as_str().into(),
                        )?;
                        self.write_typed_element(view, offset + index, value)?;
                    }
                }
                Ok(Value::Undefined)
            }
        }
    }
}

fn relative(number: f64, length: usize) -> usize {
    let integer = number.trunc();
    let relative = if integer < 0.0 {
        length as f64 + integer
    } else {
        integer
    };
    relative.clamp(0.0, length as f64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::Limits;

    #[test]
    fn typed_array_metadata_uses_branded_intrinsic_accessors() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(realm.evaluate(r#"
            const prototype = Object.getPrototypeOf(Uint8Array.prototype);
            const buffer = new ArrayBuffer(16);
            const view = new Uint16Array(buffer, 4, 3);
            const values = {buffer, byteLength:6, byteOffset:4, length:3};
            let passed = Object.getPrototypeOf(Uint16Array.prototype) === prototype;
            for (const name of ["buffer", "byteLength", "byteOffset", "length"]) {
                const descriptor = Object.getOwnPropertyDescriptor(prototype, name);
                passed = passed && descriptor.get.name === "get " + name && descriptor.get.length === 0 &&
                    descriptor.set === undefined && descriptor.configurable && !descriptor.enumerable &&
                    !Object.hasOwn(view, name) && view[name] === values[name] &&
                    descriptor.get.call(view) === values[name];
                for (const invalid of [undefined, null, {}, prototype, new DataView(buffer), new Proxy(view,{})]) {
                    let rejected = false;
                    try { descriptor.get.call(invalid); } catch (error) { rejected = error.name === "TypeError"; }
                    passed = passed && rejected;
                }
            }
            view.length = 9;
            const unchanged = view.length === 3 && !Object.hasOwn(view, "length");
            const getter = Object.getOwnPropertyDescriptor(prototype, "length").get;
            Object.defineProperty(view, "length", {value:99, configurable:true});
            passed && unchanged && view.length === 99 && getter.call(view) === 3;
        "#).unwrap(), Value::Boolean(true));
    }

    #[test]
    fn typed_array_metadata_accessors_handle_detachment_without_losing_the_buffer() {
        let mut realm = Realm::new(Limits::default());
        assert_eq!(realm.evaluate(r#"
            const buffer = new ArrayBuffer(16);
            const view = new Uint16Array(buffer, 4, 3);
            const prototype = Object.getPrototypeOf(Uint16Array.prototype);
            const copy = structuredClone(view, {transfer:[buffer]});
            let passed = view.buffer === buffer && copy.length === 3 && copy.byteLength === 6 && copy.byteOffset === 4;
            for (const name of ["length", "byteLength", "byteOffset"]) {
                const getter = Object.getOwnPropertyDescriptor(prototype, name).get;
                passed = passed && view[name] === 0 && getter.call(view) === 0;
            }
            passed && Object.getOwnPropertyDescriptor(prototype, "buffer").get.call(view) === buffer;
        "#).unwrap(), Value::Boolean(true));
    }
}
