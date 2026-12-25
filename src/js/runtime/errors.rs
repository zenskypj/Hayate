//! ECMAScript Error constructors, causes, and stack accessors.
use super::{
    Error, ErrorKind, JsString, ObjectId, ObjectKind, Realm, RuntimeResult, Value, properties,
};

impl Realm {
    pub(super) fn error_to_string(&mut self, receiver: Value) -> RuntimeResult<Value> {
        if !matches!(receiver, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "error receiver must be an object").into());
        }
        let name = self.read_property(&receiver, &"name".into())?;
        let name = if name == Value::Undefined {
            "Error".into()
        } else {
            self.as_string(name)?
        };
        let message = self.read_property(&receiver, &"message".into())?;
        let message = if message == Value::Undefined {
            "".into()
        } else {
            self.as_string(message)?
        };
        if name.units().is_empty() {
            return Ok(Value::String(message));
        }
        if message.units().is_empty() {
            return Ok(Value::String(name));
        }
        let prefix = self.binary("+", Value::String(name), Value::String(": ".into()))?;
        self.binary("+", prefix, Value::String(message))
    }

    pub(super) fn error_field(&mut self, id: ObjectId, name: &str, value: Value) {
        self.symbol_property(
            id,
            name.into(),
            value,
            properties::Attributes::data(true, false, true),
        );
    }

    pub(super) fn construct_error(
        &mut self,
        name: &'static str,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let message_index = match name {
            "AggregateError" => 1,
            "SuppressedError" => 2,
            _ => 0,
        };
        let message = match arguments.get(message_index) {
            None | Some(Value::Undefined) => None,
            Some(value) => Some(self.as_string(value.clone())?),
        };
        let id = self.make_error(name, message)?;
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if name == "SuppressedError" {
            self.error_field(id, "error", argument(0));
            self.error_field(id, "suppressed", argument(1));
        } else {
            // InstallErrorCause must consult inherited properties and Proxy
            // traps before AggregateError starts consuming its iterator.
            if let Some(Value::Object(options)) = arguments.get(message_index + 1)
                && self.has_property(*options, &"cause".into())?
            {
                let cause = self.read_property(&Value::Object(*options), &"cause".into())?;
                self.error_field(id, "cause", cause);
            }
            if name == "AggregateError" {
                let mut items = self.iterate(argument(0))?;
                let list = self.object(ObjectKind::Array(0))?;
                let mut index = 0_usize;
                while let Some(value) = items.next(self)? {
                    self.create_data_property(list, index.to_string().as_str().into(), value)?;
                    index += 1;
                }
                self.error_field(id, "errors", Value::Object(list));
            }
        }
        Ok(Value::Object(id))
    }

    pub(super) fn error_object(
        &mut self,
        name: &'static str,
        message: &str,
    ) -> RuntimeResult<Value> {
        self.make_error(name, Some(message.into()))
            .map(Value::Object)
    }

    fn make_error(
        &mut self,
        name: &'static str,
        message: Option<JsString>,
    ) -> RuntimeResult<ObjectId> {
        let trace = self.capture_error_stack(name.encode_utf16(), message.as_ref());
        let id = self.object(ObjectKind::Error(trace))?;
        if let Some(&constructor) = self.intrinsics.error_constructors.get(name)
            && let Some(Value::Object(prototype)) =
                self.object_property(constructor, &"prototype".into())
        {
            self.objects[id.0].prototype = Some(prototype);
        }
        if !self.intrinsics.error_constructors.contains_key(name) {
            self.error_field(id, "name", Value::String(name.into()));
        }
        if let Some(message) = &message {
            self.error_field(id, "message", Value::String(message.clone()));
        }
        Ok(id)
    }

    // Capture a bounded description at creation, without looking up any
    // user-controlled properties or retaining the activation objects.
    pub(super) fn capture_error_stack(
        &self,
        name: impl Iterator<Item = u16>,
        message: Option<&JsString>,
    ) -> JsString {
        let mut trace: Vec<_> = name.take(4096).collect();
        if let Some(message) = message
            && !message.units().is_empty()
        {
            trace.extend(": ".encode_utf16());
            trace.extend(message.units().iter().copied().take(4096));
        }
        for id in self.frames.iter().rev().take(32) {
            if let ObjectKind::Function(closure) = &self.objects[id.0].kind {
                trace.extend("\n    at ".encode_utf16());
                let function = &closure.function;
                trace.extend(
                    function
                        .name
                        .as_deref()
                        .unwrap_or("<anonymous>")
                        .encode_utf16()
                        .take(128),
                );
                trace.extend(format!(" @{}", function.offset).encode_utf16());
            }
        }
        trace.truncate(self.string_units);
        JsString::from_units(trace)
    }

    pub(super) fn error_stack(
        &mut self,
        receiver: Value,
        set: Option<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "stack receiver must be an object").into());
        };
        let Some(value) = set else {
            return Ok(match &self.objects[id.0].kind {
                ObjectKind::Error(trace) => Value::String(trace.clone()),
                ObjectKind::DomException(data) => Value::String(data.stack.clone()),
                _ => Value::Undefined,
            });
        };
        if !matches!(value, Value::String(_)) {
            return Err(Error::new(ErrorKind::Type, "stack must be a string").into());
        }
        let constructor = self.intrinsics.error_constructors["Error"];
        if self.object_property(constructor, &"prototype".into()) == Some(receiver) {
            return Err(
                Error::new(ErrorKind::Type, "cannot overwrite Error.prototype.stack").into(),
            );
        }
        let key = "stack".into();
        if self.own_property_enumerability(id, &key)?.is_some() {
            self.assign_property_checked(id, key, value, true)?;
        } else {
            self.create_data_property(id, key, value)?;
        }
        Ok(Value::Undefined)
    }
}
