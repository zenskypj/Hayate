use std::{collections::HashMap, sync::Arc};

use url::Url;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    dom::ScriptPage, properties::Attributes,
};

pub(crate) const CAPACITY: usize = 128;
const STATE_BYTES: usize = 256 * 1024;

#[derive(Clone, Default)]
pub(crate) struct HistoryState(Option<Arc<Snapshot>>);

pub(crate) struct Seed {
    pub(crate) url: Url,
    pub(crate) state: HistoryState,
    pub(crate) index: usize,
    pub(crate) length: usize,
}

pub(crate) enum Change {
    Push { url: Url, state: HistoryState },
    Replace { url: Url, state: HistoryState },
    Traverse(i32),
}

pub(super) struct History {
    object: ObjectId,
    state: Value,
    index: usize,
    length: usize,
    pending: Vec<Change>,
    scroll_restoration: &'static str,
}

impl History {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.object);
        mark.value(&self.state);
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    State,
    Length,
    Push,
    Replace,
    Back,
    Forward,
    Go,
    ScrollRestoration,
    SetScrollRestoration,
}

struct Snapshot {
    root: StateValue,
    objects: Vec<StateObject>,
}

struct StateObject {
    length: Option<u32>,
    properties: Vec<(Vec<u16>, StateValue)>,
}

enum StateValue {
    Null,
    Undefined,
    Boolean(bool),
    Number(f64),
    String(Vec<u16>),
    Object(usize),
}

impl StateValue {
    fn restore(&self, objects: &[ObjectId]) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Undefined => Value::Undefined,
            Self::Boolean(value) => Value::Boolean(*value),
            Self::Number(value) => Value::Number(*value),
            Self::String(units) => Value::String(JsString::from_units(units.clone())),
            Self::Object(index) => Value::Object(objects[*index]),
        }
    }
}

#[derive(Default)]
struct SnapshotBuilder {
    bytes: usize,
    ids: HashMap<ObjectId, usize>,
    objects: Vec<StateObject>,
}

impl SnapshotBuilder {
    fn charge(&mut self, realm: &mut Realm, bytes: usize) -> RuntimeResult<()> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > STATE_BYTES {
            return Err(realm.history_error("DataCloneError", "history state is too large")?);
        }
        realm.charge(1 + bytes / 16)
    }

    fn copy(&mut self, realm: &mut Realm, value: Value, depth: usize) -> RuntimeResult<StateValue> {
        self.charge(realm, 24)?;
        Ok(match value {
            Value::Null => StateValue::Null,
            Value::Undefined => StateValue::Undefined,
            Value::Boolean(value) => StateValue::Boolean(value),
            Value::Number(value) => StateValue::Number(value),
            Value::String(value) => {
                self.charge(realm, value.units().len() * 2)?;
                StateValue::String(value.units().to_vec())
            }
            Value::Object(object) => {
                if let Some(&index) = self.ids.get(&object) {
                    return Ok(StateValue::Object(index));
                }
                if depth == 48 {
                    return Err(realm
                        .history_error("DataCloneError", "history state is nested too deeply")?);
                }
                let length = match realm.objects[object.0].kind {
                    ObjectKind::Array(length) => Some(length),
                    ObjectKind::Ordinary => None,
                    _ => {
                        return Err(realm.history_error(
                            "DataCloneError",
                            "unsupported object in history state",
                        )?);
                    }
                };
                let index = self.objects.len();
                self.ids.insert(object, index);
                self.objects.push(StateObject {
                    length,
                    properties: Vec::new(),
                });
                let mut properties = Vec::new();
                for key in realm.enumerable_own_keys(object) {
                    self.charge(realm, 24 + key.units().len() * 2)?;
                    let value = realm.read_property(&Value::Object(object), &key.clone().into())?;
                    properties.push((key.units().to_vec(), self.copy(realm, value, depth + 1)?));
                }
                self.objects[index].properties = properties;
                StateValue::Object(index)
            }
            _ => {
                return Err(realm.history_error(
                    "DataCloneError",
                    "value cannot be cloned into history state",
                )?);
            }
        })
    }
}

impl HistoryState {
    fn capture(realm: &mut Realm, value: Value) -> RuntimeResult<Self> {
        if value == Value::Null {
            return Ok(Self::default());
        }
        let mut builder = SnapshotBuilder::default();
        let root = builder.copy(realm, value, 0)?;
        Ok(Self(Some(Arc::new(Snapshot {
            root,
            objects: builder.objects,
        }))))
    }

    fn restore(&self, realm: &mut Realm) -> RuntimeResult<Value> {
        let Some(snapshot) = &self.0 else {
            return Ok(Value::Null);
        };
        let objects = snapshot
            .objects
            .iter()
            .map(|object| {
                realm.object(
                    object
                        .length
                        .map_or(ObjectKind::Ordinary, ObjectKind::Array),
                )
            })
            .collect::<RuntimeResult<Vec<_>>>()?;
        for (id, object) in objects.iter().zip(&snapshot.objects) {
            for (key, value) in &object.properties {
                realm.create_data_property(
                    *id,
                    JsString::from_units(key.clone()).into(),
                    value.restore(&objects),
                )?;
            }
        }
        Ok(snapshot.root.restore(&objects))
    }
}

impl Realm {
    pub(super) fn install_history(&mut self) -> History {
        let object = self.builtin(ObjectKind::Ordinary);
        for (name, method, length) in [
            ("state", Method::State, 0),
            ("length", Method::Length, 0),
            ("pushState", Method::Push, 2),
            ("replaceState", Method::Replace, 2),
            ("back", Method::Back, 0),
            ("forward", Method::Forward, 0),
            ("go", Method::Go, 0),
            ("scrollRestoration", Method::ScrollRestoration, 0),
            ("set scrollRestoration", Method::SetScrollRestoration, 1),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::History(method)));
            self.objects[function.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
            self.objects[function.0]
                .properties
                .insert("length".into(), Value::Number(f64::from(length)));
            if matches!(
                method,
                Method::State | Method::Length | Method::ScrollRestoration
            ) {
                self.objects[object.0]
                    .descriptors
                    .insert(name.into(), Attributes::getter(Value::Object(function)));
            } else {
                self.install_builtin_method(object, name, function);
            }
        }
        self.define_global("history", object);
        History {
            object,
            state: Value::Null,
            index: 0,
            length: 1,
            pending: Vec::new(),
            scroll_restoration: "auto",
        }
    }

    pub(super) fn seed_history(&mut self, seed: &Seed) {
        let state = match seed.state.restore(self) {
            Ok(value) => value,
            Err(fault) => {
                let error = self.public_error(fault);
                self.dom.as_mut().unwrap().errors.push(error);
                Value::Null
            }
        };
        let history = &mut self.dom.as_mut().unwrap().history;
        history.state = state;
        history.index = seed.index;
        history.length = seed.length;
    }

    /// A fragment navigation adds a session history entry with no state.
    pub(super) fn record_fragment_entry(&mut self, url: Url) {
        let dom = self.dom.as_mut().unwrap();
        if dom.history.pending.len() >= CAPACITY {
            return;
        }
        dom.history.index = (dom.history.index + 1).min(CAPACITY - 1);
        dom.history.length = dom.history.index + 1;
        dom.history.state = Value::Null;
        dom.history.pending.push(Change::Push {
            url,
            state: HistoryState::default(),
        });
    }

    fn history_error(&mut self, name: &str, message: &str) -> RuntimeResult<Fault> {
        Ok(Fault::Throw(
            self.dom_exception(name.into(), message.into())?,
        ))
    }

    pub(super) fn history_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::SetScrollRestoration) {
            let value = self
                .as_string(args.into_iter().next().unwrap_or(Value::Undefined))?
                .to_string_lossy();
            self.dom.as_mut().unwrap().history.scroll_restoration =
                if value.eq_ignore_ascii_case("manual") { "manual" } else { "auto" };
            return Ok(Value::Undefined);
        }
        let dom = self.dom.as_ref().unwrap();
        if receiver != Value::Object(dom.history.object) {
            return Err(Error::new(ErrorKind::Type, "History receiver required").into());
        }
        match method {
            Method::State => return Ok(dom.history.state.clone()),
            Method::Length => return Ok(Value::Number(dom.history.length as f64)),
            Method::ScrollRestoration => {
                return Ok(Value::String(dom.history.scroll_restoration.into()))
            }
            _ => {}
        }
        if dom.history.pending.len() >= CAPACITY {
            return Err(self.history_error("SecurityError", "too many pending history changes")?);
        }
        if matches!(method, Method::Back | Method::Forward | Method::Go) {
            let delta = match method {
                Method::Back => -1,
                Method::Forward => 1,
                _ => super::to_u32(
                    self.as_number(args.into_iter().next().unwrap_or(Value::Undefined))?,
                ) as i32,
            };
            self.dom
                .as_mut()
                .unwrap()
                .history
                .pending
                .push(Change::Traverse(delta));
            return Ok(Value::Undefined);
        }
        if args.len() < 2 {
            return Err(
                Error::new(ErrorKind::Type, "history update requires state and title").into(),
            );
        }
        let mut args = args.into_iter();
        let value = args.next().unwrap();
        self.as_string(args.next().unwrap())?;
        let target = match args.next() {
            Some(Value::Null | Value::Undefined) | None => None,
            Some(value) => Some(self.as_string(value)?.to_string_lossy()),
        };
        let state = HistoryState::capture(self, value)?;
        let current = &self.dom.as_ref().unwrap().location;
        let url = match target.as_deref() {
            Some(target) if !target.is_empty() => {
                let base =
                    crate::browser::document_base(&self.dom.as_ref().unwrap().document, current);
                match base.join(target) {
                    Ok(url) if can_rewrite(current, &url) => url,
                    _ => {
                        return Err(self.history_error(
                            "SecurityError",
                            "history cannot rewrite the document URL to that address",
                        )?);
                    }
                }
            }
            _ => current.clone(),
        };
        let value = state.restore(self)?;
        let dom = self.dom.as_mut().unwrap();
        if dom.history.pending.len() >= CAPACITY {
            return Err(self.history_error("SecurityError", "too many pending history changes")?);
        }
        self.set_document_location(&url);
        let dom = self.dom.as_mut().unwrap();
        dom.history.state = value;
        if matches!(method, Method::Push) {
            dom.history.index = (dom.history.index + 1).min(CAPACITY - 1);
            dom.history.length = dom.history.index + 1;
            dom.history.pending.push(Change::Push { url, state });
        } else {
            dom.history.pending.push(Change::Replace { url, state });
        }
        Ok(Value::Undefined)
    }
}

impl ScriptPage {
    pub(crate) fn has_history_changes(&self) -> bool {
        !self.realm.dom.as_ref().unwrap().history.pending.is_empty()
    }

    pub(crate) fn set_history_position(&mut self, index: usize, length: usize) {
        let history = &mut self.realm.dom.as_mut().unwrap().history;
        history.index = index;
        history.length = length;
    }

    pub(crate) fn take_history_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.realm.dom.as_mut().unwrap().history.pending)
    }

    pub(crate) fn restore_history(&mut self, seed: &Seed, popstate: bool, hashchange: bool) {
        let old_url = self.realm.dom.as_ref().unwrap().location.clone();
        self.set_location(&seed.url);
        self.realm.reset_budget();
        self.realm.seed_history(seed);
        if popstate {
            let state = self.realm.dom.as_ref().unwrap().history.state.clone();
            self.realm.dispatch_event_with(
                ObjectId(0),
                "popstate",
                false,
                None,
                &[("state", state)],
            );
        }
        if hashchange && old_url.fragment() != seed.url.fragment() {
            self.realm.dispatch_event_with(
                ObjectId(0),
                "hashchange",
                false,
                None,
                &[
                    ("oldURL", Value::String(old_url.as_str().into())),
                    ("newURL", Value::String(seed.url.as_str().into())),
                ],
            );
        }
    }
}

fn can_rewrite(current: &Url, target: &Url) -> bool {
    if matches!(current.scheme(), "http" | "https") {
        return current.origin() == target.origin()
            && current.username() == target.username()
            && current.password() == target.password();
    }
    let mut current = current.clone();
    let mut target = target.clone();
    current.set_fragment(None);
    target.set_fragment(None);
    current == target
}
