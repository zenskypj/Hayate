use super::{
    Closure, Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    parser,
};

#[derive(Debug)]
pub(super) struct Bound {
    pub(super) target: Value,
    receiver: Value,
    arguments: Box<[Value]>,
    // For ordinary calls only, the innermost chain supplying every
    // observable parameter. It is always reachable via target.
    call_prefix: Option<ObjectId>,
    arity: usize,
    prefix_len: usize,
    layers: usize,
    base_cost: usize,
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
        // Each new argument contributes to the charge of its own layer
        // and every inner layer. Store totals, never flattened copies.
        let (prefix, depth, cost, arity, call_prefix) = match &self.objects[id.0].kind {
            ObjectKind::BoundFunction(inner) => (
                inner.prefix_len,
                inner.layers,
                inner.base_cost,
                inner.arity,
                inner
                    .call_prefix
                    .or_else(|| (inner.prefix_len >= inner.arity).then_some(id)),
            ),
            // Only use AST metadata. The public length is configurable and
            // neither proxies nor functions observing arguments can be cut.
            ObjectKind::Function(closure)
                if closure.function.kind == parser::FunctionKind::Ordinary
                    && !closure.function.needs_arguments
                    && closure.function.rest.is_none() =>
            {
                (0, 0, 0, closure.function.parameters.len(), None)
            }
            _ => (0, 0, 0, usize::MAX, None),
        };
        let layers = depth + 1;
        let function = self.object(ObjectKind::BoundFunction(Box::new(Bound {
            arity,
            call_prefix,
            prefix_len: prefix.saturating_add(arguments.len()),
            layers,
            base_cost: cost
                .saturating_add(1)
                .saturating_add(layers.saturating_mul(arguments.len())),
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
        let Value::Object(first) = target else {
            return Ok((target, receiver, arguments));
        };
        let ObjectKind::BoundFunction(bound) = &self.objects[first.0].kind else {
            return Ok((target, receiver, arguments));
        };
        let prefix = bound.prefix_len;
        let shortcut = bound
            .call_prefix
            .filter(|_| receiver.is_some() && new_target.is_none());
        let arity = bound.arity;
        let count = prefix.saturating_add(arguments.len());
        let period = if self.profile.is_some() { 128 } else { 4096 };
        let cost = bound
            .base_cost
            .saturating_add(bound.layers.saturating_mul(arguments.len()));
        if count <= self.limits.value_units()
            && cost < usize::MAX
            && cost <= self.steps
            && bound.layers < (period - self.charge_ticks % period) as usize
        {
            self.steps -= cost;
            self.charge_ticks += bound.layers as u32;
        } else {
            // Keep every poll and the first failing charge in the same place.
            let mut running = arguments.len();
            let mut current = first;
            while let ObjectKind::BoundFunction(layer) = &self.objects[current.0].kind {
                running = running.saturating_add(layer.arguments.len());
                let Value::Object(next) = layer.target else {
                    unreachable!()
                };
                current = next;
                self.charge_arguments(running)?;
            }
        }
        // Charge the full logical chain first. Construction must still
        // visit every layer to perform new.target substitution.
        let mut id = shortcut.unwrap_or(first);
        let mut combined = Vec::with_capacity(if shortcut.is_some() {
            arity + 8
        } else if prefix == 0 {
            0
        } else {
            count
        });
        loop {
            let ObjectKind::BoundFunction(layer) = &self.objects[id.0].kind else {
                unreachable!()
            };
            let Value::Object(next) = layer.target else {
                unreachable!()
            };
            if let Some(new_target) = new_target.as_deref_mut()
                && *new_target == id
            {
                *new_target = next;
            }
            let take = if shortcut.is_some() {
                arity
                    .saturating_sub(layer.prefix_len - layer.arguments.len())
                    .min(layer.arguments.len())
            } else {
                layer.arguments.len()
            };
            combined.extend(layer.arguments[..take].iter().rev().cloned());
            if layer.layers == 1 {
                target = Value::Object(next);
                if receiver.is_some() {
                    receiver = Some(layer.receiver.clone());
                }
                break;
            }
            id = next;
        }
        if prefix == 0 && shortcut.is_none() {
            return Ok((target, receiver, arguments));
        }
        combined.reverse();
        if shortcut.is_none() {
            combined.extend(arguments);
        }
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
