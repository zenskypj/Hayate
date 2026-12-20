use std::{
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use url::Url;

const MAX_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum StoreSignature {
    Chrome(String),
    Firefox(String),
}

pub(crate) struct Download {
    pub name: String,
    pub total: Option<u64>,
    body: Box<dyn Read + Send>,
    limit: u64,
    store_signature: Option<StoreSignature>,
}

impl Download {
    pub(crate) fn image_png(bytes: Vec<u8>) -> Self {
        Self::from_bytes("image.png".into(), bytes)
    }

    pub(crate) fn from_bytes(name: String, bytes: impl AsRef<[u8]> + Send + 'static) -> Self {
        Self {
            name,
            total: Some(bytes.as_ref().len() as u64),
            body: Box::new(std::io::Cursor::new(bytes)),
            limit: MAX_BYTES,
            store_signature: None,
        }
    }

    pub(super) fn new(name: String, body: ureq::Body) -> Self {
        let total = body.content_length();
        Self {
            name,
            total,
            body: Box::new(body.into_reader()),
            limit: MAX_BYTES,
            store_signature: None,
        }
    }

    pub(crate) fn into_stream(self) -> (StreamInfo, Box<dyn Read + Send>) {
        let Self {
            name,
            total,
            body,
            limit,
            store_signature,
        } = self;
        (
            StreamInfo {
                name,
                total,
                limit,
                store_signature,
            },
            body,
        )
    }

    pub(crate) fn from_stream(info: StreamInfo, body: impl Read + Send + 'static) -> Self {
        let StreamInfo {
            name,
            total,
            limit,
            store_signature,
        } = info;
        Self {
            name,
            total,
            body: Box::new(body),
            limit,
            store_signature,
        }
    }

    pub(super) fn with_limit(mut self, limit: u64) -> Self {
        self.limit = limit;
        self
    }

    pub(super) fn with_store_signature(mut self, signature: StoreSignature) -> Self {
        self.store_signature = Some(signature);
        self
    }

    pub fn save(
        self,
        path: &Path,
        replace: bool,
        cancelled: &AtomicBool,
        progress: impl FnMut(u64),
    ) -> io::Result<()> {
        let parent = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::other(crate::ui!(
                    "保存先のフォルダーが指定されていません。",
                    "Choose a destination folder."
                ))
            })?;
        let (staged, _) = self.receive(parent, cancelled, progress)?;
        if replace {
            staged.persist(path)?;
        } else {
            staged.persist_noclobber(path)?;
        }
        Ok(())
    }

    pub(super) fn receive(
        self,
        directory: &Path,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(u64),
    ) -> io::Result<(tempfile::NamedTempFile, Option<StoreSignature>)> {
        let error = || {
            io::Error::other(crate::ui_format!(
                "ファイルが {} MiB の上限を超えています。",
                "The file exceeds the {} MiB limit.",
                self.limit / (1024 * 1024)
            ))
        };
        if self.total.is_some_and(|total| total > self.limit) {
            return Err(error());
        }
        let mut staged = tempfile::Builder::new()
            .prefix(".hayate-")
            .suffix(".part")
            .tempfile_in(directory)?;
        let mut reader = self.body;
        let mut buffer = [0; 64 * 1024];
        let mut bytes = 0;
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    crate::ui!("ダウンロードを中止しました。", "Download canceled."),
                ));
            }
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            bytes += read as u64;
            if bytes > self.limit {
                return Err(error());
            }
            staged.write_all(&buffer[..read])?;
            progress(bytes);
        }
        if let Some(signature) = &self.store_signature {
            let file = staged.reopen()?;
            let (name, result) = match signature {
                StoreSignature::Chrome(id) => (
                    "Chrome Web Store",
                    crate::extensions::crx::verify_store(file, id, bytes),
                ),
                StoreSignature::Firefox(id) => (
                    "Firefox Add-ons",
                    crate::extensions::xpi::verify_store(file, id, cancelled),
                ),
            };
            result.map_err(|error| {
                io::Error::new(
                    error.kind(),
                    crate::ui_format!(
                        "{name} の署名検証に失敗しました。{error}",
                        "Could not verify the signature for {name}. {error}"
                    ),
                )
            })?;
        }
        staged.as_file().sync_all()?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                crate::ui!("ダウンロードを中止しました。", "Download canceled."),
            ));
        }
        Ok((staged, self.store_signature))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct StreamInfo {
    name: String,
    total: Option<u64>,
    limit: u64,
    store_signature: Option<StoreSignature>,
}

pub(super) fn disposition(header: &str) -> (bool, Option<String>) {
    let mut fields = header.splitn(2, ';');
    let attachment = fields
        .next()
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"));
    let mut fallback = None;
    let mut extended = None;
    let mut rest = fields.next().unwrap_or_default();
    while !rest.is_empty() {
        let end = rest.find(['=', ';']).unwrap_or(rest.len());
        let name = rest[..end].trim();
        rest = &rest[end..];
        if !rest.starts_with('=') {
            rest = rest.strip_prefix(';').unwrap_or_default();
            continue;
        }
        rest = rest[1..].trim_start();
        let (value, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            let mut escaped = false;
            let mut value = String::new();
            let mut end = quoted.len();
            for (index, ch) in quoted.char_indices() {
                if escaped {
                    // Some servers send unescaped Windows separator characters.
                    if ch != '"' && ch != '\\' {
                        value.push('\\');
                    }
                    value.push(ch);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    end = index + 1;
                    break;
                } else {
                    value.push(ch);
                }
            }
            (value, &quoted[end..])
        } else {
            let end = rest.find(';').unwrap_or(rest.len());
            (rest[..end].trim().to_owned(), &rest[end..])
        };
        rest = tail.split_once(';').map_or("", |(_, next)| next);
        if name.eq_ignore_ascii_case("filename*") && extended.is_none() {
            extended = decode_extended(&value);
        } else if name.eq_ignore_ascii_case("filename") && fallback.is_none() {
            fallback = Some(value);
        }
    }
    (attachment, extended.or(fallback))
}

fn decode_extended(value: &str) -> Option<String> {
    let mut parts = value.splitn(3, '\'');
    let charset = parts.next()?;
    parts.next()?;
    let bytes = decode_percent(parts.next()?)?;
    if charset.eq_ignore_ascii_case("UTF-8") {
        String::from_utf8(bytes).ok()
    } else if charset.eq_ignore_ascii_case("ISO-8859-1") {
        Some(bytes.into_iter().map(char::from).collect())
    } else {
        None
    }
}

fn decode_percent(value: &str) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(value.len());
    let mut iter = value.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let high = char::from(iter.next()?).to_digit(16)?;
            let low = char::from(iter.next()?).to_digit(16)?;
            result.push((high * 16 + low) as u8);
        } else {
            result.push(byte);
        }
    }
    Some(result)
}

fn safe_name(value: &str) -> Option<String> {
    let value = value.rsplit(['/', '\\']).next()?.trim_matches([' ', '.']);
    if value.is_empty() {
        return None;
    }
    let mut name = String::new();
    for ch in value.chars() {
        let ch = if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' |
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            '_'
        } else {
            ch
        };
        if name.len() + ch.len_utf8() > 200 {
            break;
        }
        name.push(ch);
    }
    let mut name = name.trim_end_matches([' ', '.']).to_owned();
    if name.is_empty() {
        return None;
    }
    let stem = name.split('.').next()?.trim_end().to_ascii_uppercase();
    let numbered_device = ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|tail| {
            tail.len() == 1 && matches!(tail.as_bytes()[0], b'0'..=b'9')
                || matches!(tail, "¹" | "²" | "³")
        })
    });
    if numbered_device || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        name.insert(0, '_');
    }
    Some(name)
}

pub(super) fn filename(url: &Url, header: Option<String>, hint: Option<&str>) -> String {
    header
        .as_deref()
        .and_then(safe_name)
        .or_else(|| hint.and_then(safe_name))
        .or_else(|| {
            let segment = url.path_segments()?.next_back()?;
            let bytes = decode_percent(segment)?;
            safe_name(&String::from_utf8_lossy(&bytes))
        })
        .unwrap_or_else(|| "download".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_is_streamed_once_and_published_only_when_complete() {
        use crate::browser::{Browse, BrowseResult, Network};
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
            thread,
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "http://{}/sample.bin",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let content = vec![b'z'; 3 * 1024 * 1024];
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&mut stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /sample.bin "));
            loop {
                line.clear();
                request.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=payload.bin\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", content.len()).unwrap();
            stream.write_all(&content).unwrap();
        });
        let cancel = AtomicBool::new(false);
        let BrowseResult::Download(download) = Network::default()
            .browse(Browse::Address(url), None, &cancel)
            .unwrap()
        else {
            panic!("attachment produced a document");
        };
        assert_eq!(download.name, "payload.bin");
        let destination = tempfile::tempdir().unwrap();
        let path = destination.path().join(&download.name);
        let mut transferred = 0;
        download
            .save(&path, false, &cancel, |bytes| {
                assert!(!path.exists());
                transferred = bytes;
            })
            .unwrap();
        server.join().unwrap();
        assert_eq!(transferred, 3 * 1024 * 1024);
        assert_eq!(
            std::fs::read(path).unwrap(),
            vec![b'z'; transferred as usize]
        );
        assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 1);
    }

    #[test]
    fn cancellation_preserves_an_existing_file_and_discards_partial_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("existing.bin");
        std::fs::write(&path, b"original").unwrap();
        let body = ureq::Body::builder().data(vec![1; 128 * 1024]);
        let cancel = AtomicBool::new(false);
        let error = Download::new("existing.bin".into(), body)
            .save(&path, true, &cancel, |_| {
                cancel.store(true, Ordering::Relaxed)
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(std::fs::read(path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn unsigned_store_download_cannot_replace_destination() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("extension.crx");
        std::fs::write(&path, b"original").unwrap();
        let body = ureq::Body::builder().data(b"Cr24\x03\0\0\0\0\0\0\0");
        let error = Download::new("extension.crx".into(), body)
            .with_store_signature(StoreSignature::Chrome("a".repeat(32)))
            .save(&path, true, &AtomicBool::new(false), |_| {})
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn unsigned_xpi_cannot_replace_destination() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("extension.xpi");
        std::fs::write(&path, b"original").unwrap();
        let body = ureq::Body::builder().data(b"not an XPI");
        Download::new("extension.xpi".into(), body)
            .with_store_signature(StoreSignature::Firefox("test@example.org".into()))
            .save(&path, true, &AtomicBool::new(false), |_| {})
            .unwrap_err();
        assert_eq!(std::fs::read(path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn disposition_prefers_valid_extended_names_and_removes_paths() {
        let url = Url::parse("https://example.test/files/default%20name.exe").unwrap();
        let (attachment, name) = disposition(
            "Attachment; filename=\"a;b\"; filename*=UTF-8''..%2F%E8%B3%87%E6%96%99.zip",
        );
        assert!(attachment);
        assert_eq!(filename(&url, name, Some("hint.bin")), "資料.zip");
        let (_, name) =
            disposition(r#"inline; filename="C:\fakepath\CON.txt"; filename*=UTF-8''%ZZ"#);
        assert_eq!(filename(&url, name, None), "_CON.txt");
        assert_eq!(filename(&url, None, Some("../..")), "default name.exe");
    }
}
