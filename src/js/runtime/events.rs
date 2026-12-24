use crate::hash::HashMap;
use std::time::Instant;

use crate::hash::IndexMap;
use crate::html::Document;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, PropertyKey, Realm,
    RuntimeResult, Value, abort::Subscription, properties::Attributes,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Interface {
    Event,
    CustomEvent,
    UiEvent,
    MouseEvent,
    PointerEvent,
    WheelEvent,
    DragEvent,
    ToggleEvent,
    ClipboardEvent,
    PromiseRejectionEvent,
    KeyboardEvent,
    InputEvent,
    FocusEvent,
    CompositionEvent,
    HashChangeEvent,
    PopStateEvent,
    SubmitEvent,
    ProgressEvent,
    ErrorEvent,
    MessageEvent,
    MediaQueryListEvent,
    CloseEvent,
    StorageEvent,
    AnimationEvent,
    TransitionEvent,
    PageTransitionEvent,
    TouchEvent,
    EventTarget,
}

impl Interface {
    /// Interfaces that derive from `UIEvent` and carry `view` / `detail`.
    fn is_ui(self) -> bool {
        matches!(
            self,
            Self::UiEvent
                | Self::MouseEvent
                | Self::PointerEvent
                | Self::WheelEvent
                | Self::DragEvent
                | Self::KeyboardEvent
                | Self::InputEvent
                | Self::FocusEvent
                | Self::CompositionEvent
        )
    }

    /// Interfaces that derive from `MouseEvent` and carry pointer coordinates.
    fn is_mouse(self) -> bool {
        matches!(
            self,
            Self::MouseEvent | Self::PointerEvent | Self::WheelEvent | Self::DragEvent
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor(Interface),
    Add,
    Remove,
    Dispatch,
    Prevent,
    Stop,
    StopImmediate,
    Path,
    Init,
    InitCustom,
    InitUi,
    InitMouse,
    MouseField(MouseField),
    MouseCoordinate(usize, bool),
    ModifierState,
    Get(Field),
    Set(Field),
    WindowEvent,
    ReportError,
    Extra(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Field {
    Type,
    Target,
    Current,
    Phase,
    Bubbles,
    Cancelable,
    Composed,
    Prevented,
    Trusted,
    Timestamp,
    CancelBubble,
    ReturnValue,
    Detail,
    View,
    Media,
    Matches,
    ErrorField(usize),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum MouseField {
    ScreenX,
    ScreenY,
    ClientX,
    ClientY,
    Ctrl,
    Alt,
    Shift,
    Meta,
    Button,
    Buttons,
    Related,
}

impl MouseField {
    const ALL: [(Self, &'static str); 11] = [
        (Self::ScreenX, "screenX"),
        (Self::ScreenY, "screenY"),
        (Self::ClientX, "clientX"),
        (Self::ClientY, "clientY"),
        (Self::Ctrl, "ctrlKey"),
        (Self::Alt, "altKey"),
        (Self::Shift, "shiftKey"),
        (Self::Meta, "metaKey"),
        (Self::Button, "button"),
        (Self::Buttons, "buttons"),
        (Self::Related, "relatedTarget"),
    ];

    fn read(self, realm: &mut Realm, value: Value) -> RuntimeResult<Value> {
        Ok(match self {
            Self::Ctrl | Self::Shift | Self::Alt | Self::Meta => Value::Boolean(value.truthy()),
            Self::Related if value.nullish() => Value::Null,
            Self::Related => {
                realm.event_target(&value)?;
                value
            }
            _ => {
                let number = if value == Value::Undefined {
                    0.0
                } else {
                    realm.as_number(value)?
                };
                Value::Number(match self {
                    Self::Button => f64::from(super::to_u32(number) as i16),
                    Self::Buttons => f64::from(super::to_u32(number) as u16),
                    _ if number.is_finite() => number,
                    _ => {
                        return Err(
                            Error::new(ErrorKind::Type, "mouse coordinate must be finite").into(),
                        );
                    }
                })
            }
        })
    }
}

#[derive(Debug)]
pub(super) struct Event {
    name: JsString,
    interface: Interface,
    target: Option<ObjectId>,
    current: Option<ObjectId>,
    phase: u8,
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    /// Event target as seen from each entry of `path` (shadow retargeting).
    retarget: Vec<ObjectId>,
    trusted: bool,
    listener_failed: bool,
    initialized: bool,
    timestamp: f64,
    prevented: bool,
    stopped: bool,
    immediate: bool,
    passive: bool,
    path: Vec<ObjectId>,
    detail: Value,
    view: Value,
    mouse: Option<Box<[Value; 11]>>,
    error: Option<Box<[Value; 5]>>,
    media: JsString,
    matches: bool,
}

impl Event {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for id in self.target.into_iter().chain(self.current) {
            mark.object(id);
        }
        for &id in self.retarget.iter().chain(self.path.iter()) {
            mark.object(id);
        }
        mark.value(&self.detail);
        mark.value(&self.view);
        if let Some(values) = self.mouse.as_deref() {
            for value in values {
                mark.value(value);
            }
        }
        if let Some(values) = self.error.as_deref() {
            for value in values {
                mark.value(value);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Listener {
    id: usize,
    signal: Option<ObjectId>,
    once: bool,
    passive: bool,
}

type TargetListeners = IndexMap<(ObjectId, bool), Listener>;

pub(super) struct Events {
    pub(super) target_prototype: ObjectId,
    event_prototype: ObjectId,
    custom_prototype: ObjectId,
    ui_prototype: ObjectId,
    mouse_prototype: ObjectId,
    error_prototype: ObjectId,
    message_prototype: ObjectId,
    media_prototype: ObjectId,
    close_prototype: ObjectId,
    storage_prototype: ObjectId,
    animation_event_prototype: ObjectId,
    transition_prototype: ObjectId,
    page_transition_prototype: ObjectId,
    touch_prototype: ObjectId,
    keyboard_prototype: ObjectId,
    input_prototype: ObjectId,
    focus_prototype: ObjectId,
    composition_prototype: ObjectId,
    pointer_prototype: ObjectId,
    wheel_prototype: ObjectId,
    drag_prototype: ObjectId,
    toggle_prototype: ObjectId,
    clipboard_prototype: ObjectId,
    rejection_prototype: ObjectId,
    hash_prototype: ObjectId,
    pop_state_prototype: ObjectId,
    submit_prototype: ObjectId,
    progress_prototype: ObjectId,
    trusted_getter: ObjectId,
    current: Option<ObjectId>,
    reporting_error: bool,
    start: Instant,
    next_listener: usize,
    listeners: HashMap<JsString, HashMap<ObjectId, TargetListeners>>,
}

impl Realm {
    fn event_registry(&self) -> &Events {
        match &self.dom {
            Some(dom) => &dom.events,
            None => self
                .workers
                .events
                .as_ref()
                .expect("worker events installed"),
        }
    }

    fn event_registry_mut(&mut self) -> &mut Events {
        match &mut self.dom {
            Some(dom) => &mut dom.events,
            None => self
                .workers
                .events
                .as_mut()
                .expect("worker events installed"),
        }
    }

    pub(super) fn install_events(&mut self, window: bool) -> Events {
        let target_prototype = self.builtin(ObjectKind::Ordinary);
        let event_prototype = self.builtin(ObjectKind::Ordinary);
        let custom_prototype = self.builtin(ObjectKind::Ordinary);
        let ui_prototype = self.builtin(ObjectKind::Ordinary);
        let mouse_prototype = self.builtin(ObjectKind::Ordinary);
        let error_prototype = self.builtin(ObjectKind::Ordinary);
        let message_prototype = self.builtin(ObjectKind::Ordinary);
        let media_prototype = self.builtin(ObjectKind::Ordinary);
        let close_prototype = self.builtin(ObjectKind::Ordinary);
        let storage_prototype = self.builtin(ObjectKind::Ordinary);
        let animation_event_prototype = self.builtin(ObjectKind::Ordinary);
        let transition_prototype = self.builtin(ObjectKind::Ordinary);
        let page_transition_prototype = self.builtin(ObjectKind::Ordinary);
        let touch_prototype = self.builtin(ObjectKind::Ordinary);
        let keyboard_prototype = self.builtin(ObjectKind::Ordinary);
        let input_prototype = self.builtin(ObjectKind::Ordinary);
        let focus_prototype = self.builtin(ObjectKind::Ordinary);
        let composition_prototype = self.builtin(ObjectKind::Ordinary);
        let pointer_prototype = self.builtin(ObjectKind::Ordinary);
        let wheel_prototype = self.builtin(ObjectKind::Ordinary);
        let drag_prototype = self.builtin(ObjectKind::Ordinary);
        let toggle_prototype = self.builtin(ObjectKind::Ordinary);
        let clipboard_prototype = self.builtin(ObjectKind::Ordinary);
        let rejection_prototype = self.builtin(ObjectKind::Ordinary);
        for p in [toggle_prototype, clipboard_prototype, rejection_prototype] {
            self.objects[p.0].prototype = Some(event_prototype);
        }
        let hash_prototype = self.builtin(ObjectKind::Ordinary);
        let pop_state_prototype = self.builtin(ObjectKind::Ordinary);
        let submit_prototype = self.builtin(ObjectKind::Ordinary);
        let progress_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[custom_prototype.0].prototype = Some(event_prototype);
        self.objects[ui_prototype.0].prototype = Some(event_prototype);
        self.objects[mouse_prototype.0].prototype = Some(ui_prototype);
        self.objects[error_prototype.0].prototype = Some(event_prototype);
        self.objects[message_prototype.0].prototype = Some(event_prototype);
        self.objects[media_prototype.0].prototype = Some(event_prototype);
        for prototype in [
            close_prototype,
            storage_prototype,
            animation_event_prototype,
            transition_prototype,
            page_transition_prototype,
        ] {
            self.objects[prototype.0].prototype = Some(event_prototype);
        }
        self.objects[touch_prototype.0].prototype = Some(ui_prototype);
        for prototype in [
            keyboard_prototype,
            input_prototype,
            focus_prototype,
            composition_prototype,
        ] {
            self.objects[prototype.0].prototype = Some(ui_prototype);
        }
        for prototype in [pointer_prototype, wheel_prototype, drag_prototype] {
            self.objects[prototype.0].prototype = Some(mouse_prototype);
        }
        for prototype in [
            hash_prototype,
            pop_state_prototype,
            submit_prototype,
            progress_prototype,
        ] {
            self.objects[prototype.0].prototype = Some(event_prototype);
        }
        let mut event_constructor = ObjectId::GLOBAL;
        let mut ui_constructor = ObjectId::GLOBAL;
        for (name, length, kind, prototype) in [
            ("EventTarget", 0, Interface::EventTarget, target_prototype),
            ("Event", 1, Interface::Event, event_prototype),
            ("CustomEvent", 1, Interface::CustomEvent, custom_prototype),
            ("UIEvent", 1, Interface::UiEvent, ui_prototype),
            ("MouseEvent", 1, Interface::MouseEvent, mouse_prototype),
            (
                "PointerEvent",
                1,
                Interface::PointerEvent,
                pointer_prototype,
            ),
            ("WheelEvent", 1, Interface::WheelEvent, wheel_prototype),
            ("DragEvent", 1, Interface::DragEvent, drag_prototype),
            ("ToggleEvent", 1, Interface::ToggleEvent, toggle_prototype),
            (
                "ClipboardEvent",
                1,
                Interface::ClipboardEvent,
                clipboard_prototype,
            ),
            (
                "PromiseRejectionEvent",
                2,
                Interface::PromiseRejectionEvent,
                rejection_prototype,
            ),
            (
                "KeyboardEvent",
                1,
                Interface::KeyboardEvent,
                keyboard_prototype,
            ),
            ("InputEvent", 1, Interface::InputEvent, input_prototype),
            ("FocusEvent", 1, Interface::FocusEvent, focus_prototype),
            (
                "CompositionEvent",
                1,
                Interface::CompositionEvent,
                composition_prototype,
            ),
            (
                "HashChangeEvent",
                1,
                Interface::HashChangeEvent,
                hash_prototype,
            ),
            (
                "PopStateEvent",
                1,
                Interface::PopStateEvent,
                pop_state_prototype,
            ),
            ("SubmitEvent", 1, Interface::SubmitEvent, submit_prototype),
            (
                "ProgressEvent",
                1,
                Interface::ProgressEvent,
                progress_prototype,
            ),
            ("ErrorEvent", 1, Interface::ErrorEvent, error_prototype),
            (
                "MessageEvent",
                1,
                Interface::MessageEvent,
                message_prototype,
            ),
            (
                "MediaQueryListEvent",
                1,
                Interface::MediaQueryListEvent,
                media_prototype,
            ),
            ("CloseEvent", 1, Interface::CloseEvent, close_prototype),
            (
                "StorageEvent",
                1,
                Interface::StorageEvent,
                storage_prototype,
            ),
            (
                "AnimationEvent",
                1,
                Interface::AnimationEvent,
                animation_event_prototype,
            ),
            (
                "TransitionEvent",
                1,
                Interface::TransitionEvent,
                transition_prototype,
            ),
            (
                "PageTransitionEvent",
                1,
                Interface::PageTransitionEvent,
                page_transition_prototype,
            ),
            ("TouchEvent", 1, Interface::TouchEvent, touch_prototype),
        ] {
            if !window
                && !matches!(
                    kind,
                    Interface::EventTarget
                        | Interface::Event
                        | Interface::CustomEvent
                        | Interface::ErrorEvent
                        | Interface::MessageEvent
                        | Interface::CloseEvent
                        | Interface::ProgressEvent
                )
            {
                continue;
            }
            let constructor = self.event_function(name, length, Method::Constructor(kind));
            self.link_constructor(constructor, prototype);
            self.objects[constructor.0]
                .descriptors
                .insert("prototype".into(), Attributes::data(false, false, false));
            self.define_global(name, constructor);
            if matches!(kind, Interface::Event) {
                event_constructor = constructor;
            } else if matches!(kind, Interface::UiEvent) {
                self.objects[constructor.0].prototype = Some(event_constructor);
                ui_constructor = constructor;
            } else if matches!(kind, Interface::MouseEvent) {
                self.objects[constructor.0].prototype = Some(ui_constructor);
            } else if matches!(kind, Interface::ErrorEvent) {
                self.objects[constructor.0].prototype = Some(event_constructor);
            }
        }
        for (name, number) in [
            ("NONE", 0),
            ("CAPTURING_PHASE", 1),
            ("AT_TARGET", 2),
            ("BUBBLING_PHASE", 3),
        ] {
            for id in [event_prototype, event_constructor] {
                self.objects[id.0]
                    .properties
                    .insert(name.into(), Value::Number(f64::from(number)));
                self.objects[id.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, true, false));
            }
        }
        for (owner, name, arity, method) in [
            (target_prototype, "addEventListener", 2, Method::Add),
            (target_prototype, "removeEventListener", 2, Method::Remove),
            (target_prototype, "dispatchEvent", 1, Method::Dispatch),
            (event_prototype, "preventDefault", 0, Method::Prevent),
            (event_prototype, "stopPropagation", 0, Method::Stop),
            (
                event_prototype,
                "stopImmediatePropagation",
                0,
                Method::StopImmediate,
            ),
            (event_prototype, "composedPath", 0, Method::Path),
            (event_prototype, "initEvent", 1, Method::Init),
            (custom_prototype, "initCustomEvent", 1, Method::InitCustom),
            (ui_prototype, "initUIEvent", 1, Method::InitUi),
            (mouse_prototype, "initMouseEvent", 1, Method::InitMouse),
            (
                mouse_prototype,
                "getModifierState",
                1,
                Method::ModifierState,
            ),
        ] {
            let id = self.event_function(name, arity, method);
            self.objects[owner.0]
                .properties
                .insert(name.into(), Value::Object(id));
            self.objects[owner.0]
                .descriptors
                .insert(name.into(), Attributes::data(true, true, true));
            if owner == target_prototype {
                self.define_global(name, id);
            }
        }
        for (owner, name, field, writable) in [
            (event_prototype, "type", Field::Type, false),
            (event_prototype, "target", Field::Target, false),
            (event_prototype, "srcElement", Field::Target, false),
            (event_prototype, "currentTarget", Field::Current, false),
            (event_prototype, "eventPhase", Field::Phase, false),
            (event_prototype, "bubbles", Field::Bubbles, false),
            (event_prototype, "cancelable", Field::Cancelable, false),
            (event_prototype, "composed", Field::Composed, false),
            (event_prototype, "defaultPrevented", Field::Prevented, false),
            (event_prototype, "timeStamp", Field::Timestamp, false),
            (event_prototype, "cancelBubble", Field::CancelBubble, true),
            (event_prototype, "returnValue", Field::ReturnValue, true),
            (custom_prototype, "detail", Field::Detail, false),
            (ui_prototype, "detail", Field::Detail, false),
            (ui_prototype, "view", Field::View, false),
            (media_prototype, "media", Field::Media, false),
            (media_prototype, "matches", Field::Matches, false),
        ] {
            let get = self.event_function(&format!("get {name}"), 0, Method::Get(field));
            let set = if writable {
                Value::Object(self.event_function(&format!("set {name}"), 1, Method::Set(field)))
            } else {
                Value::Undefined
            };
            let object = &mut self.objects[owner.0];
            object.properties.insert(name.into(), Value::Undefined);
            object
                .descriptors
                .insert(name.into(), Attributes::accessor(Value::Object(get), set));
        }
        for (field, name) in MouseField::ALL
            .into_iter()
            .chain([(MouseField::ClientX, "x"), (MouseField::ClientY, "y")])
        {
            let get = self.event_function(&format!("get {name}"), 0, Method::MouseField(field));
            self.objects[mouse_prototype.0]
                .descriptors
                .insert(name.into(), Attributes::getter(Value::Object(get)));
        }
        for (name, axis, offset) in [
            ("pageX", 0, false),
            ("pageY", 1, false),
            ("offsetX", 0, true),
            ("offsetY", 1, true),
        ] {
            let get = self.event_function(
                &format!("get {name}"),
                0,
                Method::MouseCoordinate(axis, offset),
            );
            self.objects[mouse_prototype.0]
                .descriptors
                .insert(name.into(), Attributes::getter(Value::Object(get)));
        }
        for (index, name) in ["message", "filename", "lineno", "colno", "error"]
            .into_iter()
            .enumerate()
        {
            let getter = self.event_function(
                &format!("get {name}"),
                0,
                Method::Get(Field::ErrorField(index)),
            );
            self.objects[error_prototype.0].descriptors.insert(
                name.into(),
                Attributes::accessor(Value::Object(getter), Value::Undefined),
            );
        }
        for (prototype, fields) in [
            (
                keyboard_prototype,
                &[
                    "key",
                    "code",
                    "keyCode",
                    "which",
                    "location",
                    "repeat",
                    "isComposing",
                    "ctrlKey",
                    "shiftKey",
                    "altKey",
                    "metaKey",
                ][..],
            ),
            (
                input_prototype,
                &["data", "inputType", "isComposing", "dataTransfer"][..],
            ),
            (focus_prototype, &["relatedTarget"][..]),
            (composition_prototype, &["data"][..]),
            (
                pointer_prototype,
                &[
                    "pointerId",
                    "pointerType",
                    "isPrimary",
                    "width",
                    "height",
                    "pressure",
                    "tangentialPressure",
                    "tiltX",
                    "tiltY",
                    "twist",
                    "altitudeAngle",
                    "azimuthAngle",
                ][..],
            ),
            (
                wheel_prototype,
                &["deltaX", "deltaY", "deltaZ", "deltaMode"][..],
            ),
            (drag_prototype, &["dataTransfer"][..]),
            (hash_prototype, &["oldURL", "newURL"][..]),
            (pop_state_prototype, &["state"][..]),
            (submit_prototype, &["submitter"][..]),
            (
                progress_prototype,
                &["lengthComputable", "loaded", "total"][..],
            ),
        ] {
            for &name in fields {
                let getter = self.event_function(&format!("get {name}"), 0, Method::Extra(name));
                self.objects[prototype.0].descriptors.insert(
                    name.into(),
                    Attributes::accessor(Value::Object(getter), Value::Undefined),
                );
            }
        }
        let report = self.event_function("reportError", 1, Method::ReportError);
        self.define_global("reportError", report);
        self.objects[0].prototype = Some(target_prototype);
        if window {
            let get = self.event_function("get event", 0, Method::WindowEvent);
            self.objects[0]
                .properties
                .insert("event".into(), Value::Undefined);
            self.objects[0]
                .descriptors
                .insert("event".into(), Attributes::getter(Value::Object(get)));
        }
        Events {
            target_prototype,
            event_prototype,
            custom_prototype,
            ui_prototype,
            mouse_prototype,
            error_prototype,
            message_prototype,
            media_prototype,
            keyboard_prototype,
            input_prototype,
            focus_prototype,
            composition_prototype,
            pointer_prototype,
            wheel_prototype,
            drag_prototype,
            toggle_prototype,
            clipboard_prototype,
            rejection_prototype,
            hash_prototype,
            pop_state_prototype,
            submit_prototype,
            progress_prototype,
            close_prototype,
            storage_prototype,
            animation_event_prototype,
            transition_prototype,
            page_transition_prototype,
            touch_prototype,
            trusted_getter: self.event_function("get isTrusted", 0, Method::Get(Field::Trusted)),
            current: None,
            reporting_error: false,
            start: Instant::now(),
            next_listener: 0,
            listeners: HashMap::default(),
        }
    }

    fn event_function(&mut self, name: &str, arity: u32, method: Method) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Event(method)));
        let function = &mut self.objects[id.0];
        function
            .properties
            .insert("name".into(), Value::String(name.into()));
        function
            .properties
            .insert("length".into(), Value::Number(f64::from(arity)));
        for name in ["name", "length"] {
            function
                .descriptors
                .insert(name.into(), Attributes::data(false, false, true));
        }
        id
    }

    fn event_state(&self, id: ObjectId) -> &Event {
        let ObjectKind::DomEvent(state) = &self.objects[id.0].kind else {
            unreachable!()
        };
        state
    }

    fn event_state_mut(&mut self, id: ObjectId) -> &mut Event {
        let ObjectKind::DomEvent(state) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        state
    }

    // The target context must own the native event and its prototype. Only
    // data can be copied across heaps, never a wrapper, target or path index.
    pub(super) fn copy_event_to(
        &mut self,
        id: ObjectId,
        child: &mut Realm,
    ) -> RuntimeResult<ObjectId> {
        let state = self.event_state(id);
        if state.phase != 0 || !state.initialized {
            return Err(Fault::Throw(self.dom_exception(
                "InvalidStateError".into(),
                "Event cannot be dispatched".into(),
            )?));
        }
        let copied = child
            .new_event(state.interface, state.name.clone())
            .map_err(|f| child.public_error(f))?;
        let event = child.event_state_mut(copied);
        event.bubbles = state.bubbles;
        event.cancelable = state.cancelable;
        event.composed = state.composed;
        event.trusted = false;
        event.prevented = state.prevented;
        event.timestamp = state.timestamp;
        event.matches = state.matches;
        event.media = state.media.clone();
        if let Some(values) = &state.mouse {
            event.mouse = Some(Box::new(std::array::from_fn(|index| {
                match &values[index] {
                    Value::Object(_) => Value::Null,
                    value => value.clone(),
                }
            })));
        }
        let detail = state.detail.clone();
        if matches!(detail, Value::Object(_)) {
            let copy =
                super::structured_clone::Graph::capture(self, detail, super::worker::MAX_BYTES)?;
            let detail = copy.restore(child).map_err(|f| child.public_error(f))?;
            child.event_state_mut(copied).detail = detail;
        } else {
            event.detail = detail;
        }
        for (key, value) in self.objects[id.0].properties.iter() {
            if !matches!(value, Value::Object(_)) {
                child.objects[copied.0]
                    .properties
                    .insert(key.into_owned(), value.clone());
            }
        }
        Ok(copied)
    }

    pub(super) fn sync_frame_event(&mut self, id: ObjectId, child: &Realm, copy: ObjectId) {
        self.event_state_mut(id).prevented = child.event_state(copy).prevented;
    }

    fn new_event(&mut self, interface: Interface, name: JsString) -> RuntimeResult<ObjectId> {
        let events = self.event_registry();
        let prototype = match interface {
            Interface::Event => events.event_prototype,
            Interface::CustomEvent => events.custom_prototype,
            Interface::UiEvent => events.ui_prototype,
            Interface::MouseEvent => events.mouse_prototype,
            Interface::KeyboardEvent => events.keyboard_prototype,
            Interface::InputEvent => events.input_prototype,
            Interface::FocusEvent => events.focus_prototype,
            Interface::CompositionEvent => events.composition_prototype,
            Interface::PointerEvent => events.pointer_prototype,
            Interface::WheelEvent => events.wheel_prototype,
            Interface::DragEvent => events.drag_prototype,
            Interface::ToggleEvent => events.toggle_prototype,
            Interface::ClipboardEvent => events.clipboard_prototype,
            Interface::PromiseRejectionEvent => events.rejection_prototype,
            Interface::HashChangeEvent => events.hash_prototype,
            Interface::PopStateEvent => events.pop_state_prototype,
            Interface::SubmitEvent => events.submit_prototype,
            Interface::ProgressEvent => events.progress_prototype,
            Interface::ErrorEvent => events.error_prototype,
            Interface::MessageEvent => events.message_prototype,
            Interface::MediaQueryListEvent => events.media_prototype,
            Interface::CloseEvent => events.close_prototype,
            Interface::StorageEvent => events.storage_prototype,
            Interface::AnimationEvent => events.animation_event_prototype,
            Interface::TransitionEvent => events.transition_prototype,
            Interface::PageTransitionEvent => events.page_transition_prototype,
            Interface::TouchEvent => events.touch_prototype,
            Interface::EventTarget => unreachable!(),
        };
        let state = Event {
            name,
            interface,
            target: None,
            current: None,
            phase: 0,
            bubbles: false,
            cancelable: false,
            composed: false,
            retarget: Vec::new(),
            trusted: false,
            listener_failed: false,
            initialized: true,
            timestamp: (events.start.elapsed().as_micros().max(1).div_ceil(100) as f64) * 0.1,
            prevented: false,
            stopped: false,
            immediate: false,
            passive: false,
            path: Vec::new(),
            detail: if interface.is_ui() {
                Value::Number(0.0)
            } else {
                Value::Null
            },
            view: Value::Null,
            mouse: interface.is_mouse().then(|| {
                Box::new(std::array::from_fn(|index| {
                    match MouseField::ALL[index].0 {
                        MouseField::Ctrl
                        | MouseField::Shift
                        | MouseField::Alt
                        | MouseField::Meta => Value::Boolean(false),
                        MouseField::Related => Value::Null,
                        _ => Value::Number(0.0),
                    }
                }))
            }),
            error: matches!(interface, Interface::ErrorEvent).then(|| {
                Box::new([
                    Value::String("".into()),
                    Value::String("".into()),
                    Value::Number(0.0),
                    Value::Number(0.0),
                    Value::Null,
                ])
            }),
            media: "".into(),
            matches: false,
        };
        let trusted = Value::Object(events.trusted_getter);
        let id = self.object(ObjectKind::DomEvent(Box::new(state)))?;
        let object = &mut self.objects[id.0];
        object.prototype = Some(prototype);
        object
            .properties
            .insert("isTrusted".into(), Value::Undefined);
        let mut attributes = Attributes::getter(trusted);
        attributes.configurable = false;
        object.descriptors.insert("isTrusted".into(), attributes);
        Ok(id)
    }

    pub(super) fn create_legacy_event(&mut self, interface: Value) -> RuntimeResult<Value> {
        let interface = self
            .as_string(interface)?
            .to_string_lossy()
            .to_ascii_lowercase();
        let kind = match interface.as_str() {
            "event" | "events" | "htmlevents" | "svgevents" => Interface::Event,
            "customevent" => Interface::CustomEvent,
            "uievent" | "uievents" => Interface::UiEvent,
            "mouseevent" | "mouseevents" => Interface::MouseEvent,
            "keyboardevent" | "keyboardevents" => Interface::KeyboardEvent,
            "inputevent" => Interface::InputEvent,
            "focusevent" => Interface::FocusEvent,
            "compositionevent" => Interface::CompositionEvent,
            "pointerevent" => Interface::PointerEvent,
            "wheelevent" => Interface::WheelEvent,
            "dragevent" => Interface::DragEvent,
            "hashchangeevent" => Interface::HashChangeEvent,
            "popstateevent" => Interface::PopStateEvent,
            "submitevent" => Interface::SubmitEvent,
            "progressevent" => Interface::ProgressEvent,
            "closeevent" => Interface::CloseEvent,
            "storageevent" => Interface::StorageEvent,
            "animationevent" => Interface::AnimationEvent,
            "transitionevent" => Interface::TransitionEvent,
            "pagetransitionevent" => Interface::PageTransitionEvent,
            "touchevent" => Interface::TouchEvent,
            _ => {
                return Err(Fault::Throw(self.error_object(
                    "NotSupportedError",
                    "unsupported event interface",
                )?));
            }
        };
        let id = self.new_event(kind, "".into())?;
        self.event_state_mut(id).initialized = false;
        Ok(Value::Object(id))
    }

    pub(super) fn construct_event(
        &mut self,
        interface: Interface,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(interface, Interface::EventTarget) {
            let id = self.object(ObjectKind::EventTarget)?;
            self.objects[id.0].prototype = Some(self.event_registry().target_prototype);
            return Ok(Value::Object(id));
        }
        let mut args = args.into_iter();
        let name = self.as_string(args.next().ok_or_else(missing_arguments)?)?;
        let options = args.next().unwrap_or(Value::Undefined);
        if !options.nullish() && !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "event options must be an object").into());
        }
        let id = self.new_event(interface, name)?;
        if matches!(interface, Interface::MessageEvent) {
            for (key, default) in [
                ("data", Value::Null),
                ("origin", Value::String("".into())),
                ("lastEventId", Value::String("".into())),
                ("source", Value::Null),
                ("ports", self.array_values(std::iter::empty())?),
            ] {
                let input = if options.nullish() {
                    Value::Undefined
                } else {
                    self.read_property(&options, &key.into())?
                };
                let value = if input == Value::Undefined {
                    default
                } else if matches!(key, "origin" | "lastEventId") {
                    Value::String(self.as_string(input)?)
                } else {
                    input
                };
                self.set_event_field(id, key, value)?;
            }
        }
        let extra: &[(&str, u8)] = match interface {
            Interface::CloseEvent => &[("code", 1), ("reason", 0), ("wasClean", 2)],
            Interface::StorageEvent => &[
                ("key", 3),
                ("oldValue", 3),
                ("newValue", 3),
                ("url", 0),
                ("storageArea", 3),
            ],
            Interface::AnimationEvent => &[
                ("animationName", 0),
                ("elapsedTime", 1),
                ("pseudoElement", 0),
            ],
            Interface::TransitionEvent => &[
                ("propertyName", 0),
                ("elapsedTime", 1),
                ("pseudoElement", 0),
            ],
            Interface::PageTransitionEvent => &[("persisted", 2)],
            Interface::TouchEvent => &[("touches", 4), ("targetTouches", 4), ("changedTouches", 4)],
            _ => &[],
        };
        for &(key, kind) in extra {
            let input = if options.nullish() {
                Value::Undefined
            } else {
                self.read_property(&options, &key.into())?
            };
            let value = match (kind, input) {
                (0, Value::Undefined) => Value::String("".into()),
                (0, value) => Value::String(self.as_string(value)?),
                (1, Value::Undefined) => Value::Number(0.0),
                (1, value) => Value::Number(self.as_number(value)?),
                (2, Value::Undefined) => Value::Boolean(false),
                (2, value) => Value::Boolean(value.truthy()),
                (3, Value::Undefined) => Value::Null,
                (4, Value::Undefined) => self.array_values(std::iter::empty())?,
                (_, value) => value,
            };
            self.set_event_field(id, key, value)?;
        }
        if !options.nullish() {
            let bubbles = self.read_property(&options, &"bubbles".into())?.truthy();
            let cancelable = self.read_property(&options, &"cancelable".into())?.truthy();
            let composed = self.read_property(&options, &"composed".into())?.truthy();
            let state = self.event_state_mut(id);
            state.bubbles = bubbles;
            state.cancelable = cancelable;
            state.composed = composed;
            match interface {
                Interface::ErrorEvent => {
                    for (index, field) in ["message", "filename", "lineno", "colno", "error"]
                        .into_iter()
                        .enumerate()
                    {
                        let value = self.read_property(&options, &field.into())?;
                        if value == Value::Undefined {
                            continue;
                        }
                        let value = match index {
                            0 | 1 => Value::String(self.as_string(value)?),
                            2 | 3 => {
                                Value::Number(f64::from(super::to_u32(self.as_number(value)?)))
                            }
                            _ => value,
                        };
                        self.event_state_mut(id).error.as_mut().unwrap()[index] = value;
                    }
                }
                Interface::CustomEvent => {
                    let detail = self.read_property(&options, &"detail".into())?;
                    if !matches!(detail, Value::Undefined) {
                        self.event_state_mut(id).detail = detail;
                    }
                }
                Interface::MediaQueryListEvent => {
                    let matches = self.read_property(&options, &"matches".into())?.truthy();
                    let media = self.read_property(&options, &"media".into())?;
                    let media = if matches!(media, Value::Undefined) {
                        "".into()
                    } else {
                        self.as_string(media)?
                    };
                    let state = self.event_state_mut(id);
                    state.matches = matches;
                    state.media = media;
                }
                interface if interface.is_ui() => {
                    let view = self.read_property(&options, &"view".into())?;
                    let value = self.read_property(&options, &"detail".into())?;
                    self.set_ui_fields(id, view, value)?;
                    if interface.is_mouse() {
                        for (field, name) in MouseField::ALL {
                            let value = self.read_property(&options, &name.into())?;
                            let value = field.read(self, value)?;
                            self.event_state_mut(id).mouse.as_mut().unwrap()[field as usize] =
                                value;
                        }
                    }
                }
                _ => (),
            }
            self.set_event_extra_fields(id, interface, &options)?;
        }
        Ok(Value::Object(id))
    }

    /// Interfaces expose their specific fields as own data properties, which the
    /// prototype getters fall back to when the event was created by the engine.
    fn set_event_extra_fields(
        &mut self,
        id: ObjectId,
        interface: Interface,
        options: &Value,
    ) -> RuntimeResult<()> {
        const TEXT: u8 = 0;
        const COUNT: u8 = 1;
        const FLAG: u8 = 2;
        const ANY: u8 = 3;
        const NUMBER: u8 = 4;
        let fields: &[(&str, u8)] = match interface {
            Interface::KeyboardEvent => &[
                ("key", TEXT),
                ("code", TEXT),
                ("keyCode", COUNT),
                ("which", COUNT),
                ("location", COUNT),
                ("repeat", FLAG),
                ("isComposing", FLAG),
                ("ctrlKey", FLAG),
                ("shiftKey", FLAG),
                ("altKey", FLAG),
                ("metaKey", FLAG),
            ],
            Interface::InputEvent => &[
                ("data", ANY),
                ("inputType", TEXT),
                ("isComposing", FLAG),
                ("dataTransfer", ANY),
            ],
            Interface::FocusEvent => &[("relatedTarget", ANY)],
            Interface::CompositionEvent => &[("data", TEXT)],
            Interface::PointerEvent => &[
                ("pointerId", NUMBER),
                ("pointerType", TEXT),
                ("isPrimary", FLAG),
                ("width", NUMBER),
                ("height", NUMBER),
                ("pressure", NUMBER),
                ("tangentialPressure", NUMBER),
                ("tiltX", NUMBER),
                ("tiltY", NUMBER),
                ("twist", NUMBER),
                ("altitudeAngle", NUMBER),
                ("azimuthAngle", NUMBER),
            ],
            Interface::WheelEvent => &[
                ("deltaX", NUMBER),
                ("deltaY", NUMBER),
                ("deltaZ", NUMBER),
                ("deltaMode", COUNT),
            ],
            Interface::DragEvent => &[("dataTransfer", ANY)],
            Interface::ToggleEvent => &[("oldState", TEXT), ("newState", TEXT), ("source", ANY)],
            Interface::ClipboardEvent => &[("clipboardData", ANY)],
            Interface::PromiseRejectionEvent => &[("promise", ANY), ("reason", ANY)],
            Interface::HashChangeEvent => &[("oldURL", TEXT), ("newURL", TEXT)],
            Interface::PopStateEvent => &[("state", ANY)],
            Interface::SubmitEvent => &[("submitter", ANY)],
            Interface::ProgressEvent => &[
                ("lengthComputable", FLAG),
                ("loaded", COUNT),
                ("total", COUNT),
            ],
            _ => &[],
        };
        for &(name, kind) in fields {
            let input = self.read_property(options, &name.into())?;
            let value = if matches!(input, Value::Undefined) {
                match kind {
                    TEXT => Value::String("".into()),
                    COUNT | NUMBER => Value::Number(0.0),
                    FLAG => Value::Boolean(false),
                    _ => Value::Null,
                }
            } else {
                match kind {
                    TEXT => Value::String(self.as_string(input)?),
                    NUMBER => Value::Number(self.as_number(input)?),
                    COUNT => Value::Number(f64::from(super::to_u32(self.as_number(input)?))),
                    FLAG => Value::Boolean(input.truthy()),
                    _ => input,
                }
            };
            self.create_data_property(id, name.into(), value)?;
        }
        if matches!(interface, Interface::KeyboardEvent)
            && self.read_property(options, &"which".into())? == Value::Undefined
        {
            let key_code = self.read_property(options, &"keyCode".into())?;
            if key_code != Value::Undefined {
                let key_code = super::to_u32(self.as_number(key_code)?);
                self.create_data_property(id, "which".into(), Value::Number(f64::from(key_code)))?;
            }
        }
        Ok(())
    }

    fn set_ui_fields(&mut self, id: ObjectId, view: Value, detail: Value) -> RuntimeResult<()> {
        let view = if view.nullish() {
            Value::Null
        } else if view == Value::Object(ObjectId::GLOBAL) {
            view
        } else {
            return Err(Error::new(ErrorKind::Type, "event view must be a Window").into());
        };
        let detail = super::to_u32(self.as_number(detail)?) as i32;
        let state = self.event_state_mut(id);
        state.view = view;
        state.detail = Value::Number(f64::from(detail));
        Ok(())
    }

    pub(super) fn event_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor(_)) {
            return Err(Error::new(ErrorKind::Type, "event constructor requires new").into());
        }
        if matches!(method, Method::ReportError) {
            let error = args.into_iter().next().ok_or_else(missing_arguments)?;
            self.report_script_exception(error)?;
            return Ok(Value::Undefined);
        }
        if matches!(method, Method::WindowEvent) {
            return Ok(self
                .event_registry()
                .current
                .map_or(Value::Undefined, Value::Object));
        }
        if let Method::Extra(name) = method {
            let event = self.event_id(&receiver)?;
            let key: PropertyKey = name.into();
            return Ok(self.objects[event.0]
                .properties
                .get(&key)
                .cloned()
                .unwrap_or_else(|| extra_default(name)));
        }
        let arg = |index: usize| args.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(method, Method::Add | Method::Remove | Method::Dispatch) {
            let target = self.event_target(&receiver)?;
            if args.len()
                < if matches!(method, Method::Dispatch) {
                    1
                } else {
                    2
                }
            {
                return Err(missing_arguments().into());
            }
            if matches!(method, Method::Dispatch) {
                let event = self.event_id(&arg(0))?;
                let state = self.event_state(event);
                if !state.initialized || !state.path.is_empty() {
                    return Err(Fault::Throw(self.error_object(
                        "InvalidStateError",
                        "event is already being dispatched",
                    )?));
                }
                let point = if super::is_ascii(state.name.units(), "click") {
                    state.mouse.as_ref().and_then(|m| {
                        match (
                            &m[MouseField::ClientX as usize],
                            &m[MouseField::ClientY as usize],
                        ) {
                            (Value::Number(x), Value::Number(y)) => Some([*x, *y]),
                            _ => None,
                        }
                    })
                } else {
                    None
                };
                self.event_state_mut(event).trusted = false;
                let allowed = self.dispatch(target, event, false)?;
                if allowed
                    && let Some(point) = point
                    && let ObjectKind::DomNode(node) = self.objects[target.0].kind
                {
                    self.activate_image_button(node, Some(point))?;
                }
                return Ok(Value::Boolean(allowed));
            }
            let name = self.as_string(arg(0))?;
            let callback = match arg(1) {
                Value::Object(callback) => Some(callback),
                Value::Undefined | Value::Null => None,
                _ => return Err(Error::new(ErrorKind::Type, "listener must be an object").into()),
            };
            let node = self.event_options(arg(2), matches!(method, Method::Add))?;
            if let Some(callback) = callback {
                self.register_event_listener(
                    target,
                    name,
                    callback,
                    node,
                    matches!(method, Method::Add),
                )?;
            }
            return Ok(Value::Undefined);
        }
        let id = self.event_id(&receiver)?;
        if matches!(
            method,
            Method::Init | Method::InitCustom | Method::InitUi | Method::InitMouse
        ) {
            if args.is_empty() {
                return Err(missing_arguments().into());
            }
            if matches!(method, Method::InitCustom)
                && !matches!(self.event_state(id).interface, Interface::CustomEvent)
            {
                return Err(Error::new(ErrorKind::Type, "CustomEvent receiver required").into());
            }
            let name = self.as_string(arg(0))?;
            if matches!(method, Method::InitUi | Method::InitMouse) {
                let state = self.event_state(id);
                if matches!(method, Method::InitMouse) && state.mouse.is_none()
                    || !matches!(state.interface, Interface::UiEvent | Interface::MouseEvent)
                {
                    return Err(Error::new(ErrorKind::Type, "UIEvent receiver required").into());
                }
                if state.path.is_empty() {
                    let mouse = if matches!(method, Method::InitMouse) {
                        let inputs = [
                            Some(5),
                            Some(6),
                            Some(7),
                            Some(8),
                            Some(9),
                            Some(10),
                            Some(11),
                            Some(12),
                            Some(13),
                            None,
                            Some(14),
                        ];
                        let mut buttons = self.event_state(id).mouse.as_ref().unwrap().clone();
                        for ((field, _), input) in MouseField::ALL.into_iter().zip(inputs) {
                            buttons[field as usize] =
                                field.read(self, input.map_or(Value::Undefined, arg))?;
                        }
                        Some(buttons)
                    } else {
                        None
                    };
                    self.set_ui_fields(id, arg(3), arg(4))?;
                    if let Some(mouse) = mouse {
                        self.event_state_mut(id).mouse = Some(mouse);
                    }
                }
            }
            let state = self.event_state_mut(id);
            if state.path.is_empty() {
                state.initialized = true;
                state.name = name;
                state.bubbles = arg(1).truthy();
                state.cancelable = arg(2).truthy();
                state.prevented = false;
                state.stopped = false;
                state.immediate = false;
                state.trusted = false;
                state.target = None;
                if matches!(method, Method::InitCustom) {
                    state.detail = match arg(3) {
                        Value::Undefined => Value::Null,
                        value => value,
                    };
                }
            }
            return Ok(Value::Undefined);
        }
        if matches!(method, Method::ModifierState) {
            let key = self.as_string(args.first().cloned().ok_or_else(missing_arguments)?)?;
            let field = match key.to_string_lossy().as_str() {
                "Control" => Some(MouseField::Ctrl),
                "Alt" => Some(MouseField::Alt),
                "Shift" => Some(MouseField::Shift),
                "Meta" => Some(MouseField::Meta),
                _ => None,
            };
            let mouse = self
                .event_state(id)
                .mouse
                .as_ref()
                .ok_or_else(|| Error::new(ErrorKind::Type, "MouseEvent receiver required"))?;
            return Ok(Value::Boolean(
                field.is_some_and(|field| mouse[field as usize].truthy()),
            ));
        }
        let state = self.event_state_mut(id);
        match method {
            Method::Get(field) => return state.field(field),
            Method::MouseCoordinate(axis, offset) => {
                let mouse = state
                    .mouse
                    .as_ref()
                    .ok_or_else(|| Error::new(ErrorKind::Type, "MouseEvent receiver required"))?;
                let field = if axis == 0 {
                    MouseField::ClientX
                } else {
                    MouseField::ClientY
                };
                let Value::Number(client) = mouse[field as usize] else {
                    return Ok(Value::Number(0.0));
                };
                if offset
                    && !state.path.is_empty()
                    && let Some(target) = state.target
                    && let ObjectKind::DomNode(node) = self.objects[target.0].kind
                {
                    let rect = self.client_rect(node)?;
                    let border = self.cached_node_geometry(node).client_origin[axis];
                    let edge = if axis == 0 { rect.x } else { rect.y };
                    return Ok(Value::Number(client - edge - border));
                }
                return Ok(Value::Number(client + self.window_scroll[axis]));
            }
            Method::MouseField(field) => {
                return state
                    .mouse
                    .as_ref()
                    .map(|mouse| mouse[field as usize].clone())
                    .ok_or_else(|| {
                        Error::new(ErrorKind::Type, "MouseEvent receiver required").into()
                    });
            }
            Method::Path => {
                let path = state.path.clone();
                return self.array_values(path.into_iter().map(Value::Object));
            }
            Method::Prevent => state.prevent(),
            Method::Stop => state.stopped = true,
            Method::StopImmediate => {
                state.stopped = true;
                state.immediate = true;
            }
            Method::Set(Field::CancelBubble) if arg(0).truthy() => state.stopped = true,
            Method::Set(Field::ReturnValue) if !arg(0).truthy() => state.prevent(),
            Method::Set(_) => (),
            _ => unreachable!(),
        }
        Ok(Value::Undefined)
    }

    fn event_target(&self, receiver: &Value) -> RuntimeResult<ObjectId> {
        match receiver {
            Value::Undefined | Value::Null => Ok(ObjectId::GLOBAL),
            Value::Object(id)
                if matches!(
                    self.objects[id.0].kind,
                    ObjectKind::Global
                        | ObjectKind::WindowProxy
                        | ObjectKind::DomNode(_)
                        | ObjectKind::AbortSignal(_)
                        | ObjectKind::Animation(_)
                        | ObjectKind::MediaList(_)
                        | ObjectKind::EventTarget
                        | ObjectKind::Worker
                        | ObjectKind::FileReader(_)
                        | ObjectKind::AudioContext(_)
                        | ObjectKind::AudioSource(_)
                        | ObjectKind::AudioDestination
                        | ObjectKind::PerformanceObserver(_)
                        | ObjectKind::Notification
                        | ObjectKind::Capture(_)
                        | ObjectKind::BroadcastChannel { .. }
                        | ObjectKind::WebSocket(_)
                ) =>
            {
                Ok(*id)
            }
            _ => Err(Error::new(ErrorKind::Type, "EventTarget receiver required").into()),
        }
    }

    fn event_id(&self, value: &Value) -> RuntimeResult<ObjectId> {
        match value {
            Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::DomEvent(_)) => {
                Ok(*id)
            }
            _ => Err(Error::new(ErrorKind::Type, "Event receiver required").into()),
        }
    }

    fn event_options(&mut self, options: Value, add: bool) -> RuntimeResult<ListenerOptions> {
        let mut result = ListenerOptions::default();
        if matches!(options, Value::Object(_)) {
            result.capture = self.read_property(&options, &"capture".into())?.truthy();
            if add {
                result.once = self.read_property(&options, &"once".into())?.truthy();
                result.passive = self.read_property(&options, &"passive".into())?.truthy();
                let signal = self.read_property(&options, &"signal".into())?;
                if !matches!(signal, Value::Undefined) {
                    result.signal = Some(self.signal_id(signal)?.ok_or_else(|| {
                        Error::new(ErrorKind::Type, "listener signal must be an AbortSignal")
                    })?);
                }
            }
        } else {
            result.capture = options.truthy();
        }
        Ok(result)
    }

    fn register_event_listener(
        &mut self,
        target: ObjectId,
        name: JsString,
        callback: ObjectId,
        options: ListenerOptions,
        add: bool,
    ) -> RuntimeResult<()> {
        let key = (callback, options.capture);
        let events = self.event_registry_mut();
        if !add {
            self.remove_event_listener(target, &name, key);
            return Ok(());
        }
        if events
            .at(&name, target)
            .is_some_and(|items| items.contains_key(&key))
        {
            return Ok(());
        }
        if self.abort_reason(options.signal).is_some() {
            return Ok(());
        }
        self.allocate()?;
        if let Some(signal) = options.signal {
            self.signal_mut(signal).subscriptions.insert(Subscription {
                target,
                name: name.clone(),
                callback,
                capture: options.capture,
            });
        }
        let events = self.event_registry_mut();
        let id = events.next_listener;
        events.next_listener += 1;
        events
            .listeners
            .entry(name)
            .or_default()
            .entry(target)
            .or_default()
            .insert(
                key,
                Listener {
                    id,
                    signal: options.signal,
                    once: options.once,
                    passive: options.passive,
                },
            );
        Ok(())
    }

    pub(super) fn has_event_subscription(&self, target: ObjectId, name: &str) -> bool {
        let name = name.into();
        self.event_registry().at(&name, target).is_some()
            || self.callable(&self.event_handler(target, &name))
    }

    fn has_ancestor_handler(&self, target: ObjectId, name: &JsString) -> bool {
        let ObjectKind::DomNode(node) = self.objects[target.0].kind else {
            return false;
        };
        let dom = self.dom.as_ref().unwrap();
        let key = format!("on{}", name.to_string_lossy().to_ascii_lowercase());
        crate::html::forms::ancestors(&dom.document, node).any(|ancestor| {
            if let Some(&wrapper) = dom.wrappers.get(&ancestor) {
                self.callable(&self.event_handler(wrapper, name))
            } else {
                dom.document.node(ancestor).attribute(&key).is_some()
            }
        }) || self.callable(&self.event_handler(ObjectId::GLOBAL, name))
    }

    fn event_handler(&self, target: ObjectId, name: &JsString) -> Value {
        let key = match &self.objects[target.0].kind {
            ObjectKind::AbortSignal(_) if super::is_ascii(name.units(), "abort") => "onabort",
            ObjectKind::Global if super::is_ascii(name.units(), "resize") => "onresize",
            ObjectKind::Global if super::is_ascii(name.units(), "load") => "onload",
            ObjectKind::Global if super::is_ascii(name.units(), "storage") => "onstorage",
            ObjectKind::Global if super::is_ascii(name.units(), "message") => "onmessage",
            ObjectKind::Global if super::is_ascii(name.units(), "hashchange") => "onhashchange",
            ObjectKind::Global if super::is_ascii(name.units(), "popstate") => "onpopstate",
            ObjectKind::Global if super::is_ascii(name.units(), "error") => "onerror",
            ObjectKind::MediaList(_) if super::is_ascii(name.units(), "change") => "onchange",
            ObjectKind::Worker if super::is_ascii(name.units(), "message") => "onmessage",
            ObjectKind::Worker if super::is_ascii(name.units(), "error") => "onerror",
            ObjectKind::AudioSource(_) if super::is_ascii(name.units(), "ended") => "onended",
            _ => {
                let handler = format!("on{}", name.to_string_lossy().to_lowercase());
                let value = self.property(&Value::Object(target), &handler.as_str().into());
                return value;
            }
        };
        self.property(&Value::Object(target), &key.into())
    }

    fn remove_event_listener(&mut self, target: ObjectId, name: &JsString, key: (ObjectId, bool)) {
        if let Some(signal) = self
            .event_registry_mut()
            .remove(name, target, key)
            .and_then(|listener| listener.signal)
        {
            self.signal_mut(signal)
                .subscriptions
                .swap_remove(&Subscription {
                    target,
                    name: name.clone(),
                    callback: key.0,
                    capture: key.1,
                });
        }
    }

    pub(super) fn remove_abort_listener(&mut self, sub: &Subscription) {
        self.remove_event_listener(sub.target, &sub.name, (sub.callback, sub.capture));
    }

    pub(super) fn dispatch_abort_event(&mut self, target: ObjectId, task: bool) {
        if !self.has_event_subscription(target, "abort") {
            return;
        }
        let result = (|| {
            let event = self.new_event(Interface::Event, "abort".into())?;
            self.event_state_mut(event).trusted = true;
            self.dispatch(target, event, task)
        })();
        if let Err(fault) = result {
            self.report_event_error(fault);
        }
    }

    fn set_event_field(&mut self, id: ObjectId, name: &str, value: Value) -> RuntimeResult<()> {
        self.set_property(id, name.into(), value)?;
        self.objects[id.0]
            .descriptors
            .insert(name.into(), Attributes::data(false, true, false));
        Ok(())
    }

    pub(super) fn dispatch_event_with(
        &mut self,
        target: ObjectId,
        name: &str,
        bubbles: bool,
        submitter: Option<ObjectId>,
        extra: &[(&str, Value)],
    ) -> bool {
        self.fire_event(target, name, bubbles, submitter, extra, true)
    }

    pub(super) fn fire_file_reader_progress(
        &mut self,
        reader: ObjectId,
        name: &str,
        loaded: usize,
        total: usize,
        task: bool,
    ) -> RuntimeResult<()> {
        if !self.has_event_subscription(reader, name) {
            return Ok(());
        }
        let event = self.new_event(Interface::ProgressEvent, name.into())?;
        self.event_state_mut(event).trusted = true;
        for (key, value) in [
            ("lengthComputable", Value::Boolean(total != 0)),
            ("loaded", Value::Number(loaded as f64)),
            ("total", Value::Number(total as f64)),
        ] {
            self.set_event_field(event, key, value)?;
        }
        self.dispatch(reader, event, task)?;
        Ok(())
    }

    pub(super) fn fire_event(
        &mut self,
        target: ObjectId,
        name: &str,
        bubbles: bool,
        submitter: Option<ObjectId>,
        extra: &[(&str, Value)],
        host: bool,
    ) -> bool {
        let result = (|| {
            let event_type: JsString = name.into();
            if !self.event_registry().listeners.contains_key(&event_type)
                && !self.callable(&self.event_handler(target, &event_type))
                && !(bubbles && self.has_ancestor_handler(target, &event_type))
            {
                return Ok(true);
            }
            self.cap_task_budget();
            let media =
                name == "change" && matches!(self.objects[target.0].kind, ObjectKind::MediaList(_));
            let interface = if media {
                Interface::MediaQueryListEvent
            } else if name == "message" {
                Interface::MessageEvent
            } else if matches!(name, "toggle" | "beforetoggle") {
                Interface::ToggleEvent
            } else if matches!(name, "unhandledrejection" | "rejectionhandled") {
                Interface::PromiseRejectionEvent
            } else if name.starts_with("transition") {
                Interface::TransitionEvent
            } else if name.starts_with("animation") {
                Interface::AnimationEvent
            } else if name == "hashchange" {
                Interface::HashChangeEvent
            } else if name == "popstate" {
                Interface::PopStateEvent
            } else if matches!(name, "keydown" | "keypress" | "keyup") {
                Interface::KeyboardEvent
            } else if matches!(name, "input" | "beforeinput") {
                Interface::InputEvent
            } else if matches!(
                name,
                "pointerdown"
                    | "pointerup"
                    | "pointermove"
                    | "pointerleave"
                    | "pointercancel"
                    | "gotpointercapture"
                    | "lostpointercapture"
                    | "click"
                    | "auxclick"
            ) {
                Interface::PointerEvent
            } else if matches!(name, "mousedown" | "mouseup") {
                Interface::MouseEvent
            } else {
                Interface::Event
            };
            let id = self.new_event(interface, event_type)?;
            let event = self.event_state_mut(id);
            event.bubbles = bubbles;
            event.cancelable = matches!(
                name,
                "click"
                    | "auxclick"
                    | "submit"
                    | "reset"
                    | "invalid"
                    | "keydown"
                    | "keypress"
                    | "keyup"
                    | "pointerdown"
                    | "pointermove"
                    | "pointerup"
                    | "mousedown"
                    | "mouseup"
                    | "beforeinput"
                    | "cancel"
                    | "beforetoggle"
                    | "command"
                    | "unhandledrejection"
                    | "beforeunload"
            );
            event.composed = matches!(
                interface,
                Interface::KeyboardEvent
                    | Interface::InputEvent
                    | Interface::MouseEvent
                    | Interface::PointerEvent
            );
            event.trusted = host;
            for (key, value) in extra {
                if *key == "detail" && interface.is_ui() {
                    self.event_state_mut(id).detail = value.clone();
                    continue;
                }
                if !matches!(interface, Interface::PointerEvent)
                    && matches!(*key, "pointerId" | "pointerType" | "isPrimary" | "pressure")
                {
                    continue;
                }
                if let Some(mouse) = self.event_state_mut(id).mouse.as_mut()
                    && let Some((field, _)) =
                        MouseField::ALL.into_iter().find(|(_, name)| name == key)
                {
                    mouse[field as usize] = value.clone();
                    continue;
                }
                match (*key, value) {
                    ("matches", Value::Boolean(matches)) if media => {
                        self.event_state_mut(id).matches = *matches
                    }
                    ("media", Value::String(text)) if media => {
                        self.event_state_mut(id).media = text.clone()
                    }
                    _ => self.set_event_field(id, key, value.clone())?,
                }
            }
            if name == "submit" {
                self.set_property(
                    id,
                    "submitter".into(),
                    submitter.map_or(Value::Null, Value::Object),
                )?;
            }
            self.dispatch(target, id, host)
        })();
        match result {
            Ok(allowed) => allowed,
            Err(fault) => {
                self.report_event_error(fault);
                false
            }
        }
    }

    fn dispatch(&mut self, target: ObjectId, event: ObjectId, host: bool) -> RuntimeResult<bool> {
        // Listener callbacks run microtask checkpoints, so the event object
        // must survive even when no listener keeps a reference to it.
        let root = self.gc_root_mark();
        self.gc_protect(Value::Object(event));
        let result = self.dispatch_inner(target, event, host, &[]);
        self.gc_release(root);
        result
    }

    // IndexedDB defines a non-DOM propagation path. A listener exception
    // must be reported and also abort the surrounding transaction.
    pub(super) fn dispatch_database_event(&mut self, args: &[Value]) -> RuntimeResult<Value> {
        let event = self.event_id(&args[0])?;
        if !self.event_state(event).path.is_empty() {
            return Err(Error::new(ErrorKind::Type, "Event is already being dispatched").into());
        }
        let target = self.event_target(&args[1])?;
        let path = args[2..]
            .iter()
            .filter(|arg| !arg.nullish())
            .map(|v| self.event_target(v))
            .collect::<RuntimeResult<Vec<_>>>()?;
        self.event_state_mut(event).trusted = true;
        self.event_state_mut(event).listener_failed = false;
        let root = self.gc_root_mark();
        self.gc_protect(Value::Object(event));
        let result = self.dispatch_inner(target, event, false, &path);
        self.gc_release(root);
        let sent = result?;
        Ok(Value::Number(if self.event_state(event).listener_failed {
            -1.0
        } else if sent {
            1.0
        } else {
            0.0
        }))
    }

    fn dispatch_inner(
        &mut self,
        target: ObjectId,
        event: ObjectId,
        host: bool,
        ancestors: &[ObjectId],
    ) -> RuntimeResult<bool> {
        let state = self.event_state(event);
        let name = state.name.clone();
        let bubbles = state.bubbles;
        let composed = self.event_state(event).composed;
        let mut path = vec![target];
        let mut retarget = vec![target];
        path.extend_from_slice(ancestors);
        retarget.resize(path.len(), target);
        let mut current = match self.objects[target.0].kind {
            ObjectKind::DomNode(node) => Some(node),
            _ => None,
        };
        let mut slot_roots = Vec::new();
        let skip_load = super::is_ascii(name.units(), "load");
        while let Some(node) = current {
            if node == Document::ROOT && skip_load {
                break;
            }
            if let Some(host) = self.shadow_host_of(node) {
                // A light-tree target returns through its host unchanged. Events
                // originating in the shadow tree stop at the root unless composed.
                self.charge(1)?;
                let root_object = self.dom_wrapper(node)?;
                if path.last() != Some(&root_object) {
                    path.push(root_object);
                    retarget.push(*retarget.last().unwrap());
                }
                let from_slot = slot_roots.last() == Some(&node);
                if from_slot {
                    slot_roots.pop();
                } else if !composed {
                    break;
                }
                let host_object = self.dom_wrapper(host)?;
                path.push(host_object);
                retarget.push(if from_slot {
                    *retarget.last().unwrap()
                } else {
                    host_object
                });
                current = Some(host);
                continue;
            }
            if let Some((slot, root)) = self.dom.as_ref().unwrap().assigned_slot(node, false) {
                self.charge(1)?;
                slot_roots.push(root);
                path.push(self.dom_wrapper(slot)?);
                retarget.push(*retarget.last().unwrap());
                current = Some(slot);
                continue;
            }
            match self.dom.as_ref().unwrap().document.dom_parent(node) {
                Some(parent) if self.shadow_host_of(parent).is_some() => {
                    // The shadow boundary branch records the root and its host.
                    self.charge(1)?;
                    current = Some(parent);
                }
                Some(parent) => {
                    self.charge(1)?;
                    path.push(self.dom_wrapper(parent)?);
                    retarget.push(*retarget.last().unwrap());
                    current = Some(parent);
                }
                None => {
                    if node == Document::ROOT && !skip_load {
                        path.push(ObjectId::GLOBAL);
                        retarget.push(*retarget.last().unwrap());
                    }
                    break;
                }
            }
        }
        let state = self.event_state_mut(event);
        state.target = Some(target);
        state.path.clone_from(&path);
        state.retarget.clone_from(&retarget);
        let result = (|| {
            for (capture, positions) in [
                (true, 0..path.len()),
                (false, 0..if bubbles { path.len() } else { 1 }),
            ] {
                for index in positions {
                    if self.event_state(event).stopped {
                        break;
                    }
                    let index = if capture {
                        path.len() - index - 1
                    } else {
                        index
                    };
                    let current = path[index];
                    let state = self.event_state_mut(event);
                    state.current = Some(current);
                    state.phase = if index == 0 {
                        2
                    } else if capture {
                        1
                    } else {
                        3
                    };
                    self.invoke_event(event, current, &name, capture, host)?;
                }
            }
            Ok(!self.event_state(event).prevented)
        })();
        let state = self.event_state_mut(event);
        state.phase = 0;
        state.current = None;
        state.stopped = false;
        state.immediate = false;
        state.path.clear();
        state.retarget.clear();
        result
    }

    fn invoke_event(
        &mut self,
        event: ObjectId,
        current: ObjectId,
        name: &JsString,
        capture: bool,
        host: bool,
    ) -> RuntimeResult<()> {
        let listeners = self.event_registry().at(name, current);
        let count = listeners.map_or(0, IndexMap::len);
        self.charge(1 + count)?;
        let listeners = self
            .event_registry()
            .at(name, current)
            .map(|listeners| {
                listeners
                    .iter()
                    .filter(|((_, mode), _)| *mode == capture)
                    .map(|(key, listener)| (*key, *listener))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for (key, listener) in listeners {
            let events = self.event_registry_mut();
            if !events
                .at(name, current)
                .and_then(|items| items.get(&key))
                .is_some_and(|item| item.id == listener.id)
            {
                continue;
            }
            if listener.once {
                let count = events.at(name, current).map_or(0, IndexMap::len);
                self.charge(count)?;
                self.remove_event_listener(current, name, key);
            }
            let callback = Value::Object(key.0);
            self.event_state_mut(event).passive = listener.passive;
            let previous = self.event_registry_mut().current.replace(event);
            let result = if self.callable(&callback) {
                self.call(callback, Value::Object(current), vec![Value::Object(event)])
            } else {
                self.read_property(&callback, &"handleEvent".into())
                    .and_then(|method| self.call(method, callback, vec![Value::Object(event)]))
            };
            self.event_registry_mut().current = previous;
            self.event_state_mut(event).passive = false;
            if result.is_err() {
                self.event_state_mut(event).listener_failed = true;
            }
            self.finish_event_callback(result, host)?;
            if self.event_state(event).immediate {
                return Ok(());
            }
        }
        if !capture {
            let handler = self.event_handler(current, name);
            if self.callable(&handler) {
                let previous = self.event_registry_mut().current.replace(event);
                let error = current == ObjectId::GLOBAL && super::is_ascii(name.units(), "error");
                let error_fields = self.event_state(event).error.as_ref().filter(|_| error);
                let legacy = error_fields.is_some();
                let arguments = error_fields
                    .map_or_else(|| vec![Value::Object(event)], |fields| fields.to_vec());
                let result = self.call(handler, Value::Object(current), arguments);
                self.event_registry_mut().current = previous;
                // For ordinary on* handlers, a literal false cancels
                // the default action. Window.onerror uses the reverse.
                if matches!(result, Ok(Value::Boolean(cancel)) if cancel == legacy)
                    || (super::is_ascii(name.units(), "beforeunload")
                        && result.as_ref().is_ok_and(|value| !value.nullish()))
                {
                    self.event_state_mut(event).prevent();
                }
                if result.is_err() {
                    self.event_state_mut(event).listener_failed = true;
                }
                self.finish_event_callback(result, host)?;
            }
        }
        Ok(())
    }

    fn finish_event_callback(
        &mut self,
        result: RuntimeResult<Value>,
        host: bool,
    ) -> RuntimeResult<()> {
        if let Err(fault) = result {
            if matches!(&fault, Fault::Error(error) if error.kind == ErrorKind::Limit) {
                return Err(fault);
            }
            self.report_event_error(fault);
        }
        if host {
            let errors = self.microtask_checkpoint();
            self.report_event_errors(errors);
        }
        Ok(())
    }

    fn report_event_error(&mut self, fault: Fault) {
        if self.dom.is_some() {
            if let Err(error) = self.report_page_result(Err(fault), None) {
                self.report_event_errors(vec![error]);
            }
        } else {
            let error = self.public_error(fault);
            self.report_event_errors(vec![error]);
        }
    }

    fn report_event_errors(&mut self, errors: Vec<Error>) {
        if let Some(dom) = &mut self.dom {
            dom.errors.extend(errors);
        } else {
            self.workers.report_errors(errors);
        }
    }

    fn report_script_exception(&mut self, value: Value) -> RuntimeResult<()> {
        let error = self.public_error(Fault::Throw(value.clone()));
        let location = self
            .dom
            .as_ref()
            .map(|dom| dom.location.clone())
            .or_else(|| self.worker_base_url());
        let url = location.as_ref().map_or("", |url| url.as_str());
        if self.dispatch_script_error(value, &format!("Uncaught {}", error.message), url)? {
            self.report_event_errors(vec![error]);
        }
        Ok(())
    }

    pub(super) fn dispatch_script_error(
        &mut self,
        value: Value,
        message: &str,
        filename: &str,
    ) -> RuntimeResult<bool> {
        let global = ObjectId::GLOBAL;
        if self.event_registry().reporting_error || !self.has_event_subscription(global, "error") {
            return Ok(true);
        }
        let event = self.new_event(Interface::ErrorEvent, "error".into())?;
        let state = self.event_state_mut(event);
        state.cancelable = true;
        state.trusted = true;
        state.error = Some(Box::new([
            Value::String(message.into()),
            Value::String(filename.into()),
            Value::Number(0.0),
            Value::Number(0.0),
            value,
        ]));
        self.event_registry_mut().reporting_error = true;
        let result = self.dispatch(global, event, false);
        self.event_registry_mut().reporting_error = false;
        result
    }
}

impl Events {
    pub(super) fn trace_roots(&self, mark: &mut super::gc::Mark) {
        for id in [
            self.target_prototype,
            self.event_prototype,
            self.custom_prototype,
            self.ui_prototype,
            self.mouse_prototype,
            self.error_prototype,
            self.message_prototype,
            self.media_prototype,
            self.close_prototype,
            self.storage_prototype,
            self.animation_event_prototype,
            self.transition_prototype,
            self.page_transition_prototype,
            self.touch_prototype,
            self.keyboard_prototype,
            self.input_prototype,
            self.focus_prototype,
            self.composition_prototype,
            self.pointer_prototype,
            self.wheel_prototype,
            self.drag_prototype,
            self.toggle_prototype,
            self.clipboard_prototype,
            self.rejection_prototype,
            self.hash_prototype,
            self.pop_state_prototype,
            self.submit_prototype,
            self.progress_prototype,
            self.trusted_getter,
        ] {
            mark.object(id);
        }
        if let Some(current) = self.current {
            mark.object(current);
        }
    }

    /// Listeners are reachable only through a reachable target. Collected once
    /// per GC cycle so per-object tracing stays O(1).
    pub(super) fn collect_listeners(
        &self,
    ) -> crate::hash::HashMap<ObjectId, Vec<(ObjectId, Option<ObjectId>)>> {
        let mut collected: crate::hash::HashMap<ObjectId, Vec<(ObjectId, Option<ObjectId>)>> =
            crate::hash::HashMap::default();
        for targets in self.listeners.values() {
            for (&target, listeners) in targets {
                let entry = collected.entry(target).or_default();
                for ((callback, _), listener) in listeners {
                    entry.push((*callback, listener.signal));
                }
            }
        }
        collected
    }

    pub(super) fn has_listener(&self, name: &JsString, target: ObjectId) -> bool {
        self.at(name, target)
            .is_some_and(|listeners| !listeners.is_empty())
    }

    pub(super) fn sweep_listeners(&mut self, live: &[bool]) {
        self.listeners.retain(|_, targets| {
            targets.retain(|target, _| live[target.0]);
            !targets.is_empty()
        });
    }

    fn at(&self, name: &JsString, target: ObjectId) -> Option<&TargetListeners> {
        self.listeners.get(name)?.get(&target)
    }

    fn remove(
        &mut self,
        name: &JsString,
        target: ObjectId,
        key: (ObjectId, bool),
    ) -> Option<Listener> {
        let targets = self.listeners.get_mut(name)?;
        let items = targets.get_mut(&target)?;
        let removed = items.shift_remove(&key);
        if items.is_empty() {
            targets.remove(&target);
        }
        if targets.is_empty() {
            self.listeners.remove(name);
        }
        removed
    }
}

impl Event {
    fn prevent(&mut self) {
        if self.cancelable && !self.passive {
            self.prevented = true;
        }
    }

    fn field(&self, field: Field) -> RuntimeResult<Value> {
        Ok(match field {
            Field::Type => Value::String(self.name.clone()),
            Field::Target => {
                let target = self
                    .current
                    .and_then(|current| self.path.iter().position(|entry| *entry == current))
                    .and_then(|index| self.retarget.get(index).copied())
                    .or(self.target);
                target.map_or(Value::Null, Value::Object)
            }
            Field::Current => self.current.map_or(Value::Null, Value::Object),
            Field::Phase => Value::Number(f64::from(self.phase)),
            Field::Bubbles => Value::Boolean(self.bubbles),
            Field::Cancelable => Value::Boolean(self.cancelable),
            Field::Composed => Value::Boolean(self.composed),
            Field::Prevented => Value::Boolean(self.prevented),
            Field::Trusted => Value::Boolean(self.trusted),
            Field::Timestamp => Value::Number(self.timestamp),
            Field::CancelBubble => Value::Boolean(self.stopped),
            Field::ReturnValue => Value::Boolean(!self.prevented),
            Field::ErrorField(index) if self.error.is_some() => {
                self.error.as_ref().unwrap()[index].clone()
            }
            Field::Detail
                if matches!(self.interface, Interface::CustomEvent) || self.interface.is_ui() =>
            {
                self.detail.clone()
            }
            Field::View if self.interface.is_ui() => self.view.clone(),
            Field::Media if matches!(self.interface, Interface::MediaQueryListEvent) => {
                Value::String(self.media.clone())
            }
            Field::Matches if matches!(self.interface, Interface::MediaQueryListEvent) => {
                Value::Boolean(self.matches)
            }
            _ => return Err(Error::new(ErrorKind::Type, "invalid event receiver").into()),
        })
    }
}

#[derive(Default)]
struct ListenerOptions {
    signal: Option<ObjectId>,
    capture: bool,
    once: bool,
    passive: bool,
}

fn missing_arguments() -> Error {
    Error::new(ErrorKind::Type, "missing event argument")
}

fn extra_default(name: &str) -> Value {
    match name {
        "key" | "code" | "inputType" | "pointerType" | "oldURL" | "newURL" => {
            Value::String("".into())
        }
        "repeat" | "isComposing" | "ctrlKey" | "shiftKey" | "altKey" | "metaKey" | "isPrimary"
        | "lengthComputable" => Value::Boolean(false),
        "data" | "dataTransfer" | "relatedTarget" | "state" | "submitter" => Value::Null,
        _ => Value::Number(0.0),
    }
}
