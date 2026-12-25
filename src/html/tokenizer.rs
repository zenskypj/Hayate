use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
    pub namespace: Option<AttributeNamespace>,
}

impl Attribute {
    pub fn local_name(&self) -> &str {
        if self.namespace.is_some() {
            return self
                .name
                .split_once(':')
                .map_or(&self.name, |(_, local)| local);
        }
        &self.name
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AttributeNamespace {
    XLink,
    Xml,
    Xmlns,
    Other(String),
}

impl AttributeNamespace {
    pub(crate) const XML_URI: &'static str = "http://www.w3.org/XML/1998/namespace";
    pub(crate) const XMLNS_URI: &'static str = "http://www.w3.org/2000/xmlns/";

    pub(crate) fn uri(&self) -> &str {
        match self {
            Self::XLink => "http://www.w3.org/1999/xlink",
            Self::Xml => Self::XML_URI,
            Self::Xmlns => Self::XMLNS_URI,
            Self::Other(uri) => uri,
        }
    }

    pub(crate) fn from_uri(uri: &str) -> Self {
        match uri {
            "http://www.w3.org/1999/xlink" => Self::XLink,
            Self::XML_URI => Self::Xml,
            Self::XMLNS_URI => Self::Xmlns,
            _ => Self::Other(uri.to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub attributes: Vec<Attribute>,
    pub self_closing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Text(String),
    Start(Tag),
    End(String),
    Comment(String),
    ProcessingInstruction {
        target: String,
        data: String,
    },
    Doctype {
        name: String,
        public_id: Option<String>,
        system_id: Option<String>,
        force_quirks: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMode {
    Rcdata,
    Raw,
    Script,
    Plaintext,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptState {
    Data,
    Escaped,
    DoubleEscaped,
}

pub struct Tokenizer<'a> {
    source: Cow<'a, str>,
    offset: usize,
    text_mode: Option<(TextMode, String)>,
    script_state: ScriptState,
    allow_cdata: bool,
}

fn whitespace(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

fn after_prefix(input: &str, prefix: &str) -> bool {
    input
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|bytes| bytes.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn is_tag_boundary(byte: u8) -> bool {
    whitespace(byte) || matches!(byte, b'/' | b'>')
}

impl<'a> Tokenizer<'a> {
    pub fn new(source: &'a str) -> Self {
        let source = if source.contains('\r') {
            Cow::Owned(source.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(source)
        };
        Self {
            source,
            offset: 0,
            text_mode: None,
            script_state: ScriptState::Data,
            allow_cdata: false,
        }
    }

    pub(crate) fn insert_input(&mut self, source: &str) {
        if source.contains('\r') {
            self.source.to_mut().insert_str(
                self.offset,
                &source.replace("\r\n", "\n").replace('\r', "\n"),
            );
        } else {
            self.source.to_mut().insert_str(self.offset, source);
        }
    }

    pub fn set_text_mode(&mut self, mode: TextMode, tag: impl Into<String>) {
        self.text_mode = Some((mode, tag.into()));
        self.script_state = ScriptState::Data;
    }

    pub fn allow_cdata(&mut self, allow: bool) {
        self.allow_cdata = allow;
    }

    fn byte(&self, offset: usize) -> Option<u8> {
        self.source.as_bytes().get(offset).copied()
    }

    fn skip_whitespace(&mut self) {
        while self.byte(self.offset).is_some_and(whitespace) {
            self.offset += 1;
        }
    }

    fn take_while(&mut self, predicate: impl Fn(u8) -> bool) -> &str {
        let start = self.offset;
        while self.byte(self.offset).is_some_and(&predicate) {
            self.offset += 1;
        }
        &self.source[start..self.offset]
    }

    fn tag(&mut self, closing: bool) -> Option<Token> {
        self.offset += if closing { 2 } else { 1 };
        let normalized = |raw: &str| {
            let mut name = if raw.contains('\0') {
                raw.replace('\0', "\u{fffd}")
            } else {
                raw.to_owned()
            };
            name.make_ascii_lowercase();
            name
        };
        let name = normalized(self.take_while(|byte| !is_tag_boundary(byte)));
        let mut attributes = Vec::<Attribute>::new();
        let mut names = crate::hash::HashSet::default();
        let self_closing;
        loop {
            self.skip_whitespace();
            let start = self.offset;
            match self.byte(self.offset)? {
                b'>' => {
                    self.offset += 1;
                    self_closing = false;
                    break;
                }
                b'/' if self.byte(self.offset + 1) == Some(b'>') => {
                    self.offset += 2;
                    self_closing = true;
                    break;
                }
                b'/' => {
                    self.offset += 1;
                    continue;
                }
                b'=' => self.offset += 1,
                _ => {}
            }
            self.take_while(|byte| !is_tag_boundary(byte) && byte != b'=');
            let attribute = normalized(&self.source[start..self.offset]);
            self.skip_whitespace();
            let value = if self.byte(self.offset) == Some(b'=') {
                self.offset += 1;
                self.skip_whitespace();
                match self.byte(self.offset)? {
                    quote @ (b'\'' | b'"') => {
                        self.offset += 1;
                        let value = decode(self.take_while(|byte| byte != quote), true, true, true);
                        if self.byte(self.offset) != Some(quote) {
                            return None;
                        }
                        self.offset += 1;
                        value
                    }
                    _ => decode(
                        self.take_while(|byte| !whitespace(byte) && byte != b'>'),
                        true,
                        true,
                        true,
                    ),
                }
            } else {
                String::new()
            };
            // Most start tags have only one or two attributes. Avoid
            // duplicating their names and reserving four large entries.
            let unique = if attributes.len() < 8 {
                !attributes.iter().any(|a| a.name == attribute)
            } else {
                if names.is_empty() {
                    names.extend(attributes.iter().map(|a| a.name.clone()));
                }
                names.insert(attribute.clone())
            };
            if unique {
                if attributes.is_empty() {
                    attributes.reserve_exact(2);
                }
                attributes.push(Attribute {
                    name: attribute,
                    value,
                    namespace: None,
                });
            }
        }
        Some(if closing {
            Token::End(name)
        } else {
            Token::Start(Tag {
                name,
                attributes,
                self_closing,
            })
        })
    }

    fn comment(&mut self) -> Token {
        self.offset += 4;
        let rest = &self.source[self.offset..];
        let (end, terminator) = if rest.starts_with('>') {
            (0, 1)
        } else if rest.starts_with("->") {
            (0, 2)
        } else {
            [("-->", 3), ("--!>", 4)]
                .into_iter()
                .filter_map(|(suffix, len)| rest.find(suffix).map(|index| (index, len)))
                .min()
                .unwrap_or_else(|| {
                    let incomplete = ["--!", "--", "-"]
                        .into_iter()
                        .find(|ending| rest.ends_with(ending))
                        .map_or(0, str::len);
                    (rest.len() - incomplete, incomplete)
                })
        };
        let body = rest[..end].replace('\0', "\u{fffd}");
        self.offset += end + terminator;
        Token::Comment(body)
    }

    fn quoted(&mut self) -> Option<String> {
        let quote = self.byte(self.offset)?;
        if !matches!(quote, b'\'' | b'"') {
            return None;
        }
        self.offset += 1;
        let value = self
            .take_while(|byte| !matches!(byte, b'>') && byte != quote)
            .replace('\0', "\u{fffd}");
        if self.byte(self.offset) != Some(quote) {
            return None;
        }
        self.offset += 1;
        Some(value)
    }

    fn processing_instruction(&mut self) -> Option<Token> {
        self.offset += 2;
        let start = self.offset;
        let first = self.byte(start)?;
        let target = self
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            .to_string();
        let following = self.byte(self.offset)?;
        let valid = (first.is_ascii_alphabetic() || first == b'_')
            && !target.eq_ignore_ascii_case("xml")
            && !target.eq_ignore_ascii_case("xml-stylesheet")
            && (whitespace(following) || matches!(following, b'?' | b'>'));
        if !valid {
            self.offset = start - 1;
            let comment = self
                .take_while(|byte| byte != b'>')
                .replace('\0', "\u{fffd}");
            if self.byte(self.offset).is_some() {
                self.offset += 1;
            }
            return Some(Token::Comment(comment));
        }
        self.skip_whitespace();
        let data = self.take_while(|byte| byte != b'>');
        let data = data
            .strip_suffix('?')
            .unwrap_or(data)
            .replace('\0', "\u{fffd}");
        if self.byte(self.offset).is_none() {
            return None;
        }
        self.offset += 1;
        Some(Token::ProcessingInstruction { target, data })
    }

    fn doctype(&mut self) -> Token {
        self.offset += "<!doctype".len();
        self.skip_whitespace();
        let name = self
            .take_while(|byte| !whitespace(byte) && byte != b'>')
            .replace('\0', "\u{fffd}")
            .to_ascii_lowercase();
        self.skip_whitespace();
        let mut public_id = None;
        let mut system_id = None;
        let mut force_quirks = name.is_empty();
        let rest = &self.source[self.offset..];
        if after_prefix(rest, "public") {
            self.offset += 6;
            self.skip_whitespace();
            public_id = self.quoted();
            force_quirks |= public_id.is_none();
            self.skip_whitespace();
            if self.byte(self.offset).is_some_and(|byte| byte != b'>') {
                system_id = self.quoted();
                force_quirks |= system_id.is_none();
            }
        } else if after_prefix(rest, "system") {
            self.offset += 6;
            self.skip_whitespace();
            system_id = self.quoted();
            force_quirks |= system_id.is_none();
        } else if !rest.starts_with('>') {
            force_quirks = true;
        }
        self.take_while(|byte| byte != b'>');
        if self.byte(self.offset) == Some(b'>') {
            self.offset += 1;
        } else {
            force_quirks = true;
        }
        Token::Doctype {
            name,
            public_id,
            system_id,
            force_quirks,
        }
    }

    fn text_mode(&mut self) -> Option<Token> {
        let (mode, tag) = self.text_mode.as_ref()?;
        let mode = *mode;
        let start = self.offset;
        let mut cursor = start;
        if mode == TextMode::Plaintext {
            cursor = self.source.len();
        }
        while cursor < self.source.len() {
            let tail = &self.source[cursor..];
            let closing = !tag.is_empty()
                && tail.strip_prefix("</").is_some_and(|tail| {
                    after_prefix(tail, tag)
                        && tail
                            .as_bytes()
                            .get(tag.len())
                            .is_some_and(|&b| is_tag_boundary(b))
                });
            if mode == TextMode::Script {
                match self.script_state {
                    ScriptState::Data if tail.starts_with("<!--") => {
                        self.script_state = ScriptState::Escaped
                    }
                    ScriptState::Escaped if tail.starts_with("-->") => {
                        self.script_state = ScriptState::Data
                    }
                    ScriptState::Escaped
                        if after_prefix(tail, "<script")
                            && tail.as_bytes().get(7).is_some_and(|&b| is_tag_boundary(b)) =>
                    {
                        self.script_state = ScriptState::DoubleEscaped;
                    }
                    ScriptState::DoubleEscaped if closing => {
                        self.script_state = ScriptState::Escaped
                    }
                    ScriptState::DoubleEscaped if tail.starts_with("-->") => {
                        self.script_state = ScriptState::Data
                    }
                    _ if closing => break,
                    _ => {}
                }
            } else if closing {
                break;
            }
            cursor += tail.chars().next().unwrap().len_utf8();
        }
        if cursor > start {
            self.offset = cursor;
            Some(Token::Text(decode(
                &self.source[start..cursor],
                mode == TextMode::Rcdata,
                false,
                true,
            )))
        } else {
            self.text_mode = None;
            self.tag(true)
        }
    }
}

impl Iterator for Tokenizer<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        if self.offset >= self.source.len() {
            return None;
        }
        if self.text_mode.is_some() {
            return self.text_mode();
        }
        while self.source[self.offset..].starts_with("</>") {
            self.offset += 3;
        }
        if self.offset == self.source.len() {
            return None;
        }
        let rest = &self.source[self.offset..];
        if rest.starts_with("<!--") {
            return Some(self.comment());
        }
        if after_prefix(rest, "<!doctype") {
            return Some(self.doctype());
        }
        if self.allow_cdata && rest.starts_with("<![CDATA[") {
            let content = &rest[9..];
            let end = content.find("]]>").unwrap_or(content.len());
            let text = content[..end].to_string();
            self.offset += 9 + end + if end < content.len() { 3 } else { 0 };
            return Some(Token::Text(text));
        }
        if rest.starts_with("</")
            && self
                .byte(self.offset + 2)
                .is_some_and(|byte| byte.is_ascii_alphabetic())
        {
            return self.tag(true);
        }
        if rest.starts_with('<')
            && self
                .byte(self.offset + 1)
                .is_some_and(|byte| byte.is_ascii_alphabetic())
        {
            return self.tag(false);
        }
        if rest.starts_with("<?") {
            return self.processing_instruction();
        }
        if rest.starts_with("<!") || (rest.starts_with("</") && rest.len() > 2) {
            self.offset += 2;
            let comment = self
                .take_while(|byte| byte != b'>')
                .replace('\0', "\u{fffd}");
            if self.byte(self.offset) == Some(b'>') {
                self.offset += 1;
            }
            return Some(Token::Comment(comment));
        }
        let start = self.offset;
        if rest.starts_with('<') {
            self.offset += 1;
        }
        self.take_while(|byte| byte != b'<');
        Some(Token::Text(decode(
            &self.source[start..self.offset],
            true,
            false,
            false,
        )))
    }
}

include!("entities.rs");

fn decode(input: &str, references: bool, attribute: bool, replace_null: bool) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        let end = rest
            .find(|ch| ch == '\0' || (references && ch == '&'))
            .unwrap_or(rest.len());
        output.push_str(&rest[..end]);
        rest = &rest[end..];
        match rest.as_bytes().first() {
            None => break,
            Some(b'\0') => {
                output.push(if replace_null { '\u{fffd}' } else { '\0' });
                rest = &rest[1..];
            }
            _ => {
                rest = &rest[1..];
                if let Some((count, value)) = numeric_reference(rest) {
                    output.push(value);
                    rest = &rest[count..];
                } else if let Some((count, value)) = named_reference(rest, attribute) {
                    output.push_str(value);
                    rest = &rest[count..];
                } else {
                    output.push('&');
                }
            }
        }
    }
    output
}

fn numeric_reference(input: &str) -> Option<(usize, char)> {
    let input = input.strip_prefix('#')?;
    let (digits, radix, prefix) = if input.starts_with(['x', 'X']) {
        (&input[1..], 16, 2)
    } else {
        (input, 10, 1)
    };
    let mut value = 0u32;
    let mut count = 0;
    for digit in digits.chars().map_while(|ch| ch.to_digit(radix)) {
        value = value.saturating_mul(radix).saturating_add(digit);
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let count = prefix + count + usize::from(digits.as_bytes().get(count) == Some(&b';'));
    const C1: [u16; 32] = [
        0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039,
        0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014,
        0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
    ];
    let value = match value {
        0 => '\u{fffd}',
        0x80..=0x9f => char::from_u32(u32::from(C1[(value - 0x80) as usize])).unwrap(),
        _ => char::from_u32(value).unwrap_or('\u{fffd}'),
    };
    Some((count, value))
}

pub(super) fn named_reference(input: &str, attribute: bool) -> Option<(usize, &'static str)> {
    let length = input
        .bytes()
        .take(MAX_ENTITY_NAME)
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .count();
    let length = length
        + usize::from(input.as_bytes().get(length) == Some(&b';') && length < MAX_ENTITY_NAME);
    for end in (1..=length).rev() {
        if let Ok(index) = NAMED_ENTITIES.binary_search_by_key(&&input[..end], |(key, _)| key) {
            if attribute
                && input.as_bytes()[end - 1] != b';'
                && input
                    .as_bytes()
                    .get(end)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'=')
            {
                return None;
            }
            return Some((end, NAMED_ENTITIES[index].1));
        }
    }
    None
}
