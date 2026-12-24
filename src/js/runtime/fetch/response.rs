//! Fetch Response constructors and statics.
use super::{
    Attributes, Error, ErrorKind, FetchResponse, Guard, HeaderValue, JsString, Method, ObjectId,
    ObjectKind, Realm, Response, RuntimeResult, Url, Value, type_error,
};

struct ResponseFields<'a> {
    status: u16,
    status_text: JsString,
    url: &'a str,
    kind: &'static str,
    redirected: bool,
    headers: ObjectId,
    body: Option<ObjectId>,
}

impl Realm {
    pub(in crate::js::runtime) fn construct_response(
        &mut self,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let body = arguments.next().unwrap_or(Value::Undefined);
        let init = arguments.next().unwrap_or(Value::Undefined);
        self.init_response(body, init, false)
    }

    fn response_status(&mut self, value: Value, default: u16) -> RuntimeResult<u16> {
        if value == Value::Undefined {
            return Ok(default);
        }
        let number = self.as_number(value)?;
        Ok(number.trunc().rem_euclid(65536.0) as u16)
    }

    fn init_response(&mut self, body: Value, init: Value, json: bool) -> RuntimeResult<Value> {
        let (mut status, mut status_text, mut headers) = (200, Vec::new(), Value::Undefined);
        if !init.nullish() {
            if !matches!(init, Value::Object(_)) {
                return Err(type_error("Response options must be a dictionary").into());
            }
            headers = self.read_property(&init, &"headers".into())?;
            let code = self.read_property(&init, &"status".into())?;
            status = self.response_status(code, 200)?;
            let text = self.read_property(&init, &"statusText".into())?;
            if text != Value::Undefined {
                status_text = self.fetch_bytes(text)?;
            }
        }
        if !(200..=599).contains(&status) {
            return Err(Error::new(ErrorKind::Range, "Invalid Response status").into());
        }
        if status_text
            .iter()
            .any(|&b| b != b'\t' && (b < 32 || b == 127))
        {
            return Err(type_error("Invalid Response status text").into());
        }
        let headers = self.guarded_headers(headers, Guard::Response)?;
        let stream = if body.nullish() {
            None
        } else if matches!(status, 204 | 205 | 304) {
            return Err(type_error("A null body status cannot have a body").into());
        } else if let Value::Object(id) = body
            && matches!(self.objects[id.0].kind, ObjectKind::Stream(_))
        {
            self.require_unused_stream(id)?;
            Some(id)
        } else {
            let (bytes, kind) = self.body_init(body)?;
            let kind = if json {
                Some(HeaderValue::from_static("application/json"))
            } else {
                kind
            };
            if let Some(kind) = kind
                && let ObjectKind::FetchHeaders(map, _) = &mut self.objects[headers.0].kind
                && !map.contains_key("content-type")
            {
                map.try_insert("content-type", kind)
                    .map_err(|_| type_error("Too many headers"))?;
            }
            Some(self.buffered_stream(bytes, None)?)
        };
        self.response_object(ResponseFields {
            status,
            status_text: JsString::from_units(status_text.into_iter().map(u16::from).collect()),
            url: "",
            kind: "default",
            redirected: false,
            headers,
            body: stream,
        })
    }

    pub(super) fn static_response(
        &mut self,
        method: Method,
        first: Value,
        init: Value,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::StaticJson) {
            let body = self.json_native(super::super::json::Method::Stringify, vec![first])?;
            if body == Value::Undefined {
                return Err(type_error("Value is not JSON serializable").into());
            }
            return self.init_response(body, init, true);
        }
        let headers = self.guarded_headers(Value::Undefined, Guard::Immutable)?;
        let (status, kind) = if matches!(method, Method::Redirect) {
            let text = self.as_string(first)?.to_string_lossy();
            let location = if let Some(dom) = &self.dom {
                dom.resolve_document_url(&text)
            } else if let Some(base) = self.worker_base_url() {
                base.join(&text)
            } else {
                Url::parse(&text)
            }
            .map_err(|_| type_error("Invalid redirect URL"))?;
            let status = self.response_status(init, 302)?;
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                return Err(Error::new(ErrorKind::Range, "Invalid redirect status").into());
            }
            let location = HeaderValue::from_str(location.as_str())
                .map_err(|_| type_error("Invalid redirect URL"))?;
            if let ObjectKind::FetchHeaders(map, _) = &mut self.objects[headers.0].kind {
                map.insert("location", location);
            }
            (status, "default")
        } else {
            (0, "error")
        };
        self.response_object(ResponseFields {
            status,
            status_text: "".into(),
            url: "",
            kind,
            redirected: false,
            headers,
            body: None,
        })
    }

    pub(in crate::js::runtime) fn fetch_response(
        &mut self,
        response: FetchResponse,
        signal: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        self.network_response(response, signal, None)
    }

    pub(super) fn network_response(
        &mut self,
        response: FetchResponse,
        signal: Option<ObjectId>,
        stream: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let headers = self.object(ObjectKind::FetchHeaders(response.headers, Guard::Immutable))?;
        self.objects[headers.0].prototype = self.intrinsics.fetch_headers_prototype;
        let budget = std::sync::Arc::new(response.budget);
        let body = response
            .body
            .map(|bytes| self.buffered_stream_with_budget(bytes, signal, Some(budget)))
            .transpose()?
            .or(stream);
        let kind = if response.status == 0 && response.url.is_empty() {
            "opaque"
        } else if response.status == 0 {
            "opaqueredirect"
        } else if response.cors {
            "cors"
        } else {
            "basic"
        };
        self.response_object(ResponseFields {
            status: response.status,
            status_text: response.status_text.into(),
            url: &response.url,
            kind,
            redirected: response.redirected,
            headers,
            body,
        })
    }

    fn response_object(&mut self, fields: ResponseFields<'_>) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::FetchResponse(Response { body: fields.body }))?;
        let object = &mut self.objects[id.0];
        object.prototype = self.intrinsics.fetch_responses_prototype;
        for (name, value) in [
            ("url", Value::String(fields.url.into())),
            ("status", Value::Number(f64::from(fields.status))),
            ("statusText", Value::String(fields.status_text)),
            ("ok", Value::Boolean((200..300).contains(&fields.status))),
            ("redirected", Value::Boolean(fields.redirected)),
            ("type", Value::String(fields.kind.into())),
            ("headers", Value::Object(fields.headers)),
            ("body", fields.body.map_or(Value::Null, Value::Object)),
        ] {
            object.properties.insert(name.into(), value);
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, true, false));
        }
        object
            .descriptors
            .insert("bodyUsed".into(), Attributes::data(false, true, false));
        Ok(Value::Object(id))
    }
}
