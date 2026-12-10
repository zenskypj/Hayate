//! Browser-side decoding of requests from an untrusted RTC page bridge.
//! Ids in this message are scoped to the authenticated document transport;
//! they are never accepted as identifiers for another document.

use serde::Deserialize;

const MAX_REQUEST_BYTES: usize = 128 * 1024;
const MAX_SDP_BYTES: usize = 64 * 1024;
const MAX_DATA_BYTES: usize = 16 * 1024;
const MAX_LABEL_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DescriptionKind {
    Offer,
    Answer,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Description {
    #[serde(rename = "type")]
    pub(crate) kind: DescriptionKind,
    pub(crate) sdp: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    New,
    Offer,
    Answer,
    Local(Description),
    Remote(Description),
    Channel(String),
    CloseChannel,
    Playout {
        enabled: bool,
    },
    BindTrack {
        capture: u64,
        kind: crate::browser::permissions::Kind,
    },
    Text(String),
    Binary(Vec<u8>),
    Close,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) peer: u32,
    pub(crate) id: u32,
    pub(crate) operation: Operation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRequest<'a> {
    peer: u32,
    id: u32,
    op: &'a str,
    arg: serde_json::Value,
}

impl Request {
    pub(crate) fn decode(input: &str) -> Option<Self> {
        if input.len() > MAX_REQUEST_BYTES {
            return None;
        }
        let RawRequest { peer, id, op, arg } = serde_json::from_str(input).ok()?;
        if peer == 0 {
            return None;
        }
        let operation = match (op, id, arg) {
            ("new", 0, serde_json::Value::Null) => Operation::New,
            ("close", 0, serde_json::Value::Null) => Operation::Close,
            ("closeChannel", 0, serde_json::Value::Null) => Operation::CloseChannel,
            ("offer", 1.., serde_json::Value::Null) => Operation::Offer,
            ("answer", 1.., serde_json::Value::Null) => Operation::Answer,
            ("playout", 1.., serde_json::Value::Bool(enabled)) => Operation::Playout { enabled },
            ("bindTrack", 1.., serde_json::Value::Object(o)) if o.len() == 2 => {
                let capture = o.get("capture")?.as_u64().filter(|n| *n != 0)?;
                let kind = match o.get("kind")?.as_str()? {
                    "camera" => crate::browser::permissions::Kind::Camera,
                    "microphone" => crate::browser::permissions::Kind::Microphone,
                    _ => return None,
                };
                Operation::BindTrack { capture, kind }
            }
            ("local" | "remote", 1.., arg) => {
                let value: Description = serde_json::from_value(arg).ok()?;
                if value.sdp.is_empty()
                    || value.sdp.len() > MAX_SDP_BYTES
                    || value.sdp.contains('\0')
                {
                    return None;
                }
                if op == "local" {
                    Operation::Local(value)
                } else {
                    Operation::Remote(value)
                }
            }
            ("channel", 0, serde_json::Value::String(value)) if value.len() <= MAX_LABEL_BYTES => {
                Operation::Channel(value)
            }
            ("text", 0, serde_json::Value::String(value)) if value.len() <= MAX_DATA_BYTES => {
                Operation::Text(value)
            }
            ("binary", 0, serde_json::Value::Array(values)) if values.len() <= MAX_DATA_BYTES => {
                let bytes = values
                    .into_iter()
                    .map(|v| u8::try_from(v.as_u64()?).ok())
                    .collect::<Option<Vec<_>>>()?;
                Operation::Binary(bytes)
            }
            _ => return None,
        };
        Some(Request {
            peer,
            id,
            operation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtc_wire_decodes_bounded_binary_and_typed_offer() {
        let msg = Request::decode(r#"{"peer":1,"id":0,"op":"binary","arg":[0,37,255]}"#).unwrap();
        assert_eq!(msg.operation, Operation::Binary(vec![0, 37, 255]));
        let msg = Request::decode(
            r#"{"peer":2,"id":3,"op":"remote","arg":{"type":"offer","sdp":"v=0\r\n"}}"#,
        )
        .unwrap();
        assert_eq!(
            msg.operation,
            Operation::Remote(Description {
                kind: DescriptionKind::Offer,
                sdp: "v=0\r\n".into()
            })
        );
    }

    #[test]
    fn rtc_wire_rejects_wrong_operation_shapes_and_oversize_input() {
        for input in [
            r#"{"peer":0,"id":0,"op":"new","arg":null}"#,
            r#"{"peer":1,"id":0,"op":"offer","arg":null}"#,
            r#"{"peer":1,"id":0,"op":"binary","arg":[256]}"#,
            r#"{"peer":1,"id":1,"op":"close","arg":null}"#,
        ] {
            assert!(Request::decode(input).is_none());
        }
        let large =
            serde_json::json!({"peer":1,"id":0,"op":"text","arg":"界".repeat(MAX_DATA_BYTES)});
        assert!(Request::decode(&large.to_string()).is_none());
        assert!(Request::decode(&" ".repeat(MAX_REQUEST_BYTES + 1)).is_none());
    }
}
