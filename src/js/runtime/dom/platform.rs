use super::*;

pub(super) fn named_controls(doc: &Document, form: NodeId, name: &str) -> Vec<NodeId> {
    forms::listed_controls(doc, form)
        .filter(|&id| {
            let el = doc.node(id);
            !name.is_empty()
                && (el.attribute("id") == Some(name) || el.attribute("name") == Some(name))
        })
        .collect()
}

impl Realm {
    pub(super) fn platform_interface(
        &mut self,
        name: &'static str,
        parent: Option<ObjectId>,
    ) -> ObjectId {
        let proto = self.builtin(ObjectKind::Ordinary);
        if let Some(parent) = parent {
            self.objects[proto.0].prototype = Some(parent);
        }
        let ctor = self.function_builtin(name, 0, Native::Platform(name, "constructor", None));
        self.link_constructor(ctor, proto);
        self.define_global(name, ctor);
        self.dom_interface_tag(proto, name);
        proto
    }

    pub(in crate::js::runtime) fn brand_platform_object(
        &mut self,
        id: ObjectId,
        name: &'static str,
    ) {
        let proto = self.platform_interface(name, self.objects[id.0].prototype);
        self.objects[id.0].prototype = Some(proto);
    }

    pub(in crate::js::runtime) fn platform_fields(
        &mut self,
        proto: ObjectId,
        interface: &'static str,
        ro: &'static str,
        rw: &'static str,
    ) {
        for (keys, write) in [(ro, false), (rw, true)] {
            for name in keys.split_ascii_whitespace() {
                if self.own_property(proto, &name.into()).is_some() {
                    continue;
                }
                let get = self.function_builtin(
                    &format!("get {name}"),
                    0,
                    Native::Platform(interface, name, Some(false)),
                );
                let set = write.then(|| {
                    Value::Object(self.function_builtin(
                        &format!("set {name}"),
                        1,
                        Native::Platform(interface, name, Some(true)),
                    ))
                });
                self.define_accessor(proto, name, Value::Object(get), set, true);
            }
        }
    }

    pub(super) fn platform_methods(
        &mut self,
        proto: ObjectId,
        interface: &'static str,
        keys: &'static str,
    ) {
        for name in keys.split_ascii_whitespace() {
            let method = self.function_builtin(name, 0, Native::Platform(interface, name, None));
            self.install_builtin_method(proto, name, method);
        }
    }

    pub(super) fn install_platform_properties(
        &mut self,
        doc: ObjectId,
        element: ObjectId,
        html: ObjectId,
        dialog: ObjectId,
        tags: &HashMap<&str, ObjectId>,
    ) {
        self.platform_fields(doc,"Document","readyState visibilityState hidden wasDiscarded scrollingElement currentScript activeElement forms scripts embeds compatMode characterSet charset inputEncoding contentType implementation doctype defaultView domain documentElement body head URL documentURI fonts styleSheets","dir cookie adoptedStyleSheets");
        self.platform_fields(element,"Element","clientWidth clientHeight clientLeft clientTop scrollWidth scrollHeight localName tagName attributes","scrollLeft scrollTop outerHTML");
        self.platform_fields(
            html,
            "HTMLElement",
            "dataset offsetParent offsetTop offsetLeft offsetWidth offsetHeight",
            "hidden dir",
        );
        self.platform_fields(dialog, "dialog", "", "open returnValue");
        for (tag, ro, rw) in [
            ("details", "", "open"),
            ("template", "content", ""),
            ("label", "control", "htmlFor"),
            ("form", "elements length relList", "acceptCharset"),
            (
                "select",
                "options selectedOptions type",
                "length value selectedIndex",
            ),
            (
                "option",
                "index form",
                "value selected defaultSelected text label",
            ),
            ("input", "", "checked files pattern min max step accept"),
            ("textarea", "textLength type", ""),
            ("title", "", "text"),
            ("iframe", "", "sandbox srcdoc"),
            ("a", "relList", "text"),
            ("link", "relList", ""),
            ("style", "sheet", ""),
        ] {
            if let Some(&p) = tags.get(tag) {
                self.platform_fields(p, tag, ro, rw);
            }
        }
        for tag in ["input", "textarea", "select", "button"] {
            self.platform_fields(
                tags[tag],
                tag,
                "form labels validity willValidate validationMessage",
                "value",
            );
        }
        for tag in ["input", "textarea"] {
            self.platform_fields(
                tags[tag],
                tag,
                "",
                "selectionStart selectionEnd selectionDirection placeholder minLength maxLength",
            );
        }
        self.platform_methods(tags["select"], "select", "add remove item namedItem");
    }

    pub(super) fn form_named(&mut self, form: NodeId, name: &str) -> RuntimeResult<Value> {
        self.charge(self.dom.as_ref().unwrap().document.node_count())?;
        let items = named_controls(&self.dom.as_ref().unwrap().document, form, name);
        match items.as_slice() {
            [] => Ok(Value::Undefined),
            [one] => self.dom_value(Some(*one)),
            _ => Ok(Value::Object(
                self.new_dom_collection(Collection::Radio(form, name.to_owned()))?,
            )),
        }
    }

    pub(in crate::js::runtime) fn resize_select_options(
        &mut self,
        node: NodeId,
        value: Value,
    ) -> RuntimeResult<()> {
        let len = super::super::to_u32(self.as_number(value)?) as usize;
        if len > 100000 {
            return Err(Fault::Throw(self.dom_exception(
                "IndexSizeError".into(),
                "Too many options".into(),
            )?));
        }
        let doc = &self.dom.as_ref().unwrap().document;
        let items = forms::select_options(doc, node);
        let owner = doc.owner_document(node).unwrap_or(Document::ROOT);
        for &item in items.iter().skip(len).rev() {
            self.remove_option(item);
        }
        for _ in items.len()..len {
            let item = self.create_dom_node(
                NodeKind::Element {
                    namespace: Namespace::Html,
                    name: "option".into(),
                    attributes: vec![],
                },
                owner,
            )?;
            self.dom_insert(node, Some(item), InsertPosition::Before(None))?;
        }
        Ok(())
    }

    fn remove_option(&mut self, item: NodeId) {
        let doc = &mut self.dom.as_mut().unwrap().document;
        if let Some(parent) = doc.dom_parent(item) {
            doc.remove_child(parent, item);
        }
    }

    pub(in crate::js::runtime) fn platform_call(
        &mut self,
        interface: &str,
        name: &str,
        write: Option<bool>,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if interface == "@internals" {
            return self.update_internals(args);
        }
        if interface.starts_with('@') {
            return self.interaction_call(interface, name, receiver, args);
        }
        let invalid = || Error::new(ErrorKind::Type, "Illegal invocation");
        if name == "constructor" {
            return Err(invalid().into());
        }
        let Value::Object(id) = receiver else {
            return Err(invalid().into());
        };
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        if interface == "Navigator" {
            if !matches!(self.property(&Value::Object(ObjectId::GLOBAL), &"navigator".into()),Value::Object(target) if id==target)
            {
                return Err(invalid().into());
            }
            return Ok(self.objects[id.0]
                .properties
                .get(&name.into())
                .cloned()
                .unwrap_or(Value::Undefined));
        }
        if interface == "radio" {
            let ObjectKind::DomCollection(Collection::Radio(form, ref key)) =
                self.objects[id.0].kind
            else {
                return Err(invalid().into());
            };
            let (form, key) = (form, key.clone());
            let desired = if write == Some(true) {
                Some(self.as_string(first)?.to_string_lossy())
            } else {
                None
            };
            let dom = self.dom.as_mut().unwrap();
            for item in named_controls(&dom.document, form, &key) {
                if forms::input(dom.document.node(item)) == Some(Input::Radio) {
                    let v = dom.forms.value(&dom.document, item);
                    if let Some(ref wanted) = desired {
                        if v == wanted.as_str() {
                            dom.forms.set_checked(&dom.document, item, true);
                            break;
                        }
                    } else if dom.forms.checked(&dom.document, item) {
                        return Ok(Value::String(v.as_ref().into()));
                    }
                }
            }
            return Ok(if desired.is_some() {
                Value::Undefined
            } else {
                Value::String("".into())
            });
        }
        let node = if interface == "options" {
            let ObjectKind::DomCollection(Collection::Options(node, false)) =
                self.objects[id.0].kind
            else {
                return Err(invalid().into());
            };
            node
        } else {
            self.node_id(&receiver)?
        };
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        if !match interface {
            "Document" => matches!(entry.kind, NodeKind::Document),
            "Element" => entry.name().is_some(),
            "HTMLElement" => entry.namespace() == Some(Namespace::Html),
            "options" => true,
            tag => forms::is_html(entry, tag),
        } {
            return Err(invalid().into());
        }
        match name {
            "text" if write == Some(true) => {
                let text = Value::String(self.as_string(first)?);
                let target = self.dom_wrapper(node)?;
                self.set_property(target, "textContent".into(), text)?;
                return Ok(Value::Undefined);
            }
            "text" => {
                self.charge(1 + dom.document.node_count() / 32)?;
                let doc = &self.dom.as_ref().unwrap().document;
                let text = match interface {
                    "option" => forms::option_text(doc, node),
                    "title" => doc.child_text_content(node),
                    _ => doc.text_content(node),
                };
                return Ok(Value::String(text.as_str().into()));
            }
            "label" if write == Some(true) => {
                let text = self.as_string(first)?.to_string_lossy();
                self.set_dom_attribute(node, "label".into(), Some(text));
                return Ok(Value::Undefined);
            }
            "label" => {
                return Ok(Value::String(
                    forms::option_label(&dom.document, node).as_str().into(),
                ));
            }
            "index" => {
                self.charge(1 + dom.document.node_count() / 32)?;
                let dom = self.dom.as_ref().unwrap();
                let index = forms::option_select(&dom.document, node)
                    .and_then(|select| {
                        forms::select_options(&dom.document, select)
                            .iter()
                            .position(|&option| option == node)
                    })
                    .unwrap_or(0);
                return Ok(Value::Number(index as f64));
            }
            "form" if interface == "option" => {
                let Some(select) = forms::option_select(&dom.document, node) else {
                    return Ok(Value::Null);
                };
                let select = self.dom_value(Some(select))?;
                return self.platform_call("select", "form", Some(false), select, vec![]);
            }
            "type" => {
                return Ok(Value::String(
                    match interface {
                        "textarea" => "textarea",
                        _ if entry.attribute("multiple").is_some() => "select-multiple",
                        _ => "select-one",
                    }
                    .into(),
                ));
            }
            "labels" => {
                return if forms::input(entry) == Some(Input::Hidden) {
                    Ok(Value::Null)
                } else {
                    Ok(Value::Object(
                        self.new_dom_collection(Collection::Labels(node))?,
                    ))
                };
            }
            "textLength" => {
                return Ok(Value::Number(
                    dom.forms.value(&dom.document, node).encode_utf16().count() as f64,
                ));
            }
            "length" if interface != "form" && write == Some(false) => {
                return Ok(Value::Number(
                    forms::select_options(&dom.document, node).len() as f64,
                ));
            }
            "item" | "namedItem" | "add" | "remove" => {
                let items = forms::select_options(&dom.document, node);
                match name {
                    "item" => {
                        let index = super::super::to_u32(self.as_number(first)?) as usize;
                        return self.dom_value(items.get(index).copied());
                    }
                    "namedItem" => {
                        let key = self.as_string(first)?.to_string_lossy();
                        let doc = &self.dom.as_ref().unwrap().document;
                        return self.dom_value(items.into_iter().find(|&i| {
                            !key.is_empty()
                                && ["id", "name"]
                                    .iter()
                                    .any(|attr| doc.node(i).attribute(attr) == Some(&key))
                        }));
                    }
                    "remove" => {
                        if args.is_empty() && interface == "select" {
                            self.remove_option(node)
                        } else if let Some(&i) =
                            items.get(super::super::to_u32(self.as_number(first)?) as usize)
                        {
                            self.remove_option(i)
                        }
                    }
                    _ => {
                        let child = self.node_id(&first)?;
                        if !matches!(dom.document.node(child).name(), Some("option" | "optgroup")) {
                            return Err(invalid().into());
                        }
                        let before = match args.get(1) {
                            Some(v @ Value::Object(_)) => Some(self.node_id(v)?),
                            Some(v) if !v.nullish() => items
                                .get(super::super::to_u32(self.as_number(v.clone())?) as usize)
                                .copied(),
                            _ => None,
                        };
                        let doc = &self.dom.as_ref().unwrap().document;
                        if let Some(b) = before
                            && !forms::ancestors(doc, b).any(|n| n == node)
                        {
                            return Err(Fault::Throw(self.dom_exception(
                                "NotFoundError".into(),
                                "Not a descendant".into(),
                            )?));
                        }
                        let parent = before.and_then(|b| doc.dom_parent(b)).unwrap_or(node);
                        self.dom_insert(parent, Some(child), InsertPosition::Before(before))?;
                    }
                }
                return Ok(Value::Undefined);
            }
            _ => {}
        }
        let target = self.dom_wrapper(node)?;
        if write == Some(true) {
            self.dom_set(target, node, name.into(), first)?;
            self.run_custom_element_reactions()?;
            Ok(Value::Undefined)
        } else {
            self.builtin_dom_get(target, node, &name.into(), false)
        }
    }
}

impl Realm {
    pub(super) fn assign_files(&mut self, node: NodeId, list: Value) -> RuntimeResult<()> {
        let ctor = self.property(&Value::Object(ObjectId::GLOBAL), &"FileList".into());
        if !self.instance_of(list.clone(), ctor)? {
            return Err(Error::new(ErrorKind::Type, "FileList required").into());
        }
        let mut files = Vec::new();
        let length = self.read_property(&list, &"length".into())?;
        for i in 0..self.array_length(length)? {
            self.charge(1)?;
            let value = self.read_property(&list, &i.to_string().as_str().into())?;
            let Value::Object(id) = value else {
                return Err(Error::new(ErrorKind::Type, "File required").into());
            };
            let ObjectKind::Blob(blob) = &self.objects[id.0].kind else {
                return Err(Error::new(ErrorKind::Type, "File required").into());
            };
            let bytes = blob.bytes.clone();
            let mime = blob.mime.clone();
            let name = self.read_property(&value, &"name".into())?;
            let name = self.as_string(name)?.to_string_lossy();
            let modified = self.read_property(&value, &"lastModified".into())?;
            files.push(forms::SelectedFile {
                bytes,
                mime,
                name,
                modified: self.as_number(modified)? as u64,
            });
        }
        let dom = self.dom.as_mut().unwrap();
        dom.forms
            .set_files(&dom.document, node, files)
            .map_err(|m| Error::new(ErrorKind::Type, m))?;
        if let Value::Object(id) = list {
            dom.file_lists.insert(node, id);
        }
        Ok(())
    }

    pub(super) fn update_internals(&mut self, args: Vec<Value>) -> RuntimeResult<Value> {
        let node = self.node_id(&args[0])?;
        let operation = self.as_string(args[1].clone())?.to_string_lossy();
        let dom = self.dom.as_ref().unwrap();
        match operation.as_str() {
            "form" => return self.dom_value(forms::owner(&dom.document, node)),
            "labels" => {
                return Ok(Value::Object(
                    self.new_dom_collection(Collection::Labels(node))?,
                ));
            }
            "willValidate" => return Ok(Value::Boolean(forms::will_validate(&dom.document, node))),
            "shadow" => return self.dom_value(dom.document.shadow_root(node)),
            "value" => {
                let value = if args[2].nullish() {
                    None
                } else {
                    Some(self.as_string(args[2].clone())?.to_string_lossy())
                };
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .update_element_state(node, |s| s.form_value = value);
            }
            "states" | "validity" => {
                let mut keys = Vec::new();
                let length = self.read_property(&args[2], &"length".into())?;
                for i in 0..self.array_length(length)? {
                    let v = self.read_property(&args[2], &i.to_string().as_str().into())?;
                    keys.push(self.as_string(v)?.to_string_lossy());
                }
                let message = if args.len() > 3 {
                    self.as_string(args[3].clone())?.to_string_lossy()
                } else {
                    String::new()
                };
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .update_element_state(node, |s| {
                        if operation == "states" {
                            s.states = keys
                        } else {
                            s.validity = keys;
                            s.message = message
                        }
                    });
            }
            _ => return Err(Error::new(ErrorKind::Type, "Invalid internals operation").into()),
        }
        Ok(Value::Undefined)
    }
}
