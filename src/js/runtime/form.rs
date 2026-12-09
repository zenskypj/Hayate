//! `FormData` and `FileReader`.
//!
//! FormData is the body type most upload paths use, and `fetch` bodies have to
//! serialise it as `multipart/form-data` with a boundary. FileReader is still
//! how a large part of the web turns a `File` into text, a data URL or an
//! array buffer.

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    FormData,
    FileList,
    FileItem,
    ValidityGet(crate::html::NodeId, u8),
    Append,
    Set,
    Get,
    GetAll,
    Has,
    Delete,
    Entries,
    Keys,
    Values,
    ForEach,
    FileReader,
    ReadAsText,
    ReadAsArrayBuffer,
    ReadAsDataURL,
    ReadAsBinaryString,
    Abort,
}

#[derive(Clone, Debug)]
pub(super) enum Entry {
    Text(String),
    Blob {
        bytes: Vec<u8>,
        mime: String,
        name: String,
        modified: u64,
    },
}

impl Realm {
    pub(super) fn install_form_api(&mut self, target: ObjectId) {
        let file_list = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin("FileList", 0, Native::Form(Method::FileList));
        self.link_constructor(constructor, file_list);
        self.define_global("FileList", constructor);
        let item = self.function_builtin("item", 1, Native::Form(Method::FileItem));
        self.install_builtin_method(file_list, "item", item);
        let iterator = self.function_builtin(
            "values",
            0,
            Native::Iterator(super::iterators::Method::ArrayValues),
        );
        self.install_iterator_alias(file_list, iterator);
        self.symbol_property(
            file_list,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("FileList".into()),
            Attributes::data(false, false, true),
        );
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin("FormData", 0, Native::Form(Method::FormData));
        self.link_constructor(constructor, prototype);
        self.define_global("FormData", constructor);
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("FormData".into()),
            Attributes::data(false, false, true),
        );
        for (name, length, method) in [
            ("append", 2, Method::Append),
            ("set", 2, Method::Set),
            ("get", 1, Method::Get),
            ("getAll", 1, Method::GetAll),
            ("has", 1, Method::Has),
            ("delete", 1, Method::Delete),
            ("entries", 0, Method::Entries),
            ("keys", 0, Method::Keys),
            ("values", 0, Method::Values),
            ("forEach", 1, Method::ForEach),
        ] {
            let function = self.function_builtin(name, length, Native::Form(method));
            self.install_builtin_method(prototype, name, function);
        }
        // `for (const [name, value] of formData)` iterates entries.
        let entries = self.function_builtin("entries", 0, Native::Form(Method::Entries));
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::Iterator),
            Value::Object(entries),
            Attributes::data(true, false, true),
        );

        let reader_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[reader_prototype.0].prototype = Some(target);
        let reader = self.function_builtin("FileReader", 0, Native::Form(Method::FileReader));
        self.link_constructor(reader, reader_prototype);
        self.define_global("FileReader", reader);
        self.symbol_property(
            reader_prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("FileReader".into()),
            Attributes::data(false, false, true),
        );
        for (name, method) in [
            ("readAsText", Method::ReadAsText),
            ("readAsArrayBuffer", Method::ReadAsArrayBuffer),
            ("readAsDataURL", Method::ReadAsDataURL),
            ("readAsBinaryString", Method::ReadAsBinaryString),
            ("abort", Method::Abort),
        ] {
            let function = self.function_builtin(name, 1, Native::Form(method));
            self.install_builtin_method(reader_prototype, name, function);
        }
        for (name, value) in [("EMPTY", 0.0), ("LOADING", 1.0), ("DONE", 2.0)] {
            for owner in [reader, reader_prototype] {
                self.objects[owner.0]
                    .properties
                    .insert(name.into(), Value::Number(value));
                self.objects[owner.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, false, true));
            }
        }
    }

    pub(super) fn construct_form_data(
        &mut self,
        id: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut entries = Vec::new();
        if let Some(Value::Object(form)) = arguments.first()
            && let ObjectKind::DomNode(node) = self.objects[form.0].kind
        {
            entries = self.form_entries(node)?;
        }
        let object = self.object(ObjectKind::FormData(entries))?;
        if let Value::Object(prototype) =
            self.read_property(&Value::Object(id), &"prototype".into())?
        {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    /// Collects a form's successful controls, mirroring native submission for
    /// the common input types.
    fn form_entries(&mut self, form: crate::html::NodeId) -> RuntimeResult<Vec<(String, Entry)>> {
        let dom = self.dom.as_ref().unwrap();
        if !crate::html::forms::is_html(dom.document.node(form), "form") {
            return Err(Error::new(ErrorKind::Type, "FormData requires an HTMLFormElement").into());
        }
        Ok(dom
            .forms
            .entry_list(&dom.document, form, None, "UTF-8")
            .into_iter()
            .map(|(name, value)| {
                (
                    name,
                    match value {
                        crate::html::forms::FormEntry::Text(text) => Entry::Text(text),
                        crate::html::forms::FormEntry::File(file) => Entry::Blob {
                            bytes: file.bytes.to_vec(),
                            mime: file.mime,
                            name: file.name,
                            modified: file.modified,
                        },
                    },
                )
            })
            .collect())
    }

    pub(super) fn form_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        match method {
            Method::FileList => Err(Error::new(ErrorKind::Type, "Illegal constructor").into()),
            Method::FileItem => {
                let index = super::to_u32(self.as_number(argument(0))?);
                let value = self.read_property(&receiver, &index.to_string().as_str().into())?;
                Ok(if value == Value::Undefined {
                    Value::Null
                } else {
                    value
                })
            }
            Method::ValidityGet(node, field) => {
                let dom = self
                    .dom
                    .as_ref()
                    .ok_or_else(|| Error::new(ErrorKind::Type, "Document is unavailable"))?;
                Ok(Value::Boolean(
                    dom.forms.validity(&dom.document, node).flags()[field as usize].1,
                ))
            }
            Method::FileReader => {
                let object = self.object(ObjectKind::FileReader)?;
                if let Value::Object(id) = &receiver
                    && let Value::Object(prototype) =
                        self.read_property(&Value::Object(*id), &"prototype".into())?
                {
                    self.objects[object.0].prototype = Some(prototype);
                }
                for (name, value) in [
                    ("readyState", Value::Number(0.0)),
                    ("result", Value::Null),
                    ("error", Value::Null),
                    ("onload", Value::Null),
                    ("onerror", Value::Null),
                    ("onloadend", Value::Null),
                    ("onprogress", Value::Null),
                    ("onabort", Value::Null),
                ] {
                    self.objects[object.0].properties.insert(name.into(), value);
                }
                Ok(Value::Object(object))
            }
            Method::ReadAsText
            | Method::ReadAsArrayBuffer
            | Method::ReadAsDataURL
            | Method::ReadAsBinaryString => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "FileReader receiver required").into());
                };
                if !matches!(self.objects[id.0].kind, ObjectKind::FileReader) {
                    return Err(Error::new(ErrorKind::Type, "FileReader receiver required").into());
                }
                let source = argument(0);
                let bytes = self.blob_bytes(source.clone())?;
                if bytes.len() > 256 * 1024 * 1024 {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotReadableError".into(),
                        "file is too large".into(),
                    )?));
                }
                let result = match method {
                    Method::ReadAsArrayBuffer => {
                        let buffer = self.array_buffer(bytes.clone())?;
                        Value::Object(buffer)
                    }
                    Method::ReadAsDataURL => {
                        use base64::Engine as _;
                        let mime = self.blob_type(&source);
                        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        Value::String(format!("data:{mime};base64,{encoded}").as_str().into())
                    }
                    Method::ReadAsBinaryString => Value::String(
                        bytes
                            .iter()
                            .map(|byte| char::from(*byte))
                            .collect::<String>()
                            .as_str()
                            .into(),
                    ),
                    _ => Value::String(String::from_utf8_lossy(&bytes).as_ref().into()),
                };
                self.charge(1 + bytes.len() / 64)?;
                self.objects[id.0]
                    .properties
                    .insert("readyState".into(), Value::Number(1.0));
                // Completion is a task, like the specification's queue-a-task.
                let done =
                    self.function_builtin("FileReader.onload", 1, Native::FileReaderDone(id));
                self.host_promise_then(result, Value::Object(done))?;
                Ok(Value::Undefined)
            }
            Method::Abort => {
                if let Value::Object(id) = receiver
                    && matches!(self.objects[id.0].kind, ObjectKind::FileReader)
                {
                    self.objects[id.0]
                        .properties
                        .insert("readyState".into(), Value::Number(2.0));
                    self.fire_event(id, "abort", false, None, &[], true);
                    self.fire_event(id, "loadend", false, None, &[], true);
                }
                Ok(Value::Undefined)
            }
            _ => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "FormData receiver required").into());
                };
                if !matches!(self.objects[id.0].kind, ObjectKind::FormData(_)) {
                    return Err(Error::new(ErrorKind::Type, "FormData receiver required").into());
                }
                let name = self.as_string(argument(0))?.to_string_lossy();
                match method {
                    Method::Append | Method::Set => {
                        let entry = self.form_entry(argument(1), arguments.get(2).cloned())?;
                        let ObjectKind::FormData(entries) = &mut self.objects[id.0].kind else {
                            unreachable!()
                        };
                        if matches!(method, Method::Append) {
                            entries.push((name, entry));
                        } else {
                            let mut replaced = false;
                            let mut index = 0;
                            while index < entries.len() {
                                if entries[index].0 == name {
                                    if !replaced {
                                        entries[index].1 = entry.clone();
                                        replaced = true;
                                        index += 1;
                                    } else {
                                        entries.remove(index);
                                    }
                                } else {
                                    index += 1;
                                }
                            }
                            if !replaced {
                                entries.push((name, entry));
                            }
                        }
                        Ok(Value::Undefined)
                    }
                    Method::Delete => {
                        let ObjectKind::FormData(entries) = &mut self.objects[id.0].kind else {
                            unreachable!()
                        };
                        entries.retain(|(key, _)| key != &name);
                        Ok(Value::Undefined)
                    }
                    Method::Has => {
                        let ObjectKind::FormData(entries) = &self.objects[id.0].kind else {
                            unreachable!()
                        };
                        Ok(Value::Boolean(entries.iter().any(|(key, _)| key == &name)))
                    }
                    Method::Get | Method::GetAll => {
                        let ObjectKind::FormData(entries) = &self.objects[id.0].kind else {
                            unreachable!()
                        };
                        let entries = entries
                            .iter()
                            .filter(|(key, _)| key == &name)
                            .map(|(_, entry)| entry.clone())
                            .collect::<Vec<_>>();
                        let mut values = Vec::new();
                        for entry in entries {
                            values.push(self.form_entry_value(entry)?);
                        }
                        if matches!(method, Method::Get) {
                            Ok(values.first().cloned().unwrap_or(Value::Null))
                        } else {
                            self.array_values(values.into_iter())
                        }
                    }
                    Method::Entries | Method::Keys | Method::Values => {
                        let ObjectKind::FormData(entries) = &self.objects[id.0].kind else {
                            unreachable!()
                        };
                        let entries = entries.clone();
                        let mut output = Vec::with_capacity(entries.len());
                        for (key, entry) in entries {
                            let value = self.form_entry_value(entry)?;
                            output.push(match method {
                                Method::Keys => Value::String(key.as_str().into()),
                                Method::Values => value,
                                _ => {
                                    let pair = vec![Value::String(key.as_str().into()), value];
                                    self.array_values(pair.into_iter())?
                                }
                            });
                        }
                        let array = self.array_values(output.into_iter())?;
                        let Value::Object(array_id) = array else {
                            return Ok(Value::Undefined);
                        };
                        let mode = super::iterators::Method::ArrayValues;
                        self.new_cursor(super::iterators::Cursor::Array {
                            object: Some(array_id),
                            index: 0,
                            mode,
                        })
                    }
                    Method::ForEach => {
                        let callback = argument(0);
                        if !self.callable(&callback) {
                            return Err(
                                Error::new(ErrorKind::Type, "forEach requires a callback").into()
                            );
                        }
                        let ObjectKind::FormData(entries) = &self.objects[id.0].kind else {
                            unreachable!()
                        };
                        let entries = entries.clone();
                        for (key, entry) in entries {
                            let value = self.form_entry_value(entry)?;
                            self.call(
                                callback.clone(),
                                Value::Undefined,
                                vec![value, Value::String(key.as_str().into()), Value::Object(id)],
                            )?;
                        }
                        Ok(Value::Undefined)
                    }
                    _ => Ok(Value::Undefined),
                }
            }
        }
    }

    /// Completes a FileReader read: stores the result and fires load/loadend.
    pub(super) fn file_reader_done(&mut self, reader: ObjectId, result: Value) {
        if !matches!(self.objects[reader.0].kind, ObjectKind::FileReader) {
            return;
        }
        self.objects[reader.0]
            .properties
            .insert("result".into(), result);
        self.objects[reader.0]
            .properties
            .insert("readyState".into(), Value::Number(2.0));
        self.fire_event(reader, "load", false, None, &[], true);
        self.fire_event(reader, "loadend", false, None, &[], true);
    }

    fn form_entry(&mut self, value: Value, filename: Option<Value>) -> RuntimeResult<Entry> {
        let blob = match &value {
            Value::Object(id) => match &self.objects[id.0].kind {
                ObjectKind::Blob(blob) => Some((blob.bytes.clone(), blob.mime.clone())),
                _ => None,
            },
            _ => None,
        };
        if let Some((bytes, mime)) = blob {
            let name = match filename {
                Some(name) if !name.nullish() => self.as_string(name)?.to_string_lossy(),
                _ => match self.read_property(&value, &"name".into())? {
                    Value::String(name) => name.to_string_lossy(),
                    _ => "blob".to_owned(),
                },
            };
            let modified = match self.read_property(&value, &"lastModified".into())? {
                Value::Number(value) if value.is_finite() && value >= 0.0 => value as u64,
                _ => 0,
            };
            return Ok(Entry::Blob {
                bytes: bytes.to_vec(),
                mime,
                name,
                modified,
            });
        }
        Ok(Entry::Text(self.as_string(value)?.to_string_lossy()))
    }

    fn blob_bytes(&mut self, value: Value) -> RuntimeResult<Vec<u8>> {
        if let Value::Object(id) = &value {
            if let ObjectKind::Blob(blob) = &self.objects[id.0].kind {
                return Ok(blob.bytes.to_vec());
            }
            if let Some(bytes) = self.buffer_source(*id) {
                return Ok(bytes.to_vec());
            }
        }
        Ok(self.as_string(value)?.to_string_lossy().into_bytes())
    }

    fn blob_type(&mut self, value: &Value) -> String {
        if let Value::Object(id) = value
            && let ObjectKind::Blob(blob) = &self.objects[id.0].kind
            && !blob.mime.is_empty()
        {
            return blob.mime.clone();
        }
        "application/octet-stream".to_owned()
    }

    /// Serialises FormData as multipart/form-data, returning the body and the
    /// Content-Type value naming the boundary.
    pub(super) fn multipart_form_data(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<Option<(Vec<u8>, String)>> {
        let ObjectKind::FormData(entries) = &self.objects[id.0].kind else {
            return Ok(None);
        };
        let entries = entries
            .iter()
            .map(|(name, entry)| {
                (
                    name.clone(),
                    match entry {
                        Entry::Text(text) => crate::html::forms::FormEntry::Text(text.clone()),
                        Entry::Blob {
                            bytes,
                            mime,
                            name,
                            modified,
                        } => {
                            crate::html::forms::FormEntry::File(crate::html::forms::SelectedFile {
                                bytes: bytes.clone().into(),
                                mime: mime.clone(),
                                name: name.clone(),
                                modified: *modified,
                            })
                        }
                    },
                )
            })
            .collect::<Vec<_>>();
        let encoded = crate::html::forms::multipart::encode(&entries, encoding_rs::UTF_8)
            .map_err(|message| Error::new(ErrorKind::Range, message))?;
        self.charge(1 + encoded.0.len() / 512)?;
        Ok(Some(encoded))
    }
}

impl Realm {
    fn form_entry_value(&mut self, entry: Entry) -> RuntimeResult<Value> {
        match entry {
            Entry::Text(text) => Ok(Value::String(text.as_str().into())),
            Entry::Blob {
                bytes,
                mime,
                name,
                modified,
            } => {
                let size = bytes.len();
                let id = self.object(ObjectKind::Blob(super::worker::Blob {
                    bytes: bytes.into(),
                    mime: mime.clone(),
                }))?;
                let constructor = self.property(&Value::Object(ObjectId(0)), &"File".into());
                if let Value::Object(prototype) = self.property(&constructor, &"prototype".into()) {
                    self.objects[id.0].prototype = Some(prototype);
                }
                for (key, value) in [
                    ("name", Value::String(name.as_str().into())),
                    ("type", Value::String(mime.as_str().into())),
                    ("size", Value::Number(size as f64)),
                    ("lastModified", Value::Number(modified as f64)),
                ] {
                    self.objects[id.0].properties.insert(key.into(), value);
                    self.objects[id.0]
                        .descriptors
                        .insert(key.into(), Attributes::data(false, true, false));
                }
                Ok(Value::Object(id))
            }
        }
    }

    pub(super) fn input_files(
        &mut self,
        node: crate::html::NodeId,
        refresh: bool,
    ) -> RuntimeResult<Value> {
        if !refresh && let Some(&id) = self.dom.as_ref().unwrap().file_lists.get(&node) {
            return Ok(Value::Object(id));
        }
        let files = self.dom.as_ref().unwrap().forms.files(node).to_vec();
        let existing = self.dom.as_ref().unwrap().file_lists.get(&node).copied();
        let list = if let Some(id) = existing {
            id
        } else {
            let id = self.object(ObjectKind::Ordinary)?;
            let constructor = self.property(&Value::Object(ObjectId(0)), &"FileList".into());
            if let Value::Object(prototype) = self.property(&constructor, &"prototype".into()) {
                self.objects[id.0].prototype = Some(prototype);
            }
            self.dom.as_mut().unwrap().file_lists.insert(node, id);
            id
        };
        self.objects[list.0].properties.clear();
        self.objects[list.0].descriptors.clear();
        for (index, file) in files.iter().enumerate() {
            let object = self.object(ObjectKind::Blob(super::worker::Blob {
                bytes: file.bytes.clone(),
                mime: file.mime.clone(),
            }))?;
            let constructor = self.property(&Value::Object(ObjectId(0)), &"File".into());
            if let Value::Object(prototype) = self.property(&constructor, &"prototype".into()) {
                self.objects[object.0].prototype = Some(prototype);
            }
            for (name, value) in [
                ("name", Value::String(file.name.as_str().into())),
                ("type", Value::String(file.mime.as_str().into())),
                ("size", Value::Number(file.bytes.len() as f64)),
                ("lastModified", Value::Number(file.modified as f64)),
            ] {
                self.objects[object.0].properties.insert(name.into(), value);
                self.objects[object.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, true, false));
            }
            let key = index.to_string();
            self.objects[list.0]
                .properties
                .insert(key.as_str().into(), Value::Object(object));
            self.objects[list.0]
                .descriptors
                .insert(key.as_str().into(), Attributes::data(false, true, false));
        }
        self.objects[list.0]
            .properties
            .insert("length".into(), Value::Number(files.len() as f64));
        self.objects[list.0]
            .descriptors
            .insert("length".into(), Attributes::data(false, false, false));
        Ok(Value::Object(list))
    }

    pub(super) fn control_validity(&mut self, node: crate::html::NodeId) -> RuntimeResult<Value> {
        if let Some(&id) = self.dom.as_ref().unwrap().validity_states.get(&node) {
            return Ok(Value::Object(id));
        }
        let id = self.object(ObjectKind::Ordinary)?;
        for (field, (name, _)) in crate::html::forms::Validity::default()
            .flags()
            .into_iter()
            .enumerate()
        {
            let getter = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::Form(Method::ValidityGet(node, field as u8)),
            );
            self.define_accessor(id, name, Value::Object(getter), None, true);
        }
        self.symbol_property(
            id,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("ValidityState".into()),
            Attributes::data(false, false, true),
        );
        self.dom.as_mut().unwrap().validity_states.insert(node, id);
        Ok(Value::Object(id))
    }
}
