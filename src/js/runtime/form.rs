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
    FileReaderSync,
    Read(ReadMode, bool),
    Abort,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ReadMode {
    Text,
    ArrayBuffer,
    DataUrl,
    BinaryString,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ReadState {
    #[default]
    Empty,
    Loading,
    Done,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FileReader {
    state: ReadState,
    generation: u64,
}

pub(super) struct FileRead {
    pub(super) reader: ObjectId,
    generation: u64,
    pub(super) result: Value,
    size: usize,
    stage: ReadStage,
}

enum ReadStage {
    Start,
    Progress,
    Finish,
}

#[derive(Clone, Debug)]
pub(super) enum Entry {
    Text(String),
    Blob {
        bytes: std::sync::Arc<[u8]>,
        file: Option<ObjectId>,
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
        self.install_form_data();
        self.install_file_reader(target);
    }

    pub(super) fn install_form_data(&mut self) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin("FormData", 0, Native::Form(Method::FormData));
        self.link_constructor(constructor, prototype);
        self.intrinsics.form_data_prototype = Some(prototype);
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
    }

    pub(super) fn install_file_reader(&mut self, target: ObjectId) {
        let reader_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[reader_prototype.0].prototype = Some(target);
        let reader = self.function_builtin("FileReader", 0, Native::Form(Method::FileReader));
        self.link_constructor(reader, reader_prototype);
        self.objects[reader.0]
            .descriptors
            .insert("prototype".into(), Attributes::data(false, false, false));
        self.define_global("FileReader", reader);
        self.symbol_property(
            reader_prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("FileReader".into()),
            Attributes::data(false, false, true),
        );
        self.install_file_reader_methods(reader_prototype, false);
        let abort = self.function_builtin("abort", 0, Native::Form(Method::Abort));
        self.install_builtin_method(reader_prototype, "abort", abort);
        for (name, value) in [("EMPTY", 0.0), ("LOADING", 1.0), ("DONE", 2.0)] {
            for owner in [reader, reader_prototype] {
                self.objects[owner.0]
                    .properties
                    .insert(name.into(), Value::Number(value));
                self.objects[owner.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, true, false));
            }
        }
    }

    pub(super) fn install_file_reader_sync(&mut self) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor =
            self.function_builtin("FileReaderSync", 0, Native::Form(Method::FileReaderSync));
        self.link_constructor(constructor, prototype);
        self.objects[constructor.0]
            .descriptors
            .insert("prototype".into(), Attributes::data(false, false, false));
        self.define_global("FileReaderSync", constructor);
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("FileReaderSync".into()),
            Attributes::data(false, false, true),
        );
        self.install_file_reader_methods(prototype, true);
    }

    fn install_file_reader_methods(&mut self, prototype: ObjectId, synchronous: bool) {
        for (name, mode) in [
            ("readAsText", ReadMode::Text),
            ("readAsArrayBuffer", ReadMode::ArrayBuffer),
            ("readAsDataURL", ReadMode::DataUrl),
            ("readAsBinaryString", ReadMode::BinaryString),
        ] {
            let native = Native::Form(Method::Read(mode, synchronous));
            let function = self.function_builtin(name, 1, native);
            self.install_builtin_method(prototype, name, function);
        }
    }

    pub(super) fn construct_file_reader(
        &mut self,
        constructor: ObjectId,
        synchronous: bool,
    ) -> RuntimeResult<Value> {
        let kind = if synchronous {
            ObjectKind::FileReaderSync
        } else {
            ObjectKind::FileReader(FileReader::default())
        };
        let object = self.object(kind)?;
        if let Value::Object(prototype) =
            self.read_property(&Value::Object(constructor), &"prototype".into())?
        {
            self.objects[object.0].prototype = Some(prototype);
        }
        if !synchronous {
            for (name, value) in [
                ("readyState", Value::Number(0.0)),
                ("result", Value::Null),
                ("error", Value::Null),
                ("onloadstart", Value::Null),
                ("onload", Value::Null),
                ("onerror", Value::Null),
                ("onloadend", Value::Null),
                ("onprogress", Value::Null),
                ("onabort", Value::Null),
            ] {
                self.objects[object.0].properties.insert(name.into(), value);
            }
            for name in ["readyState", "result", "error"] {
                self.objects[object.0]
                    .descriptors
                    .insert(name.into(), Attributes::data(false, true, false));
            }
        }
        Ok(Value::Object(object))
    }

    pub(super) fn construct_form_data(
        &mut self,
        id: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let entries = match arguments.first() {
            None | Some(Value::Undefined) => Vec::new(),
            Some(value) => {
                let form = self.node_id(value)?;
                let submitter = match arguments.get(1) {
                    Some(v) if !v.nullish() => Some(self.node_id(v)?),
                    _ => None,
                };
                self.form_entries(form, submitter)?
            }
        };
        let object = self.new_form_data(entries)?;
        if let Value::Object(prototype) =
            self.read_property(&Value::Object(id), &"prototype".into())?
        {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    pub(super) fn new_form_data(
        &mut self,
        mut entries: Vec<(String, Entry)>,
    ) -> RuntimeResult<ObjectId> {
        for (_, entry) in &mut entries {
            self.prepare_form_file(entry)?;
        }
        let id = self.object(ObjectKind::FormData(entries))?;
        self.objects[id.0].prototype = self.intrinsics.form_data_prototype;
        Ok(id)
    }

    fn form_entries(
        &mut self,
        form: crate::html::NodeId,
        submitter: Option<crate::html::NodeId>,
    ) -> RuntimeResult<Vec<(String, Entry)>> {
        use crate::html::forms;
        let dom = self.dom.as_ref().unwrap();
        if !crate::html::forms::is_html(dom.document.node(form), "form") {
            return Err(Error::new(ErrorKind::Type, "FormData requires an HTMLFormElement").into());
        }
        if let Some(target) = submitter {
            if !forms::is_submitter(&dom.document, target)
                && !forms::is_image_submitter(dom.document.node(target))
            {
                return Err(Error::new(ErrorKind::Type, "Submit button required").into());
            }
            if forms::owner(&dom.document, target) != Some(form) {
                return Err(Fault::Throw(self.dom_exception(
                    "NotFoundError".into(),
                    "Submit button does not belong to this form".into(),
                )?));
            }
        }
        Ok(dom
            .forms
            .entry_list(&dom.document, form, submitter, "UTF-8")
            .into_iter()
            .map(|(name, value)| {
                (
                    name,
                    match value {
                        crate::html::forms::FormEntry::Text(text) => Entry::Text(text),
                        crate::html::forms::FormEntry::File(file) => Entry::Blob {
                            bytes: file.bytes.into(),
                            file: None,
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
            Method::FileReader | Method::FileReaderSync => {
                Err(Error::new(ErrorKind::Type, "FileReader constructor requires new").into())
            }
            Method::Read(mode, synchronous) => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "FileReader receiver required").into());
                };
                match self.objects[id.0].kind {
                    ObjectKind::FileReaderSync if synchronous => {
                        let (value, _) = self.read_blob(mode, argument(0), argument(1))?;
                        Ok(value)
                    }
                    ObjectKind::FileReader(state) if !synchronous => {
                        if state.state == ReadState::Loading {
                            return Err(self.file_reader_loading()?);
                        }
                        let (result, size) = self.read_blob(mode, argument(0), argument(1))?;
                        let ObjectKind::FileReader(state) = self.objects[id.0].kind else {
                            unreachable!()
                        };
                        if state.state == ReadState::Loading {
                            return Err(self.file_reader_loading()?);
                        }
                        let generation = state.generation.wrapping_add(1);
                        self.schedule_file_read(FileRead {
                            reader: id,
                            generation,
                            result,
                            size,
                            stage: ReadStage::Start,
                        })?;
                        self.objects[id.0].kind = ObjectKind::FileReader(FileReader {
                            state: ReadState::Loading,
                            generation,
                        });
                        self.update_file_reader(id, ReadState::Loading, Value::Null);
                        Ok(Value::Undefined)
                    }
                    _ => Err(Error::new(ErrorKind::Type, "FileReader receiver required").into()),
                }
            }
            Method::Abort => {
                let Value::Object(id) = receiver else {
                    return Err(Error::new(ErrorKind::Type, "FileReader receiver required").into());
                };
                let ObjectKind::FileReader(state) = self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "FileReader receiver required").into());
                };
                if state.state != ReadState::Loading {
                    self.update_file_reader(id, state.state, Value::Null);
                    return Ok(Value::Undefined);
                }
                self.cancel_file_read(id);
                self.update_file_reader(id, ReadState::Done, Value::Null);
                self.fire_file_reader_progress(id, "abort", 0, 0, false)?;
                if self.file_reader_is_current(id, state.generation, ReadState::Done) {
                    self.fire_file_reader_progress(id, "loadend", 0, 0, false)?;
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
                let required = match method {
                    Method::Append | Method::Set => 2,
                    Method::Entries | Method::Keys | Method::Values => 0,
                    _ => 1,
                };
                if arguments.len() < required {
                    return Err(Error::new(ErrorKind::Type, "Missing FormData argument").into());
                }
                let name = if required > 0 && !matches!(method, Method::ForEach) {
                    self.as_string(argument(0))?.to_string_lossy()
                } else {
                    String::new()
                };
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
                        let mut values = entries
                            .iter()
                            .filter(|(key, _)| key == &name)
                            .map(|(_, entry)| entry.value());
                        if matches!(method, Method::Get) {
                            Ok(values.next().unwrap_or(Value::Null))
                        } else {
                            let values = values.collect::<Vec<_>>();
                            self.array_values(values.into_iter())
                        }
                    }
                    Method::Entries | Method::Keys | Method::Values => {
                        use super::iterators::{Cursor, Method as Mode};
                        let mode = match method {
                            Method::Keys => Mode::ArrayKeys,
                            Method::Values => Mode::ArrayValues,
                            _ => Mode::ArrayEntries,
                        };
                        self.new_cursor(Cursor::WebEntries {
                            object: Some(id),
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
                        let this = argument(1);
                        let mut index = 0;
                        while let Some((key, value)) = self.web_entry_at(id, index)? {
                            self.call(
                                callback.clone(),
                                this.clone(),
                                vec![value, key, receiver.clone()],
                            )?;
                            index += 1;
                        }
                        Ok(Value::Undefined)
                    }
                    _ => Ok(Value::Undefined),
                }
            }
        }
    }

    fn read_blob(
        &mut self,
        mode: ReadMode,
        source: Value,
        label: Value,
    ) -> RuntimeResult<(Value, usize)> {
        let Value::Object(source) = source else {
            return Err(Error::new(ErrorKind::Type, "FileReader requires a Blob").into());
        };
        let ObjectKind::Blob(blob) = &self.objects[source.0].kind else {
            return Err(Error::new(ErrorKind::Type, "FileReader requires a Blob").into());
        };
        let bytes = blob.bytes.clone();
        let mime = blob.mime.clone();
        if bytes.len() > 256 * 1024 * 1024 {
            return Err(Fault::Throw(self.dom_exception(
                "NotReadableError".into(),
                "file is too large".into(),
            )?));
        }
        let result = match mode {
            ReadMode::ArrayBuffer => {
                let buffer = self.array_buffer(bytes.to_vec())?;
                Value::Object(buffer)
            }
            ReadMode::DataUrl => {
                use base64::Engine as _;
                let mime = if mime.is_empty() {
                    "application/octet-stream"
                } else {
                    &mime
                };
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                Value::String(format!("data:{mime};base64,{encoded}").as_str().into())
            }
            ReadMode::BinaryString => Value::String(
                bytes
                    .iter()
                    .map(|byte| char::from(*byte))
                    .collect::<String>()
                    .as_str()
                    .into(),
            ),
            ReadMode::Text => {
                let encoding = if label == Value::Undefined {
                    None
                } else {
                    encoding_rs::Encoding::for_label(
                        self.as_string(label)?.to_string_lossy().as_bytes(),
                    )
                };
                let text = match encoding {
                    Some(encoding) => encoding.decode(&bytes).0,
                    None => crate::browser::decode_mime_text(&bytes, &mime),
                };
                Value::String(text.as_ref().into())
            }
        };
        self.charge(1 + bytes.len() / 64)?;
        Ok((result, bytes.len()))
    }

    fn file_reader_loading(&mut self) -> RuntimeResult<Fault> {
        Ok(Fault::Throw(self.dom_exception(
            "InvalidStateError".into(),
            "FileReader is already reading a Blob".into(),
        )?))
    }

    fn update_file_reader(&mut self, reader: ObjectId, phase: ReadState, result: Value) {
        let object = &mut self.objects[reader.0];
        let ObjectKind::FileReader(state) = &mut object.kind else {
            unreachable!()
        };
        state.state = phase;
        object.properties.insert("result".into(), result);
        object
            .properties
            .insert("readyState".into(), Value::Number(f64::from(phase as u8)));
    }

    fn file_reader_is_current(&self, reader: ObjectId, generation: u64, phase: ReadState) -> bool {
        matches!(
            self.objects[reader.0].kind,
            ObjectKind::FileReader(state) if state.generation == generation && state.state == phase
        )
    }

    pub(super) fn run_file_read(&mut self, mut read: FileRead) -> RuntimeResult<()> {
        let reader = read.reader;
        let generation = read.generation;
        if !self.file_reader_is_current(reader, generation, ReadState::Loading) {
            return Ok(());
        }
        let size = read.size;
        match read.stage {
            ReadStage::Start => {
                self.fire_file_reader_progress(reader, "loadstart", 0, size, true)?;
                read.stage = if size == 0 {
                    ReadStage::Finish
                } else {
                    ReadStage::Progress
                };
            }
            ReadStage::Progress => {
                self.fire_file_reader_progress(reader, "progress", size, size, true)?;
                read.stage = ReadStage::Finish;
            }
            ReadStage::Finish => {
                self.update_file_reader(reader, ReadState::Done, read.result);
                self.fire_file_reader_progress(reader, "load", size, size, true)?;
                if self.file_reader_is_current(reader, generation, ReadState::Done) {
                    self.fire_file_reader_progress(reader, "loadend", size, size, true)?;
                }
                return Ok(());
            }
        }
        if self.file_reader_is_current(reader, generation, ReadState::Loading) {
            self.reschedule_file_read(read);
        }
        Ok(())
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
            let Value::Object(id) = value else {
                unreachable!()
            };
            let is_file = if let Some(&proto) = self.intrinsics.clone_prototypes.get("File") {
                self.prototype_chain_contains(id, proto)?
            } else {
                false
            };
            let filename = filename.filter(|v| *v != Value::Undefined);
            let file = if is_file && filename.is_none() {
                Some(id)
            } else {
                None
            };
            let name = match filename {
                Some(name) => self.as_string(name)?.to_string_lossy(),
                None if is_file => match self.property(&value, &"name".into()) {
                    Value::String(name) => name.to_string_lossy(),
                    _ => String::new(),
                },
                None => "blob".into(),
            };
            let modified = match self.property(&value, &"lastModified".into()) {
                Value::Number(n) if is_file => n as u64,
                _ => super::worker::now_millis() as u64,
            };
            let mut entry = Entry::Blob {
                bytes,
                mime,
                name,
                modified,
                file,
            };
            self.prepare_form_file(&mut entry)?;
            return Ok(entry);
        }
        if filename.is_some() {
            return Err(Error::new(ErrorKind::Type, "A filename requires a Blob").into());
        }
        Ok(Entry::Text(self.as_string(value)?.to_string_lossy()))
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
                            ..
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
    fn prepare_form_file(&mut self, entry: &mut Entry) -> RuntimeResult<()> {
        if let Entry::Blob {
            bytes,
            mime,
            name,
            modified,
            file,
        } = entry
            && file.is_none()
        {
            let size = bytes.len();
            let id = self.object(ObjectKind::Blob(super::worker::Blob {
                bytes: bytes.clone(),
                mime: mime.clone(),
            }))?;
            self.objects[id.0].prototype = self.intrinsics.clone_prototypes.get("File").copied();
            for (key, value) in [
                ("name", Value::String(name.as_str().into())),
                ("type", Value::String(mime.as_str().into())),
                ("size", Value::Number(size as f64)),
                ("lastModified", Value::Number(*modified as f64)),
            ] {
                self.objects[id.0].properties.insert(key.into(), value);
                self.objects[id.0]
                    .descriptors
                    .insert(key.into(), Attributes::data(false, true, false));
            }
            *file = Some(id);
        }
        Ok(())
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
            let constructor = self.property(&Value::Object(ObjectId::GLOBAL), &"FileList".into());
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
            let constructor = self.property(&Value::Object(ObjectId::GLOBAL), &"File".into());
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
        self.objects[id.0].prototype = Some(self.dom.as_ref().unwrap().validity_prototype);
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

impl Entry {
    pub(super) fn value(&self) -> Value {
        match self {
            Self::Text(s) => Value::String(s.as_str().into()),
            Self::Blob { file, .. } => {
                Value::Object(file.expect("FormData initializes File objects on insertion"))
            }
        }
    }
}
