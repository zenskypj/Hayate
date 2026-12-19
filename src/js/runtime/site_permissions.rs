use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::browser::permissions::{
    Decision, Kind, Operation, Position, Request, Result as Outcome, secure_origin,
};

use super::{Error, ErrorKind, ObjectId, Realm, RuntimeResult, Value, dom::ScriptPage};

const MAX_PENDING: usize = 24;
const WATCH_INTERVAL: Duration = Duration::from_secs(30);

enum Pending {
    Query(Kind, ObjectId),
    Notifications(ObjectId, Value),
    Notify(ObjectId),
    Clipboard(ObjectId),
    Capture(ObjectId),
    StopCapture,
    Location {
        success: Value,
        error: Value,
        watch: Option<u64>,
    },
}

struct Watch {
    success: Value,
    error: Value,
    precise: bool,
    timeout_ms: u32,
    next: Option<Instant>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) enabled: bool,
    pub(super) blocked: Vec<Kind>,
    next_id: u64,
    gesture: Option<Instant>,
    decisions: HashMap<Kind, Decision>,
    statuses: Vec<(Kind, ObjectId)>,
    requests: Vec<Request>,
    pending: HashMap<u64, Pending>,
    watches: HashMap<u64, Watch>,
}

impl State {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for (_, status) in &self.statuses {
            mark.object(*status);
        }
        for pending in self.pending.values() {
            match pending {
                Pending::Query(_, id)
                | Pending::Notify(id)
                | Pending::Clipboard(id)
                | Pending::Capture(id) => mark.object(*id),
                Pending::Notifications(id, callback) => {
                    mark.object(*id);
                    mark.value(callback);
                }
                Pending::StopCapture => {}
                Pending::Location { success, error, .. } => {
                    mark.value(success);
                    mark.value(error);
                }
            }
        }
        for watch in self.watches.values() {
            mark.value(&watch.success);
            mark.value(&watch.error);
        }
    }

    fn sequence(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

impl ScriptPage {
    #[cfg(all(test, any(target_os = "linux", windows)))]
    pub(in crate::js::runtime) fn enable_test_capture(&mut self) {
        self.realm.site_permissions.enabled = true;
    }

    pub(crate) fn has_site_permission_requests(&self) -> bool {
        !self.realm.site_permissions.requests.is_empty()
    }
    pub(crate) fn take_site_permission_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.realm.site_permissions.requests)
    }

    pub(crate) fn resolve_site_permission(&mut self, id: u64, outcome: Outcome) {
        self.run_permission_job(|realm| realm.resolve_site_permission(id, outcome));
    }

    pub(crate) fn set_site_permissions(&mut self, decisions: Vec<(Kind, Decision)>) {
        if !self.realm.site_permissions.enabled {
            return;
        }
        self.run_permission_job(|realm| {
            for (kind, decision) in decisions {
                realm.change_permission(kind, decision)?;
            }
            Ok(())
        });
    }

    pub(super) fn run_permission_job(
        &mut self,
        action: impl FnOnce(&mut Realm) -> RuntimeResult<()>,
    ) {
        self.realm.reset_budget();
        if let Err(fault) = action(&mut self.realm) {
            let error = self.realm.public_error(fault);
            self.realm.dom.as_mut().unwrap().errors.push(error);
        }
        let errors = self.realm.microtask_checkpoint();
        self.realm.dom.as_mut().unwrap().errors.extend(errors);
    }

    pub(crate) fn site_permission_delay(&self) -> Option<Duration> {
        self.realm
            .site_permissions
            .watches
            .values()
            .filter_map(|watch| watch.next)
            .min()
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    pub(crate) fn poll_site_permissions(&mut self) {
        let now = Instant::now();
        let ready = self
            .realm
            .site_permissions
            .watches
            .iter()
            .filter_map(|(&id, watch)| watch.next.is_some_and(|next| next <= now).then_some(id))
            .collect::<Vec<_>>();
        for id in ready {
            if self.realm.site_permissions.pending.len() >= MAX_PENDING {
                break;
            }
            let watch = self.realm.site_permissions.watches.get_mut(&id).unwrap();
            watch.next = None;
            let (success, error, precise, timeout_ms) = (
                watch.success.clone(),
                watch.error.clone(),
                watch.precise,
                watch.timeout_ms,
            );
            self.realm.queue_permission(
                Operation::Locate {
                    precise,
                    timeout_ms,
                },
                Pending::Location {
                    success,
                    error,
                    watch: Some(id),
                },
            );
        }
    }
}

impl Realm {
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn rtc_trusted_activation(&self) -> bool {
        self.site_permissions
            .gesture
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
    }
    pub(super) fn activate_site_permissions(&mut self) {
        self.site_permissions.gesture = Some(Instant::now());
    }

    fn permission_context(&self) -> bool {
        self.site_permissions.enabled
            && self
                .dom
                .as_ref()
                .and_then(|dom| secure_origin(&dom.location))
                .is_some()
    }

    fn queue_permission(&mut self, operation: Operation, pending: Pending) -> bool {
        if !self.permission_context()
            || self.site_permissions.blocked.contains(&operation.kind())
            || matches!(&operation, Operation::Capture(request) if request.kinds().any(|kind| self.site_permissions.blocked.contains(&kind)))
            || self.site_permissions.pending.len() >= MAX_PENDING
        {
            return false;
        }
        let id = self.site_permissions.sequence();
        self.site_permissions
            .requests
            .push(Request { id, operation });
        self.site_permissions.pending.insert(id, pending);
        true
    }

    pub(super) fn notification_decision(&self) -> Decision {
        if !self.site_permissions.enabled {
            return Decision::Ask;
        }
        if !self.permission_context()
            || self.site_permissions.blocked.contains(&Kind::Notifications)
        {
            return Decision::Block;
        }
        self.site_permissions
            .decisions
            .get(&Kind::Notifications)
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn request_notifications(&mut self, callback: Value) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        if !self.queue_permission(
            Operation::AskNotifications,
            Pending::Notifications(promise, callback.clone()),
        ) {
            self.finish_notifications(promise, callback, self.notification_decision())?;
        }
        Ok(Value::Object(promise))
    }

    fn finish_notifications(
        &mut self,
        id: ObjectId,
        callback: Value,
        decision: Decision,
    ) -> RuntimeResult<()> {
        let value = Value::String(decision.notification().into());
        self.settle(id, value.clone(), false);
        if self.callable(&callback) {
            self.host_promise_then(value, callback)?;
        }
        Ok(())
    }

    pub(super) fn notify_site(
        &mut self,
        id: ObjectId,
        title: Value,
        body: Value,
    ) -> RuntimeResult<()> {
        let title = self
            .as_string(title)?
            .to_string_lossy()
            .chars()
            .take(160)
            .collect();
        let body = self
            .as_string(body)?
            .to_string_lossy()
            .chars()
            .take(400)
            .collect();
        if !self.queue_permission(Operation::Notify { title, body }, Pending::Notify(id)) {
            self.fire_event(id, "error", false, None, &[], true);
        }
        Ok(())
    }

    pub(super) fn query_permission(&mut self, name: &str) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let kind = Kind::ALL.into_iter().find(|kind| kind.name() == name);
        if let Some(kind) = kind
            && kind.supported()
            && self.queue_permission(Operation::Query(kind), Pending::Query(kind, promise))
        {
            return Ok(Value::Object(promise));
        }
        let status = self.permission_status(name, Decision::Block)?;
        self.settle(promise, Value::Object(status), false);
        Ok(Value::Object(promise))
    }

    fn permission_status(&mut self, name: &str, decision: Decision) -> RuntimeResult<ObjectId> {
        let status = self.object(super::ObjectKind::EventTarget)?;
        self.objects[status.0].prototype = self.dom.as_ref().map(|dom| dom.events.target_prototype);
        self.symbol_property(
            status,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("PermissionStatus".into()),
            super::properties::Attributes::data(false, false, true),
        );
        for (key, value) in [
            ("name", Value::String(name.into())),
            ("state", Value::String(decision.state().into())),
            ("onchange", Value::Null),
        ] {
            self.set_property(status, key.into(), value)?;
        }
        Ok(status)
    }

    fn change_permission(&mut self, kind: Kind, decision: Decision) -> RuntimeResult<()> {
        let decision = if self.site_permissions.blocked.contains(&kind) {
            Decision::Block
        } else {
            decision
        };
        if self.site_permissions.decisions.insert(kind, decision) == Some(decision) {
            return Ok(());
        }
        let ids = self
            .site_permissions
            .statuses
            .iter()
            .filter_map(|&(entry, id)| (entry == kind).then_some(id))
            .collect::<Vec<_>>();
        for id in ids {
            self.set_property(id, "state".into(), Value::String(decision.state().into()))?;
            self.fire_event(id, "change", false, None, &[], true);
        }
        Ok(())
    }

    pub(super) fn clipboard_site(&mut self, operation: Operation) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        let activated = self
            .site_permissions
            .gesture
            .is_some_and(|when| when.elapsed() < Duration::from_secs(5));
        if !activated || !self.queue_permission(operation, Pending::Clipboard(promise)) {
            self.reject_clipboard(promise)?;
        }
        Ok(Value::Object(promise))
    }

    pub(super) fn capture_display(&mut self, constraints: Value) -> RuntimeResult<Value> {
        if !constraints.nullish() {
            if !matches!(constraints, Value::Object(_)) {
                return self.fail_capture("TypeError", "Invalid display constraints");
            }
            let video = self.read_property(&constraints, &"video".into())?;
            if matches!(video, Value::Boolean(false)) {
                return self.fail_capture("TypeError", "Display capture requires video");
            }
        }
        if !Kind::Display.supported() {
            return self.fail_capture("NotSupportedError", "Display capture unavailable");
        }
        if !self.permission_context() || self.site_permissions.blocked.contains(&Kind::Display) {
            return self.fail_capture("NotAllowedError", "Display capture not permitted");
        }
        if !self
            .site_permissions
            .gesture
            .take()
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return self.fail_capture(
                "InvalidStateError",
                "Display capture requires a user action",
            );
        }
        let id = self.host_promise()?;
        if !self.queue_permission(Operation::Display, Pending::Capture(id)) {
            self.reject_capture(id, "NotAllowedError", "Display capture denied")?;
        }
        Ok(Value::Object(id))
    }

    pub(super) fn capture_site(&mut self, constraints: Value) -> RuntimeResult<Value> {
        use crate::browser::permissions::CaptureRequest;
        if !matches!(constraints, Value::Object(_)) {
            return self.fail_capture("TypeError", "Media stream constraints are required");
        }
        let audio = self.read_property(&constraints, &"audio".into())?.truthy();
        let video = self.read_property(&constraints, &"video".into())?.truthy();
        if !audio && !video {
            return self.fail_capture("TypeError", "An audio or video track must be requested");
        }
        let request = CaptureRequest { audio, video };
        if request.kinds().any(|kind| !kind.supported()) {
            return self.fail_capture(
                "NotSupportedError",
                "Media capture is unavailable on this platform",
            );
        }
        let id = self.host_promise()?;
        if !self.queue_permission(Operation::Capture(request), Pending::Capture(id)) {
            self.reject_capture(id, "NotAllowedError", "Media capture was not allowed")?;
        }
        Ok(Value::Object(id))
    }

    fn fail_capture(&mut self, name: &str, message: &str) -> RuntimeResult<Value> {
        let promise = self.host_promise()?;
        self.reject_capture(promise, name, message)?;
        Ok(Value::Object(promise))
    }

    fn reject_capture(
        &mut self,
        promise: ObjectId,
        name: &str,
        message: &str,
    ) -> RuntimeResult<()> {
        let error = self.dom_exception(name.into(), message.into())?;
        self.settle(promise, error, true);
        Ok(())
    }

    pub(super) fn stop_device_capture(&mut self, track: u64, kind: Kind) {
        // Stopping a live track must also work when camera access is blocked
        // or all permission request slots are occupied.
        let id = self.site_permissions.sequence();
        self.site_permissions.requests.push(Request {
            id,
            operation: Operation::StopCapture { track, kind },
        });
        self.site_permissions
            .pending
            .insert(id, Pending::StopCapture);
    }

    fn reject_clipboard(&mut self, id: ObjectId) -> RuntimeResult<()> {
        let error = self.dom_exception(
            "NotAllowedError".into(),
            "Clipboard access was not allowed".into(),
        )?;
        self.settle(id, error, true);
        Ok(())
    }

    pub(super) fn locate_site(
        &mut self,
        callbacks: [Value; 2],
        options: Value,
        watch: bool,
    ) -> RuntimeResult<Value> {
        let [success, error] = callbacks;
        if !self.callable(&success) {
            return Err(
                Error::new(ErrorKind::Type, "Geolocation requires a success callback").into(),
            );
        }
        let (precise, timeout_ms) = if matches!(options, Value::Object(_)) {
            let precise = self
                .read_property(&options, &"enableHighAccuracy".into())?
                .truthy();
            let timeout = self.read_property(&options, &"timeout".into())?;
            let timeout = if timeout == Value::Undefined {
                25_000
            } else {
                self.as_number(timeout)?.clamp(0.0, 25_000.0) as u32
            };
            (precise, timeout)
        } else {
            (false, 25_000)
        };
        let mut watch_id = None;
        if watch && self.permission_context() && self.site_permissions.watches.len() < 4 {
            let id = self.site_permissions.sequence();
            self.site_permissions.watches.insert(
                id,
                Watch {
                    success: success.clone(),
                    error: error.clone(),
                    precise,
                    timeout_ms,
                    next: None,
                },
            );
            watch_id = Some(id);
        }
        let pending = Pending::Location {
            success,
            error: error.clone(),
            watch: watch_id,
        };
        if !Kind::Location.supported()
            || (watch && watch_id.is_none())
            || !self.queue_permission(
                Operation::Locate {
                    precise,
                    timeout_ms,
                },
                pending,
            )
        {
            if let Some(id) = watch_id.take() {
                self.site_permissions.watches.remove(&id);
            }
            let code = if self.permission_context()
                && !self.site_permissions.blocked.contains(&Kind::Location)
            {
                2
            } else {
                1
            };
            self.location_error(error, code)?;
        }
        Ok(watch_id.map_or(Value::Undefined, |id| Value::Number(id as f64)))
    }

    pub(super) fn stop_site_watch(&mut self, id: Value) -> RuntimeResult<Value> {
        let id = self.as_number(id)? as u64;
        self.site_permissions.watches.remove(&id);
        self.site_permissions.pending.retain(|_, pending| {
            !matches!(pending, Pending::Location { watch: Some(watch), .. } if *watch == id)
        });
        self.site_permissions
            .requests
            .retain(|request| self.site_permissions.pending.contains_key(&request.id));
        Ok(Value::Undefined)
    }

    fn location_error(&mut self, callback: Value, code: u32) -> RuntimeResult<()> {
        if !self.callable(&callback) {
            return Ok(());
        }
        let error = self.object(super::ObjectKind::Ordinary)?;
        let message = match code {
            1 => "Location access denied",
            3 => "Location request timed out",
            _ => "Location provider unavailable",
        };
        for (key, value) in [
            ("code", Value::Number(f64::from(code))),
            ("message", Value::String(message.into())),
            ("PERMISSION_DENIED", Value::Number(1.0)),
            ("POSITION_UNAVAILABLE", Value::Number(2.0)),
            ("TIMEOUT", Value::Number(3.0)),
        ] {
            self.set_property(error, key.into(), value)?;
        }
        self.host_promise_then(Value::Object(error), callback)?;
        Ok(())
    }

    fn position(&mut self, value: Position) -> RuntimeResult<Value> {
        let coords = self.object(super::ObjectKind::Ordinary)?;
        for (key, field) in [
            ("latitude", Value::Number(value.latitude)),
            ("longitude", Value::Number(value.longitude)),
            ("accuracy", Value::Number(value.accuracy)),
            ("altitude", Value::Null),
            ("altitudeAccuracy", Value::Null),
            ("heading", Value::Null),
            ("speed", Value::Null),
        ] {
            self.set_property(coords, key.into(), field)?;
        }
        let position = self.object(super::ObjectKind::Ordinary)?;
        self.set_property(position, "coords".into(), Value::Object(coords))?;
        self.set_property(position, "timestamp".into(), Value::Number(value.timestamp))?;
        Ok(Value::Object(position))
    }

    fn resolve_site_permission(&mut self, id: u64, outcome: Outcome) -> RuntimeResult<()> {
        let Some(pending) = self.site_permissions.pending.remove(&id) else {
            return Ok(());
        };
        let decision = match &outcome {
            Outcome::Decision(decision) => *decision,
            _ => Decision::Block,
        };
        match pending {
            Pending::Query(kind, id) => {
                self.change_permission(kind, decision)?;
                let status = self.permission_status(kind.name(), decision)?;
                if self.site_permissions.statuses.len() < 64 {
                    self.site_permissions.statuses.push((kind, status));
                }
                self.settle(id, Value::Object(status), false);
            }
            Pending::Notifications(id, callback) => {
                self.change_permission(Kind::Notifications, decision)?;
                self.finish_notifications(id, callback, decision)?;
            }
            Pending::Notify(id) => {
                let event = if matches!(outcome, Outcome::Complete) {
                    "show"
                } else {
                    "error"
                };
                self.fire_event(id, event, false, None, &[], true);
            }
            Pending::Capture(id) => match outcome {
                Outcome::Captured { track, request } => {
                    let stream = self.new_capture_stream(track, request, false)?;
                    self.settle(id, stream, false);
                }
                Outcome::Display { track } => {
                    let stream = self.new_capture_stream(
                        track,
                        crate::browser::permissions::CaptureRequest {
                            video: true,
                            audio: false,
                        },
                        true,
                    )?;
                    self.settle(id, stream, false);
                }
                Outcome::Denied => {
                    self.reject_capture(id, "NotAllowedError", "Media capture was not allowed")?
                }
                Outcome::DeviceNotFound => self.reject_capture(
                    id,
                    "NotFoundError",
                    "No matching capture device was found",
                )?,
                _ => self.reject_capture(
                    id,
                    "NotReadableError",
                    "The capture device could not be opened",
                )?,
            },
            Pending::StopCapture => {}
            Pending::Clipboard(id) => match outcome {
                Outcome::Text(text) => self.settle(id, Value::String(text.as_str().into()), false),
                Outcome::Complete => self.settle(id, Value::Undefined, false),
                _ => self.reject_clipboard(id)?,
            },
            Pending::Location {
                success,
                error,
                watch,
            } => {
                if let Some(id) = watch {
                    if matches!(outcome, Outcome::Denied) {
                        self.site_permissions.watches.remove(&id);
                    } else if let Some(watch) = self.site_permissions.watches.get_mut(&id) {
                        watch.next = Some(Instant::now() + WATCH_INTERVAL);
                    }
                }
                match outcome {
                    Outcome::Position(value) => {
                        let position = self.position(value)?;
                        self.host_promise_then(position, success)?;
                    }
                    Outcome::Denied => self.location_error(error, 1)?,
                    Outcome::Timeout => self.location_error(error, 3)?,
                    _ => self.location_error(error, 2)?,
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::Limits;

    fn page() -> ScriptPage {
        let mut page = ScriptPage::parse("<button>test</button>", Limits::default());
        page.set_location(&url::Url::parse("https://example.test/").unwrap());
        page.realm.site_permissions.enabled = true;
        page
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn display_capture_requires_a_fresh_gesture_and_never_grants_camera_or_audio() {
        let mut page = page();
        page.realm.site_permissions.blocked.push(Kind::Camera);
        page.evaluate(
            r#"
            var failure='', track;
            function share() {
                navigator.mediaDevices.getDisplayMedia({audio:true}).then(stream => {
                    if(stream.getAudioTracks().length) throw Error('unexpected audio');
                    track=stream.getVideoTracks()[0];
                }, e=>failure=e.name);
            }
            share();
        "#,
        )
        .unwrap();
        assert!(page.take_site_permission_requests().is_empty());
        assert_eq!(
            page.evaluate("failure==='InvalidStateError'").unwrap(),
            Value::Boolean(true)
        );
        page.realm.activate_site_permissions();
        page.evaluate("share();share()").unwrap();
        let requests = page.take_site_permission_requests();
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0].operation, Operation::Display));
        let id = requests[0].id;
        page.resolve_site_permission(id, Outcome::Display { track: id });
        assert_eq!(page.evaluate("track.kind==='video' && track.label==='Screen' && track.getSettings().displaySurface==='monitor'").unwrap(),Value::Boolean(true));
        page.evaluate("track.stop();share()").unwrap();
        let requests = page.take_site_permission_requests();
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0].operation, Operation::StopCapture{track,..} if track==id));
        assert_eq!(
            page.evaluate("track.readyState==='ended'").unwrap(),
            Value::Boolean(true)
        );
        page.realm.activate_site_permissions();
        page.realm.site_permissions.blocked.push(Kind::Display);
        page.evaluate("share()").unwrap();
        assert!(page.take_site_permission_requests().is_empty());
        assert_eq!(
            page.evaluate("failure==='NotAllowedError'").unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn permissions_use_browser_decisions_and_deliver_change_events() {
        let mut page = page();
        page.evaluate(r#"
            var result = "";
            navigator.permissions.query({name:"notifications"}).then(status => {
                result = status.state;
                status.addEventListener("change", event => { result += ":" + event.type + ":" + status.state; });
            });
        "#).unwrap();
        let request = page.take_site_permission_requests().pop().unwrap();
        assert!(matches!(
            request.operation,
            Operation::Query(Kind::Notifications)
        ));
        page.resolve_site_permission(request.id, Outcome::Decision(Decision::Ask));
        page.set_site_permissions(vec![(Kind::Notifications, Decision::Allow)]);
        assert_eq!(
            page.evaluate("result + ':' + Notification.permission")
                .unwrap(),
            Value::String("prompt:change:granted:granted".into())
        );
        page.evaluate("new Notification('Title', {body:'Body'});")
            .unwrap();
        let request = page.take_site_permission_requests().pop().unwrap();
        assert!(
            matches!(request.operation, Operation::Notify { title, body } if title == "Title" && body == "Body")
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn location_and_clipboard_only_go_through_the_browser_broker() {
        let mut page = page();
        page.evaluate(r#"
            var locationResult = "", clipboard = "";
            navigator.geolocation.getCurrentPosition(position => { locationResult = position.coords.latitude + ":" + position.coords.accuracy; });
            navigator.clipboard.readText().catch(error => { clipboard = error.name; });
        "#).unwrap();
        let requests = page.take_site_permission_requests();
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0].operation, Operation::Locate { .. }));
        page.resolve_site_permission(
            requests[0].id,
            Outcome::Position(Position {
                latitude: 42.0,
                longitude: 13.0,
                accuracy: 150.0,
                timestamp: 12.0,
            }),
        );
        assert_eq!(
            page.evaluate("locationResult + ':' + clipboard").unwrap(),
            Value::String("42:150:NotAllowedError".into())
        );
        page.realm.activate_site_permissions();
        page.evaluate("navigator.clipboard.readText().then(text => { clipboard = text; });")
            .unwrap();
        let request = page.take_site_permission_requests().pop().unwrap();
        assert!(matches!(request.operation, Operation::ClipboardRead));
        page.resolve_site_permission(request.id, Outcome::Text("sample".into()));
        assert_eq!(
            page.evaluate("clipboard").unwrap(),
            Value::String("sample".into())
        );

        page.realm.site_permissions.blocked.push(Kind::Location);
        page.evaluate("navigator.permissions.query({name:'geolocation'}).then(status => { locationResult = status.state; });").unwrap();
        assert!(page.take_site_permission_requests().is_empty());
        assert_eq!(
            page.evaluate("locationResult").unwrap(),
            Value::String("denied".into())
        );
    }
}
