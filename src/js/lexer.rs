use super::{Error, JsString};

include!("identifiers.rs");

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Word {
        value: String,
        escaped: bool,
    },
    Private(String),
    Number(f64),
    BigInt(super::BigInt),
    String(JsString),
    Template {
        chunk: TemplateChunk,
        initial: bool,
        tail: bool,
    },
    Punct(&'static str),
    Invalid(Error),
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TemplateChunk {
    pub cooked: Option<JsString>,
    pub raw: JsString,
}

#[derive(Clone, Debug)]
pub(super) struct Token {
    pub kind: Kind,
    pub offset: usize,
    pub end: usize,
    pub newline: bool,
    // Lookahead can lex a token before its strictness is known.
    pub legacy_literal: bool,
}

#[derive(Clone)]
pub(super) struct Lexer<'a> {
    source: &'a str,
    offset: usize,
    substitutions: Vec<usize>,
    legacy_literal: bool,
    pub(super) module_goal: bool,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Self {
            source,
            offset: 0,
            substitutions: Vec::new(),
            legacy_literal: false,
            module_goal: false,
        }
    }

    pub(super) fn token(&mut self) -> Token {
        let offset = self.offset;
        self.next_token().unwrap_or_else(|error| Token {
            offset: error.offset.unwrap_or(offset),
            end: self.offset,
            kind: Kind::Invalid(error),
            newline: false,
            legacy_literal: false,
        })
    }

    fn next_token(&mut self) -> Result<Token, Error> {
        self.legacy_literal = false;
        let newline = self.skip()?;
        let offset = self.offset;
        let kind = match self.peek() {
            None if !self.substitutions.is_empty() => {
                return Err(Error::syntax(offset, "unterminated template substitution"));
            }
            None => Kind::Eof,
            Some('`') => {
                let (chunk, tail) = self.template_chunk()?;
                if !tail {
                    if self.substitutions.len() >= 128 {
                        return Err(Error::syntax(offset, "template nesting limit exceeded"));
                    }
                    self.substitutions.push(0);
                }
                Kind::Template {
                    chunk,
                    initial: true,
                    tail,
                }
            }
            Some('}') if self.substitutions.last() == Some(&0) => {
                let (chunk, tail) = self.template_chunk()?;
                if tail {
                    self.substitutions.pop();
                }
                Kind::Template {
                    chunk,
                    initial: false,
                    tail,
                }
            }
            Some(ch)
                if ch.is_ascii_digit()
                    || (ch == '.'
                        && self
                            .rest()
                            .as_bytes()
                            .get(1)
                            .is_some_and(u8::is_ascii_digit)) =>
            {
                self.number()?
            }
            Some('#') => {
                self.bump();
                if !self
                    .peek()
                    .is_some_and(|ch| identifier_start(ch) || ch == '\\')
                {
                    return Err(Error::syntax(offset, "expected an identifier after '#'"));
                }
                let Kind::Word { value, .. } = self.word()? else {
                    unreachable!()
                };
                Kind::Private(value)
            }
            Some(ch) if identifier_start(ch) || ch == '\\' => self.word()?,
            Some(ch @ ('"' | '\'')) => self.string(ch)?,
            Some(_) => self.punctuator()?,
        };
        if let Some(depth) = self.substitutions.last_mut() {
            match kind {
                Kind::Punct("{") => *depth += 1,
                Kind::Punct("}") => *depth -= 1,
                _ => {}
            }
        }
        Ok(Token {
            kind,
            offset,
            end: self.offset,
            newline,
            legacy_literal: self.legacy_literal,
        })
    }

    pub(super) fn position(&self) -> usize {
        self.offset
    }

    pub(super) fn regexp(&mut self, offset: usize) -> Result<(String, String), Error> {
        self.offset = offset + 1;
        let start = self.offset;
        let mut character_class = false;
        while let Some(ch) = self.bump().filter(|&ch| !line_terminator(ch)) {
            match ch {
                '\\' => {
                    if self.bump().is_none_or(line_terminator) {
                        break;
                    }
                }
                '[' => character_class = true,
                ']' => character_class = false,
                '/' if !character_class => {
                    let pattern = self.source[start..self.offset - 1].to_owned();
                    let flags = self.offset;
                    while self.peek().is_some_and(identifier_continue) {
                        self.bump();
                    }
                    return Ok((pattern, self.source[flags..self.offset].to_owned()));
                }
                _ => {}
            }
        }
        Err(Error::syntax(
            offset,
            "unterminated regular expression literal",
        ))
    }

    fn rest(&self) -> &str {
        &self.source[self.offset..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.offset += ch.len_utf8();
        Some(ch)
    }

    fn eat(&mut self, prefix: &str) -> bool {
        if self.rest().starts_with(prefix) {
            self.offset += prefix.len();
            true
        } else {
            false
        }
    }

    fn skip(&mut self) -> Result<bool, Error> {
        let first = self.offset == 0;
        let mut newline = false;
        loop {
            match self.peek() {
                Some(ch) if line_terminator(ch) => {
                    self.bump();
                    newline = true;
                }
                Some(ch) if whitespace(ch) => {
                    self.bump();
                }
                // Annex B.1.1 permits HTML comment delimiters in classic
                // scripts, including strict scripts. A close delimiter needs
                // a line boundary, so `x-->0` still decrements and compares.
                _ if (self.offset == 0 && self.eat("#!"))
                    || self.eat("//")
                    || !self.module_goal
                        && (self.eat("<!--") || (first || newline) && self.eat("-->")) =>
                {
                    while self.peek().is_some_and(|ch| !line_terminator(ch)) {
                        self.bump();
                    }
                }
                _ if self.eat("/*") => {
                    let offset = self.offset - 2;
                    let Some(end) = self.rest().find("*/") else {
                        return Err(Error::syntax(offset, "unterminated block comment"));
                    };
                    newline |= self.rest()[..end].chars().any(line_terminator);
                    self.offset += end + 2;
                }
                _ => return Ok(newline),
            }
        }
    }

    fn word(&mut self) -> Result<Kind, Error> {
        // The caller checked the first character. Copy ordinary ASCII names
        // once and enter the Unicode/escape path only for mixed identifiers.
        let start = self.offset;
        let bytes = self.source.as_bytes();
        while let Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'$') =
            bytes.get(self.offset)
        {
            self.offset += 1;
        }
        let mut value = self.source[start..self.offset].to_owned();
        let mut escaped = false;
        let mut first = self.offset == start;
        if bytes
            .get(self.offset)
            .is_none_or(|&ch| ch.is_ascii() && ch != b'\\')
        {
            return Ok(Kind::Word { value, escaped });
        }
        while let Some(ch) = self.peek() {
            let valid = if first {
                identifier_start
            } else {
                identifier_continue
            };
            if ch == '\\' {
                let offset = self.offset;
                self.bump();
                if !self.eat("u") {
                    return Err(Error::syntax(offset, "expected a Unicode escape"));
                }
                let codepoint = self.unicode_escape()?;
                let decoded = char::from_u32(codepoint)
                    .filter(|&ch| valid(ch))
                    .ok_or_else(|| Error::syntax(offset, "invalid escaped identifier character"))?;
                value.push(decoded);
                escaped = true;
            } else if valid(ch) {
                self.bump();
                value.push(ch);
            } else {
                break;
            }
            first = false;
        }
        Ok(Kind::Word { value, escaped })
    }

    fn hex_digits(&mut self, count: usize) -> Result<u32, Error> {
        let mut number = 0;
        for _ in 0..count {
            let digit = self
                .peek()
                .and_then(|ch| ch.to_digit(16))
                .ok_or_else(|| Error::syntax(self.offset, "expected a hexadecimal digit"))?;
            self.bump();
            number = number * 16 + digit;
        }
        Ok(number)
    }

    fn unicode_escape(&mut self) -> Result<u32, Error> {
        if !self.eat("{") {
            return self.hex_digits(4);
        }
        let start = self.offset;
        let mut number: u32 = 0;
        while let Some(digit) = self.peek().and_then(|ch| ch.to_digit(16)) {
            self.bump();
            number = number.saturating_mul(16).saturating_add(digit);
        }
        if self.offset == start || !self.eat("}") || number > 0x10ffff {
            return Err(Error::syntax(start, "invalid Unicode code point escape"));
        }
        Ok(number)
    }

    fn string(&mut self, quote: char) -> Result<Kind, Error> {
        let offset = self.offset;
        self.bump();
        let mut units = Vec::new();
        while let Some(ch) = self.bump() {
            match ch {
                ch if ch == quote => return Ok(Kind::String(JsString::from_units(units))),
                '\r' | '\n' => return Err(Error::syntax(offset, "unterminated string literal")),
                '\\' => {
                    if let Some(value) = self.escaped_code_point(false)? {
                        append_code_point(&mut units, value);
                    }
                }
                ch => units.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
            }
        }
        Err(Error::syntax(offset, "unterminated string literal"))
    }

    fn digits(&mut self, radix: u32) -> Result<usize, Error> {
        let mut count = 0;
        while let Some(ch) = self.peek() {
            if ch.is_digit(radix) {
                self.bump();
                count += 1;
            } else if ch == '_' && count > 0 {
                self.bump();
                if !self.peek().is_some_and(|ch| ch.is_digit(radix)) {
                    return Err(Error::syntax(
                        self.offset - 1,
                        "numeric separator must be between digits",
                    ));
                }
            } else {
                break;
            }
        }
        Ok(count)
    }

    fn escaped_code_point(&mut self, template: bool) -> Result<Option<u32>, Error> {
        let value = match self.bump() {
            Some('\r') => {
                self.eat("\n");
                return Ok(None);
            }
            Some('\n' | '\u{2028}' | '\u{2029}') => return Ok(None),
            Some('b') => 8,
            Some('f') => 12,
            Some('n') => 10,
            Some('r') => 13,
            Some('t') => 9,
            Some('v') => 11,
            Some('0') if !self.peek().is_some_and(|ch| ch.is_ascii_digit()) => 0,
            Some(first @ '0'..='9') => {
                if template {
                    return Err(Error::syntax(
                        self.offset - 1,
                        "legacy escape in template literal",
                    ));
                }
                self.legacy_literal = true;
                // Annex B.1.2. The first digit bounds the number of octal
                // digits so that the resulting code unit never exceeds 255.
                if let Some(mut value) = first.to_digit(8) {
                    for _ in 0..if value <= 3 { 2 } else { 1 } {
                        let Some(digit) = self.peek().and_then(|c| c.to_digit(8)) else {
                            break;
                        };
                        self.bump();
                        value = value * 8 + digit;
                    }
                    value
                } else {
                    first as u32
                }
            }
            Some('x') => self.hex_digits(2)?,
            Some('u') => self.unicode_escape()?,
            Some(ch) => ch as u32,
            None => return Err(Error::syntax(self.offset, "unterminated escape")),
        };
        Ok(Some(value))
    }

    fn template_chunk(&mut self) -> Result<(TemplateChunk, bool), Error> {
        let offset = self.offset;
        self.bump();
        let start = self.offset;
        let mut units = Vec::new();
        let mut valid = true;
        loop {
            let end = self.offset;
            let tail = if self.eat("\x60") {
                true
            } else if self.eat("${") {
                false
            } else {
                match self.bump() {
                    Some('\\') => match self.escaped_code_point(true) {
                        Ok(Some(point)) => append_code_point(&mut units, point),
                        Ok(None) => (),
                        Err(_) => valid = false,
                    },
                    Some('\r') => {
                        self.eat("\n");
                        units.push(10);
                    }
                    Some(ch) => units.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
                    None => return Err(Error::syntax(offset, "unterminated template literal")),
                }
                continue;
            };
            let raw = self.source[start..end]
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            return Ok((
                TemplateChunk {
                    cooked: valid.then(|| JsString::from_units(units)),
                    raw: raw.as_str().into(),
                },
                tail,
            ));
        }
    }

    fn number(&mut self) -> Result<Kind, Error> {
        let start = self.offset;
        let radix = match self.rest().as_bytes().get(..2) {
            Some(b"0x" | b"0X") => Some(16),
            Some(b"0o" | b"0O") => Some(8),
            Some(b"0b" | b"0B") => Some(2),
            _ => None,
        };
        let value = if let Some(radix) = radix {
            self.offset += 2;
            let digits = self.offset;
            if self.digits(radix)? == 0 {
                return Err(Error::syntax(digits, "expected numeric literal digits"));
            }
            let text = number_text(&self.source[digits..self.offset]);
            if self.eat("n") {
                let parsed = super::BigInt::parse_digits(&text, radix)
                    .ok_or_else(|| Error::syntax(start, "invalid BigInt literal"))?;
                self.number_suffix()?;
                return Ok(Kind::BigInt(parsed));
            }
            text.chars()
                .filter_map(|ch| ch.to_digit(radix))
                .fold(0.0, |value, digit| {
                    value * f64::from(radix) + f64::from(digit)
                })
        } else {
            let count = self.digits(10)?;
            if count > 1 && self.source.as_bytes()[start] == b'0' {
                let digits = &self.source[start..self.offset];
                if digits.contains('_') || self.peek() == Some('n') {
                    return Err(Error::syntax(
                        start,
                        "invalid leading zero in numeric literal",
                    ));
                }
                self.legacy_literal = true;
                if digits.bytes().all(|b| b <= b'7') {
                    self.number_suffix()?;
                    let value = digits
                        .bytes()
                        .fold(0.0, |n, b| n * 8.0 + f64::from(b - b'0'));
                    return Ok(Kind::Number(value));
                }
                // A leading-zero sequence containing 8 or 9 is decimal,
                // and can be followed by a fraction or exponent.
            }
            if self.eat(".") {
                self.digits(10)?;
            }
            let mut fractional = self.source[start..self.offset].contains('.');
            if self.eat("e") || self.eat("E") {
                fractional = true;
                if !self.eat("+") {
                    self.eat("-");
                }
                if self.digits(10)? == 0 {
                    return Err(Error::syntax(self.offset, "missing exponent"));
                }
            }
            let text = number_text(&self.source[start..self.offset]);
            if !fractional && self.eat("n") {
                let parsed = super::BigInt::parse_digits(&text, 10)
                    .ok_or_else(|| Error::syntax(start, "invalid BigInt literal"))?;
                self.number_suffix()?;
                return Ok(Kind::BigInt(parsed));
            }
            text.parse()
                .map_err(|_| Error::syntax(start, "invalid numeric literal"))?
        };
        self.number_suffix()?;
        Ok(Kind::Number(value))
    }

    fn number_suffix(&self) -> Result<(), Error> {
        if self
            .peek()
            .is_some_and(|ch| identifier_continue(ch) || ch == '\\')
        {
            return Err(Error::syntax(
                self.offset,
                "invalid suffix after numeric literal",
            ));
        }
        Ok(())
    }

    fn punctuator(&mut self) -> Result<Kind, Error> {
        // Longest match within the first-byte group, including the decimal
        // lookahead exception for optional chaining.
        let candidates: &[&'static str] = match self.source.as_bytes()[self.offset] {
            b'!' => &["!==", "!=", "!"],
            b'%' => &["%=", "%"],
            b'&' => &["&&=", "&&", "&=", "&"],
            b'(' => &["("],
            b')' => &[")"],
            b'*' => &["**=", "**", "*=", "*"],
            b'+' => &["++", "+=", "+"],
            b',' => &[","],
            b'-' => &["--", "-=", "-"],
            b'.' => &["...", "."],
            b'/' => &["/=", "/"],
            b':' => &[":"],
            b';' => &[";"],
            b'<' => &["<<=", "<=", "<<", "<"],
            b'=' => &["===", "=>", "==", "="],
            b'>' => &[">>>=", ">>=", ">>>", ">=", ">>", ">"],
            b'?' => &["??=", "??", "?.", "?"],
            b'[' => &["["],
            b']' => &["]"],
            b'^' => &["^=", "^"],
            b'{' => &["{"],
            b'|' => &["||=", "||", "|=", "|"],
            b'}' => &["}"],
            b'~' => &["~"],
            _ => &[],
        };
        for &punctuator in candidates {
            if punctuator == "?."
                && self
                    .rest()
                    .as_bytes()
                    .get(2)
                    .is_some_and(u8::is_ascii_digit)
            {
                continue;
            }
            if self.eat(punctuator) {
                return Ok(Kind::Punct(punctuator));
            }
        }
        Err(Error::syntax(self.offset, "unrecognized JavaScript token"))
    }
}

fn number_text(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('_') {
        text.replace('_', "").into()
    } else {
        text.into()
    }
}

fn append_code_point(units: &mut Vec<u16>, code_point: u32) {
    if code_point <= 0xffff {
        units.push(code_point as u16);
    } else {
        let pair = code_point - 0x10000;
        units.extend([0xd800 + (pair >> 10) as u16, 0xdc00 + (pair & 0x3ff) as u16]);
    }
}

pub(super) fn line_terminator(ch: char) -> bool {
    matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

pub(super) fn whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\x0b' | '\x0c' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn in_ranges(ch: char, ranges: &[(u32, u32)]) -> bool {
    let codepoint = ch as u32;
    ranges
        .get(ranges.partition_point(|&(_, end)| end < codepoint))
        .is_some_and(|&(start, _)| start <= codepoint)
}

pub(super) fn identifier_start(ch: char) -> bool {
    if ch.is_ascii() {
        ch.is_ascii_alphabetic() || matches!(ch, '$' | '_')
    } else {
        in_ranges(ch, ID_START)
    }
}

pub(super) fn identifier_continue(ch: char) -> bool {
    if ch.is_ascii() {
        ch.is_ascii_alphanumeric() || matches!(ch, '$' | '_')
    } else {
        matches!(ch, '\u{200c}' | '\u{200d}') || in_ranges(ch, ID_CONTINUE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_identifiers_continue_through_unicode_and_escapes() {
        let mut lexer = Lexer::new(r"abc123_$日本語 a\u0062c \u0061z z\u{200c}9");
        for (expected, escaped) in [
            ("abc123_$日本語", false),
            ("abc", true),
            ("az", true),
            ("z\u{200c}9", true),
        ] {
            assert_eq!(
                lexer.token().kind,
                Kind::Word {
                    value: expected.into(),
                    escaped
                }
            );
        }
        assert_eq!(lexer.token().kind, Kind::Eof);
        for text in [r"\u0031abc", r"a\u0020", r"a\x61"] {
            assert!(matches!(Lexer::new(text).token().kind, Kind::Invalid(_)));
        }
    }

    #[test]
    fn longest_punctuator_respects_decimal_lookahead() {
        let mut lexer =
            Lexer::new(">>>= >>> >>= >> >= > === => == = ?. ?.5 ??= ?? ? ... . **= ** *=");
        for op in [
            ">>>=", ">>>", ">>=", ">>", ">=", ">", "===", "=>", "==", "=", "?.", "?",
        ] {
            assert_eq!(lexer.token().kind, Kind::Punct(op));
        }
        assert_eq!(lexer.token().kind, Kind::Number(0.5));
        for op in ["??=", "??", "?", "...", ".", "**=", "**", "*="] {
            assert_eq!(lexer.token().kind, Kind::Punct(op));
        }
        assert_eq!(lexer.token().kind, Kind::Eof);
    }
}
