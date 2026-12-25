//! Persistent structured clones use the same graph and validation as
//! structuredClone. All edges are indices, never in-process handles.
use super::{Graph, MAX_CLONE_BYTES, Realm, RuntimeResult, StoredObject, StoredValue, Value};
use crate::js::runtime::{collections::Kind, regexp::Pattern};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

pub(super) mod number {
    use super::*;
    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        v.to_bits().serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        Ok(f64::from_bits(u64::deserialize(d)?))
    }
}

pub(super) mod point {
    use super::*;
    pub fn serialize<S: Serializer>(v: &[f64; 4], s: S) -> Result<S::Ok, S::Error> {
        v.map(f64::to_bits).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[f64; 4], D::Error> {
        Ok(<[u64; 4]>::deserialize(d)?.map(f64::from_bits))
    }
}

pub(super) mod pattern {
    use super::*;
    pub fn serialize<S: Serializer>(v: &Pattern, s: S) -> Result<S::Ok, S::Error> {
        v.serialized_pattern().serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<std::sync::Arc<Pattern>, D::Error> {
        let (source, flags) = <(String, String)>::deserialize(d)?;
        Pattern::parse(source, flags)
            .map(std::sync::Arc::new)
            .map_err(|_| D::Error::custom("invalid regular expression"))
    }
}

pub(super) mod bytes {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        STANDARD.encode(v).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(d)?)
            .map_err(D::Error::custom)
    }
}
pub(super) fn error_name<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let name = String::deserialize(d)?;
    [
        "Error",
        "EvalError",
        "RangeError",
        "ReferenceError",
        "SyntaxError",
        "TypeError",
        "URIError",
    ]
    .into_iter()
    .find(|&v| v == name)
    .map(str::to_owned)
    .ok_or_else(|| D::Error::custom("invalid error type"))
}

impl Graph {
    fn valid_snapshot(&self) -> bool {
        let valid = |v: &StoredValue| !matches!(v,StoredValue::Object(i) if *i>=self.objects.len());
        valid(&self.root)
            && self.objects.iter().all(|obj| match obj {
                StoredObject::Plain(properties)
                | StoredObject::Array(_, properties)
                | StoredObject::Error { properties, .. } => {
                    properties.iter().all(|(_, v)| valid(v))
                }
                StoredObject::Buffer(data, max, _) => {
                    max.is_none_or(|n| n >= data.len() && n <= u32::MAX as usize)
                }
                StoredObject::View {
                    buffer,
                    offset,
                    length,
                    element,
                    data_view,
                    ..
                } => {
                    let Some(StoredObject::Buffer(data, ..)) = self.objects.get(*buffer) else {
                        return false;
                    };
                    let width = if *data_view { 1 } else { element.size() };
                    offset.is_multiple_of(width)
                        && length
                            .checked_mul(width)
                            .and_then(|n| n.checked_add(*offset))
                            .is_some_and(|n| n <= data.len())
                }
                StoredObject::Collection(kind, entries) => {
                    matches!(kind, Kind::Set | Kind::Map)
                        && entries.iter().all(|(k, v)| valid(k) && valid(v))
                }
                StoredObject::Boxed(v) => matches!(
                    v,
                    StoredValue::Number(_)
                        | StoredValue::BigInt(_)
                        | StoredValue::String(_)
                        | StoredValue::Boolean(_)
                ),
                StoredObject::Shared(_) | StoredObject::Port(_) => false,
                _ => true,
            })
    }

    pub(in crate::js::runtime) fn encode(realm: &mut Realm, value: Value) -> RuntimeResult<String> {
        let graph = Self::capture_for_storage(realm, value, MAX_CLONE_BYTES)?;
        if let Ok(data) = serde_json::to_string(&(1u8, graph))
            && data.len() <= MAX_CLONE_BYTES
        {
            Ok(data)
        } else {
            Err(realm.clone_error("Stored value is too large")?)
        }
    }
    pub(in crate::js::runtime) fn decode(realm: &mut Realm, text: &str) -> RuntimeResult<Value> {
        if text.len() <= MAX_CLONE_BYTES
            && let Ok((1, graph)) = serde_json::from_str::<(u8, Self)>(text)
            && graph.valid_snapshot()
        {
            graph.restore(realm)
        } else {
            Err(realm.clone_error("Invalid stored value")?)
        }
    }
}
