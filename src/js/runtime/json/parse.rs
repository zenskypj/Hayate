use crate::hash::HashMap;
use std::ops::Range;

use super::{Error, ErrorKind, JsString, ObjectId, ObjectKind, Realm, RuntimeResult, Value};

pub(super) struct Snapshot {
    pub value: Value,
    pub span: Range<usize>,
}

pub(super) type Records = HashMap<(usize, JsString), Snapshot>;

pub(super) struct Parser<'a> {
    input: &'a [u16],
    offset: usize,
    pub records: Option<Records>,
}

impl<'a> Parser<'a> {
    pub fn new(input: &'a JsString, track_source: bool) -> Self {
        Self {
            input: input.units(),
            offset: 0,
            records: track_source.then(HashMap::default),
        }
    }

    pub fn parse(&mut self, realm: &mut Realm) -> RuntimeResult<Snapshot> {
        realm.charge(self.input.len() / 4)?;
        let root = self.value(realm, 0)?;
        self.space();
        if self.peek().is_some() {
            return Err(self.invalid());
        }
        Ok(root)
    }

    fn value(&mut self, realm: &mut Realm, depth: usize) -> RuntimeResult<Snapshot> {
        realm.charge(1)?;
        if depth >= 96 {
            return Err(Error::new(ErrorKind::Range, "JSON nesting limit exceeded").into());
        }
        self.space();
        let start = self.offset;
        let value = match self.peek() {
            Some(0x7b) => self.container(realm, depth, false)?,
            Some(0x5b) => self.container(realm, depth, true)?,
            Some(0x22) => Value::String(self.string()?),
            Some(0x2d | 0x30..=0x39) => Value::Number(self.number()?),
            Some(0x74) => {
                self.word(b"true")?;
                Value::Boolean(true)
            }
            Some(0x66) => {
                self.word(b"false")?;
                Value::Boolean(false)
            }
            Some(0x6e) => {
                self.word(b"null")?;
                Value::Null
            }
            _ => return Err(self.invalid()),
        };
        Ok(Snapshot {
            value,
            span: start..self.offset,
        })
    }

    fn container(&mut self, realm: &mut Realm, depth: usize, array: bool) -> RuntimeResult<Value> {
        self.offset += 1;
        let kind = if array {
            ObjectKind::Array(0)
        } else {
            ObjectKind::Ordinary
        };
        let object = realm.object(kind)?;
        let end = if array { b']' } else { b'}' };
        self.space();
        if self.eat(end) {
            return Ok(Value::Object(object));
        }
        let mut index = 0;
        loop {
            self.space();
            let key = if array {
                let key = index.to_string().as_str().into();
                index += 1;
                key
            } else {
                let key = self.string()?;
                self.space();
                if !self.eat(b':') {
                    return Err(self.invalid());
                }
                key
            };
            let value = self.value(realm, depth + 1)?;
            realm.set_property(object, key.clone().into(), value.value.clone())?;
            self.record(object, key, value);
            self.space();
            if self.eat(end) {
                return Ok(Value::Object(object));
            }
            if !self.eat(b',') {
                return Err(self.invalid());
            }
        }
    }

    fn record(&mut self, object: ObjectId, key: JsString, value: Snapshot) {
        if let Some(records) = &mut self.records {
            records.insert((object.0, key), value);
        }
    }

    fn word(&mut self, bytes: &[u8]) -> RuntimeResult<()> {
        for &byte in bytes {
            if !self.eat(byte) {
                return Err(self.invalid());
            }
        }
        Ok(())
    }

    fn string(&mut self) -> RuntimeResult<JsString> {
        if !self.eat(b'"') {
            return Err(self.invalid());
        }
        let mut units = Vec::new();
        while let Some(unit) = self.next() {
            let unit = match unit {
                0x22 => return Ok(JsString::from_units(units)),
                0x5c => match self.next() {
                    Some(0x22 | 0x2f | 0x5c) => self.input[self.offset - 1],
                    Some(0x62) => 8,
                    Some(0x66) => 12,
                    Some(0x6e) => 10,
                    Some(0x72) => 13,
                    Some(0x74) => 9,
                    Some(0x75) => {
                        let mut value = 0;
                        for _ in 0..4 {
                            let digit = self
                                .next()
                                .and_then(|unit| char::from_u32(u32::from(unit)))
                                .and_then(|ch| ch.to_digit(16))
                                .ok_or_else(|| self.invalid())?;
                            value = (value << 4) | digit as u16;
                        }
                        value
                    }
                    _ => return Err(self.invalid()),
                },
                0..=31 => return Err(self.invalid()),
                _ => unit,
            };
            units.push(unit);
        }
        Err(self.invalid())
    }

    fn number(&mut self) -> RuntimeResult<f64> {
        let start = self.offset;
        self.eat(b'-');
        if !self.eat(b'0') {
            self.digits()?;
        }
        if self.eat(b'.') {
            self.digits()?;
        }
        if self.eat(b'e') || self.eat(b'E') {
            if !self.eat(b'+') {
                self.eat(b'-');
            }
            self.digits()?;
        }
        let text = String::from_utf16(&self.input[start..self.offset]).unwrap();
        text.parse().map_err(|_| self.invalid())
    }

    fn digits(&mut self) -> RuntimeResult<()> {
        let start = self.offset;
        while matches!(self.peek(), Some(0x30..=0x39)) {
            self.offset += 1;
        }
        if self.offset == start {
            return Err(self.invalid());
        }
        Ok(())
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(0x20 | 0x09 | 0x0a | 0x0d)) {
            self.offset += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(u16::from(byte)) {
            self.offset += 1;
            true
        } else {
            false
        }
    }

    fn next(&mut self) -> Option<u16> {
        let unit = self.peek()?;
        self.offset += 1;
        Some(unit)
    }

    fn peek(&self) -> Option<u16> {
        self.input.get(self.offset).copied()
    }

    fn invalid(&self) -> super::Fault {
        Error::new(
            ErrorKind::Syntax,
            format!("Invalid JSON at UTF-16 offset {}", self.offset),
        )
        .into()
    }
}
