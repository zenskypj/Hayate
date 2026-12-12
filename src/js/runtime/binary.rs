use super::{Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

mod codecs;
use codecs::Codec;

#[derive(Clone, Copy, Debug)]
pub(super) struct View {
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
    IndexOf,
    Set,
    Subarray,
    Fill,
    From(Element),
    Of(Element),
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

#[derive(Clone, Copy, Debug, PartialEq)]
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
}

impl Element {
    const TYPES: [(&'static str, Self); 9] = [
        ("Uint8Array", Self::U8),
        ("Int8Array", Self::I8),
        ("Uint8ClampedArray", Self::U8Clamped),
        ("Uint16Array", Self::U16),
        ("Int16Array", Self::I16),
        ("Uint32Array", Self::U32),
        ("Int32Array", Self::I32),
        ("Float32Array", Self::F32),
        ("Float64Array", Self::F64),
    ];

    pub(super) fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 | Self::U8Clamped => 1,
            Self::U16 | Self::I16 => 2,
            Self::U32 | Self::I32 | Self::F32 => 4,
            Self::F64 => 8,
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
        }
    }

    pub(super) fn integer(self) -> bool {
        !matches!(self, Self::F32 | Self::F64)
    }

    fn read(self, bytes: &[u8]) -> f64 {
        match self {
            Self::U8 | Self::U8Clamped => f64::from(bytes[0]),
            Self::I8 => f64::from(bytes[0] as i8),
            Self::U16 => f64::from(u16::from_ne_bytes(bytes.try_into().unwrap())),
            Self::I16 => f64::from(i16::from_ne_bytes(bytes.try_into().unwrap())),
            Self::U32 => f64::from(u32::from_ne_bytes(bytes.try_into().unwrap())),
            Self::I32 => f64::from(i32::from_ne_bytes(bytes.try_into().unwrap())),
            Self::F32 => f64::from(f32::from_ne_bytes(bytes.try_into().unwrap())),
            Self::F64 => f64::from_ne_bytes(bytes.try_into().unwrap()),
        }
    }

    fn write(self, value: f64, bytes: &mut [u8]) {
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
        }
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
        self.binary_prototypes[0] = Some(buffer);
        let is_view = self.function_builtin("isView", 1, Native::IsBufferView);
        self.install_builtin_method(constructor, "isView", is_view);
        let transfer = self.function_builtin("transfer", 0, Native::TransferArrayBuffer);
        self.install_builtin_method(buffer, "transfer", transfer);
        let fixed = self.function_builtin("transferToFixedLength", 0, Native::TransferArrayBuffer);
        self.install_builtin_method(buffer, "transferToFixedLength", fixed);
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
        for (name, element) in Element::TYPES {
            let specific = self.builtin(ObjectKind::Ordinary);
            self.objects[specific.0].prototype = Some(prototype);
            let constructor =
                self.function_builtin(name, 3, Native::TypedArrayConstructor(element));
            self.link_constructor(constructor, specific);
            self.define_global(name, constructor);
            let tag = self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag);
            self.objects[specific.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[specific.0].descriptors.insert(
                tag,
                crate::js::runtime::properties::Attributes::data(false, false, true),
            );
            self.binary_prototypes[1 + element as usize] = Some(specific);
            let from = self.function_builtin("from", 1, Native::TypedArray(Method::From(element)));
            let of = self.function_builtin("of", 0, Native::TypedArray(Method::Of(element)));
            self.install_builtin_method(constructor, "from", from);
            self.install_builtin_method(constructor, "of", of);
            if element == Element::U8 {
                self.install_uint8_codecs(constructor, specific);
            }
        }
        for (name, length, method) in [
            ("indexOf", 1, Method::IndexOf),
            ("set", 1, Method::Set),
            ("subarray", 2, Method::Subarray),
            ("fill", 1, Method::Fill),
        ] {
            let function = self.function_builtin(name, length, Native::TypedArray(method));
            self.install_builtin_method(prototype, name, function);
        }
        let array = self.array_prototype.unwrap();
        let Some(Value::Object(values)) = self.own_property(array, &"values".into()) else {
            unreachable!("array iterator must already be installed");
        };
        self.install_iterator_alias(prototype, values);
        // Typed arrays expose the array methods as well; the implementations
        // only rely on `length` and indexed access.
        for key in self.own_keys_of(array, false) {
            let Some(name) = key.as_string().cloned() else {
                continue;
            };
            if matches!(
                name.to_string_lossy().as_str(),
                "values" | "constructor" | "toString" | "toLocaleString" | "indexOf" | "fill"
            ) {
                continue;
            }
            let Some(value) = self.objects[array.0].properties.get(&key).cloned() else {
                continue;
            };
            if matches!(value, Value::Object(_)) {
                self.install_builtin_method(prototype, &name.to_string_lossy(), {
                    let Value::Object(function) = value else {
                        unreachable!()
                    };
                    function
                });
            }
        }
    }

    pub(super) fn transfer_array_buffer(
        &mut self,
        receiver: Value,
        length: Value,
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
            self.buffer_index(length, self.limits.allocations)?
        };
        self.require_attached_buffer(source)?;
        if self.wasm_memories.iter().any(|&id| {
            matches!(self.objects[id.0].kind, ObjectKind::WasmMemory { buffer, .. } if buffer == source)
        }) {
            return Err(Error::new(ErrorKind::Type, "Cannot transfer a WebAssembly memory buffer").into());
        }
        self.charge(1 + length)?;
        let budget = self.fetch_value_budget(&Value::Object(source));
        let target = self.array_buffer(Vec::new())?;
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

    pub(super) fn buffer_source(&self, object: ObjectId) -> Option<&[u8]> {
        match &self.objects[object.0].kind {
            ObjectKind::ArrayBuffer(bytes) => Some(bytes),
            ObjectKind::TypedArray(view) | ObjectKind::DataView(view) => {
                let ObjectKind::ArrayBuffer(bytes) = &self.objects[view.buffer.0].kind else {
                    return None;
                };
                bytes.get(view.offset..view.offset.checked_add(view.byte_length())?)
            }
            _ => None,
        }
    }

    pub(super) fn byte_view_mut(&mut self, view: View) -> &mut [u8] {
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
        self.objects[buffer.0].prototype = self.binary_prototypes[0];
        Ok(buffer)
    }

    pub(super) fn byte_array(&mut self, bytes: Vec<u8>) -> RuntimeResult<Value> {
        let length = bytes.len();
        let buffer = self.array_buffer(bytes)?;
        self.byte_view(View {
            buffer,
            offset: 0,
            length,
            element: Element::U8,
        })
    }

    pub(super) fn byte_view(&mut self, view: View) -> RuntimeResult<Value> {
        let array = self.object(ObjectKind::TypedArray(view))?;
        self.objects[array.0].prototype = self.binary_prototypes[1 + view.element as usize];
        Ok(Value::Object(array))
    }

    fn buffer_index(&mut self, value: Value, maximum: usize) -> RuntimeResult<usize> {
        let number = self.as_number(value)?;
        let integer = if number.is_nan() { 0.0 } else { number.trunc() };
        if integer < 0.0 || integer > maximum as f64 {
            return Err(Error::new(ErrorKind::Range, "invalid buffer index or length").into());
        }
        Ok(integer as usize)
    }

    fn install_data_view(&mut self) {
        use super::properties::Attributes;
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.data_view_prototype = Some(prototype);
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
            ("Float32", Element::F32),
            ("Float64", Element::F64),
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
        if !matches!(method, DataViewMethod::Buffer) {
            self.require_attached_buffer(view.buffer)?;
        }
        let (element, write) = match method {
            DataViewMethod::Buffer => return Ok(Value::Object(view.buffer)),
            DataViewMethod::ByteLength => return Ok(Value::Number(view.length as f64)),
            DataViewMethod::ByteOffset => return Ok(Value::Number(view.offset as f64)),
            DataViewMethod::Get(element) => (element, false),
            DataViewMethod::Set(element) => (element, true),
        };
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let offset = self.buffer_index(
            arg(0),
            9_007_199_254_740_991u64.min(usize::MAX as u64) as usize,
        )?;
        let value = write.then(|| self.as_number(arg(1))).transpose()?;
        let little_endian = arg(if write { 2 } else { 1 }).truthy();
        let reverse = little_endian != cfg!(target_endian = "little");
        let size = element.size();
        self.require_attached_buffer(view.buffer)?;
        if offset > view.length || view.length - offset < size {
            return Err(Error::new(ErrorKind::Range, "DataView access is out of bounds").into());
        }
        let mut bytes = [0; 8];
        let bytes = &mut bytes[..size];
        if let Some(value) = value {
            element.write(value, bytes);
            if reverse {
                bytes.reverse();
            }
            self.byte_view_mut(view)[offset..offset + size].copy_from_slice(bytes);
            Ok(Value::Undefined)
        } else {
            bytes.copy_from_slice(&self.buffer_source(id).unwrap()[offset..offset + size]);
            if reverse {
                bytes.reverse();
            }
            Ok(Value::Number(element.read(bytes)))
        }
    }

    pub(super) fn typed_element(&self, id: ObjectId, view: View, index: usize) -> Option<f64> {
        let size = view.element.size();
        if index >= view.length {
            return None;
        }
        let bytes = self.buffer_source(id)?;
        Some(view.element.read(&bytes[index * size..(index + 1) * size]))
    }

    pub(super) fn write_typed_element(&mut self, view: View, index: usize, number: f64) {
        if index < view.length && self.buffer_attached(view.buffer) {
            let size = view.element.size();
            view.element.write(
                number,
                &mut self.byte_view_mut(view)[index * size..(index + 1) * size],
            );
        }
    }

    fn array_like_bytes(
        &mut self,
        id: ObjectId,
        length: usize,
        element: Element,
    ) -> RuntimeResult<Vec<u8>> {
        self.charge(length)?;
        let size = element.size();
        let mut bytes = vec![0; length * size];
        for (index, entry) in bytes.chunks_exact_mut(size).enumerate() {
            let value =
                self.read_property(&Value::Object(id), &index.to_string().as_str().into())?;
            element.write(self.as_number(value)?, entry);
        }
        Ok(bytes)
    }

    pub(super) fn construct_binary(
        &mut self,
        native: Native,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(native, Native::DataViewConstructor) {
            let Value::Object(buffer) = arg(0) else {
                return Err(Error::new(ErrorKind::Type, "DataView requires an ArrayBuffer").into());
            };
            let ObjectKind::ArrayBuffer(bytes) = &self.objects[buffer.0].kind else {
                return Err(Error::new(ErrorKind::Type, "DataView requires an ArrayBuffer").into());
            };
            let limit = bytes.len();
            let offset = self.buffer_index(arg(1), limit)?;
            let length = if arg(2) == Value::Undefined {
                limit - offset
            } else {
                self.buffer_index(arg(2), limit - offset)?
            };
            self.require_attached_buffer(buffer)?;
            let id = self.object(ObjectKind::DataView(View {
                buffer,
                offset,
                length,
                element: Element::U8,
            }))?;
            self.objects[id.0].prototype = self.data_view_prototype;
            return Ok(Value::Object(id));
        }
        let typed = match native {
            Native::TypedArrayConstructor(element) => Some(element),
            _ => None,
        };
        let element = typed.unwrap_or(Element::U8);
        let size = element.size();
        let bytes = if let Value::Object(id) = arg(0) {
            if matches!(self.objects[id.0].kind, ObjectKind::DetachedArrayBuffer) {
                self.require_attached_buffer(id)?;
            }
            if let ObjectKind::TypedArray(view) | ObjectKind::DataView(view) =
                self.objects[id.0].kind
            {
                self.require_attached_buffer(view.buffer)?;
            }
            if typed.is_some()
                && let ObjectKind::ArrayBuffer(bytes) = &self.objects[id.0].kind
            {
                let limit = bytes.len();
                let offset = self.buffer_index(arg(1), limit)?;
                if offset % size != 0
                    || (arg(2) == Value::Undefined && (limit - offset) % size != 0)
                {
                    return Err(Error::new(ErrorKind::Range, "misaligned typed array view").into());
                }
                let remaining = (limit - offset) / size;
                let length = if arg(2) == Value::Undefined {
                    remaining
                } else {
                    self.buffer_index(arg(2), remaining)?
                };
                self.require_attached_buffer(id)?;
                return self.byte_view(View {
                    buffer: id,
                    offset,
                    length,
                    element,
                });
            }
            if typed.is_none()
                && let Some(bytes) = self.buffer_source(id)
            {
                let bytes = bytes.to_vec();
                self.charge(1 + bytes.len() / 8)?;
                bytes
            } else {
                let length = self.array_like_length(id)? as usize;
                self.array_like_bytes(id, length, element)?
            }
        } else {
            let length = self.buffer_index(arg(0), self.limits.allocations)?;
            vec![0; length * size]
        };
        let length = bytes.len() / size;
        let buffer = self.array_buffer(bytes)?;
        if typed.is_some() {
            self.byte_view(View {
                buffer,
                offset: 0,
                length,
                element,
            })
        } else {
            Ok(Value::Object(buffer))
        }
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
        if let Method::From(element) | Method::Of(element) = method {
            let mut values = Vec::new();
            if matches!(method, Method::Of(_)) {
                values = arguments;
            } else {
                let source = arguments.first().cloned().unwrap_or(Value::Undefined);
                let array = match source {
                    Value::Object(id)
                        if matches!(self.objects[id.0].kind, ObjectKind::Array(_)) =>
                    {
                        Some(id)
                    }
                    Value::Object(id) => {
                        let length = self.array_like_length(id)?;
                        if length > 0 || source_has_length(&self.objects[id.0].kind) {
                            Some(id)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                let length = match array {
                    Some(id) => {
                        let length = self.array_like_length(id)?;
                        for index in 0..length {
                            values.push(self.read_property(
                                &Value::Object(id),
                                &index.to_string().as_str().into(),
                            )?);
                        }
                        length
                    }
                    None => 0,
                };
                let _ = length;
                if let Some(map) = arguments.get(1).cloned()
                    && map != Value::Undefined
                {
                    if !self.callable(&map) {
                        return Err(
                            Error::new(ErrorKind::Type, "map callback is not callable").into()
                        );
                    }
                    let this = arguments.get(2).cloned().unwrap_or(Value::Undefined);
                    let mut mapped = Vec::with_capacity(values.len());
                    for (index, value) in values.into_iter().enumerate() {
                        mapped.push(self.call(
                            map.clone(),
                            this.clone(),
                            vec![value, Value::Number(index as f64)],
                        )?);
                    }
                    values = mapped;
                }
            }
            let array = self.array_values(values.into_iter())?;
            let Value::Object(id) = array else {
                unreachable!()
            };
            let length = self.array_like_length(id)? as usize;
            let bytes = self.array_like_bytes(id, length, element)?;
            let length = bytes.len() / element.size();
            let buffer = self.array_buffer(bytes)?;
            return self.byte_view(View {
                buffer,
                offset: 0,
                length,
                element,
            });
        }
        let Value::Object(array) = receiver else {
            return Err(Error::new(ErrorKind::Type, "typed array receiver required").into());
        };
        let ObjectKind::TypedArray(view) = self.objects[array.0].kind else {
            return Err(Error::new(ErrorKind::Type, "typed array receiver required").into());
        };
        let attached = self.buffer_attached(view.buffer);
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
        self.require_attached_buffer(view.buffer)?;
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::Buffer | Method::ByteLength | Method::ByteOffset | Method::Length => {
                unreachable!("metadata getters are handled before the detached-buffer check")
            }
            Method::IndexOf => {
                let start = relative(self.as_number(arg(1))?, view.length);
                self.require_attached_buffer(view.buffer)?;
                let Value::Number(search) = arg(0) else {
                    return Ok(Value::Number(-1.0));
                };
                let size = view.element.size();
                let found = self.buffer_source(array).unwrap()[start * size..]
                    .chunks_exact(size)
                    .position(|entry| view.element.read(entry) == search);
                self.charge(1 + found.map_or(view.length - start, |index| index + 1) / 8)?;
                Ok(Value::Number(
                    found.map_or(-1.0, |index| (start + index) as f64),
                ))
            }
            Method::From(_) | Method::Of(_) | Method::Codec(_) => {
                unreachable!("handled before the receiver check")
            }
            Method::Fill => {
                let value = self.as_number(arg(0))?;
                let start = relative(self.as_number(arg(1))?, view.length);
                let end = if arg(2) == Value::Undefined {
                    view.length
                } else {
                    relative(self.as_number(arg(2))?, view.length)
                };
                self.charge(1 + end.saturating_sub(start) / 8)?;
                self.require_attached_buffer(view.buffer)?;
                let size = view.element.size();
                let bytes = &mut self.byte_view_mut(view)[start * size..end.max(start) * size];
                for bytes in bytes.chunks_exact_mut(size) {
                    view.element.write(value, bytes);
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
                self.require_attached_buffer(view.buffer)?;
                self.byte_view(View {
                    buffer: view.buffer,
                    offset: view.offset + start * view.element.size(),
                    length: end.saturating_sub(start),
                    element: view.element,
                })
            }
            Method::Set => {
                let offset = self.buffer_index(arg(1), view.length)?;
                let source = self.to_object(arg(0))?;
                if let ObjectKind::TypedArray(source_view) = self.objects[source.0].kind {
                    self.require_attached_buffer(source_view.buffer)?;
                }
                let length = self.array_like_length(source)? as usize;
                if length > view.length - offset {
                    return Err(
                        Error::new(ErrorKind::Range, "source does not fit in typed array").into(),
                    );
                }
                let bytes = self.array_like_bytes(source, length, view.element)?;
                self.require_attached_buffer(view.buffer)?;
                let size = view.element.size();
                self.byte_view_mut(view)[offset * size..(offset + length) * size]
                    .copy_from_slice(&bytes);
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

fn source_has_length(kind: &ObjectKind) -> bool {
    matches!(
        kind,
        ObjectKind::Array(_)
            | ObjectKind::TypedArray(_)
            | ObjectKind::DataView(_)
            | ObjectKind::Ordinary
            | ObjectKind::Function(_)
            | ObjectKind::BoundFunction(_)
    )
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
