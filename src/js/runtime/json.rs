mod parse;
mod stringify;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, Reference,
    RuntimeResult, Value,
    properties::{Attributes, same_value},
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Parse,
    Stringify,
    RawJson,
    IsRawJson,
}

impl Realm {
    pub(super) fn install_json(&mut self) {
        let json = self.builtin(ObjectKind::Ordinary);
        self.symbol_property(
            json,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("JSON".into()),
            Attributes::data(false, false, true),
        );
        for (name, method, length) in [
            ("parse", Method::Parse, 2),
            ("stringify", Method::Stringify, 3),
            ("rawJSON", Method::RawJson, 1),
            ("isRawJSON", Method::IsRawJson, 1),
        ] {
            let native = self.builtin(ObjectKind::Native(Native::Json(method)));
            let function = &mut self.objects[native.0];
            function
                .properties
                .insert("name".into(), Value::String(name.into()));
            function
                .properties
                .insert("length".into(), Value::Number(f64::from(length)));
            for name in ["name", "length"] {
                function
                    .descriptors
                    .insert(name.into(), Attributes::data(false, false, true));
            }
            let json = &mut self.objects[json.0];
            json.properties.insert(name.into(), Value::Object(native));
            json.descriptors
                .insert(name.into(), Attributes::data(true, false, true));
        }
        self.define_global("JSON", json);
    }

    pub(super) fn json_native(
        &mut self,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        let value = args.next().unwrap_or(Value::Undefined);
        let callback = args.next().unwrap_or(Value::Undefined);
        match method {
            Method::Parse => {
                let source = self.as_string(value)?;
                if !self.callable(&callback) {
                    return self.parse_json(&source);
                }
                let mut parser = parse::Parser::new(&source, true);
                let snapshot = parser.parse(self)?;
                let wrapper = self.json_wrapper(snapshot.value.clone())?;
                let records = parser.records.take().unwrap();
                let reviver = Reviver {
                    callback,
                    source,
                    records,
                };
                reviver.visit(self, wrapper, "".into(), Some(&snapshot), 0)
            }
            Method::IsRawJson => Ok(Value::Boolean(matches!(value, Value::Object(id)
                if matches!(self.objects[id.0].kind, ObjectKind::RawJson(_))))),
            Method::RawJson => {
                let source = self.as_string(value)?;
                let edge_space = |unit: &u16| matches!(unit, 0x20 | 0x09 | 0x0a | 0x0d);
                if source.units().first().is_some_and(edge_space)
                    || source.units().last().is_some_and(edge_space)
                    || matches!(self.parse_json(&source)?, Value::Object(_))
                {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        "Expected raw JSON primitive without surrounding whitespace",
                    )
                    .into());
                }
                let id = self.object(ObjectKind::RawJson(source.clone()))?;
                self.set_property(id, "rawJSON".into(), Value::String(source))?;
                let object = &mut self.objects[id.0];
                object.prototype = None;
                object
                    .descriptors
                    .insert("rawJSON".into(), Attributes::data(false, true, false));
                Ok(Value::Object(id))
            }
            Method::Stringify => stringify::stringify(
                self,
                value,
                callback,
                args.next().unwrap_or(Value::Undefined),
            ),
        }
    }

    pub(super) fn parse_json(&mut self, source: &JsString) -> RuntimeResult<Value> {
        let budget = self.fetch_bodies.for_string(source);
        let value = parse::Parser::new(source, false).parse(self)?.value;
        if let Some(budget) = budget {
            self.retain_fetch_value(&value, budget);
        }
        Ok(value)
    }

    fn json_wrapper(&mut self, value: Value) -> RuntimeResult<ObjectId> {
        let wrapper = self.object(ObjectKind::Ordinary)?;
        self.set_property(wrapper, "".into(), value)?;
        Ok(wrapper)
    }
}

struct Reviver {
    callback: Value,
    source: JsString,
    records: parse::Records,
}

impl Reviver {
    fn visit(
        &self,
        realm: &mut Realm,
        holder: ObjectId,
        key: JsString,
        snapshot: Option<&parse::Snapshot>,
        depth: usize,
    ) -> RuntimeResult<Value> {
        realm.charge(1)?;
        if depth >= 96 {
            return Err(Error::new(ErrorKind::Range, "JSON reviver nesting limit exceeded").into());
        }
        let receiver = Value::Object(holder);
        let value = realm.read_property(&receiver, &key.clone().into())?;
        let snapshot = snapshot.filter(|snapshot| same_value(&snapshot.value, &value));
        let context = realm.object(ObjectKind::Ordinary)?;
        if let Value::Object(object) = value {
            let keys: Box<dyn Iterator<Item = JsString>> = match realm.objects[object.0].kind {
                ObjectKind::Array(length) => {
                    Box::new((0..length).map(|index| index.to_string().as_str().into()))
                }
                _ => Box::new(realm.enumerable_own_keys(object).into_iter()),
            };
            for property in keys {
                let record = snapshot.and_then(|_| self.records.get(&(object.0, property.clone())));
                let replacement = self.visit(realm, object, property.clone(), record, depth + 1)?;
                let property = super::PropertyKey::from(property);
                if replacement == Value::Undefined {
                    realm.delete(Reference::Property(value.clone(), property));
                } else if realm.is_extensible(object)
                    && !realm.array_index_blocked(object, &property)
                    && realm
                        .own_attributes(object, &property)
                        .is_none_or(|attr| attr.configurable)
                {
                    realm.set_property(object, property.clone(), replacement)?;
                    realm.objects[object.0].descriptors.remove(&property);
                }
            }
        } else if let Some(snapshot) = snapshot {
            let units = self.source.units()[snapshot.span.clone()].to_vec();
            realm.set_property(
                context,
                "source".into(),
                Value::String(JsString::from_units(units)),
            )?;
        }
        realm.call(
            self.callback.clone(),
            receiver,
            vec![Value::String(key), value, Value::Object(context)],
        )
    }
}
