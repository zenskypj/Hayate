use super::*;
use flate2::{Compression, write::*};
use std::io::{self, Write};

#[derive(Debug, Default)]
pub(in crate::js::runtime) struct Output {
    bytes: Vec<u8>,
    total: usize,
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > crate::browser::fetch::FETCH_BODY_LIMIT - self.total {
            return Err(io::Error::other("compression output limit"));
        }
        self.bytes
            .try_reserve(bytes.len())
            .map_err(io::Error::other)?;
        self.bytes.extend_from_slice(bytes);
        self.total += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
pub(in crate::js::runtime) enum Codec {
    Gzip(GzEncoder<Output>),
    Gunzip(GzDecoder<Output>),
    Zlib(ZlibEncoder<Output>),
    Unzlib(ZlibDecoder<Output>),
    Deflate(DeflateEncoder<Output>),
    Inflate(DeflateDecoder<Output>),
}

impl Codec {
    fn push(&mut self, data: Option<&[u8]>) -> io::Result<Vec<u8>> {
        macro_rules! write_chunk {
            ($codec:expr) => {{
                match data {
                    Some(bytes) => $codec.write_all(bytes)?,
                    None => $codec.try_finish()?,
                }
                Ok(std::mem::take(&mut $codec.get_mut().bytes))
            }};
        }
        match self {
            Self::Gzip(c) => write_chunk!(c),
            Self::Gunzip(c) => write_chunk!(c),
            Self::Zlib(c) => write_chunk!(c),
            Self::Unzlib(c) => write_chunk!(c),
            Self::Deflate(c) => write_chunk!(c),
            Self::Inflate(c) => write_chunk!(c),
        }
    }
}

impl Realm {
    pub(super) fn codec(&mut self, receiver: Value, value: Value) -> RuntimeResult<Value> {
        if let Value::String(format) = value {
            let out = Output::default();
            let level = Compression::default();
            let codec = match format.to_string_lossy().as_str() {
                "gzip" => Codec::Gzip(GzEncoder::new(out, level)),
                "deflate" => Codec::Zlib(ZlibEncoder::new(out, level)),
                "deflate-raw" => Codec::Deflate(DeflateEncoder::new(out, level)),
                "-gzip" => Codec::Gunzip(GzDecoder::new(out)),
                "-deflate" => Codec::Unzlib(ZlibDecoder::new(out)),
                "-deflate-raw" => Codec::Inflate(DeflateDecoder::new(out)),
                _ => return Err(stream_receiver()),
            };
            return self
                .object(ObjectKind::Codec(Box::new(codec)))
                .map(Value::Object);
        }
        let Value::Object(id) = receiver else {
            return Err(stream_receiver());
        };
        let bytes = match value {
            Value::Undefined => None,
            Value::Object(input) => Some(
                self.buffer_source(input)
                    .ok_or_else(stream_receiver)?
                    .to_vec(),
            ),
            _ => return Err(stream_receiver()),
        };
        let ObjectKind::Codec(codec) = &mut self.objects[id.0].kind else {
            return Err(stream_receiver());
        };
        let result = codec
            .push(bytes.as_deref())
            .map_err(|_| stream_receiver())?;
        self.charge(1 + result.len() / 1024)?;
        self.byte_array(result)
    }
}
