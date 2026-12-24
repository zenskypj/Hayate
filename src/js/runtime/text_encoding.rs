use encoding_rs::{CoderResult, DecoderResult, Encoding, REPLACEMENT, UTF_8};

use super::{JsString, Native, ObjectKind, Realm, RuntimeResult};
use crate::js::{Error, ErrorKind, Value, value::ObjectId};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Encoder,
    Decoder,
    Encode,
    EncodeInto,
    Decode,
}

pub(super) struct Decoder {
    encoding: &'static Encoding,
    fatal: bool,
    ignore_bom: bool,
    stream: Option<encoding_rs::Decoder>,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        format
            .debug_struct("TextDecoder")
            .field("encoding", &self.encoding.name())
            .field("fatal", &self.fatal)
            .field("ignore_bom", &self.ignore_bom)
            .finish_non_exhaustive()
    }
}

impl Realm {
    pub(super) fn install_text_encoding(&mut self) {
        for (name, constructor_kind, method_name, method_kind) in [
            ("TextEncoder", Method::Encoder, "encode", Method::Encode),
            ("TextDecoder", Method::Decoder, "decode", Method::Decode),
        ] {
            let constructor =
                self.builtin(ObjectKind::Native(Native::TextEncoding(constructor_kind)));
            let prototype = self.builtin(ObjectKind::Ordinary);
            let method = self.builtin(ObjectKind::Native(Native::TextEncoding(method_kind)));
            self.link_constructor(constructor, prototype);
            self.install_builtin_method(prototype, method_name, method);
            if matches!(constructor_kind, Method::Encoder) {
                let encode_into =
                    self.builtin(ObjectKind::Native(Native::TextEncoding(Method::EncodeInto)));
                self.install_builtin_method(prototype, "encodeInto", encode_into);
            }
            self.define_global(name, constructor);
        }
    }

    pub(super) fn construct_text_encoding(
        &mut self,
        constructor: ObjectId,
        method: Method,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let (kind, encoding, options) = match method {
            Method::Encoder => (ObjectKind::TextEncoder, "utf-8".to_owned(), None),
            Method::Decoder => {
                let encoding = match arguments.first() {
                    None | Some(Value::Undefined) => UTF_8,
                    Some(label) => {
                        let label = self.as_string(label.clone())?.to_string_lossy();
                        Encoding::for_label(label.as_bytes())
                            .filter(|&encoding| encoding != REPLACEMENT)
                            .ok_or_else(|| {
                                Error::new(ErrorKind::Range, "unsupported encoding label")
                            })?
                    }
                };
                let read_option = |realm: &mut Realm, name: &str| -> RuntimeResult<bool> {
                    match arguments.get(1) {
                        None | Some(Value::Null | Value::Undefined) => Ok(false),
                        Some(options @ Value::Object(_)) => {
                            Ok(realm.read_property(options, &name.into())?.truthy())
                        }
                        Some(_) => {
                            Err(Error::new(ErrorKind::Type, "invalid TextDecoder options").into())
                        }
                    }
                };
                let fatal = read_option(self, "fatal")?;
                let ignore_bom = read_option(self, "ignoreBOM")?;
                let decoder = Decoder {
                    encoding,
                    fatal,
                    ignore_bom,
                    stream: None,
                };
                (
                    ObjectKind::TextDecoder(decoder),
                    encoding.name().to_ascii_lowercase(),
                    Some((fatal, ignore_bom)),
                )
            }
            _ => unreachable!(),
        };
        let prototype = self.read_property(&Value::Object(constructor), &"prototype".into())?;
        let object = self.object(kind)?;
        if let Value::Object(prototype) = prototype {
            self.objects[object.0].prototype = Some(prototype);
        }
        self.objects[object.0]
            .properties
            .insert("encoding".into(), Value::String(encoding.as_str().into()));
        self.objects[object.0].descriptors.insert(
            "encoding".into(),
            super::properties::Attributes::data(false, true, true),
        );
        if let Some((fatal, ignore_bom)) = options {
            for (key, value) in [("fatal", fatal), ("ignoreBOM", ignore_bom)] {
                self.objects[object.0]
                    .properties
                    .insert(key.into(), Value::Boolean(value));
                self.objects[object.0].descriptors.insert(
                    key.into(),
                    super::properties::Attributes::data(false, true, true),
                );
            }
        }
        Ok(Value::Object(object))
    }

    pub(super) fn text_encoding(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(receiver) = receiver else {
            return Err(Error::new(ErrorKind::Type, "invalid text encoding receiver").into());
        };
        let input = arguments.first().cloned().unwrap_or(Value::Undefined);
        match (&self.objects[receiver.0].kind, method) {
            (ObjectKind::TextEncoder, Method::Encode) => {
                let bytes = if input == Value::Undefined {
                    Vec::new()
                } else {
                    self.as_string(input)?.to_string_lossy().into_bytes()
                };
                self.charge(1 + bytes.len())?;
                self.byte_array(bytes)
            }
            (ObjectKind::TextEncoder, Method::EncodeInto) => {
                let [source, Value::Object(destination), ..] = arguments.as_slice() else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "encodeInto requires a source and a Uint8Array",
                    )
                    .into());
                };
                let source = self.as_string(source.clone())?;
                self.charge(1 + source.units().len())?;
                let result = self.object(ObjectKind::Ordinary)?;
                let ObjectKind::TypedArray(view) = self.objects[destination.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "encodeInto destination must be a Uint8Array",
                    )
                    .into());
                };
                if view.element != super::binary::Element::U8 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "encodeInto destination must be a Uint8Array",
                    )
                    .into());
                }
                if matches!(
                    self.objects[view.buffer.0].kind,
                    ObjectKind::DetachedArrayBuffer
                ) {
                    self.set_property(result, "read".into(), Value::Number(0.))?;
                    self.set_property(result, "written".into(), Value::Number(0.))?;
                    return Ok(Value::Object(result));
                }
                self.require_mutable_buffer(view.buffer)?;
                let current = self.current_view(view);
                let mut temporary = Vec::new();
                let shared = matches!(
                    self.objects[view.buffer.0].kind,
                    ObjectKind::SharedArrayBuffer(_)
                );
                let destination = if shared {
                    temporary.resize(
                        current
                            .map_or(0, |v| v.byte_length())
                            .min(source.units().len().saturating_mul(3)),
                        0,
                    );
                    temporary.as_mut_slice()
                } else {
                    self.byte_view_mut(view)
                };
                let mut read = 0;
                let mut written = 0;
                for character in char::decode_utf16(source.units().iter().copied()) {
                    let character = character.unwrap_or(char::REPLACEMENT_CHARACTER);
                    let mut storage = [0; 4];
                    let bytes = character.encode_utf8(&mut storage).as_bytes();
                    if bytes.len() > destination.len() - written {
                        break;
                    }
                    destination[written..written + bytes.len()].copy_from_slice(bytes);
                    written += bytes.len();
                    read += character.len_utf16();
                }
                if shared && let Some(view) = current {
                    self.write_view_bytes(view, 0, &temporary[..written]);
                }
                self.set_property(result, "read".into(), Value::Number(read as f64))?;
                self.set_property(result, "written".into(), Value::Number(written as f64))?;
                Ok(Value::Object(result))
            }
            (ObjectKind::TextDecoder(_), Method::Decode) => {
                if !matches!(&input, Value::Undefined)
                    && !matches!(&input, Value::Object(id) if matches!(
                        self.objects[id.0].kind,
                        ObjectKind::ArrayBuffer(_) | ObjectKind::SharedArrayBuffer(_) | ObjectKind::DetachedArrayBuffer
                            | ObjectKind::TypedArray(_) | ObjectKind::DataView(_)
                    ))
                {
                    return Err(
                        Error::new(ErrorKind::Type, "decode requires a BufferSource").into(),
                    );
                }
                let streaming = match arguments.get(1) {
                    None | Some(Value::Null | Value::Undefined) => false,
                    Some(options @ Value::Object(_)) => {
                        self.read_property(options, &"stream".into())?.truthy()
                    }
                    Some(_) => {
                        return Err(Error::new(ErrorKind::Type, "invalid decode options").into());
                    }
                };
                let budget = self.fetch_value_budget(&input);
                let bytes = match input {
                    Value::Object(id) => self.decoder_bytes(id),
                    _ => Vec::new(),
                };
                self.charge(1 + bytes.len())?;
                let ObjectKind::TextDecoder(decoder) = &mut self.objects[receiver.0].kind else {
                    unreachable!("the receiver was checked before reading options")
                };
                let mut engine = decoder.stream.take().unwrap_or_else(|| {
                    if decoder.ignore_bom {
                        decoder.encoding.new_decoder_without_bom_handling()
                    } else {
                        decoder.encoding.new_decoder_with_bom_removal()
                    }
                });
                let capacity = engine.max_utf8_buffer_length(bytes.len()).ok_or_else(|| {
                    Error::new(ErrorKind::Limit, "decoded string exceeds the byte limit")
                })?;
                let mut text = String::with_capacity(capacity);
                if decoder.fatal {
                    let (result, _) =
                        engine.decode_to_string_without_replacement(&bytes, &mut text, !streaming);
                    match result {
                        DecoderResult::InputEmpty => {}
                        DecoderResult::Malformed(..) => {
                            return Err(
                                Error::new(ErrorKind::Type, "malformed encoded input").into()
                            );
                        }
                        DecoderResult::OutputFull => {
                            return Err(Error::new(
                                ErrorKind::Limit,
                                "decoded string exceeds the byte limit",
                            )
                            .into());
                        }
                    }
                } else if engine.decode_to_string(&bytes, &mut text, !streaming).0
                    == CoderResult::OutputFull
                {
                    return Err(Error::new(
                        ErrorKind::Limit,
                        "decoded string exceeds the byte limit",
                    )
                    .into());
                }
                if streaming {
                    decoder.stream = Some(engine);
                }
                let value = Value::String(JsString::from(text.as_ref()));
                if let Some(budget) = budget {
                    self.retain_fetch_value(&value, budget);
                }
                Ok(value)
            }
            _ => Err(Error::new(ErrorKind::Type, "invalid text encoding receiver").into()),
        }
    }
}
