use super::{
    Closure, Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    parser,
};

#[derive(Debug)]
pub(super) struct Bound {
    pub(super) target: Value,
    receiver: Value,
    arguments: Vec<Value>,
}

impl Bound {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.value(&self.target);
        mark.value(&self.receiver);
        for argument in &self.arguments {
            mark.value(argument);
        }
    }
}

impl Realm {
    pub(super) fn install_function_methods(&mut self, prototype: ObjectId) {
        let constructor = self.function_builtin("Function", 1, Native::FunctionConstructor);
        self.link_constructor(constructor, prototype);
        self.define_global("Function", constructor);
        for (name, length, method) in [
            ("apply", 2, Native::FunctionApply),
            ("bind", 1, Native::FunctionBind),
        ] {
            let function = self.function_builtin(name, length, method);
            self.install_builtin_method(prototype, name, function);
        }
    }

    pub(super) fn function_builtin(&mut self, name: &str, length: u8, method: Native) -> ObjectId {
        let function = self.builtin(ObjectKind::Native(method));
        self.function_metadata(function, name.into(), f64::from(length));
        function
    }

    fn function_metadata(&mut self, function: ObjectId, name: JsString, length: f64) {
        let object = &mut self.objects[function.0];
        for (key, value) in [
            ("name", Value::String(name)),
            ("length", Value::Number(length)),
        ] {
            object.properties.insert(key.into(), value);
        }
        object.descriptors.function_metadata();
    }

    pub(super) fn apply_function(
        &mut self,
        target: Value,
        receiver: Value,
        list: Value,
    ) -> RuntimeResult<Value> {
        if !self.callable(&target) {
            return Err(
                Error::new(ErrorKind::Type, "Function.apply receiver is not callable").into(),
            );
        }
        if list.nullish() {
            return self.call(target, receiver, Vec::new());
        }
        let Value::Object(id) = list else {
            return Err(Error::new(
                ErrorKind::Type,
                "Function.apply arguments must be an object",
            )
            .into());
        };
        let length = if let ObjectKind::Array(length) = self.objects[id.0].kind {
            length as usize
        } else {
            let length = self.read_property(&list, &"length".into())?;
            self.as_number(length)?.trunc().max(0.0) as usize
        };
        self.charge_arguments(length)?;
        // A packed array with no descriptors has an own data value at
        // every index. Holes, accessors and proxies require ordered Get.
        let object = &self.objects[id.0];
        // Compiled functions reuse this vector for their operand stack.
        let mut arguments = Vec::with_capacity(if length == 0 { 0 } else { length + 8 });
        if matches!(object.kind, ObjectKind::Array(_))
            && object.descriptors.is_empty()
            && let super::own_properties::OwnProperties::Dense(values) = &object.properties
            && values.len() == length
        {
            arguments.extend_from_slice(values);
        } else {
            for index in 0..length {
                arguments.push(self.read_property(&list, &super::PropertyKey::index(index))?);
            }
        }
        self.call(target, receiver, arguments)
    }

    pub(super) fn bind_function(
        &mut self,
        target: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = target else {
            return Err(
                Error::new(ErrorKind::Type, "Function.bind receiver is not callable").into(),
            );
        };
        if !self.callable(&target) {
            return Err(
                Error::new(ErrorKind::Type, "Function.bind receiver is not callable").into(),
            );
        }
        // BoundFunctionCreate gets the target's [[Prototype]] before bind
        // observes its own length descriptor, length, or name. A Proxy's
        // stored prototype is not the result of its [[GetPrototypeOf]].
        let prototype = if let Some((inner, handler)) = self.proxy_parts(id) {
            match self.proxy_get_prototype(inner, handler)? {
                Value::Object(prototype) => Some(prototype),
                Value::Null => None,
                _ => unreachable!("proxy_get_prototype validates its result"),
            }
        } else {
            self.objects[id.0].prototype
        };
        let mut arguments = arguments.into_iter();
        let receiver = arguments.next().unwrap_or(Value::Undefined);
        self.charge_arguments(arguments.len())?;
        let length = if self
            .own_property_enumerability(id, &"length".into())?
            .is_some()
            && let Value::Number(length) = self.read_property(&target, &"length".into())?
        {
            let remaining = length.trunc() - arguments.len() as f64;
            if remaining > 0.0 { remaining } else { 0.0 }
        } else {
            0.0
        };
        let mut name = "bound ".encode_utf16().collect::<Vec<_>>();
        if let Value::String(target_name) = self.read_property(&target, &"name".into())? {
            if target_name.units().len() + name.len() > self.limits.value_units() {
                return Err(Error::new(
                    ErrorKind::Limit,
                    "function name exceeds the code unit limit",
                )
                .into());
            }
            name.extend_from_slice(target_name.units());
        }
        let function = self.object(ObjectKind::BoundFunction(Box::new(Bound {
            target,
            receiver,
            arguments: arguments.collect(),
        })))?;
        self.objects[function.0].prototype = prototype;
        self.function_metadata(function, JsString::from_units(name), length);
        Ok(Value::Object(function))
    }

    pub(super) fn unbind(
        &mut self,
        mut target: Value,
        mut receiver: Option<Value>,
        arguments: Vec<Value>,
        mut new_target: Option<&mut ObjectId>,
    ) -> RuntimeResult<(Value, Option<Value>, Vec<Value>)> {
        if !matches!(target, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::BoundFunction(_)))
        {
            return Ok((target, receiver, arguments));
        }
        let first = target.clone();
        let mut count = arguments.len();
        let mut layers = 0;
        while let Value::Object(id) = target
            && let ObjectKind::BoundFunction(bound) = &self.objects[id.0].kind
        {
            count = count.saturating_add(bound.arguments.len());
            // Preserve the previous per-layer budget, even though the actual
            // copies below are now linear in the final argument count.
            self.charge_arguments(count)?;
            let ObjectKind::BoundFunction(bound) = &self.objects[id.0].kind else {
                unreachable!()
            };
            if let Some(new_target) = new_target.as_deref_mut()
                && *new_target == id
                && let Value::Object(next) = &bound.target
            {
                *new_target = *next;
            }
            target = bound.target.clone();
            if receiver.is_some() {
                receiver = Some(bound.receiver.clone());
            }
            layers += 1;
        }

        let prefix = count - arguments.len();
        if prefix == 0 {
            return Ok((target, receiver, arguments));
        }
        let mut combined = Vec::with_capacity(count);
        if layers == 1 {
            let Value::Object(id) = first else {
                unreachable!()
            };
            let ObjectKind::BoundFunction(bound) = &self.objects[id.0].kind else {
                unreachable!()
            };
            combined.extend(bound.arguments.iter().cloned());
        } else {
            // Walking outer to inner and filling backwards gives the final
            // inner -> outer -> call ordering without a temporary chain Vec.
            combined.resize(prefix, Value::Undefined);
            let mut end = prefix;
            let mut current = first;
            while let Value::Object(id) = current
                && let ObjectKind::BoundFunction(bound) = &self.objects[id.0].kind
            {
                let start = end - bound.arguments.len();
                combined[start..end].clone_from_slice(&bound.arguments);
                end = start;
                current = bound.target.clone();
            }
            debug_assert_eq!(end, 0);
        }
        combined.extend(arguments);
        Ok((target, receiver, combined))
    }

    fn charge_arguments(&mut self, count: usize) -> RuntimeResult<()> {
        if count > self.limits.value_units() {
            return Err(Error::new(ErrorKind::Limit, "argument list exceeds the limit").into());
        }
        self.charge(1 + count)
    }

    pub(super) fn dynamic_function(&mut self, mut arguments: Vec<Value>) -> RuntimeResult<Value> {
        self.check_string_compilation()?;
        let body = arguments.pop();
        let mut parameters = String::new();
        for (index, value) in arguments.into_iter().enumerate() {
            if index != 0 {
                parameters.push(',');
            }
            let value = self.as_string(value)?.to_string_lossy();
            if parameters.len().saturating_add(value.len()) > self.limits.source_bytes {
                return Err(
                    Error::new(ErrorKind::Limit, "function source exceeds the byte limit").into(),
                );
            }
            parameters.push_str(&value);
        }
        let body = match body {
            Some(body) => self.as_string(body)?.to_string_lossy(),
            None => String::new(),
        };
        let length = body.len().saturating_add(parameters.len());
        if length > self.limits.source_bytes {
            return Err(
                Error::new(ErrorKind::Limit, "function source exceeds the byte limit").into(),
            );
        }
        self.charge(1 + length / 16)?;
        let function = parser::parse_dynamic_function(&parameters, &body)?;
        self.function_object(Closure {
            function,
            scope: self.intrinsics.scope,
        })
    }
}
