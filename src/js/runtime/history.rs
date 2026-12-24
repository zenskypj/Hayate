use std::sync::Arc;

use url::Url;

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    dom::ScriptPage, properties::Attributes,
};

pub(crate) const CAPACITY: usize = 128;
const STATE_BYTES: usize = 256 * 1024;

#[derive(Clone, Default)]
pub(crate) struct HistoryState(Option<Arc<super::structured_clone::Graph>>);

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
    Position,
    Length,
    Push,
    Replace,
    Back,
    Forward,
    Go,
    ScrollRestoration,
    SetScrollRestoration,
}

impl HistoryState {
    fn capture(realm: &mut Realm, value: Value) -> RuntimeResult<Self> {
        if value == Value::Null {
            return Ok(Self::default());
        }
        Ok(Self(Some(Arc::new(
            super::structured_clone::Graph::capture_for_storage(realm, value, STATE_BYTES)?,
        ))))
    }

    fn restore(&self, realm: &mut Realm) -> RuntimeResult<Value> {
        match &self.0 {
            Some(snapshot) => snapshot.restore(realm),
            None => Ok(Value::Null),
        }
    }
}

impl Realm {
    pub(super) fn install_history(&mut self) -> History {
        let object = self.builtin(ObjectKind::Ordinary);
        self.brand_platform_object(object, "History");
        let prototype = self.objects[object.0].prototype.unwrap();
        for (name, method, length) in [
            ("state", Method::State, 0),
            ("length", Method::Length, 0),
            ("pushState", Method::Push, 2),
            ("replaceState", Method::Replace, 2),
            ("back", Method::Back, 0),
            ("forward", Method::Forward, 0),
            ("go", Method::Go, 0),
            ("scrollRestoration", Method::ScrollRestoration, 0),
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
                let get = Value::Object(function);
                let descriptor = if matches!(method, Method::ScrollRestoration) {
                    let set = self.function_builtin(
                        "set scrollRestoration",
                        1,
                        Native::History(Method::SetScrollRestoration),
                    );
                    Attributes::accessor(get, Value::Object(set))
                } else {
                    Attributes::getter(get)
                };
                self.objects[prototype.0]
                    .descriptors
                    .insert(name.into(), descriptor);
            } else {
                self.install_builtin_method(prototype, name, function);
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
        if matches!(method, Method::Position) {
            return Ok(Value::Number(
                self.dom.as_ref().unwrap().history.index as f64,
            ));
        }
        if receiver != Value::Object(self.dom.as_ref().unwrap().history.object) {
            return Err(Error::new(ErrorKind::Type, "History receiver required").into());
        }
        if matches!(method, Method::SetScrollRestoration) {
            let value = self.as_string(args.into_iter().next().unwrap_or(Value::Undefined))?;
            let mode = match value.to_string_lossy().as_str() {
                "manual" => "manual",
                "auto" => "auto",
                _ => return Ok(Value::Undefined),
            };
            self.dom.as_mut().unwrap().history.scroll_restoration = mode;
            return Ok(Value::Undefined);
        }
        let dom = self.dom.as_ref().unwrap();
        match method {
            Method::State => return Ok(dom.history.state.clone()),
            Method::Length => return Ok(Value::Number(dom.history.length as f64)),
            Method::ScrollRestoration => {
                return Ok(Value::String(dom.history.scroll_restoration.into()));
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
                ObjectId::GLOBAL,
                "popstate",
                false,
                None,
                &[("state", state)],
            );
        }
        if hashchange && old_url.fragment() != seed.url.fragment() {
            self.realm.dispatch_event_with(
                ObjectId::GLOBAL,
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
