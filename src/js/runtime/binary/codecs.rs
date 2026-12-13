//! ECMAScript Uint8Array base64/hex codecs. The decoders retain complete
//! chunks before an error so setFrom* can make the specified partial write.

use base64::{Engine, engine::general_purpose};

use super::{
    Element, Error, ErrorKind, Method, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    View,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Codec {
    FromBase64,
    FromHex,
    ToBase64,
    ToHex,
    SetFromBase64,
    SetFromHex,
}

#[derive(Clone, Copy, PartialEq)]
enum LastChunk {
    Loose,
    Strict,
    StopBeforePartial,
}

struct Decoded {
    read: usize,
    bytes: Vec<u8>,
    error: bool,
}

impl Decoded {
    fn empty() -> Self {
        Self {
            read: 0,
            bytes: Vec::new(),
            error: false,
        }
    }

    fn invalid(mut self) -> Self {
        self.error = true;
        self
    }
}

impl Realm {
    pub(super) fn install_uint8_codecs(&mut self, constructor: ObjectId, prototype: ObjectId) {
        for (object, name, codec, length) in [
            (constructor, "fromBase64", Codec::FromBase64, 1),
            (constructor, "fromHex", Codec::FromHex, 1),
            (prototype, "toBase64", Codec::ToBase64, 0),
            (prototype, "toHex", Codec::ToHex, 0),
            (prototype, "setFromBase64", Codec::SetFromBase64, 1),
            (prototype, "setFromHex", Codec::SetFromHex, 1),
        ] {
            let function =
                self.function_builtin(name, length, Native::TypedArray(Method::Codec(codec)));
            self.install_builtin_method(object, name, function);
        }
    }

    fn codec_option(&mut self, options: &Value, name: &str) -> RuntimeResult<Value> {
        match options {
            Value::Undefined => Ok(Value::Undefined),
            Value::Object(_) => self.read_property(options, &name.into()),
            _ => Err(Error::new(ErrorKind::Type, "codec options must be an object").into()),
        }
    }

    fn codec_alphabet(&mut self, options: &Value) -> RuntimeResult<bool> {
        match self.codec_option(options, "alphabet")? {
            Value::Undefined => Ok(false),
            Value::String(value)
                if value.units() == "base64".encode_utf16().collect::<Vec<_>>() =>
            {
                Ok(false)
            }
            Value::String(value)
                if value.units() == "base64url".encode_utf16().collect::<Vec<_>>() =>
            {
                Ok(true)
            }
            _ => Err(Error::new(ErrorKind::Type, "invalid base64 alphabet").into()),
        }
    }

    fn codec_last_chunk(&mut self, options: &Value) -> RuntimeResult<LastChunk> {
        match self.codec_option(options, "lastChunkHandling")? {
            Value::Undefined => Ok(LastChunk::Loose),
            Value::String(value) => match value.to_string_lossy().as_str() {
                "loose" => Ok(LastChunk::Loose),
                "strict" => Ok(LastChunk::Strict),
                "stop-before-partial" => Ok(LastChunk::StopBeforePartial),
                _ => Err(Error::new(ErrorKind::Type, "invalid base64 lastChunkHandling").into()),
            },
            _ => Err(Error::new(ErrorKind::Type, "invalid base64 lastChunkHandling").into()),
        }
    }

    fn codec_view(&self, receiver: &Value) -> RuntimeResult<(ObjectId, View)> {
        if let Value::Object(id) = receiver
            && let ObjectKind::TypedArray(view) = self.objects[id.0].kind
            && view.element == Element::U8
        {
            return Ok((*id, view));
        }
        Err(Error::new(ErrorKind::Type, "codec requires a Uint8Array receiver").into())
    }

    pub(super) fn uint8_codec(
        &mut self,
        codec: Codec,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Codec::*;
        let argument = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        let target = if matches!(codec, FromBase64 | FromHex) {
            None
        } else {
            Some(self.codec_view(&receiver)?)
        };
        if matches!(codec, ToBase64 | ToHex) {
            let (_, view) = target.unwrap();
            let (url, omit_padding) = if matches!(codec, ToBase64) {
                let options = argument(0);
                (
                    self.codec_alphabet(&options)?,
                    self.codec_option(&options, "omitPadding")?.truthy(),
                )
            } else {
                (false, false)
            };
            // Accessors on options can detach the receiver's buffer.
            let view = self.require_view(view)?;
            self.charge(1 + view.length / 8)?;
            let bytes = self.view_bytes(view);
            let bytes = bytes.as_ref();
            let encoded = if matches!(codec, ToHex) {
                const HEX: &[u8] = b"0123456789abcdef";
                let mut result = String::with_capacity(bytes.len() * 2);
                for &byte in bytes {
                    result.push(char::from(HEX[(byte >> 4) as usize]));
                    result.push(char::from(HEX[(byte & 15) as usize]));
                }
                result
            } else {
                match (url, omit_padding) {
                    (false, false) => general_purpose::STANDARD.encode(bytes),
                    (false, true) => general_purpose::STANDARD_NO_PAD.encode(bytes),
                    (true, false) => general_purpose::URL_SAFE.encode(bytes),
                    (true, true) => general_purpose::URL_SAFE_NO_PAD.encode(bytes),
                }
            };
            return Ok(Value::String(encoded.as_str().into()));
        }
        if let Some((_, view)) = target {
            self.require_mutable_buffer(view.buffer)?;
        }
        let Value::String(input) = argument(0) else {
            return Err(Error::new(ErrorKind::Type, "codec input must be a string").into());
        };
        let base64 = matches!(codec, FromBase64 | SetFromBase64);
        let (url, last_chunk) = if base64 {
            let options = argument(1);
            (
                self.codec_alphabet(&options)?,
                self.codec_last_chunk(&options)?,
            )
        } else {
            (false, LastChunk::Loose)
        };
        let maximum = if let Some((_, view)) = target {
            let view = self.require_view(view)?;
            view.length
        } else {
            input.units().len()
        };
        self.charge(1 + input.units().len() / 8)?;
        let decoded = if base64 {
            decode_base64(input.units(), url, last_chunk, maximum)
        } else {
            decode_hex(input.units(), maximum)
        };
        if let Some((_, view)) = target {
            // Complete chunks preceding invalid input are observable even
            // when the operation subsequently throws SyntaxError.
            self.write_view_bytes(view, 0, &decoded.bytes);
        }
        if decoded.error {
            return Err(Error::new(ErrorKind::Syntax, "invalid encoded byte string").into());
        }
        if target.is_none() {
            // Static codecs always allocate the intrinsic Uint8Array,
            // regardless of their this argument or a replaced global.
            return self.byte_array(decoded.bytes);
        }
        let result = self.object(ObjectKind::Ordinary)?;
        self.set_property(result, "read".into(), Value::Number(decoded.read as f64))?;
        self.set_property(
            result,
            "written".into(),
            Value::Number(decoded.bytes.len() as f64),
        )?;
        Ok(Value::Object(result))
    }
}

fn skip_whitespace(input: &[u16], mut index: usize) -> usize {
    while input
        .get(index)
        .is_some_and(|unit| matches!(unit, 0x09 | 0x0a | 0x0c | 0x0d | 0x20))
    {
        index += 1;
    }
    index
}

fn base64_digit(unit: u16, url: bool) -> Option<u8> {
    match unit {
        0x41..=0x5a => Some((unit - 0x41) as u8),
        0x61..=0x7a => Some((unit - 0x61 + 26) as u8),
        0x30..=0x39 => Some((unit - 0x30 + 52) as u8),
        0x2b if !url => Some(62),
        0x2f if !url => Some(63),
        0x2d if url => Some(62),
        0x5f if url => Some(63),
        _ => None,
    }
}

fn append_chunk(bytes: &mut Vec<u8>, chunk: &[u8], strict: bool) -> bool {
    if strict && (chunk.len() == 2 && chunk[1] & 15 != 0 || chunk.len() == 3 && chunk[2] & 3 != 0) {
        return false;
    }
    bytes.push((chunk[0] << 2) | (chunk[1] >> 4));
    if chunk.len() >= 3 {
        bytes.push((chunk[1] << 4) | (chunk[2] >> 2));
    }
    if chunk.len() == 4 {
        bytes.push((chunk[2] << 6) | chunk[3]);
    }
    true
}

fn decode_base64(input: &[u16], url: bool, last: LastChunk, maximum: usize) -> Decoded {
    let mut result = Decoded::empty();
    if maximum == 0 {
        return result;
    }
    let mut chunk = [0; 4];
    let mut chunk_length = 0;
    let mut index = 0;
    loop {
        index = skip_whitespace(input, index);
        if index == input.len() {
            if chunk_length > 0 {
                match last {
                    LastChunk::StopBeforePartial => return result,
                    LastChunk::Loose if chunk_length > 1 => {
                        append_chunk(&mut result.bytes, &chunk[..chunk_length], false);
                    }
                    _ => return result.invalid(),
                }
            }
            result.read = input.len();
            return result;
        }
        let unit = input[index];
        index += 1;
        if unit == u16::from(b'=') {
            if chunk_length < 2 {
                return result.invalid();
            }
            index = skip_whitespace(input, index);
            if chunk_length == 2 {
                if index == input.len() {
                    return if last == LastChunk::StopBeforePartial {
                        result
                    } else {
                        result.invalid()
                    };
                }
                if input[index] == u16::from(b'=') {
                    index = skip_whitespace(input, index + 1);
                }
            }
            if index < input.len()
                || !append_chunk(
                    &mut result.bytes,
                    &chunk[..chunk_length],
                    last == LastChunk::Strict,
                )
            {
                return result.invalid();
            }
            result.read = input.len();
            return result;
        }
        let Some(digit) = base64_digit(unit, url) else {
            return result.invalid();
        };
        let remaining = maximum - result.bytes.len();
        // Never write part of a quantum merely because the destination is
        // short. Padding/end-of-input may still complete a smaller quantum.
        if remaining == 1 && chunk_length == 2 || remaining == 2 && chunk_length == 3 {
            return result;
        }
        chunk[chunk_length] = digit;
        chunk_length += 1;
        if chunk_length == 4 {
            append_chunk(&mut result.bytes, &chunk, false);
            chunk_length = 0;
            result.read = index;
            if result.bytes.len() == maximum {
                return result;
            }
        }
    }
}

fn hex_digit(unit: u16) -> Option<u8> {
    match unit {
        0x30..=0x39 => Some((unit - 0x30) as u8),
        0x41..=0x46 => Some((unit - 0x41 + 10) as u8),
        0x61..=0x66 => Some((unit - 0x61 + 10) as u8),
        _ => None,
    }
}

fn decode_hex(input: &[u16], maximum: usize) -> Decoded {
    let mut result = Decoded::empty();
    if input.len() % 2 != 0 {
        return result.invalid();
    }
    while result.read < input.len() && result.bytes.len() < maximum {
        let (Some(high), Some(low)) = (
            hex_digit(input[result.read]),
            hex_digit(input[result.read + 1]),
        ) else {
            return result.invalid();
        };
        result.bytes.push(high * 16 + low);
        result.read += 2;
    }
    result
}
