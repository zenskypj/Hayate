//! Parsing the two form encodings accepted by the Fetch Body mixin.
use super::super::form::Entry;
use super::{Error, type_error};

const MAX_ENTRIES: usize = 16_384;
const MAX_HEADERS: usize = 16_384;

fn invalid() -> Error {
    type_error("Invalid form data")
}

pub(super) fn decode(bytes: &[u8], content_type: &str) -> Result<Vec<(String, Entry)>, Error> {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    if essence.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        let mut entries = Vec::new();
        for (name, value) in url::form_urlencoded::parse(bytes) {
            if entries.len() == MAX_ENTRIES {
                return Err(invalid());
            }
            entries.push((name.into_owned(), Entry::Text(value.into_owned())));
        }
        return Ok(entries);
    }
    if !essence.eq_ignore_ascii_case("multipart/form-data") {
        return Err(type_error("Expected a form Content-Type"));
    }
    let boundary = parameter(content_type, "boundary").ok_or_else(invalid)?;
    if boundary.is_empty()
        || boundary.len() > 70
        || !boundary.bytes().all(|b| (32..127).contains(&b))
    {
        return Err(invalid());
    }
    let delimiter = format!("--{boundary}");
    let mut entries = Vec::new();
    let mut remaining = bytes;
    loop {
        remaining = remaining
            .strip_prefix(delimiter.as_bytes())
            .ok_or_else(invalid)?;
        if remaining.starts_with(b"--") {
            return Ok(entries);
        }
        if entries.len() == MAX_ENTRIES {
            return Err(invalid());
        }
        remaining = remaining.strip_prefix(b"\r\n").ok_or_else(invalid)?;
        let end = remaining[..remaining.len().min(MAX_HEADERS)]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(invalid)?;
        let headers = String::from_utf8_lossy(&remaining[..end]);
        let mut disposition = None;
        let mut mime = "text/plain";
        for line in headers.split("\r\n") {
            let (key, value) = line.split_once(':').ok_or_else(invalid)?;
            if key.eq_ignore_ascii_case("content-disposition") {
                disposition = Some(value.trim());
            } else if key.eq_ignore_ascii_case("content-type") {
                mime = value.trim();
            }
        }
        let disposition = disposition.ok_or_else(invalid)?;
        if !disposition
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("form-data")
        {
            return Err(invalid());
        }
        let name = parameter(disposition, "name").ok_or_else(invalid)?;
        let filename = parameter(disposition, "filename");
        let data = &remaining[end + 4..];
        let offset = data
            .iter()
            .enumerate()
            .find_map(|(i, &b)| {
                if b != b'\r' {
                    return None;
                }
                let after = data[i..]
                    .strip_prefix(b"\r\n")?
                    .strip_prefix(delimiter.as_bytes())?;
                (after.starts_with(b"--") || after.starts_with(b"\r\n")).then_some(i)
            })
            .ok_or_else(invalid)?;
        let entry = match filename {
            Some(name) => Entry::Blob {
                bytes: data[..offset].into(),
                file: None,
                mime: mime.to_ascii_lowercase(),
                name,
                modified: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            },
            None => Entry::Text(String::from_utf8_lossy(&data[..offset]).into_owned()),
        };
        entries.push((name, entry));
        remaining = &data[offset + 2..];
    }
}

// A semicolon inside a quoted name belongs to that name. Leave percent escapes
// intact, as required for file and field names in a multipart payload.
fn parameter(value: &str, target: &str) -> Option<String> {
    let (_, mut rest) = value.split_once(';')?;
    while !rest.is_empty() {
        let (name, text) = rest.trim_start().split_once('=')?;
        let text = text.trim_start();
        let value = if let Some(quoted) = text.strip_prefix('"') {
            let mut result = String::new();
            let mut chars = quoted.chars();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => result.push(chars.next()?),
                    ch => result.push(ch),
                }
            }
            rest = chars.as_str().trim_start();
            if !rest.is_empty() {
                rest = rest.strip_prefix(';')?;
            }
            result
        } else {
            let (result, next) = text.split_once(';').unwrap_or((text, ""));
            rest = next;
            result.trim().to_owned()
        };
        if name.trim().eq_ignore_ascii_case(target) {
            return Some(value);
        }
    }
    None
}
