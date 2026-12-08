use super::{Error, ErrorKind, JsString, Native, ObjectKind, Realm, RuntimeResult, Value};

const RESERVED: &[u8] = b";/?:@&=+$,#";
const UNESCAPED: &[u8] = b"-_.!~*'()";
const HEX: &[u8; 16] = b"0123456789ABCDEF";

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Encode(bool),
    Decode(bool),
    Escape,
    Unescape,
}

impl Realm {
    pub(super) fn install_uri(&mut self) {
        for (name, method) in [
            ("encodeURI", Method::Encode(true)),
            ("encodeURIComponent", Method::Encode(false)),
            ("decodeURI", Method::Decode(true)),
            ("decodeURIComponent", Method::Decode(false)),
            ("escape", Method::Escape),
            ("unescape", Method::Unescape),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::Uri(method)));
            self.objects[function.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
            self.objects[function.0]
                .properties
                .insert("length".into(), Value::Number(1.0));
            self.define_global(name, function);
        }
    }

    pub(super) fn uri_native(&mut self, method: Method, input: Value) -> RuntimeResult<Value> {
        let text = self.as_string(input)?;
        self.charge(1 + text.units().len())?;
        let output = match method {
            Method::Encode(full) => encode(text.units(), full, self.limits.value_units())?,
            Method::Decode(full) => decode(text.units(), full)?,
            Method::Escape => escape(text.units(), self.limits.value_units())?,
            Method::Unescape => unescape(text.units()),
        };
        Ok(Value::String(JsString::from_units(output)))
    }
}

fn encode(text: &[u16], full: bool, limit: usize) -> RuntimeResult<Vec<u16>> {
    let mut output = Vec::new();
    for scalar in char::decode_utf16(text.iter().copied()) {
        let scalar = scalar.map_err(|_| malformed())?;
        let mut utf8 = [0; 4];
        for &byte in scalar.encode_utf8(&mut utf8).as_bytes() {
            if byte.is_ascii_alphanumeric()
                || UNESCAPED.contains(&byte)
                || full && RESERVED.contains(&byte)
            {
                output.push(u16::from(byte));
            } else {
                output.extend(
                    [b'%', HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]].map(u16::from),
                );
            }
        }
        if output.len() > limit {
            return Err(Error::new(ErrorKind::Limit, "URI exceeds the code unit limit").into());
        }
    }
    Ok(output)
}

fn decode(text: &[u16], full: bool) -> RuntimeResult<Vec<u16>> {
    let mut output = Vec::with_capacity(text.len());
    let mut index = 0;
    while let Some(&unit) = text.get(index) {
        if unit != u16::from(b'%') {
            output.push(unit);
            index += 1;
            continue;
        }
        let first = escaped_byte(text, index).ok_or_else(malformed)?;
        if first.is_ascii() {
            if full && RESERVED.contains(&first) {
                output.extend_from_slice(&text[index..index + 3]);
            } else {
                output.push(u16::from(first));
            }
            index += 3;
            continue;
        }
        let count = first.leading_ones() as usize;
        if !(2..=4).contains(&count) {
            return Err(malformed().into());
        }
        let mut bytes = [first, 0, 0, 0];
        for (offset, byte) in bytes[..count].iter_mut().enumerate().skip(1) {
            *byte = escaped_byte(text, index + offset * 3).ok_or_else(malformed)?;
        }
        let decoded = std::str::from_utf8(&bytes[..count]).map_err(|_| malformed())?;
        output.extend(decoded.encode_utf16());
        index += count * 3;
    }
    Ok(output)
}

fn escape(text: &[u16], limit: usize) -> RuntimeResult<Vec<u16>> {
    let mut output = Vec::new();
    for &unit in text {
        if u8::try_from(unit)
            .is_ok_and(|byte| byte.is_ascii_alphanumeric() || b"@*_+-./".contains(&byte))
        {
            output.push(unit);
        } else {
            output.push(u16::from(b'%'));
            if unit > 0xff {
                output.push(u16::from(b'u'));
                output.push(u16::from(HEX[(unit >> 12) as usize]));
                output.push(u16::from(HEX[((unit >> 8) & 15) as usize]));
            }
            output.push(u16::from(HEX[((unit >> 4) & 15) as usize]));
            output.push(u16::from(HEX[(unit & 15) as usize]));
        }
        if output.len() > limit {
            return Err(Error::new(ErrorKind::Limit, "URI exceeds the code unit limit").into());
        }
    }
    Ok(output)
}

fn unescape(mut text: &[u16]) -> Vec<u16> {
    let mut output = Vec::with_capacity(text.len());
    while let Some((&unit, rest)) = text.split_first() {
        text = rest;
        if unit == u16::from(b'%') {
            let escape = if rest.first() == Some(&u16::from(b'u')) {
                rest.get(1..5).and_then(hex_units).map(|unit| (unit, 5))
            } else {
                rest.get(..2).and_then(hex_units).map(|unit| (unit, 2))
            };
            if let Some((decoded, consumed)) = escape {
                output.push(decoded);
                text = &rest[consumed..];
                continue;
            }
        }
        output.push(unit);
    }
    output
}

fn hex_units(units: &[u16]) -> Option<u16> {
    units.iter().try_fold(0, |number, &unit| {
        let digit = char::from_u32(u32::from(unit))?.to_digit(16)?;
        Some(number * 16 + digit as u16)
    })
}

fn escaped_byte(text: &[u16], start: usize) -> Option<u8> {
    let [37, first, second] = *text.get(start..start + 3)? else {
        return None;
    };
    let digit = |value| {
        char::from_u32(u32::from(value))?
            .to_digit(16)
            .map(|value| value as u8)
    };
    Some(digit(first)? * 16 + digit(second)?)
}

fn malformed() -> Error {
    Error::new(ErrorKind::Uri, "URI malformed")
}
