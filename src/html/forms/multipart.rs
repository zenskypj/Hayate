use super::{FormEntry, MAX_SELECTED_BYTES};
use encoding_rs::Encoding;

pub(crate) const MAX_MULTIPART_BYTES: usize = MAX_SELECTED_BYTES + 2 * 1024 * 1024;

pub(crate) fn encode(
    entries: &[(String, FormEntry)],
    encoding: &'static Encoding,
) -> Result<(Vec<u8>, String), &'static str> {
    let mut seed = [0u8; 16];
    getrandom::getrandom(&mut seed).map_err(|_| "cannot create multipart boundary")?;
    let boundary = format!(
        "----HayateFormBoundary{}",
        seed.iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let mut body = Vec::new();
    for (name, entry) in entries {
        append(
            &mut body,
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"").as_bytes(),
        )?;
        append(&mut body, &encoding.encode(&escape(&normalize(name))).0)?;
        append(&mut body, b"\"")?;
        match entry {
            FormEntry::Text(value) => {
                append(&mut body, b"\r\n\r\n")?;
                let normalized = normalize(value);
                let encoded = encoding.encode(&normalized).0;
                append(&mut body, &encoded)?;
            }
            FormEntry::File(file) => {
                append(&mut body, b"; filename=\"")?;
                append(&mut body, &encoding.encode(&escape(&file.name)).0)?;
                append(&mut body, b"\"\r\n")?;
                let mime = if file.mime.is_empty()
                    || !file.mime.bytes().all(|b| (0x20..0x7f).contains(&b))
                {
                    "application/octet-stream"
                } else {
                    &file.mime
                };
                append(
                    &mut body,
                    format!("Content-Type: {mime}\r\n\r\n").as_bytes(),
                )?;
                append(&mut body, &file.bytes)?;
            }
        }
        append(&mut body, b"\r\n")?;
    }
    append(&mut body, format!("--{boundary}--\r\n").as_bytes())?;
    Ok((body, format!("multipart/form-data; boundary={boundary}")))
}

fn append(body: &mut Vec<u8>, bytes: &[u8]) -> Result<(), &'static str> {
    if body.len().saturating_add(bytes.len()) > MAX_MULTIPART_BYTES {
        return Err("multipart body exceeds 18 MiB");
    }
    body.extend_from_slice(bytes);
    Ok(())
}

fn normalize(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

fn escape(value: &str) -> String {
    value
        .replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

#[cfg(test)]
mod tests {
    use super::super::SelectedFile;
    use super::*;
    #[test]
    fn native_multipart_uses_the_form_encoding_for_names_and_filenames() {
        let entries = vec![(
            "添付".into(),
            FormEntry::File(SelectedFile {
                name: "資料.txt".into(),
                mime: "text/plain".into(),
                modified: 0,
                bytes: b"body".to_vec().into(),
            }),
        )];
        let (body, _) = encode(&entries, encoding_rs::SHIFT_JIS).unwrap();
        for text in ["添付", "資料.txt"] {
            let encoded = encoding_rs::SHIFT_JIS.encode(text).0;
            assert!(
                body.windows(encoded.len())
                    .any(|window| window == encoded.as_ref())
            );
            assert!(
                !body
                    .windows(text.len())
                    .any(|window| window == text.as_bytes())
            );
        }
    }

    #[test]
    fn binary_parts_headers_line_endings_and_boundaries_are_valid() {
        let entries = vec![
            ("text\"\n".into(), FormEntry::Text("one\ntwo\rthree".into())),
            (
                "upload".into(),
                FormEntry::File(SelectedFile {
                    name: "file\"\n.bin".into(),
                    mime: "application/octet-stream".into(),
                    modified: 0,
                    bytes: vec![0, 255, 13, 10].into(),
                }),
            ),
        ];
        let (body, content_type) = encode(&entries, encoding_rs::UTF_8).unwrap();
        let boundary = content_type.split("boundary=").nth(1).unwrap();
        assert!(body.starts_with(format!("--{boundary}\r\n").as_bytes()));
        assert!(body.ends_with(format!("--{boundary}--\r\n").as_bytes()));
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"text%22%0D%0A\""));
        assert!(text.contains("one\r\ntwo\r\nthree"));
        assert!(text.contains("filename=\"file%22%0A.bin\""));
        assert!(body.windows(4).any(|part| part == [0, 255, 13, 10]));
        assert_ne!(
            content_type,
            encode(&entries, encoding_rs::UTF_8).unwrap().1
        );
    }
}
