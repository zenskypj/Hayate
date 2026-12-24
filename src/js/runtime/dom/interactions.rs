use super::*;

pub(super) fn toggle_fields(open: bool) -> [(&'static str, Value); 2] {
    [
        (
            "oldState",
            Value::String(if open { "closed" } else { "open" }.into()),
        ),
        (
            "newState",
            Value::String(if open { "open" } else { "closed" }.into()),
        ),
    ]
}

impl DomState {
    pub(in crate::js::runtime) fn assigned_slot(
        &self,
        child: NodeId,
        exposed: bool,
    ) -> Option<(NodeId, NodeId)> {
        if self.shadows.is_empty() {
            return None;
        }
        let doc = &self.document;
        let entry = doc.node(child);
        if !matches!(entry.kind, NodeKind::Element { .. } | NodeKind::Text(_)) {
            return None;
        }
        let shadow = self.shadows.get(&doc.dom_parent(child)?)?;
        if exposed && !shadow.open {
            return None;
        }
        let key = entry.attribute("slot").unwrap_or("");
        doc.walk(shadow.root)
            .find(|(_, n)| forms::is_html(n, "slot") && n.attribute("name").unwrap_or("") == key)
            .map(|(id, _)| (id, shadow.root))
    }

    fn assigned(&self, slot: NodeId) -> Vec<NodeId> {
        let Some(host) = self.shadow_hosts.get(&self.tree_root(slot, false)) else {
            return vec![];
        };
        self.document
            .dom_children(*host)
            .iter()
            .copied()
            .filter(|&n| self.assigned_slot(n, false).is_some_and(|(s, _)| s == slot))
            .collect()
    }

    pub(in crate::js::runtime) fn platform_events_pending(&self) -> bool {
        !self.pending_toggles.is_empty()
            || (!self.shadows.is_empty() && self.slot_revision != Some(self.document.revision))
    }

    fn target_of(&self, node: NodeId, attr: &str) -> Option<NodeId> {
        let id = self
            .document
            .node(node)
            .attribute(attr)
            .filter(|s| !s.is_empty())?;
        self.document
            .walk(self.tree_root(node, false))
            .find(|(_, el)| el.attribute("id") == Some(id))
            .map(|(id, _)| id)
    }
}

impl Realm {
    pub(super) fn install_interactions(
        &mut self,
        doc: ObjectId,
        el: ObjectId,
        html: ObjectId,
        shadow: ObjectId,
        text: ObjectId,
        dialog: ObjectId,
        tags: &HashMap<&str, ObjectId>,
    ) {
        self.platform_fields(
            ObjectId::GLOBAL,
            "@window",
            "origin isSecureContext crossOriginIsolated",
            "",
        );
        self.platform_methods(ObjectId::GLOBAL, "@window", "print stop focus blur open");
        self.platform_fields(doc, "@doc", "fullscreenElement fullscreenEnabled", "");
        self.platform_methods(doc, "@doc", "exitFullscreen");
        self.platform_methods(el,"@element","setPointerCapture hasPointerCapture releasePointerCapture requestFullscreen getHTML setHTMLUnsafe setHTML");
        self.platform_methods(shadow, "@shadow", "getHTML setHTMLUnsafe setHTML");
        self.platform_fields(
            shadow,
            "@shadow",
            "host mode serializable",
            "adoptedStyleSheets",
        );
        self.platform_fields(el, "@element", "assignedSlot", "");
        self.platform_fields(text, "@text", "assignedSlot", "");
        self.platform_methods(html, "@html", "showPopover hidePopover togglePopover");
        self.platform_methods(dialog, "@dialog", "requestClose");
        self.platform_methods(tags["slot"], "@slot", "assignedNodes assignedElements");
        for tag in ["input", "button"] {
            self.platform_fields(tags[tag], "@html", "popoverTargetElement", "");
        }
        self.platform_fields(tags["button"], "@html", "commandForElement", "command");
    }

    pub(super) fn consume_shadow_templates(&mut self, root: NodeId) {
        let doc = &self.dom.as_ref().unwrap().document;
        let templates: Vec<_> = doc
            .walk(root)
            .filter_map(|(id, n)| {
                if !forms::is_html(n, "template") {
                    return None;
                }
                let mode = n.attribute("shadowrootmode")?.to_ascii_lowercase();
                if !matches!(mode.as_str(), "open" | "closed") {
                    return None;
                }
                Some((
                    id,
                    doc.dom_parent(id)?,
                    doc.template_content(id)?,
                    mode == "open",
                ))
            })
            .collect();
        for (template, host, root, open) in templates {
            let dom = self.dom.as_mut().unwrap();
            if dom.shadows.contains_key(&host)
                || !dom.document.node(host).name().is_some_and(|n| {
                    n.contains('-')
                        || matches!(
                            n,
                            "div"
                                | "p"
                                | "article"
                                | "aside"
                                | "blockquote"
                                | "body"
                                | "footer"
                                | "header"
                                | "main"
                                | "nav"
                                | "section"
                                | "span"
                                | "h1"
                                | "h2"
                                | "h3"
                                | "h4"
                                | "h5"
                                | "h6"
                        )
                })
            {
                continue;
            }
            dom.document.remove_child(host, template);
            let serializable = dom
                .document
                .node(template)
                .attribute("shadowrootserializable")
                .is_some();
            dom.shadows.insert(
                host,
                ShadowRoot {
                    root,
                    open,
                    serializable,
                    declarative: true,
                },
            );
            dom.shadow_hosts.insert(root, host);
            dom.document.register_custom_element_shadow_root(host, root);
            if let Some(&id) = dom.wrappers.get(&root) {
                self.objects[id.0].prototype = Some(dom.shadow_prototype);
            }
        }
    }

    pub(in crate::js::runtime) fn flush_platform_events(&mut self) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        let mut changes = Vec::new();
        if !dom.shadows.is_empty() && dom.slot_revision != Some(dom.document.revision) {
            let mut next = HashMap::default();
            for (&root, &host) in &dom.shadow_hosts {
                let mut groups: HashMap<&str, Vec<NodeId>> = HashMap::default();
                for &child in dom.document.dom_children(host) {
                    let n = dom.document.node(child);
                    if matches!(n.kind, NodeKind::Element { .. } | NodeKind::Text(_)) {
                        groups
                            .entry(n.attribute("slot").unwrap_or(""))
                            .or_default()
                            .push(child);
                    }
                }
                for (slot, n) in dom.document.walk(root) {
                    if forms::is_html(n, "slot") {
                        let items = groups
                            .remove(n.attribute("name").unwrap_or(""))
                            .unwrap_or_default();
                        if dom
                            .slot_snapshot
                            .get(&slot)
                            .map(Vec::as_slice)
                            .unwrap_or_default()
                            != items.as_slice()
                        {
                            changes.push(slot)
                        }
                        next.insert(slot, items);
                    }
                }
            }
            changes.extend(dom.slot_snapshot.iter().filter_map(|(id, old)| {
                (!old.is_empty() && !next.contains_key(id)).then_some(*id)
            }));
            dom.slot_snapshot = next;
            dom.slot_revision = Some(dom.document.revision);
        }
        let toggles = std::mem::take(&mut dom.pending_toggles);
        for slot in changes {
            let id = self.dom_wrapper(slot)?;
            self.fire_event(id, "slotchange", true, None, &[], true);
        }
        for (node, (old, open)) in toggles {
            let id = self.dom_wrapper(node)?;
            let mut fields = toggle_fields(open);
            fields[0].1 = Value::String(if old { "open" } else { "closed" }.into());
            self.fire_event(id, "toggle", false, None, &fields, true);
        }
        Ok(())
    }

    pub(super) fn queue_toggle(&mut self, node: NodeId, open: bool) {
        self.dom
            .as_mut()
            .unwrap()
            .pending_toggles
            .entry(node)
            .or_insert((!open, open))
            .1 = open;
    }

    pub(super) fn details_changed(&mut self, node: NodeId, value: Option<String>) {
        let open = value.is_some();
        let dom = self.dom.as_mut().unwrap();
        dom.document.set_attribute(node, "open".into(), value);
        if open
            && let Some(name) = dom
                .document
                .node(node)
                .attribute("name")
                .filter(|s| !s.is_empty())
        {
            let others: Vec<_> = dom
                .document
                .walk(dom.tree_root(node, false))
                .filter_map(|(id, n)| {
                    (id != node
                        && forms::is_html(n, "details")
                        && n.attribute("open").is_some()
                        && n.attribute("name") == Some(name))
                    .then_some(id)
                })
                .collect();
            for other in others {
                self.details_changed(other, None)
            }
        }
        self.queue_toggle(node, open);
    }

    fn change_popover(&mut self, node: NodeId, force: Option<bool>) -> RuntimeResult<bool> {
        let dom = self.dom.as_ref().unwrap();
        let n = dom.document.node(node);
        let Some(mode) = n.attribute("popover") else {
            return Err(Fault::Throw(self.dom_exception(
                "NotSupportedError".into(),
                "Missing popover attribute".into(),
            )?));
        };
        let auto = !mode.eq_ignore_ascii_case("manual");
        let old = n.platform.as_ref().is_some_and(|s| s.popover);
        let open = force.unwrap_or(!old);
        if old == open {
            return Ok(old);
        }
        if open && dom.tree_root(node, true) != Document::ROOT {
            return Err(Fault::Throw(self.dom_exception(
                "InvalidStateError".into(),
                "Detached popover".into(),
            )?));
        }
        let id = self.dom_wrapper(node)?;
        if !self.fire_event(id, "beforetoggle", false, None, &toggle_fields(open), true) && open {
            return Ok(false);
        }
        if open && auto {
            self.dismiss_popovers(node)?
        }
        let doc = &mut self.dom.as_mut().unwrap().document;
        if doc.node(node).attribute("popover").is_none() {
            return Ok(false);
        }
        doc.update_element_state(node, |s| s.popover = open);
        self.queue_toggle(node, open);
        Ok(open)
    }

    fn dismiss_popovers(&mut self, inside: NodeId) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        let others: Vec<_> = doc
            .walk(Document::ROOT)
            .filter_map(|(id, n)| {
                (n.platform.as_ref().is_some_and(|s| s.popover)
                    && !n
                        .attribute("popover")
                        .is_some_and(|s| s.eq_ignore_ascii_case("manual"))
                    && id != inside
                    && !forms::ancestors(doc, inside).any(|a| a == id))
                .then_some(id)
            })
            .collect();
        for other in others {
            self.change_popover(other, Some(false))?;
        }
        Ok(())
    }

    fn request_close(&mut self, node: NodeId, value: Option<Value>) -> RuntimeResult<()> {
        let id = self.dom_wrapper(node)?;
        if self
            .dom
            .as_ref()
            .unwrap()
            .document
            .node(node)
            .attribute("open")
            .is_some()
            && self.fire_event(id, "cancel", false, None, &[], true)
        {
            self.close_dialog(node, value)?
        }
        Ok(())
    }

    pub(super) fn invoke_target(&mut self, node: NodeId) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        let source = std::iter::once(node)
            .chain(forms::ancestors(&dom.document, node))
            .find(|&n| matches!(dom.document.node(n).name(), Some("button" | "input")));
        if let Some(source) = source {
            let el = dom.document.node(source);
            if let Some(target) = dom.target_of(source, "commandfor") {
                let command = el.attribute("command").unwrap_or("").to_ascii_lowercase();
                let dialog = forms::is_html(dom.document.node(target), "dialog");
                let id = self.dom_wrapper(target)?;
                let source = self.dom_wrapper(source)?;
                if self.fire_event(
                    id,
                    "command",
                    false,
                    None,
                    &[
                        ("command", Value::String(command.as_str().into())),
                        ("source", Value::Object(source)),
                    ],
                    true,
                ) {
                    match command.as_str() {
                        "show-modal" if dialog => self.show_dialog(target, true)?,
                        "close" if dialog => self.close_dialog(target, None)?,
                        "request-close" if dialog => self.request_close(target, None)?,
                        "show-popover" | "hide-popover" | "toggle-popover" => {
                            self.change_popover(
                                target,
                                match command.as_str() {
                                    "show-popover" => Some(true),
                                    "hide-popover" => Some(false),
                                    _ => None,
                                },
                            )?;
                        }
                        _ => {}
                    }
                }
                return Ok(());
            }
            if let Some(target) = dom.target_of(source, "popovertarget")
                && dom.document.node(target).attribute("popover").is_some()
            {
                let force = match el.attribute("popovertargetaction") {
                    Some("show") => Some(true),
                    Some("hide") => Some(false),
                    _ => None,
                };
                self.change_popover(target, force)?;
                return Ok(());
            }
        }
        self.dismiss_popovers(node)
    }

    pub(super) fn capture_pointer(
        &mut self,
        pointer: i32,
        node: Option<NodeId>,
    ) -> RuntimeResult<()> {
        let captures = &mut self.dom.as_mut().unwrap().pointer_capture;
        let old = captures.remove(&pointer);
        if let Some(n) = node {
            captures.insert(pointer, n);
        }
        if old != node {
            for (n, name) in [(old, "lostpointercapture"), (node, "gotpointercapture")] {
                if let Some(n) = n {
                    let id = self.dom_wrapper(n)?;
                    self.fire_event(
                        id,
                        name,
                        true,
                        None,
                        &[("pointerId", Value::Number(pointer as f64))],
                        true,
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn interaction_call(
        &mut self,
        interface: &str,
        name: &str,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let dom = self.dom.as_ref().unwrap();
        if interface == "@window" {
            if name == "open" {
                let source = match args.first() {
                    Some(v) if v != &Value::Undefined => {
                        self.as_string(v.clone())?.to_string_lossy()
                    }
                    _ => String::new(),
                };
                let target = match args.get(1) {
                    Some(v) => self
                        .as_string(v.clone())?
                        .to_string_lossy()
                        .to_ascii_lowercase(),
                    None => String::new(),
                };
                let dom = self.dom.as_mut().unwrap();
                if let Ok(url) = dom.resolve_document_url(&source)
                    && matches!(url.scheme(), "http" | "https")
                {
                    if matches!(target.as_str(), "_self" | "_top" | "_parent") {
                        self.queue_location_navigation(url.into());
                        return Ok(Value::Object(ObjectId::GLOBAL));
                    }
                    if std::mem::take(&mut dom.allow_popup) {
                        dom.popup = Some(url);
                    }
                }
                return Ok(Value::Null);
            }
            if matches!(name, "focus" | "blur") {
                if name == "blur" {
                    self.update_focus(None)?;
                }
                self.fire_event(ObjectId::GLOBAL, name, false, None, &[], true);
                return Ok(Value::Undefined);
            }
            if name == "stop" {
                let dom = self.dom.as_mut().unwrap();
                dom.navigation = None;
                dom.pending_form_submission = None;
                dom.async_scripts.clear();
                dom.prepared_dynamic = None;
                dom.deferred_external_scripts = false;
                return Ok(Value::Undefined);
            }
            if name == "print" {
                if !dom.print_requested {
                    self.dom.as_mut().unwrap().print_requested = true;
                    self.fire_event(ObjectId::GLOBAL, "beforeprint", false, None, &[], true);
                    self.fire_event(ObjectId::GLOBAL, "afterprint", false, None, &[], true);
                }
                return Ok(Value::Undefined);
            }
            let url = &dom.location;
            return Ok(match name {
                "origin" => Value::String(url.origin().ascii_serialization().as_str().into()),
                "isSecureContext" => Value::Boolean(
                    matches!(url.scheme(), "https" | "file" | "wss")
                        || url.host_str().is_some_and(|h| {
                            matches!(h, "localhost" | "[::1]")
                                || h.ends_with(".localhost")
                                || h.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
                        }),
                ),
                _ => Value::Boolean(false),
            });
        }
        let node = self.node_id(&receiver)?;
        let doc = &dom.document;
        let entry = doc.node(node);
        let valid = match interface {
            "@doc" => matches!(entry.kind, NodeKind::Document),
            "@shadow" => dom.shadow_hosts.contains_key(&node),
            "@text" => matches!(entry.kind, NodeKind::Text(_)),
            "@dialog" => forms::is_html(entry, "dialog"),
            "@html" => entry.namespace() == Some(Namespace::Html),
            _ => entry.name().is_some(),
        };
        if !valid {
            return Err(Error::new(ErrorKind::Type, "Illegal invocation").into());
        }
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        match name {
            "host" | "mode" | "adoptedStyleSheets" => {
                let id = self.dom_wrapper(node)?;
                if !args.is_empty() && name == "adoptedStyleSheets" {
                    self.adopt_stylesheets(node, first)?;
                } else {
                    return self.builtin_dom_get(id, node, &name.into(), false);
                }
            }
            "assignedSlot" => return self.dom_value(dom.assigned_slot(node, true).map(|p| p.0)),
            "assignedNodes" | "assignedElements" => {
                if !forms::is_html(entry, "slot") {
                    return Err(Error::new(ErrorKind::Type, "slot required").into());
                }
                let flatten =
                    !first.nullish() && self.read_property(&first, &"flatten".into())?.truthy();
                let dom = self.dom.as_ref().unwrap();
                let mut pending = vec![node];
                let mut nodes = Vec::new();
                while let Some(n) = pending.pop() {
                    let item = dom.document.node(n);
                    if n == node
                        || (flatten
                            && forms::is_html(item, "slot")
                            && dom.shadow_hosts.contains_key(&dom.tree_root(n, false)))
                    {
                        let mut items = dom.assigned(n);
                        if flatten
                            && items.is_empty()
                            && dom.shadow_hosts.contains_key(&dom.tree_root(n, false))
                        {
                            items.extend_from_slice(dom.document.dom_children(n))
                        }
                        pending.extend(items.into_iter().rev());
                    } else if item.name().is_some()
                        || (name == "assignedNodes" && matches!(item.kind, NodeKind::Text(_)))
                    {
                        nodes.push(n)
                    }
                }
                let values = nodes
                    .into_iter()
                    .map(|n| self.dom_value(Some(n)))
                    .collect::<RuntimeResult<Vec<_>>>()?;
                return self.array_values(values.into_iter());
            }
            "setHTML" => {
                let html = self.as_string(first)?.to_string_lossy();
                self.replace_html(node, &html, true)?;
            }
            "serializable" => {
                return Ok(Value::Boolean(
                    dom.shadows[&dom.shadow_hosts[&node]].serializable,
                ));
            }
            "getHTML" => {
                if first.nullish() {
                    return Ok(Value::String(
                        serialize_html(doc, node, false).as_str().into(),
                    ));
                }
                let all = self
                    .read_property(&first, &"serializableShadowRoots".into())?
                    .truthy();
                let list = self.read_property(&first, &"shadowRoots".into())?;
                let mut explicit = HashSet::default();
                if let Value::Object(id) = list {
                    for i in 0..self.array_like_length(id)? {
                        let root = self.read_property(&list, &i.to_string().as_str().into())?;
                        explicit.insert(self.node_id(&root)?);
                    }
                }
                let dom = self.dom.as_ref().unwrap();
                let roots = dom
                    .shadows
                    .iter()
                    .filter_map(|(&id, &s)| {
                        ((all && s.serializable) || explicit.contains(&s.root)).then_some((id, s))
                    })
                    .collect();
                let mut output = String::new();
                serialize_children(&dom.document, node, &mut output, Some(&roots));
                return Ok(Value::String(output.as_str().into()));
            }
            "setHTMLUnsafe" => {
                let html = self.as_string(first)?.to_string_lossy();
                self.set_inner_html(node, &html)?;
                self.consume_shadow_templates(node);
            }
            "command" => {
                return Ok(Value::String(
                    entry.attribute("command").unwrap_or("").into(),
                ));
            }
            "commandForElement" | "popoverTargetElement" => {
                return self.dom_value(dom.target_of(
                    node,
                    if name == "commandForElement" {
                        "commandfor"
                    } else {
                        "popovertarget"
                    },
                ));
            }
            "requestClose" => self.request_close(node, args.first().cloned())?,
            "showPopover" | "hidePopover" | "togglePopover" => {
                let force = match name {
                    "showPopover" => Some(true),
                    "hidePopover" => Some(false),
                    _ => match first {
                        Value::Object(_) => {
                            let v = self.read_property(&first, &"force".into())?;
                            (v != Value::Undefined).then(|| v.truthy())
                        }
                        Value::Undefined => None,
                        _ => Some(first.truthy()),
                    },
                };
                let open = self.change_popover(node, force)?;
                if name == "togglePopover" {
                    return Ok(Value::Boolean(open));
                }
            }
            "setPointerCapture" | "releasePointerCapture" | "hasPointerCapture" => {
                let pointer = self.as_number(first)? as i32;
                let held = self.dom.as_ref().unwrap().pointer_capture.get(&pointer) == Some(&node);
                if name == "hasPointerCapture" {
                    return Ok(Value::Boolean(held));
                }
                if name == "setPointerCapture" {
                    self.capture_pointer(pointer, Some(node))?
                } else if held {
                    self.capture_pointer(pointer, None)?
                }
            }
            "fullscreenEnabled" => return Ok(Value::Boolean(true)),
            "fullscreenElement" | "requestFullscreen" | "exitFullscreen" => {
                let current = doc
                    .walk(Document::ROOT)
                    .find(|(_, n)| n.platform.as_ref().is_some_and(|s| s.fullscreen))
                    .map(|p| p.0);
                if name == "fullscreenElement" {
                    return self.dom_value(current);
                }
                let next = (name == "requestFullscreen").then_some(node);
                let disconnected = next.is_some() && dom.tree_root(node, true) != Document::ROOT;
                let promise = self.host_promise()?;
                if disconnected || (current.is_none() && next.is_none()) {
                    let error = self.error_object("TypeError", "Invalid fullscreen target")?;
                    self.settle(promise, error, true);
                } else {
                    let doc = &mut self.dom.as_mut().unwrap().document;
                    if let Some(n) = current {
                        doc.update_element_state(n, |s| s.fullscreen = false)
                    }
                    if let Some(n) = next {
                        doc.update_element_state(n, |s| s.fullscreen = true)
                    }
                    let id = self.dom_wrapper(next.or(current).unwrap())?;
                    self.fire_event(id, "fullscreenchange", true, None, &[], true);
                    self.settle(promise, Value::Undefined, false);
                }
                return Ok(Value::Object(promise));
            }
            _ => return Err(Error::new(ErrorKind::Type, "Illegal invocation").into()),
        }
        Ok(Value::Undefined)
    }
}

// Filter the parsed tree before importing any nodes or upgrading custom elements.
pub(super) fn sanitize_fragment(doc: &mut Document) {
    let mut drop_nodes = Vec::new();
    let mut attributes = Vec::new();
    for (id, node) in doc.walk(Document::ROOT) {
        let NodeKind::Element {
            namespace,
            name,
            attributes: attrs,
        } = &node.kind
        else {
            continue;
        };
        if *namespace != Namespace::Html
            || name.contains('-')
            || matches!(
                name.as_str(),
                "script"
                    | "style"
                    | "iframe"
                    | "frame"
                    | "frameset"
                    | "object"
                    | "embed"
                    | "base"
                    | "link"
                    | "meta"
                    | "template"
                    | "noscript"
                    | "noembed"
                    | "applet"
            )
        {
            drop_nodes.push(id);
            continue;
        }
        for a in attrs {
            let key = a.name.to_ascii_lowercase();
            let url = matches!(
                key.as_str(),
                "src" | "href" | "action" | "formaction" | "poster" | "background"
            );
            let unsafe_url = url
                && url::Url::parse(&a.value)
                    .is_ok_and(|v| !matches!(v.scheme(), "http" | "https" | "mailto" | "tel"));
            if unsafe_url
                || key.starts_with("on")
                || matches!(key.as_str(), "is" | "style" | "srcdoc" | "srcset" | "ping")
            {
                attributes.push((id, a.name.clone()));
            }
        }
    }
    for id in drop_nodes {
        doc.detach(id);
    }
    for (id, key) in attributes {
        doc.set_attribute(id, key, None);
    }
}
