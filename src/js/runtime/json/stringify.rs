use std::collections::HashSet;

use super::{Error, ErrorKind, JsString, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
use crate::js::value::number_text;

pub(super) fn stringify(
    realm: &mut Realm,
    value: Value,
    replacer: Value,
    space: Value,
) -> RuntimeResult<Value> {
    let mut names = None;
    if let Value::Object(id) = replacer
        && let ObjectKind::Array(length) = realm.objects[id.0].kind
    {
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        for index in 0..length {
            realm.charge(1)?;
            let item = realm.read_property(&replacer, &index.to_string().as_str().into())?;
            if is_string_or_number(realm, &item) {
                let item = realm.as_string(item)?;
                if seen.insert(item.clone()) {
                    keys.push(item);
                }
            }
        }
        names = Some(keys);
    }
    let gap = match &space {
        Value::Number(_) => {
            vec![u16::from(b' '); realm.as_number(space)?.clamp(0.0, 10.0) as usize]
        }
        Value::String(text) => text.units().iter().copied().take(10).collect(),
        Value::Object(id) => match &realm.objects[id.0].kind {
            ObjectKind::Boxed(Value::Number(_)) => {
                vec![u16::from(b' '); realm.as_number(space)?.clamp(0.0, 10.0) as usize]
            }
            ObjectKind::Boxed(Value::String(_)) => realm
                .as_string(space)?
                .units()
                .iter()
                .copied()
                .take(10)
                .collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let mut writer = Writer {
        output: Vec::new(),
        parents: Vec::new(),
        names,
        replacer: realm.callable(&replacer).then_some(replacer),
        gap,
    };
    let wrapper = realm.json_wrapper(value)?;
    let Some(value) = writer.property(realm, wrapper, "".into())? else {
        return Ok(Value::Undefined);
    };
    writer.value(realm, value)?;
    Ok(Value::String(JsString::from_units(writer.output)))
}

fn is_string_or_number(realm: &Realm, value: &Value) -> bool {
    match value {
        Value::String(_) | Value::Number(_) => true,
        Value::Object(id) => matches!(
            realm.objects[id.0].kind,
            ObjectKind::Boxed(Value::String(_) | Value::Number(_))
        ),
        _ => false,
    }
}

struct Writer {
    output: Vec<u16>,
    parents: Vec<ObjectId>,
    names: Option<Vec<JsString>>,
    replacer: Option<Value>,
    gap: Vec<u16>,
}

impl Writer {
    fn property(
        &self,
        realm: &mut Realm,
        object: ObjectId,
        key: JsString,
    ) -> RuntimeResult<Option<Value>> {
        realm.charge(1)?;
        let holder = Value::Object(object);
        let mut value = realm.read_property(&holder, &key.clone().into())?;
        if matches!(value, Value::Object(_)) {
            let to_json = realm.read_property(&value, &"toJSON".into())?;
            if realm.callable(&to_json) {
                value = realm.call(to_json, value, vec![Value::String(key.clone())])?;
            }
        }
        if let Some(replacer) = &self.replacer {
            value = realm.call(replacer.clone(), holder, vec![Value::String(key), value])?;
        }
        if let Value::Object(id) = value {
            value = match &realm.objects[id.0].kind {
                ObjectKind::Function(_) | ObjectKind::BoundFunction(_) | ObjectKind::Native(_) => {
                    return Ok(None);
                }
                ObjectKind::Boxed(Value::Number(_)) => Value::Number(realm.as_number(value)?),
                ObjectKind::Boxed(Value::String(_)) => Value::String(realm.as_string(value)?),
                ObjectKind::Boxed(value @ Value::Boolean(_)) => value.clone(),
                _ => value,
            };
        }
        Ok((!matches!(value, Value::Undefined | Value::Symbol(_))).then_some(value))
    }

    fn value(&mut self, realm: &mut Realm, value: Value) -> RuntimeResult<()> {
        match value {
            Value::Object(id) => {
                if let ObjectKind::RawJson(text) = &realm.objects[id.0].kind {
                    let text = text.clone();
                    realm.charge(text.units().len())?;
                    self.output.extend_from_slice(text.units());
                    Ok(())
                } else {
                    self.container(realm, id)
                }
            }
            Value::String(text) => self.quote(realm, &text),
            Value::Number(number) if number.is_finite() => self.ascii(realm, &number_text(number)),
            Value::BigInt(_) => Err(Error::new(
                ErrorKind::Type,
                "BigInt values cannot be serialized to JSON",
            )
            .into()),
            Value::Number(_) | Value::Null | Value::Undefined | Value::Symbol(_) => {
                self.ascii(realm, "null")
            }
            Value::Boolean(value) => self.ascii(realm, if value { "true" } else { "false" }),
        }
    }

    fn container(&mut self, realm: &mut Realm, object: ObjectId) -> RuntimeResult<()> {
        if self.parents.contains(&object) {
            return Err(Error::new(ErrorKind::Type, "Cannot serialize a cyclic object").into());
        }
        if self.parents.len() >= 96 {
            return Err(Error::new(ErrorKind::Range, "JSON nesting limit exceeded").into());
        }
        self.parents.push(object);
        let array = match realm.objects[object.0].kind {
            ObjectKind::Array(length) => Some(length),
            _ => None,
        };
        self.ascii(realm, if array.is_some() { "[" } else { "{" })?;
        let mut has_members = false;
        if let Some(length) = array {
            for index in 0..length {
                let value = self.property(realm, object, index.to_string().as_str().into())?;
                self.separator(realm, has_members)?;
                has_members = true;
                self.value(realm, value.unwrap_or(Value::Null))?;
            }
        } else {
            let keys = self
                .names
                .clone()
                .unwrap_or_else(|| realm.enumerable_own_keys(object));
            for key in keys {
                let Some(value) = self.property(realm, object, key.clone())? else {
                    continue;
                };
                self.separator(realm, has_members)?;
                has_members = true;
                self.quote(realm, &key)?;
                self.ascii(realm, if self.gap.is_empty() { ":" } else { ": " })?;
                self.value(realm, value)?;
            }
        }
        self.parents.pop();
        if has_members {
            self.indent(realm)?;
        }
        self.ascii(realm, if array.is_some() { "]" } else { "}" })
    }

    fn separator(&mut self, realm: &mut Realm, has_members: bool) -> RuntimeResult<()> {
        if has_members {
            self.ascii(realm, ",")?;
        }
        self.indent(realm)
    }

    fn indent(&mut self, realm: &mut Realm) -> RuntimeResult<()> {
        if self.gap.is_empty() {
            return Ok(());
        }
        realm.charge(1 + self.gap.len() * self.parents.len())?;
        self.output.push(u16::from(b'\n'));
        for _ in &self.parents {
            self.output.extend(&self.gap);
        }
        Ok(())
    }

    fn ascii(&mut self, realm: &mut Realm, text: &str) -> RuntimeResult<()> {
        realm.charge(text.len())?;
        self.output.extend(text.bytes().map(u16::from));
        Ok(())
    }

    fn quote(&mut self, realm: &mut Realm, text: &JsString) -> RuntimeResult<()> {
        self.ascii(realm, "\"")?;
        for character in char::decode_utf16(text.units().iter().copied()) {
            match character {
                Ok('"') => self.ascii(realm, "\\\"")?,
                Ok('\\') => self.ascii(realm, "\\\\")?,
                Ok('\u{8}') => self.ascii(realm, "\\b")?,
                Ok('\u{c}') => self.ascii(realm, "\\f")?,
                Ok('\n') => self.ascii(realm, "\\n")?,
                Ok('\r') => self.ascii(realm, "\\r")?,
                Ok('\t') => self.ascii(realm, "\\t")?,
                Ok(control @ '\u{0}'..='\u{1f}') => {
                    self.ascii(realm, &format!("\\u{:04x}", control as u32))?
                }
                Ok(character) => {
                    let mut units = [0; 2];
                    let units = character.encode_utf16(&mut units);
                    realm.charge(units.len())?;
                    self.output.extend_from_slice(units);
                }
                Err(error) => {
                    self.ascii(realm, &format!("\\u{:04x}", error.unpaired_surrogate()))?
                }
            }
        }
        self.ascii(realm, "\"")
    }
}
