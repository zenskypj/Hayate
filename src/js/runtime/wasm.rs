use wasmi::{
    Config, EnforcedLimits, Engine, Extern, ExternType, Func, Global, Linker, Module, Mutability,
    Store, StoreLimits, StoreLimitsBuilder, Val, ValType,
};

use super::{Native, ObjectKind, Realm, RuntimeResult};
use crate::js::{
    Error, ErrorKind, Value,
    value::{ObjectId, to_u32},
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Reflection {
    Imports,
    Exports,
    CustomSections,
}

#[derive(Clone, Debug)]
pub(super) struct Compiled {
    module: Module,
    // wasmi groups imports by kind and exposes exports through a map.
    // Reflection must preserve the order of both sections in the binary.
    imports: Vec<(String, String, &'static str)>,
    exports: Vec<(String, &'static str)>,
}

impl Realm {
    pub(super) fn wasm_reflect(
        &mut self,
        method: Reflection,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let compiled = match args.first() {
            Some(Value::Object(id)) => match &self.objects[id.0].kind {
                ObjectKind::WasmModule(compiled) => Some(compiled.clone()),
                _ => None,
            },
            _ => None,
        }
        .ok_or_else(|| Error::new(ErrorKind::Type, "WebAssembly.Module required"))?;
        let mut values = Vec::new();
        match method {
            Reflection::CustomSections => {
                let name = args
                    .get(1)
                    .cloned()
                    .ok_or_else(|| Error::new(ErrorKind::Type, "section name required"))?;
                let name = self.as_string(name)?;
                for section in compiled.module.custom_sections() {
                    self.charge(1 + section.name().len().min(name.units().len()) / 16)?;
                    if section
                        .name()
                        .encode_utf16()
                        .eq(name.units().iter().copied())
                    {
                        self.charge(1 + section.data().len() / 8)?;
                        values.push(Value::Object(self.array_buffer(section.data().to_vec())?));
                    }
                }
            }
            Reflection::Imports => {
                for (module, name, kind) in compiled.imports.iter() {
                    values.push(self.wasm_descriptor(Some(module), name, kind)?);
                }
            }
            Reflection::Exports => {
                for (name, kind) in compiled.exports.iter() {
                    values.push(self.wasm_descriptor(None, name, kind)?);
                }
            }
        }
        self.array_values(values.into_iter())
    }

    fn wasm_descriptor(
        &mut self,
        module: Option<&str>,
        name: &str,
        kind: &str,
    ) -> RuntimeResult<Value> {
        self.charge(1 + (name.len() + module.map_or(0, str::len)) / 16)?;
        let id = self.object(ObjectKind::Ordinary)?;
        let props = &mut self.objects[id.0].properties;
        if let Some(module) = module {
            props.insert("module".into(), Value::String(module.into()));
        }
        props.insert("name".into(), Value::String(name.into()));
        props.insert("kind".into(), Value::String(kind.into()));
        Ok(Value::Object(id))
    }

    fn wasm_store(&mut self) -> &mut Store<StoreLimits> {
        self.wasm.get_or_insert_with(|| {
            let mut config = Config::default();
            config
                .consume_fuel(true)
                .enforced_limits(EnforcedLimits::strict());
            let engine = Engine::new(&config);
            let limits = StoreLimitsBuilder::new()
                .instances(16)
                .memories(8)
                .memory_size(16 * 1024 * 1024)
                .tables(8)
                .table_elements(16_384)
                .build();
            let mut store = Store::new(&engine, limits);
            store.limiter(|limits| limits);
            store
        })
    }

    pub(super) fn wasm_validate(&mut self, input: Value) -> RuntimeResult<Value> {
        let bytes = self.wasm_bytes(input)?;
        Ok(Value::Boolean(
            Module::validate(self.wasm_store().engine(), &bytes).is_ok(),
        ))
    }

    pub(super) fn wasm_promise(&mut self, native: Native, input: Value) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let result = self.wasm_operation(native, input);
        self.settle_host_promise(promise, result)?;
        Ok(Value::Object(promise))
    }

    fn wasm_operation(&mut self, native: Native, input: Value) -> RuntimeResult<Value> {
        let [module_constructor, instance_constructor, ..] =
            self.intrinsics.wasm_constructors.unwrap();
        let compile = |realm: &mut Realm, input| {
            realm.construct_wasm(module_constructor, Native::WebAssemblyModule, vec![input])
        };
        if matches!(native, Native::WebAssemblyCompile) {
            return compile(self, input);
        }
        let instantiate = |realm: &mut Realm, module| {
            realm.construct_wasm(
                instance_constructor,
                Native::WebAssemblyInstance,
                vec![module],
            )
        };
        if matches!(input, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::WasmModule(_)))
        {
            return instantiate(self, input);
        }
        let module = compile(self, input)?;
        self.wasm_module_and_instance(module)
    }

    pub(super) fn wasm_stream(&mut self, source: Value, instantiate: bool) -> RuntimeResult<Value> {
        let callback = self.object(ObjectKind::Native(Native::WasmStreamResponse(instantiate)))?;
        self.host_promise_then(source, Value::Object(callback))
    }

    pub(super) fn wasm_stream_response(
        &mut self,
        response: Value,
        instantiate: bool,
    ) -> RuntimeResult<Value> {
        let bytes = self.wasm_response_bytes(response)?;
        self.charge(1 + bytes.len() / 8)?;
        let constructor = self.intrinsics.wasm_constructors.unwrap()[0];
        let module = self.wasm_compile(constructor, &bytes)?;
        if instantiate {
            self.wasm_module_and_instance(module)
        } else {
            Ok(module)
        }
    }

    fn wasm_module_and_instance(&mut self, module: Value) -> RuntimeResult<Value> {
        let constructor = self.intrinsics.wasm_constructors.unwrap()[1];
        let instance = self.construct_wasm(
            constructor,
            Native::WebAssemblyInstance,
            vec![module.clone()],
        )?;
        let result = self.object(ObjectKind::Ordinary)?;
        self.set_property(result, "module".into(), module)?;
        self.set_property(result, "instance".into(), instance)?;
        Ok(Value::Object(result))
    }

    pub(super) fn construct_wasm(
        &mut self,
        constructor: ObjectId,
        native: Native,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let input = arguments.first().cloned().unwrap_or(Value::Undefined);
        let mut created_memory = false;
        let kind = match native {
            Native::WebAssemblyMemory => {
                let descriptor = input;
                let initial = self.member_number(&descriptor, "initial")?.unwrap_or(0.0);
                let maximum = self.member_number(&descriptor, "maximum")?;
                if self.member_bool(&descriptor, "shared")?.unwrap_or(false) {
                    let maximum = maximum.ok_or_else(|| {
                        Error::new(ErrorKind::Type, "Shared memory requires maximum")
                    })?;
                    if !initial.is_finite()
                        || !maximum.is_finite()
                        || initial < 0.
                        || maximum < initial
                        || maximum > 65536.
                    {
                        return Err(
                            Error::new(ErrorKind::Range, "Invalid shared memory size").into()
                        );
                    }
                    let bytes = |pages: f64| {
                        (pages as usize).checked_mul(65536).ok_or_else(|| {
                            Error::new(ErrorKind::Range, "Memory size exceeds address space")
                        })
                    };
                    let maximum = bytes(maximum)?;
                    let buffer = self.wasm_shared_buffer(None, bytes(initial)?, maximum)?;
                    return self.wasm_object(
                        constructor,
                        ObjectKind::WasmSharedMemory { buffer, maximum },
                    );
                }
                let initial = initial.max(0.0).min(65_536.0) as u32;
                let maximum =
                    maximum.map(|value| value.max(f64::from(initial)).min(65_536.0) as u32);
                let (memory, bytes) = {
                    let store = self.wasm_store();
                    let kind = wasmi::MemoryType::new(initial, maximum);
                    let memory = wasmi::Memory::new(&mut *store, kind)
                        .map_err(|error| Error::new(ErrorKind::WasmCompile, error.to_string()))?;
                    let bytes = memory.data(&*store).to_vec();
                    (memory, bytes)
                };
                let buffer = self.array_buffer(bytes)?;
                created_memory = true;
                ObjectKind::WasmMemory { memory, buffer }
            }
            Native::WebAssemblyTable => {
                let descriptor = input;
                let initial = self.member_number(&descriptor, "initial")?.unwrap_or(0.0);
                let maximum = self.member_number(&descriptor, "maximum")?;
                let initial = initial.max(0.0).min(1_000_000.0) as usize;
                let maximum =
                    maximum.map(|value| value.max(initial as f64).min(1_000_000.0) as u32);
                self.charge(1 + initial)?;
                ObjectKind::WasmTable {
                    elements: vec![Value::Null; initial],
                    maximum,
                }
            }
            Native::WebAssemblyGlobal => {
                let mutable = self.member_bool(&input, "mutable")?.unwrap_or(false);
                let value = arguments.get(1).cloned().unwrap_or(Value::Number(0.0));
                let value = match value {
                    Value::Object(_) => Value::Number(0.0),
                    value => value,
                };
                ObjectKind::WasmGlobal { value, mutable }
            }
            Native::WebAssemblyModule => {
                let bytes = self.wasm_bytes(input)?;
                return self.wasm_compile(constructor, &bytes);
            }
            Native::WebAssemblyInstance => {
                let module = match input {
                    Value::Object(id) => match &self.objects[id.0].kind {
                        ObjectKind::WasmModule(module) => Some(module.module.clone()),
                        _ => None,
                    },
                    _ => None,
                }
                .ok_or_else(|| {
                    Error::new(ErrorKind::Type, "WebAssembly.Instance requires a Module")
                })?;
                // Imports: memories, globals and tables are linked from the
                // import object. Function imports would require re-entering
                // the JS realm from inside wasm, which is not supported yet.
                let import_object = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let mut imports = Vec::new();
                for import in module.imports() {
                    let module_name = import.module().to_owned();
                    let field = import.name().to_owned();
                    let value = self.wasm_import(&import_object, &module_name, &field)?;
                    match import.ty() {
                        ExternType::Memory(_) => {
                            let Value::Object(id) = value else {
                                return Err(Error::new(
                                    ErrorKind::WasmLink,
                                    "imported memory must be a WebAssembly.Memory",
                                )
                                .into());
                            };
                            let ObjectKind::WasmMemory { memory, .. } = self.objects[id.0].kind
                            else {
                                return Err(Error::new(
                                    ErrorKind::WasmLink,
                                    "imported memory must be a WebAssembly.Memory",
                                )
                                .into());
                            };
                            imports.push((module_name, field, Extern::Memory(memory)));
                        }
                        ExternType::Global(ty) => {
                            let Value::Object(id) = value else {
                                return Err(Error::new(
                                    ErrorKind::WasmLink,
                                    "imported global must be a WebAssembly.Global",
                                )
                                .into());
                            };
                            let ObjectKind::WasmGlobal { value, mutable } =
                                &self.objects[id.0].kind
                            else {
                                return Err(Error::new(
                                    ErrorKind::WasmLink,
                                    "imported global must be a WebAssembly.Global",
                                )
                                .into());
                            };
                            let (number, mutable) = (wasm_number(value), *mutable);
                            let mutability = if mutable {
                                Mutability::Var
                            } else {
                                Mutability::Const
                            };
                            let global = {
                                let store = self.wasm_store();
                                let _ = ty;
                                Global::new(&mut *store, number, mutability)
                            };
                            imports.push((module_name, field, Extern::Global(global)));
                        }
                        _ => {
                            return Err(Error::new(
                                ErrorKind::WasmLink,
                                "WebAssembly function and table imports are unavailable",
                            )
                            .into());
                        }
                    }
                }
                let budget = self.steps.min(100_000) as u64;
                let store = self.wasm_store();
                let mut linker = Linker::new(store.engine());
                for (module_name, field, item) in imports {
                    linker
                        .define(&module_name, &field, item)
                        .map_err(|error| Error::new(ErrorKind::WasmLink, error.to_string()))?;
                }
                store.set_fuel(budget).expect("fuel is enabled");
                let instance = linker.instantiate_and_start(&mut *store, &module);
                let used = budget - store.get_fuel().expect("fuel is enabled");
                let exports_list = instance.map(|instance| {
                    instance
                        .exports(&*store)
                        .map(|export| (export.name().to_owned(), export.into_extern()))
                        .collect::<Vec<_>>()
                });
                self.charge(used as usize)?;
                let exports_list = exports_list
                    .map_err(|error| Error::new(ErrorKind::WasmRuntime, error.to_string()))?;
                self.sync_wasm_memories(false);
                let exports = self.object(ObjectKind::Ordinary)?;
                self.objects[exports.0].prototype = None;
                for (name, export) in exports_list {
                    let value = match export {
                        Extern::Func(function) => {
                            let object =
                                self.object(ObjectKind::Native(Native::WasmFunction(function)))?;
                            Value::Object(object)
                        }
                        Extern::Memory(memory) => {
                            // Reuse the wrapper of an imported memory: the
                            // spec hands back the same object, and a second
                            // wrapper would clobber JS edits on the next sync.
                            let existing = {
                                let store = self.wasm.as_mut().unwrap();
                                let pointer = memory.data(&*store).as_ptr();
                                self.wasm_memories.iter().copied().find(|id| {
                                    match self.objects[id.0].kind {
                                        ObjectKind::WasmMemory {
                                            memory: candidate, ..
                                        } => candidate.data(&*store).as_ptr() == pointer,
                                        _ => false,
                                    }
                                })
                            };
                            if let Some(existing) = existing {
                                Value::Object(existing)
                            } else {
                                let bytes = {
                                    let store = self.wasm_store();
                                    memory.data(&*store).to_vec()
                                };
                                let buffer = self.array_buffer(bytes)?;
                                let prototype = self.wasm_prototype(2);
                                let object =
                                    self.object(ObjectKind::WasmMemory { memory, buffer })?;
                                if let Some(prototype) = prototype {
                                    self.objects[object.0].prototype = Some(prototype);
                                }
                                self.wasm_memories.push(object);
                                Value::Object(object)
                            }
                        }
                        Extern::Global(global) => {
                            let value = {
                                let store = self.wasm_store();
                                wasm_value(global.get(&*store))
                            };
                            // wasmi does not expose mutability, so exported
                            // globals stay writable through the JS wrapper.
                            let prototype = self.wasm_prototype(4);
                            let object = self.object(ObjectKind::WasmGlobal {
                                value,
                                mutable: true,
                            })?;
                            if let Some(prototype) = prototype {
                                self.objects[object.0].prototype = Some(prototype);
                            }
                            Value::Object(object)
                        }
                        Extern::Table(table) => {
                            let size = {
                                let store = self.wasm_store();
                                table.size(&*store)
                            } as usize;
                            let prototype = self.wasm_prototype(3);
                            let object = self.object(ObjectKind::WasmTable {
                                elements: vec![Value::Null; size],
                                maximum: None,
                            })?;
                            if let Some(prototype) = prototype {
                                self.objects[object.0].prototype = Some(prototype);
                            }
                            Value::Object(object)
                        }
                    };
                    let name = super::PropertyKey::from(name.as_str());
                    self.objects[exports.0]
                        .properties
                        .insert(name.clone(), value);
                    self.objects[exports.0].descriptors.insert(
                        name,
                        super::properties::Attributes::data(false, true, false),
                    );
                }
                self.objects[exports.0].extensible = false;
                ObjectKind::WasmInstance(exports)
            }
            _ => unreachable!(),
        };
        let value = self.wasm_object(constructor, kind)?;
        if created_memory && let Value::Object(id) = value {
            self.wasm_memories.push(id);
        }
        Ok(value)
    }

    fn wasm_prototype(&mut self, index: usize) -> Option<ObjectId> {
        let constructor = *self.intrinsics.wasm_constructors.as_ref()?.get(index)?;
        match self.read_property(&Value::Object(constructor), &"prototype".into()) {
            Ok(Value::Object(prototype)) => Some(prototype),
            _ => None,
        }
    }

    pub(super) fn wasm_compile(
        &mut self,
        constructor: ObjectId,
        bytes: &[u8],
    ) -> RuntimeResult<Value> {
        let module = Module::new(self.wasm_store().engine(), bytes)
            .map_err(|error| Error::new(ErrorKind::WasmCompile, error.to_string()))?;
        use wasmparser::{ExternalKind, Parser, Payload, TypeRef};
        let invalid =
            |e: wasmparser::BinaryReaderError| Error::new(ErrorKind::WasmCompile, e.to_string());
        let mut imports = Vec::new();
        let mut exports = Vec::new();
        for payload in Parser::new(0).parse_all(bytes) {
            match payload.map_err(invalid)? {
                Payload::ImportSection(section) => {
                    for entry in section {
                        let entry = entry.map_err(invalid)?;
                        let kind = match entry.ty {
                            TypeRef::Func(_) => "function",
                            TypeRef::Memory(_) => "memory",
                            TypeRef::Global(_) => "global",
                            TypeRef::Table(_) => "table",
                            TypeRef::Tag(_) => "tag",
                        };
                        imports.push((entry.module.to_owned(), entry.name.to_owned(), kind));
                    }
                }
                Payload::ExportSection(section) => {
                    for entry in section {
                        let entry = entry.map_err(invalid)?;
                        let kind = match entry.kind {
                            ExternalKind::Func => "function",
                            ExternalKind::Memory => "memory",
                            ExternalKind::Global => "global",
                            ExternalKind::Table => "table",
                            ExternalKind::Tag => "tag",
                        };
                        exports.push((entry.name.to_owned(), kind));
                    }
                    break;
                }
                Payload::CodeSectionStart { .. } | Payload::DataSection(_) => break,
                _ => {}
            }
        }
        self.wasm_object(
            constructor,
            ObjectKind::WasmModule(std::rc::Rc::new(Compiled {
                module,
                imports,
                exports,
            })),
        )
    }

    fn wasm_object(&mut self, constructor: ObjectId, kind: ObjectKind) -> RuntimeResult<Value> {
        let prototype = self.read_property(&Value::Object(constructor), &"prototype".into())?;
        let object = self.object(kind)?;
        if let Value::Object(prototype) = prototype {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    pub(super) fn call_wasm(
        &mut self,
        function: Func,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let signature = function.ty(self.wasm_store());
        let numeric = |kind| matches!(kind, ValType::I32 | ValType::F32 | ValType::F64);
        if !signature
            .params()
            .iter()
            .chain(signature.results())
            .copied()
            .all(numeric)
        {
            return Err(
                Error::new(ErrorKind::Type, "unsupported WebAssembly JS value type").into(),
            );
        }
        let mut arguments = arguments.into_iter();
        let mut inputs = Vec::with_capacity(signature.params().len());
        for kind in signature.params() {
            let number = self.as_number(arguments.next().unwrap_or(Value::Undefined))?;
            inputs.push(match kind {
                ValType::I32 => Val::I32(to_u32(number) as i32),
                ValType::F32 => Val::from(number as f32),
                ValType::F64 => Val::from(number),
                _ => unreachable!(),
            });
        }
        let mut results = signature
            .results()
            .iter()
            .copied()
            .map(Val::default_for_ty)
            .collect::<Vec<_>>();
        self.sync_wasm_memories(true);
        let budget = self.steps.min(100_000) as u64;
        let store = self.wasm_store();
        store.set_fuel(budget).expect("fuel is enabled");
        let result = function.call(&mut *store, &inputs, &mut results);
        let used = budget - store.get_fuel().expect("fuel is enabled");
        self.charge(used as usize)?;
        self.sync_wasm_memories(false);
        result.map_err(|error| Error::new(ErrorKind::WasmRuntime, error.to_string()))?;
        let mut results = results.into_iter().map(|value| {
            Value::Number(match value {
                Val::I32(value) => f64::from(value),
                Val::F32(value) => f64::from(f32::from(value)),
                Val::F64(value) => f64::from(value),
                _ => unreachable!(),
            })
        });
        match signature.results().len() {
            0 => Ok(Value::Undefined),
            1 => Ok(results.next().unwrap()),
            _ => self.array_values(results),
        }
    }

    /// Reads `importObject[module][field]`, following the specified
    /// "undefined property" and "not an object" errors.
    fn wasm_import(&mut self, object: &Value, module: &str, field: &str) -> RuntimeResult<Value> {
        if !matches!(object, Value::Object(_)) && !object.nullish() {
            return Err(
                Error::new(ErrorKind::WasmLink, "WebAssembly imports must be an object").into(),
            );
        }
        let namespace = self.read_property(object, &module.into())?;
        if !matches!(namespace, Value::Object(_)) {
            return Err(Error::new(
                ErrorKind::WasmLink,
                "WebAssembly import namespace is missing",
            )
            .into());
        }
        let value = self.read_property(&namespace, &field.into())?;
        if value == Value::Undefined {
            return Err(Error::new(ErrorKind::WasmLink, "WebAssembly import is missing").into());
        }
        Ok(value)
    }

    /// Copies every JS `ArrayBuffer` owned by a `WebAssembly.Memory` into the
    /// wasmi memory before a call, and back afterwards.
    pub(super) fn sync_wasm_memories(&mut self, into_wasm: bool) {
        for id in self.wasm_memories.clone() {
            let ObjectKind::WasmMemory { memory, buffer } = self.objects[id.0].kind else {
                continue;
            };
            if into_wasm {
                let data = match &self.objects[buffer.0].kind {
                    ObjectKind::ArrayBuffer(bytes) => bytes.clone(),
                    _ => continue,
                };
                let store = self.wasm_store();
                let target = memory.data_mut(&mut *store);
                let length = target.len().min(data.len());
                target[..length].copy_from_slice(&data[..length]);
            } else {
                let data = {
                    let store = self.wasm_store();
                    memory.data(&*store).to_vec()
                };
                if let ObjectKind::ArrayBuffer(bytes) = &mut self.objects[buffer.0].kind {
                    *bytes = data;
                }
            }
        }
    }

    fn member_number(&mut self, object: &Value, name: &str) -> RuntimeResult<Option<f64>> {
        if !matches!(object, Value::Object(_)) {
            return Ok(None);
        }
        let value = self.read_property(object, &name.into())?;
        if value.nullish() {
            return Ok(None);
        }
        Ok(Some(self.as_number(value)?))
    }

    fn member_bool(&mut self, object: &Value, name: &str) -> RuntimeResult<Option<bool>> {
        if !matches!(object, Value::Object(_)) {
            return Ok(None);
        }
        let value = self.read_property(object, &name.into())?;
        if value.nullish() {
            return Ok(None);
        }
        Ok(Some(value.truthy()))
    }

    pub(super) fn wasm_api_native(
        &mut self,
        native: Native,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "WebAssembly receiver required").into());
        };
        let argument = arguments.first().cloned().unwrap_or(Value::Undefined);
        match native {
            Native::WasmMemoryBuffer => {
                let (ObjectKind::WasmMemory { buffer, .. }
                | ObjectKind::WasmSharedMemory { buffer, .. }) = self.objects[id.0].kind
                else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "WebAssembly.Memory receiver required",
                    )
                    .into());
                };
                // The array buffer is the authoritative copy between calls;
                // wasm writes are copied out after every invocation.
                Ok(Value::Object(buffer))
            }
            Native::WasmMemoryGrow => {
                let delta = u64::from(super::to_u32(self.as_number(argument)?));
                if let ObjectKind::WasmSharedMemory { buffer, maximum } = self.objects[id.0].kind {
                    let length = self.shared_memory_len(buffer);
                    let new_length = (delta as usize)
                        .checked_mul(65536)
                        .and_then(|n| n.checked_add(length))
                        .ok_or_else(|| {
                            Error::new(ErrorKind::Range, "Memory size exceeds address space")
                        })?;
                    let buffer = self.wasm_shared_buffer(Some(buffer), new_length, maximum)?;
                    self.objects[id.0].kind = ObjectKind::WasmSharedMemory { buffer, maximum };
                    return Ok(Value::Number((length / 65536) as f64));
                }
                let ObjectKind::WasmMemory { memory, buffer } = self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "WebAssembly.Memory receiver required",
                    )
                    .into());
                };
                let (previous, bytes) = {
                    let store = self.wasm_store();
                    let previous = memory.size(&*store);
                    match memory.grow(&mut *store, delta) {
                        Ok(_) => (previous, memory.data(&*store).to_vec()),
                        Err(error) => {
                            return Err(
                                Error::new(ErrorKind::WasmRuntime, error.to_string()).into()
                            );
                        }
                    }
                };
                if let ObjectKind::ArrayBuffer(data) = &mut self.objects[buffer.0].kind {
                    *data = bytes;
                }
                Ok(Value::Number(previous as f64))
            }
            Native::WasmTableLength => {
                let ObjectKind::WasmTable { elements, .. } = &self.objects[id.0].kind else {
                    return Err(
                        Error::new(ErrorKind::Type, "WebAssembly.Table receiver required").into(),
                    );
                };
                Ok(Value::Number(elements.len() as f64))
            }
            Native::WasmTableGet => {
                let index = super::to_u32(self.as_number(argument)?) as usize;
                let ObjectKind::WasmTable { elements, .. } = &self.objects[id.0].kind else {
                    return Err(
                        Error::new(ErrorKind::Type, "WebAssembly.Table receiver required").into(),
                    );
                };
                Ok(elements.get(index).cloned().unwrap_or(Value::Null))
            }
            Native::WasmTableSet => {
                let index = super::to_u32(self.as_number(argument)?) as usize;
                let value = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let ObjectKind::WasmTable { elements, .. } = &mut self.objects[id.0].kind else {
                    return Err(
                        Error::new(ErrorKind::Type, "WebAssembly.Table receiver required").into(),
                    );
                };
                let Some(slot) = elements.get_mut(index) else {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "WebAssembly.Table index is out of range",
                    )
                    .into());
                };
                *slot = value;
                Ok(Value::Undefined)
            }
            Native::WasmTableGrow => {
                let delta = super::to_u32(self.as_number(argument)?) as usize;
                let fill = arguments.get(1).cloned().unwrap_or(Value::Null);
                self.charge(1 + delta)?;
                let ObjectKind::WasmTable { elements, maximum } = &mut self.objects[id.0].kind
                else {
                    return Err(
                        Error::new(ErrorKind::Type, "WebAssembly.Table receiver required").into(),
                    );
                };
                let previous = elements.len();
                let grew = previous.saturating_add(delta);
                if maximum.is_some_and(|maximum| grew > maximum as usize) {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "WebAssembly.Table cannot grow that far",
                    )
                    .into());
                }
                elements.resize(grew, fill);
                Ok(Value::Number(previous as f64))
            }
            Native::WasmGlobalValue(set) => {
                if set {
                    let value = argument;
                    let ObjectKind::WasmGlobal {
                        value: stored,
                        mutable,
                    } = &mut self.objects[id.0].kind
                    else {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "WebAssembly.Global receiver required",
                        )
                        .into());
                    };
                    if !*mutable {
                        return Err(
                            Error::new(ErrorKind::Type, "WebAssembly.Global is immutable").into(),
                        );
                    }
                    *stored = value;
                    return Ok(Value::Undefined);
                }
                let ObjectKind::WasmGlobal { value, .. } = &self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "WebAssembly.Global receiver required",
                    )
                    .into());
                };
                Ok(value.clone())
            }
            Native::WasmGlobalValueOf => {
                let ObjectKind::WasmGlobal { value, .. } = &self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "WebAssembly.Global receiver required",
                    )
                    .into());
                };
                Ok(value.clone())
            }
            _ => Err(Error::new(ErrorKind::Type, "unsupported WebAssembly operation").into()),
        }
    }

    fn wasm_bytes(&mut self, value: Value) -> RuntimeResult<Vec<u8>> {
        let Value::Object(id) = value else {
            return Err(Error::new(
                ErrorKind::Type,
                "WebAssembly.validate requires a BufferSource",
            )
            .into());
        };
        let kind = &self.objects[id.0].kind;
        let length = match kind {
            ObjectKind::Array(length) => *length as usize,
            ObjectKind::ArrayBuffer(_) | ObjectKind::DataView(_) | ObjectKind::TypedArray(_) => {
                let bytes = self
                    .buffer_source(id)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "invalid buffer source"))?
                    .to_vec();
                self.charge(1 + bytes.len() / 8)?;
                return Ok(bytes);
            }
            _ => {
                return Err(Error::new(
                    ErrorKind::Type,
                    "WebAssembly.validate requires a BufferSource",
                )
                .into());
            }
        };
        self.charge(1 + length)?;
        let mut bytes = Vec::with_capacity(length);
        for index in 0..length {
            let value =
                self.read_property(&Value::Object(id), &index.to_string().as_str().into())?;
            let number = self.as_number(value)?;
            if !number.is_finite() || !(0.0..=255.0).contains(&number) {
                return Err(
                    Error::new(ErrorKind::Type, "invalid byte in WebAssembly buffer").into(),
                );
            }
            bytes.push(number.trunc() as u8);
        }
        Ok(bytes)
    }
}

fn wasm_number(value: &Value) -> Val {
    match value {
        Value::Boolean(flag) => Val::I32(i32::from(*flag)),
        Value::Number(number) => Val::from(*number),
        _ => Val::I32(0),
    }
}

fn wasm_value(value: Val) -> Value {
    match value {
        Val::I32(number) => Value::Number(f64::from(number)),
        Val::I64(number) => Value::Number(number as f64),
        Val::F32(number) => Value::Number(f64::from(f32::from(number))),
        Val::F64(number) => Value::Number(f64::from(number)),
        _ => Value::Undefined,
    }
}
