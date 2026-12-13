use crate::browser::storage::{Area, Failure};

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, to_u32,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    Local,
    Session,
    Length,
    Key,
    Get,
    Set,
    Remove,
    Clear,
}

impl Realm {
    pub(super) fn install_storage(&mut self, areas: Option<(Area, Area)>) {
        let proto = self.builtin(ObjectKind::Ordinary);
        let constructor = self.storage_builtin("Storage", Method::Constructor, 0);
        self.link_constructor(constructor, proto);
        self.define_global("Storage", constructor);
        self.scopes[0].bindings.insert(
            "onstorage".to_owned(),
            super::Binding {
                value: Some(Value::Null),
                kind: super::BindingKind::Var,
                deletable: true,
                enumerable: true,
            },
        );
        self.storage_wrappers = areas.map(|(local, session)| {
            [local, session].map(|area| {
                let object = self.builtin(ObjectKind::Storage(area));
                self.objects[object.0].prototype = Some(proto);
                object
            })
        });
        for (name, method, length) in [
            ("key", Method::Key, 1),
            ("getItem", Method::Get, 1),
            ("setItem", Method::Set, 2),
            ("removeItem", Method::Remove, 1),
            ("clear", Method::Clear, 0),
        ] {
            let function = self.storage_builtin(name, method, length);
            self.objects[proto.0]
                .properties
                .insert(name.into(), Value::Object(function));
            self.objects[proto.0]
                .descriptors
                .insert(name.into(), Attributes::data(true, true, true));
        }
        for (owner, name, method) in [
            (proto, "length", Method::Length),
            (ObjectId::GLOBAL, "localStorage", Method::Local),
            (ObjectId::GLOBAL, "sessionStorage", Method::Session),
        ] {
            let getter = self.storage_builtin(&format!("get {name}"), method, 0);
            self.objects[owner.0]
                .properties
                .insert(name.into(), Value::Undefined);
            self.objects[owner.0]
                .descriptors
                .insert(name.into(), Attributes::getter(Value::Object(getter)));
        }
    }

    pub(super) fn poll_storage(&mut self) -> bool {
        let Some(wrappers) = self.storage_wrappers else {
            return false;
        };
        let mut dispatched = false;
        for wrapper in wrappers {
            let ObjectKind::Storage(area) = &self.objects[wrapper.0].kind else {
                unreachable!()
            };
            let area = area.clone();
            for change in area.take_changes() {
                dispatched |= self.dispatch_storage(wrapper, &change);
            }
        }
        dispatched
    }

    pub(super) fn update_storage_source(&mut self, source: std::sync::Arc<str>) {
        if let Some(wrappers) = self.storage_wrappers {
            for wrapper in wrappers {
                let ObjectKind::Storage(area) = &mut self.objects[wrapper.0].kind else {
                    unreachable!()
                };
                area.update_source(source.clone());
            }
        }
    }

    fn storage_builtin(&mut self, name: &str, method: Method, args: u8) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Storage(method)));
        let function = &mut self.objects[id.0];
        function
            .properties
            .insert("name".into(), Value::String(name.into()));
        function
            .properties
            .insert("length".into(), Value::Number(f64::from(args)));
        for property in ["name", "length"] {
            function
                .descriptors
                .insert(property.into(), Attributes::data(false, false, true));
        }
        id
    }

    pub(super) fn storage_native(
        &mut self,
        method: Method,
        receiver: Value,
        mut arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let type_error = |message| Error::new(ErrorKind::Type, message);
        match method {
            Method::Constructor => return Err(type_error("Illegal Storage constructor").into()),
            Method::Local | Method::Session => {
                return if let Some(wrappers) = self.storage_wrappers {
                    Ok(Value::Object(
                        wrappers[usize::from(matches!(method, Method::Session))],
                    ))
                } else {
                    let error = self
                        .error_object("SecurityError", "Storage is unavailable for this origin")?;
                    Err(Fault::Throw(error))
                };
            }
            _ => (),
        }
        let Value::Object(id) = receiver else {
            return Err(type_error("Invalid Storage receiver").into());
        };
        let ObjectKind::Storage(area) = &self.objects[id.0].kind else {
            return Err(type_error("Invalid Storage receiver").into());
        };
        let area = area.clone();
        let arity = match method {
            Method::Get | Method::Key | Method::Remove => 1,
            Method::Set => 2,
            _ => 0,
        };
        if arguments.len() < arity {
            return Err(type_error("Missing Storage argument").into());
        }
        let result = match method {
            Method::Length => area.len().map(|len| Value::Number(len as f64)),
            Method::Key => {
                let index = to_u32(self.as_number(arguments.remove(0))?);
                area.key(index).map(storage_string)
            }
            Method::Get | Method::Set | Method::Remove => {
                let name = self.as_string(arguments.remove(0))?;
                self.charge(1 + name.units().len() / 16)?;
                match method {
                    Method::Get => area.get(name.units()).map(storage_string),
                    Method::Set => {
                        let value = self.as_string(arguments.remove(0))?;
                        self.charge(1 + value.units().len() / 16)?;
                        area.set(name.units(), value.units())
                            .map(|()| Value::Undefined)
                    }
                    Method::Remove => area.remove(name.units()).map(|()| Value::Undefined),
                    _ => unreachable!(),
                }
            }
            Method::Clear => area.clear().map(|()| Value::Undefined),
            _ => unreachable!(),
        };
        result.map_err(|failure| self.storage_error(failure))
    }

    pub(super) fn storage_error(&mut self, failure: Failure) -> Fault {
        let (name, message) = match failure {
            Failure::Quota => ("QuotaExceededError", "Storage quota exceeded"),
            Failure::Unavailable => ("SecurityError", "Storage is unavailable"),
        };
        match self.error_object(name, message) {
            Ok(value) => Fault::Throw(value),
            Err(fault) => fault,
        }
    }

    pub(super) fn storage_name_visible(&self, id: ObjectId, key: &JsString) -> bool {
        self.objects[id.0].prototype.is_none_or(|prototype| {
            self.object_property(prototype, &key.clone().into())
                .is_none()
        })
    }

    pub(super) fn storage_own(&self, id: ObjectId, key: &JsString) -> Option<Value> {
        let ObjectKind::Storage(area) = &self.objects[id.0].kind else {
            return None;
        };
        if !self.storage_name_visible(id, key) {
            return None;
        }
        area.get(key.units())
            .ok()
            .flatten()
            .map(|units| Value::String(JsString::from_units(units)))
    }
}

fn storage_string(units: Option<Vec<u16>>) -> Value {
    units.map_or(Value::Null, |units| {
        Value::String(JsString::from_units(units))
    })
}
