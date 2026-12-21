//! Body mixin for both Request and Response. Network bodies have a fast path
//! for moving the original bytes. For a web-authored stream, keep just one
//! pending read and copy the addressed range of each Uint8Array when it arrives.
use super::super::{binary::Element, streams::Method as StreamMethod};
use super::{
    BodyBytes, Error, Fault, Method, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    type_error,
};
use crate::browser::fetch::{
    FETCH_BODY_LIMIT, FetchBudget, FetchBudgetGuard, TAB_FETCH_BODY_LIMIT,
};
use std::sync::Arc;

#[derive(Debug)]
pub(in crate::js::runtime) struct BodyRead {
    pub(in crate::js::runtime) reader: ObjectId,
    pub(in crate::js::runtime) promise: ObjectId,
    method: Method,
    mime: String,
    bytes: Vec<u8>,
    budget: FetchBudgetGuard,
}

impl BodyRead {
    fn append(&mut self, chunk: &[u8]) -> Result<(), Error> {
        if chunk.len() > FETCH_BODY_LIMIT.saturating_sub(self.bytes.len()) {
            return Err(type_error("Body exceeds the fetch size limit"));
        }
        self.budget.grow(chunk.len()).map_err(type_error)?;
        self.bytes
            .try_reserve(chunk.len())
            .map_err(|_| type_error("Could not allocate body"))?;
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }
}

impl Realm {
    fn body_mime(&self, response: ObjectId) -> String {
        if let Some(Value::Object(id)) = self.object_property(response, &"headers".into())
            && let ObjectKind::FetchHeaders(headers, _) = &self.objects[id.0].kind
            && let Some(content_type) = headers
                .get("content-type")
                .and_then(|header| header.to_str().ok())
        {
            return content_type.to_owned();
        }
        String::new()
    }

    pub(super) fn consume_response(
        &mut self,
        receiver: Value,
        method: Method,
        promise: ObjectId,
    ) -> RuntimeResult<()> {
        let Value::Object(id) = receiver else {
            return Err(type_error("Invalid body receiver").into());
        };
        let ObjectKind::FetchResponse(response) = &self.objects[id.0].kind else {
            return Err(type_error("Invalid body receiver").into());
        };
        let mime = if matches!(method, Method::Blob | Method::FormData) {
            self.body_mime(id)
        } else {
            String::new()
        };
        if let Some(stream) = response.body
            && !self.buffered_bytes(stream)
        {
            self.require_unused_stream(stream)?;
            let Value::Object(reader) = self.stream_native(
                StreamMethod::GetReader,
                Value::Object(stream),
                Value::Undefined,
            )?
            else {
                return Err(type_error("Cannot read stream").into());
            };
            let pool = match &self.fetch {
                Some(host) => host.transport.body_budget(),
                None => self
                    .fetch_bodies
                    .stream_budget
                    .get_or_insert_with(|| Arc::new(FetchBudget::new(TAB_FETCH_BODY_LIMIT))),
            };
            let budget = pool
                .reserve(0)
                .ok_or_else(|| type_error("Fetch memory limit exceeded"))?;
            let state = self.object(ObjectKind::BodyRead(Box::new(BodyRead {
                reader,
                promise,
                method,
                mime,
                bytes: Vec::new(),
                budget,
            })))?;
            return self.read_next_body_chunk(state, reader);
        }
        let body = self.consume_response_body(receiver)?;
        let result = self.decode_body(method, &mime, body);
        self.settle_host_promise(promise, result)
    }

    fn read_next_body_chunk(&mut self, state: ObjectId, reader: ObjectId) -> RuntimeResult<()> {
        let Value::Object(next) =
            self.stream_native(StreamMethod::Read, Value::Object(reader), Value::Undefined)?
        else {
            return Err(type_error("Cannot read stream").into());
        };
        let yes = self.object(ObjectKind::Native(Native::Fetch(Method::ReadBody(
            state, false,
        ))))?;
        let no = self.object(ObjectKind::Native(Native::Fetch(Method::ReadBody(
            state, true,
        ))))?;
        self.observe_host_promise(next, Value::Object(yes), Value::Object(no))
    }

    pub(super) fn advance_body_read(
        &mut self,
        id: ObjectId,
        value: Value,
        rejected: bool,
    ) -> RuntimeResult<Value> {
        let ObjectKind::BodyRead(mut state) =
            std::mem::replace(&mut self.objects[id.0].kind, ObjectKind::Ordinary)
        else {
            return Ok(Value::Undefined);
        };
        let promise = state.promise;
        let result = if rejected {
            Err(Fault::Throw(value))
        } else if let Value::Object(result) = value {
            if self.object_property(result, &"done".into()) == Some(Value::Boolean(true)) {
                self.decode_body(
                    state.method,
                    &state.mime,
                    BodyBytes {
                        bytes: state.bytes,
                        budget: Some(Arc::new(state.budget)),
                    },
                )
            } else if let Some(Value::Object(chunk)) = self.object_property(result, &"value".into())
                && matches!(self.objects[chunk.0].kind, ObjectKind::TypedArray(view) if view.element == Element::U8)
                && let Some(bytes) = self.buffer_source(chunk)
            {
                let length = bytes.len();
                let append = state.append(bytes);
                self.charge(1 + length / 16_384)?;
                match append {
                    Ok(()) => {
                        let reader = state.reader;
                        self.objects[id.0].kind = ObjectKind::BodyRead(state);
                        if let Err(error) = self.read_next_body_chunk(id, reader) {
                            self.settle_host_promise(promise, Err(error))?;
                        }
                        return Ok(Value::Undefined);
                    }
                    Err(error) => Err(error.into()),
                }
            } else {
                Err(type_error("A body stream must supply Uint8Array chunks").into())
            }
        } else {
            Err(type_error("Invalid stream read result").into())
        };
        self.settle_host_promise(promise, result)?;
        Ok(Value::Undefined)
    }

    fn decode_body(&mut self, method: Method, mime: &str, body: BodyBytes) -> RuntimeResult<Value> {
        let BodyBytes { bytes, budget } = body;
        let value = match method {
            Method::ArrayBuffer => self.array_buffer(bytes).map(Value::Object)?,
            Method::Bytes => self.byte_array(bytes)?,
            Method::Blob => {
                let mime = mime.trim().to_ascii_lowercase();
                let mime = if mime
                    .split(';')
                    .next()
                    .is_some_and(|s| s.contains('/') && s != "*/*")
                {
                    mime
                } else {
                    String::new()
                };
                Value::Object(self.new_blob(bytes.into(), mime)?)
            }
            Method::FormData => {
                let entries = super::form_data::decode(&bytes, mime)?;
                self.charge(1 + entries.len())?;
                let form = self.object(ObjectKind::FormData(entries))?;
                self.objects[form.0].prototype = self.intrinsics.form_data_prototype;
                Value::Object(form)
            }
            Method::Text | Method::Json => {
                let text =
                    String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
                if matches!(method, Method::Text) {
                    Value::String(text.as_ref().into())
                } else {
                    self.parse_json(&text.as_ref().into())?
                }
            }
            _ => unreachable!(),
        };
        if let Some(budget) = budget {
            self.retain_fetch_value(&value, budget);
        }
        Ok(value)
    }
}
