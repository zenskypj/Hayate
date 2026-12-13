use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
};

use super::{
    JsString, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::js::{Error, ErrorKind, Symbol};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Create,
    For,
    KeyFor,
    Description,
    ToString,
    ValueOf,
}

#[derive(Clone, Copy)]
pub(super) enum WellKnown {
    AsyncIterator,
    HasInstance,
    IsConcatSpreadable,
    Iterator,
    Match,
    MatchAll,
    Replace,
    Search,
    Species,
    Split,
    ToPrimitive,
    ToStringTag,
    Unscopables,
    Dispose,
    AsyncDispose,
}

impl WellKnown {
    const ALL: [(Self, &'static str); 15] = [
        (Self::AsyncIterator, "asyncIterator"),
        (Self::HasInstance, "hasInstance"),
        (Self::IsConcatSpreadable, "isConcatSpreadable"),
        (Self::Iterator, "iterator"),
        (Self::Match, "match"),
        (Self::MatchAll, "matchAll"),
        (Self::Replace, "replace"),
        (Self::Search, "search"),
        (Self::Species, "species"),
        (Self::Split, "split"),
        (Self::ToPrimitive, "toPrimitive"),
        (Self::ToStringTag, "toStringTag"),
        (Self::Unscopables, "unscopables"),
        (Self::Dispose, "dispose"),
        (Self::AsyncDispose, "asyncDispose"),
    ];
}

pub(super) struct Registry {
    well_known: Vec<Symbol>,
    registered: Rc<RefCell<Registered>>,
}

#[derive(Default)]
struct Registered {
    by_key: HashMap<JsString, Symbol>,
    keys: HashMap<Symbol, JsString>,
}

impl Registry {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for symbol in &self.well_known {
            mark.symbol(symbol.id);
        }
        for symbol in self.registered.borrow().by_key.values() {
            mark.symbol(symbol.id);
        }
    }
}

impl Default for Registry {
    fn default() -> Self {
        // Page and extension realms on the same JavaScript thread share an
        // agent. Release its registry when that thread has no live realms.
        thread_local! {
            static AGENT: RefCell<Weak<RefCell<Registered>>> = const { RefCell::new(Weak::new()) };
        }
        let registered = AGENT.with_borrow_mut(|slot| {
            if let Some(registered) = slot.upgrade() {
                return registered;
            }
            let registered = Rc::new(RefCell::new(Registered::default()));
            *slot = Rc::downgrade(&registered);
            registered
        });
        Self {
            well_known: Vec::new(),
            registered,
        }
    }
}

fn fresh_symbol(description: Option<JsString>) -> Symbol {
    static NEXT: AtomicU64 = AtomicU64::new(WellKnown::ALL.len() as u64);
    Symbol {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        description,
    }
}

impl Symbol {
    pub(super) fn descriptive_string(&self) -> JsString {
        let mut units = "Symbol(".encode_utf16().collect::<Vec<_>>();
        if let Some(description) = &self.description {
            units.extend_from_slice(description.units());
        }
        units.push(u16::from(b')'));
        JsString::from_units(units)
    }
}

impl Realm {
    pub(super) fn can_hold_weak_key(&self, value: &Value) -> bool {
        match value {
            Value::Object(_) => true,
            Value::Symbol(symbol) => !self.symbols.registered.borrow().keys.contains_key(symbol),
            _ => false,
        }
    }

    pub(super) fn install_symbols(&mut self) {
        let constructor = self.symbol_method("Symbol", 0, Method::Create);
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(constructor, prototype);
        self.objects[constructor.0]
            .descriptors
            .insert("prototype".into(), Attributes::data(false, false, false));
        self.intrinsics.primitive_prototypes[3] = Some(prototype);
        self.define_global("Symbol", constructor);

        for (well_known, name) in WellKnown::ALL {
            let id = well_known as u64;
            let symbol = Symbol {
                id,
                description: Some(format!("Symbol.{name}").as_str().into()),
            };
            if self.symbols.well_known.len() == id as usize {
                self.symbols.well_known.push(symbol.clone());
            }
            self.symbol_property(
                constructor,
                name.into(),
                Value::Symbol(symbol),
                Attributes::data(false, false, false),
            );
        }
        for (owner, name, length, method) in [
            (constructor, "for", 1, Method::For),
            (constructor, "keyFor", 1, Method::KeyFor),
            (prototype, "toString", 0, Method::ToString),
            (prototype, "valueOf", 0, Method::ValueOf),
        ] {
            let function = self.symbol_method(name, length, method);
            self.install_builtin_method(owner, name, function);
        }
        let description = self.symbol_method("get description", 0, Method::Description);
        let mut getter = Attributes::getter(Value::Object(description));
        getter.enumerable = false;
        self.symbol_property(prototype, "description".into(), Value::Undefined, getter);
        let to_primitive = self.symbol_method("[Symbol.toPrimitive]", 1, Method::ValueOf);
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToPrimitive),
            Value::Object(to_primitive),
            Attributes::data(false, false, true),
        );
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Symbol".into()),
            Attributes::data(false, false, true),
        );
    }

    fn symbol_method(&mut self, name: &str, length: u32, method: Method) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Symbol(method)));
        for (key, value) in [
            ("name", Value::String(name.into())),
            ("length", Value::Number(f64::from(length))),
        ] {
            self.symbol_property(id, key.into(), value, Attributes::data(false, false, true));
        }
        id
    }

    pub(super) fn symbol_property(
        &mut self,
        id: ObjectId,
        key: PropertyKey,
        value: Value,
        attrs: Attributes,
    ) {
        let object = &mut self.objects[id.0];
        object.properties.insert(key.clone(), value);
        object.descriptors.insert(key, attrs);
    }

    pub(super) fn symbol_key(&self, symbol: WellKnown) -> PropertyKey {
        PropertyKey::Symbol(self.symbols.well_known[symbol as usize].clone())
    }

    pub(super) fn symbol_native(
        &mut self,
        method: Method,
        receiver: Value,
        input: Value,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Create => {
                let description = if input == Value::Undefined {
                    None
                } else {
                    Some(self.as_string(input)?)
                };
                self.allocate()?;
                Ok(Value::Symbol(fresh_symbol(description)))
            }
            Method::For => {
                let key = self.as_string(input)?;
                if let Some(symbol) = self.symbols.registered.borrow().by_key.get(&key).cloned() {
                    return Ok(Value::Symbol(symbol));
                }
                self.allocate()?;
                let mut registered = self.symbols.registered.borrow_mut();
                let symbol = fresh_symbol(Some(key.clone()));
                registered.by_key.insert(key.clone(), symbol.clone());
                registered.keys.insert(symbol.clone(), key);
                Ok(Value::Symbol(symbol))
            }
            Method::KeyFor => {
                let Value::Symbol(value) = input else {
                    return Err(
                        Error::new(ErrorKind::Type, "Symbol.keyFor requires a symbol").into(),
                    );
                };
                Ok(self
                    .symbols
                    .registered
                    .borrow()
                    .keys
                    .get(&value)
                    .cloned()
                    .map_or(Value::Undefined, Value::String))
            }
            Method::Description | Method::ToString | Method::ValueOf => {
                let value = match receiver {
                    Value::Object(id) => match &self.objects[id.0].kind {
                        ObjectKind::Boxed(value) => value.clone(),
                        _ => Value::Undefined,
                    },
                    other => other,
                };
                let Value::Symbol(symbol) = value else {
                    return Err(Error::new(ErrorKind::Type, "invalid Symbol receiver").into());
                };
                match method {
                    Method::Description => {
                        Ok(symbol.description.map_or(Value::Undefined, Value::String))
                    }
                    Method::ToString => Ok(Value::String(symbol.descriptive_string())),
                    _ => Ok(Value::Symbol(symbol)),
                }
            }
        }
    }
}
