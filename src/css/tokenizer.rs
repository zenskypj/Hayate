use std::borrow::Cow;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Number {
    #[serde(with = "number_bits")]
    pub value: f64,
    pub integer: bool,
    pub spelling: String,
}

mod number_bits {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(value.to_bits())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        let number = f64::from_bits(u64::deserialize(deserializer)?);
        if number.is_nan() {
            return Err(serde::de::Error::custom("NaN is not a CSS numeric token"));
        }
        Ok(number)
    }
}

impl std::hash::Hash for Number {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Equality treats signed zeros as equal.
        (if self.value == 0. {
            0
        } else {
            self.value.to_bits()
        })
        .hash(state);
        self.integer.hash(state);
        self.spelling.hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Hash, Serialize, Deserialize)]
pub enum Token {
    Whitespace,
    Ident(String),
    Function(String),
    AtKeyword(String),
    Hash { value: String, id: bool },
    String(String),
    BadString,
    Url(String),
    BadUrl,
    Number(Number),
    Percentage(Number),
    Dimension(Number, String),
    Colon,
    Semicolon,
    Comma,
    Open(char),
    Close(char),
    Cdo,
    Cdc,
    Delim(char),
}

pub struct Tokenizer<'a> {
    input: Cow<'a, str>,
    offset: usize,
}

impl<'a> Tokenizer<'a> {
    pub fn new(input: &'a str) -> Self {
        let input = if input.contains(['\r', '\x0c', '\0']) {
            Cow::Owned(
                input
                    .replace("\r\n", "\n")
                    .replace(['\r', '\x0c'], "\n")
                    .replace('\0', "\u{fffd}"),
            )
        } else {
            Cow::Borrowed(input)
        };
        Self { input, offset: 0 }
    }

    fn rest(&self) -> &str {
        &self.input[self.offset..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn consume(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.offset += ch.len_utf8();
        Some(ch)
    }

    fn whitespace(&mut self) {
        while self.peek().is_some_and(space) {
            self.consume();
        }
    }

    fn comments(&mut self) {
        while self.rest().starts_with("/*") {
            let remaining = &self.rest()[2..];
            self.offset += 2 + remaining.find("*/").map_or(remaining.len(), |end| end + 2);
        }
    }

    fn escape(&mut self) -> char {
        debug_assert_eq!(self.peek(), Some('\\'));
        self.consume();
        let Some(first) = self.consume() else {
            return '\u{fffd}';
        };
        let Some(mut value) = first.to_digit(16) else {
            return first;
        };
        for _ in 1..6 {
            let Some(digit) = self.peek().and_then(|ch| ch.to_digit(16)) else {
                break;
            };
            self.consume();
            value = value * 16 + digit;
        }
        if self.peek().is_some_and(space) {
            self.consume();
        }
        char::from_u32(value)
            .filter(|&ch| ch != '\0')
            .unwrap_or('\u{fffd}')
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        while let Some(ch) = self.peek() {
            if name_char(ch) {
                name.push(self.consume().unwrap());
            } else if valid_escape(self.rest()) {
                name.push(self.escape());
            } else {
                break;
            }
        }
        name
    }

    fn string(&mut self, quote: char) -> Token {
        let mut value = String::new();
        loop {
            match self.peek() {
                None => return Token::String(value),
                Some(ch) if ch == quote => {
                    self.consume();
                    return Token::String(value);
                }
                Some('\n') => return Token::BadString,
                Some('\\') if self.rest().starts_with("\\\n") => self.offset += 2,
                Some('\\') if self.rest().len() == 1 => self.offset += 1,
                Some('\\') => value.push(self.escape()),
                Some(ch) => {
                    self.consume();
                    value.push(ch);
                }
            }
        }
    }

    fn url(&mut self) -> Token {
        self.whitespace();
        let mut result = String::new();
        loop {
            match self.peek() {
                None => return Token::Url(result),
                Some(')') => {
                    self.consume();
                    return Token::Url(result);
                }
                Some(ch) if space(ch) => {
                    self.whitespace();
                    if self.peek().is_none() || self.peek() == Some(')') {
                        self.consume();
                        return Token::Url(result);
                    }
                    return self.bad_url();
                }
                Some('\\') if valid_escape(self.rest()) => result.push(self.escape()),
                Some(
                    '\\' | '"' | '\'' | '(' | '\x00'..='\x08' | '\x0b' | '\x0e'..='\x1f' | '\x7f',
                ) => {
                    return self.bad_url();
                }
                Some(ch) => {
                    self.consume();
                    result.push(ch);
                }
            }
        }
    }

    fn bad_url(&mut self) -> Token {
        while let Some(ch) = self.peek() {
            if valid_escape(self.rest()) {
                self.escape();
            } else {
                self.consume();
                if ch == ')' {
                    break;
                }
            }
        }
        Token::BadUrl
    }

    fn ident_like(&mut self) -> Token {
        let name = self.name();
        if self.peek() != Some('(') {
            return Token::Ident(name);
        }
        self.consume();
        if name.eq_ignore_ascii_case("url") {
            let leading = self.rest().chars().take_while(|&ch| space(ch)).count();
            self.offset += leading.saturating_sub(1);
            if !self
                .rest()
                .trim_start_matches(space)
                .starts_with(['"', '\''])
            {
                return self.url();
            }
        }
        Token::Function(name)
    }

    fn numeric(&mut self) -> Token {
        let start = self.offset;
        if matches!(self.peek(), Some('+' | '-')) {
            self.consume();
        }
        self.digits();
        let mut integer = true;
        let next = self.rest().as_bytes();
        if next.first() == Some(&b'.') && next.get(1).is_some_and(u8::is_ascii_digit) {
            self.offset += 1;
            self.digits();
            integer = false;
        }
        let next = self.rest().as_bytes();
        if matches!(next.first(), Some(b'e' | b'E')) {
            let digits = if matches!(next.get(1), Some(b'+' | b'-')) {
                2
            } else {
                1
            };
            if next.get(digits).is_some_and(u8::is_ascii_digit) {
                self.offset += digits;
                self.digits();
                integer = false;
            }
        }
        let spelling = self.input[start..self.offset].to_string();
        let number = Number {
            value: spelling.parse().expect("valid CSS number"),
            integer,
            spelling,
        };
        if starts_ident(self.rest()) {
            Token::Dimension(number, self.name())
        } else if self.peek() == Some('%') {
            self.consume();
            Token::Percentage(number)
        } else {
            Token::Number(number)
        }
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            self.offset += 1;
        }
    }
}

impl Iterator for Tokenizer<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        self.comments();
        let first = self.peek()?;
        if space(first) {
            self.whitespace();
            return Some(Token::Whitespace);
        }
        if self.rest().starts_with("<!--") {
            self.offset += 4;
            return Some(Token::Cdo);
        }
        if self.rest().starts_with("-->") {
            self.offset += 3;
            return Some(Token::Cdc);
        }
        if starts_number(self.rest()) {
            return Some(self.numeric());
        }
        if starts_ident(self.rest()) {
            return Some(self.ident_like());
        }
        self.consume();
        Some(match first {
            '"' | '\'' => self.string(first),
            '#' if self.peek().is_some_and(name_char) || valid_escape(self.rest()) => {
                let id = starts_ident(self.rest());
                Token::Hash {
                    value: self.name(),
                    id,
                }
            }
            '@' if starts_ident(self.rest()) => Token::AtKeyword(self.name()),
            ':' => Token::Colon,
            ';' => Token::Semicolon,
            ',' => Token::Comma,
            '(' | '[' | '{' => Token::Open(first),
            ')' | ']' | '}' => Token::Close(first),
            _ => Token::Delim(first),
        })
    }
}

fn space(ch: char) -> bool {
    matches!(ch, ' ' | '\n' | '\t')
}

fn name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || !ch.is_ascii()
}

fn name_char(ch: char) -> bool {
    name_start(ch) || ch.is_ascii_digit() || ch == '-'
}

fn valid_escape(input: &str) -> bool {
    input.starts_with('\\') && !input.starts_with("\\\n")
}

fn starts_ident(input: &str) -> bool {
    let mut chars = input.chars();
    match chars.next() {
        Some('-') => {
            chars.next().is_some_and(|ch| name_start(ch) || ch == '-') || valid_escape(&input[1..])
        }
        Some('\\') => valid_escape(input),
        Some(ch) => name_start(ch),
        None => false,
    }
}

fn starts_number(input: &str) -> bool {
    let input = input.strip_prefix(['+', '-']).unwrap_or(input);
    let bytes = input.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_digit)
        || (bytes.first() == Some(&b'.') && bytes.get(1).is_some_and(u8::is_ascii_digit))
}
