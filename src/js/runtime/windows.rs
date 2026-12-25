mod blank;
mod same_origin;

use crate::hash::HashMap;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
};

use url::{Origin, Url};

use crate::html::{Document, NodeId, forms};

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, ScriptPage, Value,
    properties::Attributes,
    worker::{MAX_BYTES, Packet},
};

pub(super) const MAX_QUEUED_MESSAGES: usize = 32;

type Endpoint = Arc<Mutex<Mailbox>>;
type WindowRef = Weak<Mutex<Mailbox>>;

#[derive(Clone, Copy, Debug)]
pub(super) struct TransferredPort {
    pub endpoint: u64,
    pub peer: u64,
}

struct Message {
    sequence: u64,
    target_origin: Option<Origin>,
    origin: Origin,
    source: WindowRef,
    data: Packet,
    ports: Vec<TransferredPort>,
}

pub(super) struct PortMessage {
    pub sequence: u64,
    pub endpoint: u64,
    pub data: Packet,
    pub ports: Vec<TransferredPort>,
    pub source: WindowRef,
}

pub(super) struct Mailbox {
    children: Vec<(String, WindowRef)>,
    origin: Origin,
    pub(super) active: bool,
    sequence: u64,
    queue: VecDeque<Message>,
    pub(super) port_queue: VecDeque<PortMessage>,
}

impl Mailbox {
    /// Stamps a message so that window messages and port messages share one
    /// arrival order: a port transferred by `postMessage` must be delivered
    /// before anything posted on it afterwards.
    pub(super) fn stamp(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }
}

impl Default for Mailbox {
    fn default() -> Self {
        Self {
            origin: Url::parse("about:blank").unwrap().origin(),
            active: false,
            children: Vec::new(),
            sequence: 0,
            queue: VecDeque::new(),
            port_queue: VecDeque::new(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct FrameWindow {
    name: String,
    endpoint: Endpoint,
    parent: WindowRef,
    top: WindowRef,
}

#[derive(Default)]
struct Child {
    binding: same_origin::Binding,
    endpoint: Endpoint,
    blank_document: Option<ObjectId>,
    view: Option<blank::View>,
}

#[derive(Default)]
pub(super) struct Windows {
    access: same_origin::Access,
    pub(super) own: Endpoint,
    top: Option<WindowRef>,
    children: HashMap<NodeId, Child>,
    proxies: HashMap<usize, ObjectId>,
    references: HashMap<ObjectId, WindowRef>,
    blank_documents: HashMap<ObjectId, ObjectId>,
    loads: VecDeque<NodeId>,
    observed: Option<(u64, u64, crate::css::Viewport)>,
    submissions: VecDeque<(NodeId, crate::browser::Submission)>,
}

impl Windows {
    pub(super) fn queue_submission(
        &mut self,
        node: NodeId,
        form: crate::browser::Submission,
    ) -> Result<(), crate::browser::LoadError> {
        // A newer navigation to a frame supersedes an uncommitted navigation.
        self.submissions.retain(|(id, _)| *id != node);
        if self.submissions.len() >= 16 {
            return Err(crate::browser::LoadError::Budget);
        }
        self.loads.retain(|&id| id != node);
        self.submissions.push_back((node, form));
        Ok(())
    }

    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        self.trace_exported(mark);
        for child in self.children.values() {
            if let Some(document) = child.blank_document {
                mark.object(document);
            }
            if let Some(view) = &child.view {
                mark.object(view.proxy);
                if let Some(visual) = view.visual {
                    mark.object(visual);
                }
            }
        }
        for &proxy in self.proxies.values() {
            mark.object(proxy);
        }
        for &window in self.references.keys() {
            mark.object(window);
        }
        for (&window, &document) in &self.blank_documents {
            mark.object(window);
            mark.object(document);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    PostMessage,
    Document,
    Closed,
    ContentWindow,
    ContentDocument,
    Attribute(&'static str, bool),
    Scroll(bool),
}

impl ScriptPage {
    pub(crate) fn sync_frame_names(&mut self, nodes: impl Iterator<Item = NodeId>) {
        let mut entries = Vec::new();
        for node in nodes {
            let name = self
                .document()
                .node(node)
                .attribute("name")
                .unwrap_or_default()
                .to_owned();
            let child = self.realm.windows.children.entry(node).or_default();
            entries.push((name, Arc::downgrade(&child.endpoint)));
        }
        self.realm.windows.own.lock().unwrap().children = entries;
    }

    pub(crate) fn frame_window(&mut self, node: NodeId) -> FrameWindow {
        let parent = Arc::downgrade(&self.realm.windows.own);
        let top = self
            .realm
            .windows
            .top
            .clone()
            .unwrap_or_else(|| parent.clone());
        FrameWindow {
            name: self
                .document()
                .node(node)
                .attribute("name")
                .unwrap_or_default()
                .to_owned(),
            endpoint: Arc::clone(
                &self
                    .realm
                    .windows
                    .children
                    .entry(node)
                    .or_default()
                    .endpoint,
            ),
            parent,
            top,
        }
    }

    pub(crate) fn attach_frame_window(&mut self, frame: FrameWindow, url: &Url, opaque: bool) {
        self.realm.attach_frame_window(frame, url, opaque);
    }

    pub(crate) fn prune_frame_windows(&mut self) {
        let dom = self.realm.dom.as_ref().unwrap();
        self.realm
            .windows
            .children
            .retain(|&node, _| dom.tree_root(node, true) == Document::ROOT);
    }

    pub(crate) fn reset_blank_frame(&mut self, node: NodeId) {
        if let Some(child) = self.realm.windows.children.get_mut(&node) {
            let mut mailbox = child.endpoint.lock().unwrap();
            if mailbox.active {
                *mailbox = Mailbox::default();
                child.blank_document = None;
                child.view = None;
            }
        }
    }

    pub(crate) fn queue_frame_load(&mut self, node: NodeId) {
        if !self
            .realm
            .windows
            .submissions
            .iter()
            .any(|(id, _)| *id == node)
        {
            self.realm.windows.loads.push_back(node);
        }
    }

    pub(crate) fn queue_frame_submission(
        &mut self,
        node: NodeId,
        form: crate::browser::Submission,
    ) -> Result<(), crate::browser::LoadError> {
        self.realm.windows.queue_submission(node, form)
    }

    pub(crate) fn has_frame_submissions(&self) -> bool {
        !self.realm.windows.submissions.is_empty()
    }

    pub(crate) fn take_frame_submission(&mut self) -> Option<(NodeId, crate::browser::Submission)> {
        self.realm.windows.submissions.pop_front()
    }
}

impl Realm {
    pub(super) fn install_window_api(&mut self) {
        self.objects[ObjectId::GLOBAL.0]
            .properties
            .insert("name".into(), Value::String("".into()));
        let post = self.function_builtin("postMessage", 1, Native::Window(Method::PostMessage));
        self.define_global("postMessage", post);
        for (name, absolute) in [("scrollTo", true), ("scrollBy", false), ("scroll", true)] {
            let function = self.function_builtin(name, 2, Native::Window(Method::Scroll(absolute)));
            self.define_global(name, function);
        }
        self.define_global("frames", ObjectId::GLOBAL);
        self.windows.own.lock().unwrap().active = true;
    }

    pub(super) fn install_iframe_accessors(&mut self, prototype: ObjectId) {
        for (name, method) in [
            ("contentWindow", Method::ContentWindow),
            ("contentDocument", Method::ContentDocument),
        ] {
            let getter = self.function_builtin(&format!("get {name}"), 0, Native::Window(method));
            self.objects[prototype.0].descriptors.insert(
                name.into(),
                Attributes::accessor(Value::Object(getter), Value::Undefined),
            );
        }
        for (name, attribute) in [
            ("frameBorder", "frameborder"),
            ("width", "width"),
            ("height", "height"),
        ] {
            let get = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::Window(Method::Attribute(attribute, false)),
            );
            let set = self.function_builtin(
                &format!("set {name}"),
                1,
                Native::Window(Method::Attribute(attribute, true)),
            );
            self.define_accessor(
                prototype,
                name,
                Value::Object(get),
                Some(Value::Object(set)),
                true,
            );
        }
    }

    pub(super) fn set_window_origin(&mut self, url: &Url) {
        self.windows.own.lock().unwrap().origin = url.origin();
    }

    pub(super) fn attach_frame_window(&mut self, frame: FrameWindow, url: &Url, opaque: bool) {
        {
            let mut mailbox = frame.endpoint.lock().unwrap();
            mailbox.origin = if opaque {
                Mailbox::default().origin
            } else {
                url.origin()
            };
            mailbox.children.clear();
            mailbox.queue.clear();
            mailbox.active = true;
        }
        self.objects[ObjectId::GLOBAL.0]
            .properties
            .insert("name".into(), Value::String(frame.name.as_str().into()));
        self.windows.own = frame.endpoint;
        self.windows.top = Some(frame.top.clone());
        for (name, reference) in [("parent", frame.parent), ("top", frame.top)] {
            // These proxies are part of the global environment, like the global itself.
            let proxy = self.make_window_proxy(reference);
            self.define_global(name, proxy);
        }
    }

    fn make_window_proxy(&mut self, reference: WindowRef) -> ObjectId {
        let key = reference.as_ptr() as usize;
        if let Some(&id) = self.windows.proxies.get(&key) {
            return id;
        }
        let id = self.builtin(ObjectKind::WindowProxy);
        self.windows.proxies.insert(key, id);
        self.windows.references.insert(id, reference);
        let post = self.function_builtin("postMessage", 1, Native::Window(Method::PostMessage));
        self.install_builtin_method(id, "postMessage", post);
        for name in ["window", "self", "frames"] {
            self.objects[id.0]
                .properties
                .insert(name.into(), Value::Object(id));
            self.objects[id.0]
                .descriptors
                .insert(name.into(), Attributes::data(false, false, false));
        }
        for (name, method) in [("document", Method::Document), ("closed", Method::Closed)] {
            let get = self.function_builtin(name, 0, Native::Window(method));
            self.objects[id.0].descriptors.insert(
                name.into(),
                Attributes::accessor(Value::Object(get), Value::Undefined),
            );
        }
        id
    }

    fn window_proxy(&mut self, reference: WindowRef) -> RuntimeResult<ObjectId> {
        if Weak::ptr_eq(&reference, &Arc::downgrade(&self.windows.own)) {
            return Ok(ObjectId::GLOBAL);
        }
        if let Some(&id) = self.windows.proxies.get(&(reference.as_ptr() as usize)) {
            return Ok(id);
        }
        self.allocate()?;
        Ok(self.make_window_proxy(reference))
    }

    pub(super) fn iframe_window(&mut self, node: NodeId, document: bool) -> RuntimeResult<Value> {
        let dom = self.dom.as_ref().unwrap();
        if dom.tree_root(node, true) != Document::ROOT {
            return Ok(Value::Null);
        }
        let endpoint = self
            .windows
            .children
            .entry(node)
            .or_default()
            .endpoint
            .clone();
        let proxy = self.window_proxy(Arc::downgrade(&endpoint))?;
        if document {
            self.blank_frame_document(node, proxy)
        } else {
            Ok(Value::Object(proxy))
        }
    }

    fn blank_frame_document(&mut self, node: NodeId, proxy: ObjectId) -> RuntimeResult<Value> {
        if self.windows.children[&node].endpoint.lock().unwrap().active {
            return self.active_frame_document(node);
        }
        let doc = &self.dom.as_ref().unwrap().document;
        let element = doc.node(node);
        let child = &self.windows.children[&node];
        if self.dom.as_ref().unwrap().tree_root(node, true) != Document::ROOT
            || crate::browser::frame_sandbox::Restrictions::of(element).inert
            || element
                .attribute("srcdoc")
                .is_some_and(|markup| !markup.is_empty())
        {
            return Ok(Value::Null);
        }
        if let Some(document) = child.blank_document {
            return Ok(Value::Object(document));
        }
        let document = self.create_empty_frame_document()?;
        self.windows.children.get_mut(&node).unwrap().blank_document = Some(document);
        self.windows.blank_documents.insert(document, proxy);
        Ok(Value::Object(document))
    }

    pub(super) fn blank_frame_view(&self, document: ObjectId) -> Value {
        self.windows
            .blank_documents
            .get(&document)
            .copied()
            .map_or(Value::Null, Value::Object)
    }

    pub(super) fn window_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if let Method::Scroll(absolute) = method {
            let next = self.scroll_arguments(self.window_scroll, absolute, &arguments)?;
            self.request_window_scroll(next)?;
            return Ok(Value::Undefined);
        }
        if matches!(
            method,
            Method::ContentWindow | Method::ContentDocument | Method::Attribute(..)
        ) {
            if let Value::Object(id) = receiver
                && let ObjectKind::DomNode(node) = self.objects[id.0].kind
                && forms::is_html(self.dom.as_ref().unwrap().document.node(node), "iframe")
            {
                if let Method::Attribute(attribute, write) = method {
                    if write {
                        let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                        let value = self.as_string(value)?.to_string_lossy();
                        self.allocate()?;
                        self.dom.as_mut().unwrap().document.set_attribute(
                            node,
                            attribute.into(),
                            Some(value),
                        );
                        return Ok(Value::Undefined);
                    }
                    let entry = self.dom.as_ref().unwrap().document.node(node);
                    return Ok(Value::String(
                        entry.attribute(attribute).unwrap_or("").into(),
                    ));
                }
                return self.iframe_window(node, matches!(method, Method::ContentDocument));
            }
            return Err(Error::new(ErrorKind::Type, "HTMLIFrameElement receiver required").into());
        }
        let receiver = match receiver {
            Value::Undefined | Value::Null => ObjectId::GLOBAL,
            Value::Object(id)
                if id == ObjectId::GLOBAL || self.windows.references.contains_key(&id) =>
            {
                id
            }
            _ => return Err(Error::new(ErrorKind::Type, "Window receiver required").into()),
        };
        let target = if receiver == ObjectId::GLOBAL {
            Some(Arc::clone(&self.windows.own))
        } else {
            self.windows.references[&receiver].upgrade()
        };
        match method {
            Method::Closed => return Ok(Value::Boolean(target.is_none())),
            Method::Document => {
                if let Some(target) = target
                    && let Some((&node, _)) = self
                        .windows
                        .children
                        .iter()
                        .find(|(_, child)| Arc::ptr_eq(&target, &child.endpoint))
                {
                    let result = self.blank_frame_document(node, receiver)?;
                    if result != Value::Null {
                        return Ok(result);
                    }
                }
                return Err(Fault::Throw(self.dom_exception(
                    "SecurityError".into(),
                    "The frame document is inaccessible".into(),
                )?));
            }
            Method::PostMessage => {}
            Method::ContentWindow
            | Method::ContentDocument
            | Method::Attribute(..)
            | Method::Scroll(_) => unreachable!(),
        }
        let mut arguments = arguments.into_iter();
        let data = arguments
            .next()
            .ok_or_else(|| Error::new(ErrorKind::Type, "postMessage requires a message"))?;
        let option = arguments.next().unwrap_or(Value::Undefined);
        let (target_origin, transfer) = if matches!(option, Value::Object(_)) {
            (
                self.read_property(&option, &"targetOrigin".into())?,
                self.read_property(&option, &"transfer".into())?,
            )
        } else {
            (option, arguments.next().unwrap_or(Value::Undefined))
        };
        let origin = self.windows.own.lock().unwrap().origin.clone();
        let target_origin = if target_origin == Value::Undefined {
            "/".to_owned()
        } else {
            self.as_string(target_origin)?.to_string_lossy()
        };
        let target_origin = match target_origin.as_str() {
            "*" => None,
            "/" => Some(origin.clone()),
            address => {
                let Ok(url) = Url::parse(address) else {
                    return Err(Fault::Throw(self.dom_exception(
                        "SyntaxError".into(),
                        "Invalid target origin".into(),
                    )?));
                };
                Some(url.origin())
            }
        };
        if !transfer.nullish()
            && self.read_property(&transfer, &"length".into())? != Value::Number(0.0)
            && target.is_none()
        {
            return Err(Fault::Throw(self.dom_exception(
                "DataCloneError".into(),
                "The target frame cannot receive transferred ports".into(),
            )?));
        }
        let prepared = self.prepare_transfers(&transfer)?;
        let data = super::structured_clone::Graph::capture_with_ports(
            self,
            data,
            MAX_BYTES / MAX_QUEUED_MESSAGES,
            &prepared.ports,
        )?;
        let ports = self.commit_transfers(prepared, target.as_ref())?;
        if self.trace_enabled {
            eprintln!(
                "KAZE_WINDOW post ports={} target={}",
                ports.len(),
                target.is_some()
            );
        }
        if let Some(target) = target {
            let mut mailbox = target.lock().unwrap();
            if mailbox.active && mailbox.queue.len() < MAX_QUEUED_MESSAGES {
                let sequence = mailbox.stamp();
                mailbox.queue.push_back(Message {
                    sequence,
                    target_origin,
                    origin,
                    source: Arc::downgrade(&self.windows.own),
                    data,
                    ports,
                });
            }
        }
        Ok(Value::Undefined)
    }

    /// Whether the next queued task is a port message. Window messages and
    /// port messages share one arrival order, so a port transferred by
    /// `postMessage` is attached before anything posted on it afterwards.
    fn port_message_first(&self) -> bool {
        let mailbox = self.windows.own.lock().unwrap();
        match (mailbox.queue.front(), mailbox.port_queue.front()) {
            (Some(window), Some(port)) => port.sequence < window.sequence,
            (None, Some(_)) => true,
            _ => false,
        }
    }

    pub(super) fn frame_load_queued(&self) -> bool {
        !self.windows.loads.is_empty()
    }

    pub(super) fn window_task_pending(&self) -> bool {
        let mailbox = self.windows.own.lock().unwrap();
        !self.windows.loads.is_empty()
            || self.blank_resize_pending()
            || !mailbox.queue.is_empty()
            || !mailbox.port_queue.is_empty()
    }

    pub(super) fn poll_window_task(&mut self) -> bool {
        if self.blank_resize_pending() && self.poll_blank_resizes() {
            return true;
        }
        if self.port_message_first() {
            return self.poll_port_messages();
        }
        if let Some(node) = self.windows.loads.pop_front() {
            let dom = self.dom.as_ref().unwrap();
            if dom.tree_root(node, true) == Document::ROOT
                && forms::is_html(dom.document.node(node), "iframe")
            {
                self.reset_budget();
                if let Ok(target) = self.dom_wrapper(node) {
                    self.dispatch_event_with(target, "load", false, None, &[]);
                }
            }
            return true;
        }
        let message = loop {
            let next = {
                let mut mailbox = self.windows.own.lock().unwrap();
                mailbox.queue.pop_front()
            };
            let Some(message) = next else {
                return self.poll_port_messages();
            };
            let accepted = {
                let mailbox = self.windows.own.lock().unwrap();
                !message
                    .target_origin
                    .as_ref()
                    .is_some_and(|target| *target != mailbox.origin)
            };
            if accepted {
                break message;
            }
        };
        self.reset_budget();
        let result = (|| {
            let sender = message.source.clone();
            let source = Value::Object(self.window_proxy(sender.clone())?);
            let ports = self.attach_transferred_ports(&message.ports, &sender)?;
            let data = self.unpack(message.data)?;
            self.dispatch_event_with(
                ObjectId::GLOBAL,
                "message",
                false,
                None,
                &[
                    ("data", data),
                    ("source", source),
                    (
                        "origin",
                        Value::String(message.origin.ascii_serialization().as_str().into()),
                    ),
                    ("lastEventId", Value::String("".into())),
                    ("ports", ports),
                ],
            );
            Ok(())
        })();
        if let Err(fault) = result {
            let error = self.public_error(fault);
            self.dom.as_mut().unwrap().errors.push(error);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        css::Viewport,
        js::{Limits, ParserResources},
        resources::Resources,
    };

    struct EmbeddedPage(FrameWindow, Url);

    impl ParserResources for EmbeddedPage {
        fn script(
            &mut self,
            _: &Document,
            _: &str,
            _: &crate::browser::script_policy::ScriptPolicy,
            _: &crate::browser::script_policy::ScriptAttributes,
        ) -> Option<(String, Url)> {
            None
        }

        fn styles(&mut self, _: &Document) -> Resources {
            Resources::default()
        }

        fn frame_window(&self) -> Option<(FrameWindow, &Url)> {
            Some((self.0.clone(), &self.1))
        }
    }

    #[test]
    fn messages_across_frame_origins_keep_the_sender_and_queue_order() {
        let parent_url = Url::parse("http://127.0.0.1:3000/").unwrap();
        let child_url = Url::parse("http://127.0.0.1:3001/").unwrap();
        let mut parent = ScriptPage::parse("<iframe id=frame></iframe>", Limits::default());
        parent.set_location(&parent_url);
        let iframe = parent.document().element_by_id("frame").unwrap();
        parent
            .evaluate(
                r#"
            const frame = document.getElementById("frame");
            const childWindow = frame.contentWindow;
            const records = [];
            frame.onload = () => records.push("load");
            window.onmessage = event => {
                if (!(event instanceof MessageEvent) || event.source !== childWindow ||
                    event.origin !== "http://127.0.0.1:3001") throw new Error("invalid sender");
                records.push(event.data);
            };
        "#,
            )
            .unwrap();
        let frame = parent.frame_window(iframe);
        let mut child = ScriptPage::parse_with_loader(
            r#"
            <script>
            if (parent === window || top !== parent) throw new Error("incorrect window references");
            parent.postMessage("ready", "http://127.0.0.1:3000");
            addEventListener("message", event => {
                if (event.source !== parent || event.origin !== "http://127.0.0.1:3000")
                    throw new Error("invalid parent");
                event.source.postMessage(event.data.value, event.origin);
            });
            </script>
        "#,
            Limits::default(),
            None,
            None,
            Viewport::default(),
            EmbeddedPage(frame, child_url),
        );
        parent.queue_frame_load(iframe);
        assert_eq!(parent.evaluate(r#"
            let blocked = false;
            try { childWindow.document; } catch (error) { blocked = error.name === "SecurityError"; }
            let badOrigin = false;
            try { childWindow.postMessage({}, "invalid"); } catch (error) {
                badOrigin = error.name === "SyntaxError";
            }
            const message = {value: "first"};
            childWindow.postMessage(message, "http://127.0.0.1:3001/path");
            message.value = "second";
            childWindow.postMessage({value: "wrong origin"}, "http://127.0.0.1:3000");
            childWindow.postMessage({value: "default origin"});
            childWindow.postMessage(message, {targetOrigin: "*"});
            blocked && badOrigin && frame.contentDocument === null &&
                frame.contentWindow === childWindow && records.length === 0;
        "#).unwrap(), Value::Boolean(true));

        while child.poll_timer() {}
        while parent.poll_timer() {}
        assert!(child.errors().is_empty(), "{:?}", child.errors());
        assert!(parent.errors().is_empty(), "{:?}", parent.errors());
        assert_eq!(
            parent.evaluate("records.join(',')").unwrap(),
            Value::String("load,ready,first,second".into())
        );
    }

    #[test]
    fn named_sibling_frames_support_messages_and_respect_origin_and_detachment() {
        let mut parent = ScriptPage::parse(
            "<iframe id=a name=first></iframe><iframe id=b name=second></iframe><iframe id=c name=other></iframe>",
            Limits::default(),
        );
        parent.set_location(&Url::parse("https://host.example/").unwrap());
        let [a, b, c] = ["a", "b", "c"].map(|id| parent.document().element_by_id(id).unwrap());
        parent.sync_frame_names([a, b, c].into_iter());
        let mut load = |node, url| {
            ScriptPage::parse_with_loader(
                "",
                Limits::default(),
                None,
                None,
                Viewport::default(),
                EmbeddedPage(parent.frame_window(node), Url::parse(url).unwrap()),
            )
        };
        let mut first = load(a, "https://widget.example/a");
        let mut second = load(b, "https://widget.example/b");
        let _other = load(c, "https://elsewhere.example/");
        first
            .evaluate("let got = ''; onmessage = e => got = e.data")
            .unwrap();
        assert_eq!(
            second
                .evaluate(
                    r#"
            parent.frames.first.postMessage('ok', 'https://widget.example');
            name === 'second' && parent.frames.length === 3 &&
            parent.frames[0] === parent.frames.first && parent.frames[1] === window &&
            parent.frames.other === undefined
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
        first.poll_timer();
        assert_eq!(first.evaluate("got").unwrap(), Value::String("ok".into()));
        parent.sync_frame_names([b, c].into_iter());
        assert_eq!(
            second
                .evaluate("parent.frames.first === undefined")
                .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn blank_frame_globals_follow_the_document_access_checks() {
        let mut page = ScriptPage::parse("<iframe id=f></iframe>", Limits::default());
        assert_eq!(
            page.evaluate(
                r#"
            const f = document.querySelector('iframe'), view = f.contentWindow;
            const parsed = view.JSON.parse('{"ok":true}').ok && view.String(42) === '42';
            f.setAttribute('sandbox','');
            parsed && view.JSON === undefined && view.String === undefined
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn blank_frame_document_inherits_access_and_remains_distinct() {
        let mut page = ScriptPage::parse("", Limits::default());
        assert_eq!(
            page.evaluate(
                r#"
            const iframe = document.createElement("iframe");
            const detached = iframe.contentWindow === null;
            iframe.src = "about:blank";
            document.body.appendChild(iframe);
            const view = iframe.contentWindow;
            const child = iframe.contentDocument;
            child.body.appendChild(child.createElement("p")).textContent = "child";
            const restricted = document.createElement("iframe");
            restricted.setAttribute("sandbox", "");
            document.body.appendChild(restricted);
            let blocked = false;
            try { restricted.contentWindow.document; } catch (error) {
                blocked = error.name === "SecurityError";
            }
            iframe instanceof HTMLIFrameElement && "contentWindow" in iframe &&
                detached && view.document === child && child.defaultView === view &&
                child.body.textContent === "child" && document.querySelector("p") === null &&
                blocked && restricted.contentDocument === null;
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }
}
