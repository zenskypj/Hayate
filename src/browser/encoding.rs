use std::borrow::Cow;

use encoding_rs::{
    BIG5, EUC_JP, Encoding, GB18030, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252,
};

use crate::html::{TextMode, Token, Tokenizer, XhtmlError};

pub(crate) fn decode_mime_text<'a>(body: &'a [u8], mime: &str) -> Cow<'a, str> {
    Media::parse(mime).text(body, UTF_8)
}

/// HTML's URL parser uses the document's output encoding only for the
/// query of an HTTP(S), FTP or file URL. url::Url handles that scheme check.
pub(crate) fn document_url(
    base: &url::Url,
    text: &str,
    encoding: &'static Encoding,
) -> Result<url::Url, url::ParseError> {
    let encoding = encoding.output_encoding();
    if encoding == UTF_8 || !text.contains('?') {
        return base.join(text);
    }
    url::Url::options()
        .base_url(Some(base))
        .encoding_override(Some(&|text| query_bytes(text, encoding)))
        .parse(text)
}

fn query_bytes<'a>(mut text: &'a str, encoding: &'static Encoding) -> Cow<'a, [u8]> {
    use encoding_rs::EncoderResult;
    if text.is_ascii() && encoding != encoding_rs::ISO_2022_JP {
        return Cow::Borrowed(text.as_bytes());
    }
    let mut encoder = encoding.new_encoder();
    let mut output = Vec::with_capacity(text.len());
    let mut buf = [0; 2048];
    loop {
        let (status, consumed, written) =
            encoder.encode_from_utf8_without_replacement(text, &mut buf, true);
        output.extend_from_slice(&buf[..written]);
        text = &text[consumed..];
        match status {
            EncoderResult::InputEmpty => break,
            EncoderResult::OutputFull => continue,
            EncoderResult::Unmappable(ch) => {
                // Encode the delimiters of the decimal character reference
                // too. A literal ampersand must not introduce a parameter.
                output.extend_from_slice(format!("%26%23{}%3B", u32::from(ch)).as_bytes());
            }
        }
    }
    Cow::Owned(output)
}

pub(crate) fn set_document_query(url: &mut url::Url, value: &str, encoding: &'static Encoding) {
    let encoding = encoding.output_encoding();
    if value.is_empty()
        || encoding == UTF_8
        || !matches!(url.scheme(), "http" | "https" | "file" | "ftp")
    {
        url::quirks::set_search(url, value);
        return;
    }
    let query = value.strip_prefix('?').unwrap_or(value);
    let mut ascii = String::new();
    for &byte in query_bytes(query, encoding).as_ref() {
        if byte.is_ascii() {
            ascii.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(&mut ascii, "%{byte:02X}").unwrap();
        }
    }
    url.set_query(Some(&ascii));
}

pub(super) struct Media {
    pub mime: String,
    charset: Option<String>,
}

impl Media {
    pub(super) fn is_displayable(&self) -> bool {
        matches!(
            self.mime.as_str(),
            "" | "text/html"
                | "text/plain"
                | "application/xhtml+xml"
                | "text/xml"
                | "application/xml"
                | "application/pdf"
                | "image/png"
                | "image/jpeg"
                | "image/gif"
                | "image/webp"
                | "image/svg+xml"
                | "image/apng"
                | "image/x-png"
                | "image/jpg"
        )
    }

    pub fn parse(header: &str) -> Self {
        let mut parts = header.split(';');
        let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let charset = parts.find_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            if !name.trim().eq_ignore_ascii_case("charset") {
                return None;
            }
            let value = value.trim().trim_matches(['\'', '"']).trim();
            (!value.is_empty()).then(|| value.to_owned())
        });
        Self { mime, charset }
    }

    pub fn html(&self, body: &[u8]) -> (String, &'static Encoding) {
        let encoding = Encoding::for_bom(body)
            .map(|(encoding, _)| encoding)
            .or_else(|| self.header_encoding())
            .or_else(|| html_encoding(body))
            .unwrap_or_else(|| default_encoding(body));
        (encoding.decode(body).0.into_owned(), encoding)
    }

    pub fn text<'a>(&self, body: &'a [u8], fallback: &'static Encoding) -> Cow<'a, str> {
        let encoding = Encoding::for_bom(body)
            .map(|(encoding, _)| encoding)
            .or_else(|| self.header_encoding())
            .unwrap_or(fallback);
        encoding.decode(body).0
    }

    pub(super) fn xhtml<'a>(
        &self,
        body: &'a [u8],
    ) -> Result<(Cow<'a, str>, &'static Encoding), XhtmlError> {
        let signature = match body {
            [0, b'<', 0, _, ..] => Some(UTF_16BE),
            [b'<', 0, _, 0, ..] => Some(UTF_16LE),
            _ => None,
        };
        let encoding = Encoding::for_bom(body)
            .map(|(encoding, _)| encoding)
            .or_else(|| self.header_encoding())
            .or(signature)
            .or_else(|| xml_declaration_encoding(body))
            .unwrap_or(UTF_8);
        let (source, _, had_errors) = encoding.decode(body);
        if had_errors {
            return Err(XhtmlError::InvalidEncoding);
        }
        Ok((source, encoding))
    }

    pub fn css<'a>(
        &self,
        body: &'a [u8],
        fallback: &'static Encoding,
    ) -> (Cow<'a, str>, &'static Encoding) {
        let encoding = Encoding::for_bom(body)
            .map(|(encoding, _)| encoding)
            .or_else(|| self.header_encoding())
            .or_else(|| {
                let bytes = body
                    .get(..body.len().min(1024))?
                    .strip_prefix(b"@charset \"")?;
                let end = bytes.iter().position(|&byte| byte == b'"')?;
                if bytes.get(end + 1) != Some(&b';') {
                    return None;
                }
                Encoding::for_label(&bytes[..end])
            })
            .unwrap_or(fallback);
        (encoding.decode(body).0, encoding)
    }

    fn header_encoding(&self) -> Option<&'static Encoding> {
        self.charset
            .as_ref()
            .and_then(|label| Encoding::for_label(label.as_bytes()))
    }
}

fn xml_declaration_encoding(body: &[u8]) -> Option<&'static Encoding> {
    let prefix = body.get(..body.len().min(1024))?.strip_prefix(b"<?xml")?;
    if !prefix.first()?.is_ascii_whitespace() {
        return None;
    }
    let end = prefix.windows(2).position(|pair| pair == b"?>")?;
    let declaration = std::str::from_utf8(&prefix[..end]).ok()?;
    let (_, encoding) = declaration.split_once("encoding")?;
    let literal = encoding.trim_start().strip_prefix('=')?.trim_start();
    let quote = literal
        .chars()
        .next()
        .filter(|ch| matches!(ch, '"' | '\''))?;
    let (label, _) = literal[1..].split_once(quote)?;
    Encoding::for_label(label.as_bytes())
}

fn html_encoding(body: &[u8]) -> Option<&'static Encoding> {
    let prefix = String::from_utf8_lossy(&body[..body.len().min(1024)]);
    let mut tokenizer = Tokenizer::new(&prefix);
    while let Some(token) = tokenizer.next() {
        let Token::Start(tag) = token else {
            continue;
        };
        if matches!(tag.name.as_str(), "script" | "style" | "title" | "textarea") {
            tokenizer.set_text_mode(TextMode::Raw, tag.name);
            continue;
        }
        if tag.name != "meta" {
            continue;
        }
        let attribute = |name| {
            tag.attributes
                .iter()
                .find(|attribute| attribute.name == name)
                .map(|attribute| attribute.value.as_str())
        };
        let charset = attribute("charset").map(str::to_owned).or_else(|| {
            if !attribute("http-equiv")
                .is_some_and(|value| value.eq_ignore_ascii_case("content-type"))
            {
                return None;
            }
            Media::parse(attribute("content")?).charset
        });
        if let Some(encoding) = charset.and_then(|label| Encoding::for_label(label.as_bytes())) {
            return Some(if encoding == UTF_16LE || encoding == UTF_16BE {
                UTF_8
            } else {
                encoding
            });
        }
    }
    None
}

fn default_encoding(body: &[u8]) -> &'static Encoding {
    if std::str::from_utf8(body).is_ok() {
        return UTF_8;
    }
    chinese_encoding(body)
        .or_else(|| japanese_encoding(body))
        .unwrap_or(WINDOWS_1252)
}

fn chinese_encoding(body: &[u8]) -> Option<&'static Encoding> {
    let prefix = String::from_utf8_lossy(&body[..body.len().min(1024)]);
    let start = Tokenizer::new(&prefix).find_map(|token| match token {
        Token::Start(tag) if tag.name == "html" => Some(tag),
        _ => None,
    })?;
    let language = start
        .attributes
        .iter()
        .find(|attribute| attribute.name == "lang")?
        .value
        .trim()
        .to_ascii_lowercase();
    let mut parts = language.split('-');
    if !matches!(parts.next(), Some("zh" | "cmn" | "yue")) {
        return None;
    }
    let traditional = language.starts_with("yue")
        || parts.any(|part| matches!(part, "hant" | "tw" | "hk" | "mo"));
    let encodings = if traditional {
        [BIG5, GB18030]
    } else {
        [GB18030, BIG5]
    };
    encodings.into_iter().find(|encoding| {
        encoding
            .decode_without_bom_handling_and_without_replacement(body)
            .is_some()
    })
}

fn japanese_encoding(body: &[u8]) -> Option<&'static Encoding> {
    let mut best = None;
    let mut best_score = 0;
    for encoding in [SHIFT_JIS, EUC_JP] {
        let Some(text) = encoding.decode_without_bom_handling_and_without_replacement(body) else {
            continue;
        };
        let score = japanese_score(&text);
        if score > best_score {
            best_score = score;
            best = Some(encoding);
        }
    }
    best
}

fn japanese_score(text: &str) -> usize {
    text.chars()
        .filter(|ch| {
            matches!(
                ch,
                '\u{3040}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}'
            )
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_url_queries_use_legacy_encodings_without_changing_paths_or_fragments() {
        let base = url::Url::parse("https://example.test/index").unwrap();
        let parsed = document_url(&base, "あ?q=あ😀&x=1#あ", SHIFT_JIS).unwrap();
        assert_eq!(
            parsed.as_str(),
            "https://example.test/%E3%81%82?q=%82%A0%26%23128512%3B&x=1#%E3%81%82"
        );
        let mut parsed = parsed;
        set_document_query(&mut parsed, "?あ#&x=😀", EUC_JP);
        assert_eq!(parsed.query(), Some("%A4%A2%23&x=%26%23128512%3B"));
        assert_eq!(parsed.fragment(), Some("%E3%81%82"));
        for input in ["data:,x?あ", "ws://e.test/?あ"] {
            assert_eq!(
                document_url(&base, input, SHIFT_JIS).unwrap().query(),
                Some("%E3%81%82")
            );
        }
        assert_eq!(
            document_url(&base, "?あ", UTF_16LE).unwrap().query(),
            Some("%E3%81%82")
        );
    }

    fn media() -> Media {
        Media {
            mime: "text/html".into(),
            charset: None,
        }
    }

    #[test]
    fn undeclared_utf8_pages_stay_utf8() {
        let (text, encoding) = media().html("こんにちは、世界".as_bytes());
        assert_eq!(encoding, UTF_8);
        assert_eq!(text, "こんにちは、世界");
    }

    #[test]
    fn undeclared_shift_jis_pages_are_detected() {
        let (bytes, _, _) = SHIFT_JIS.encode("こんにちは、世界");
        let (text, encoding) = media().html(&bytes);
        assert_eq!(encoding, SHIFT_JIS);
        assert_eq!(text, "こんにちは、世界");
    }

    #[test]
    fn undeclared_euc_jp_pages_are_detected() {
        let (bytes, _, _) = EUC_JP.encode("こんにちは、世界");
        let (text, encoding) = media().html(&bytes);
        assert_eq!(encoding, EUC_JP);
        assert_eq!(text, "こんにちは、世界");
    }

    #[test]
    fn western_bytes_still_fall_back_to_windows_1252() {
        let (text, encoding) = media().html(b"caf\xe9 cr\xe8me");
        assert_eq!(encoding, WINDOWS_1252);
        assert_eq!(text, "café crème");
    }

    #[test]
    fn undeclared_chinese_pages_use_their_html_language() {
        for (text, preferred) in [
            ("<html lang=zh-CN><p>简体中文，浏览器正常显示。", GB18030),
            ("<html lang=zh-Hant-TW><p>繁體中文，瀏覽器正常顯示。", BIG5),
        ] {
            let (bytes, _, had_errors) = preferred.encode(text);
            assert!(!had_errors);
            let (decoded, encoding) = media().html(&bytes);
            assert_eq!(encoding, preferred);
            assert_eq!(decoded, text);
        }
    }
}
