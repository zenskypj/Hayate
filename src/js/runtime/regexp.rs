//! JavaScript regular expressions with a bounded backtracking budget.

use fancy_regex::{Match, Regex, RegexBuilder, RuntimeError};
use std::sync::Arc;

use super::{
    Native, ObjectId, ObjectKind, Realm, RuntimeResult,
    properties::{Attributes, same_value},
    sequence_methods::ReplacementMatch,
    symbols::WellKnown,
};
use crate::js::{Error, ErrorKind, JsString, Value};

const SURROGATE_BASE: u32 = 0xf0000;
const SURROGATE_END: u32 = SURROGATE_BASE + 0x7ff;

/// A standalone class of surrogate code points can use the same private-use
/// encoding as legacy regexps. Real characters in that range can be projected
/// onto another supplementary character, since the class cannot name them.
fn surrogate_class(source: &str) -> Option<String> {
    fn escape(source: &mut &str) -> Option<u16> {
        let rest = source.strip_prefix(r"\u")?;
        let (digits, tail) = if let Some(braced) = rest.strip_prefix('{') {
            braced.split_once('}')?
        } else {
            (rest.get(..4)?, rest.get(4..)?)
        };
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let unit = u16::from_str_radix(digits, 16).ok()?;
        if !(0xd800..=0xdfff).contains(&unit) {
            return None;
        }
        *source = tail;
        Some(unit)
    }

    let mut source = source.strip_prefix('[')?.strip_suffix(']')?;
    let mut translated = String::from("[");
    if let Some(rest) = source.strip_prefix('^') {
        source = rest;
        translated.push('^');
    }
    let mut previous = None;
    let mut nonempty = false;
    while !source.is_empty() {
        let start = escape(&mut source)?;
        if previous.is_some_and(|unit| unit <= 0xdbff) && start >= 0xdc00 {
            // Adjacent high and low escapes can represent a scalar value.
            return None;
        }
        translated.push(code_unit(start));
        previous = Some(start);
        if let Some(end) = source.strip_prefix('-') {
            source = end;
            let end = escape(&mut source)?;
            if end < start {
                return None;
            }
            translated.push('-');
            translated.push(code_unit(end));
            previous = Some(end);
        }
        nonempty = true;
    }
    translated.push(']');
    nonempty.then_some(translated)
}

/// Escape literal pattern text at the UTF-16/code-point boundary. In
/// particular, lone surrogates must not go through lossy UTF-8 conversion.
fn escape_pattern_text(text: &JsString) -> JsString {
    let units = text.units();
    let mut escaped = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xd800..=0xdbff).contains(&unit)
            && units
                .get(index + 1)
                .is_some_and(|next| (0xdc00..=0xdfff).contains(next))
        {
            escaped.extend_from_slice(&units[index..index + 2]);
            index += 2;
            continue;
        }
        let ascii = u8::try_from(unit).ok();
        let control = match unit {
            0x0c => Some(b'f'),
            0x0a => Some(b'n'),
            0x0d => Some(b'r'),
            0x09 => Some(b't'),
            0x0b => Some(b'v'),
            _ => None,
        };
        if index == 0 && ascii.is_some_and(|byte| byte.is_ascii_alphanumeric()) {
            escaped.extend(format!("\\x{unit:02x}").encode_utf16());
        } else if ascii.is_some_and(|byte| b"^$\\.*+?()[]{}|/".contains(&byte)) {
            escaped.extend([u16::from(b'\\'), unit]);
        } else if let Some(control) = control {
            escaped.extend([u16::from(b'\\'), u16::from(control)]);
        } else if ascii.is_some_and(|byte| b",-=<>#&!%:;@~'`\"".contains(&byte))
            || matches!(unit, 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff | 0xd800..=0xdfff)
        {
            if unit <= 0xff {
                escaped.extend(format!("\\x{unit:02x}").encode_utf16());
            } else {
                escaped.extend(format!("\\u{unit:04x}").encode_utf16());
            }
        } else {
            escaped.push(unit);
        }
        index += 1;
    }
    JsString::from_units(escaped)
}

// Keep the same UCD version as the identifier tables. Do not pass names
// directly to the backend, which also accepts loose Unicode aliases.
fn property_class(name: &str, invert: bool) -> Option<String> {
    use crate::hash::HashMap;
    use std::sync::OnceLock;
    static CLASSES: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let classes = CLASSES.get_or_init(|| {
        include_str!("regexp_unicode.txt")
            .lines()
            .skip(1)
            .flat_map(|line| {
                let (aliases, ranges) = line.split_once(':').expect("generated property table");
                aliases
                    .split_ascii_whitespace()
                    .map(move |alias| (alias, ranges))
            })
            .collect()
    });
    let ranges = match name.split_once('=') {
        Some(("General_Category" | "gc", value)) => classes.get(format!("gc={value}").as_str())?,
        Some(("Script" | "sc", value)) => classes.get(format!("sc={value}").as_str())?,
        Some(("Script_Extensions" | "scx", value)) => {
            classes.get(format!("scx={value}").as_str())?
        }
        Some(_) => return None,
        None => classes
            .get(name)
            .or_else(|| classes.get(format!("gc={name}").as_str()))?,
    };
    if ranges.is_empty() {
        return Some(if invert { r"[\s\S]" } else { r"[^\s\S]" }.into());
    }
    Some(format!("[{}{ranges}]", if invert { "^" } else { "" }))
}

fn capture_count(source: &str) -> usize {
    let mut chars = source.chars().peekable();
    let mut in_class = false;
    let mut count = 0;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '[' => in_class = true,
            ']' => in_class = false,
            '(' if !in_class => {
                let mut after = chars.clone();
                if after.next() != Some('?')
                    || (after.next() == Some('<') && !matches!(after.next(), Some('=' | '!')))
                {
                    count += 1;
                }
            }
            _ => {}
        }
    }
    count
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Match,
    MatchAll,
    Constructor,
    Escape,
    Exec,
    Test,
    ToString,
    Split,
    Replace,
    Search,
    LegacyCapture(usize),
}

#[derive(Clone, Debug)]
pub(in crate::js) struct Pattern {
    source: String,
    flags: String,
    matching: Option<Arc<Regex>>,
    encoding: MatchEncoding,
}

#[derive(Clone, Copy, Debug)]
enum MatchEncoding {
    CodeUnits,
    Unicode,
    SurrogateClass,
}

impl MatchEncoding {
    fn text(self, original: &JsString) -> String {
        match self {
            Self::CodeUnits => original.units().iter().copied().map(code_unit).collect(),
            Self::Unicode => original.to_string_lossy(),
            Self::SurrogateClass => char::decode_utf16(original.units().iter().copied())
                .map(|entry| match entry {
                    Ok(ch) if (SURROGATE_BASE..=SURROGATE_END).contains(&u32::from(ch)) => {
                        '\u{10000}'
                    }
                    Ok(ch) => ch,
                    Err(error) => code_unit(error.unpaired_surrogate()),
                })
                .collect(),
        }
    }

    fn width(self, ch: char) -> usize {
        match self {
            Self::CodeUnits => 1,
            Self::SurrogateClass if (SURROGATE_BASE..=SURROGATE_END).contains(&u32::from(ch)) => 1,
            _ => ch.len_utf16(),
        }
    }

    fn units(self, text: &str) -> usize {
        if text.is_ascii() {
            return text.len();
        }
        match self {
            Self::CodeUnits => text.chars().count(),
            Self::Unicode => text.encode_utf16().count(),
            Self::SurrogateClass => text.chars().map(|ch| self.width(ch)).sum(),
        }
    }
}

fn compile_pattern(pattern: &str, flags: &str) -> Result<Arc<Regex>, Error> {
    RegexBuilder::new(pattern)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .delegate_size_limit(8 * 1024 * 1024)
        .backtrack_limit(1_000_000)
        .build()
        .map(Arc::new)
        .map_err(|error| Error::new(ErrorKind::Syntax, error.to_string()))
}

impl Pattern {
    pub(super) fn serialized_pattern(&self) -> (&str, &str) {
        (&self.source, &self.flags)
    }
    pub(super) fn serialized_size(&self) -> usize {
        self.source.len().saturating_add(self.flags.len())
    }

    pub(in crate::js) fn parse(source: String, flags: String) -> Result<Self, Error> {
        let mut seen = 0u8;
        for ch in flags.chars() {
            let bit = "dgimsuvy".find(ch).map(|index| 1 << index).unwrap_or(0);
            if bit == 0
                || seen & bit != 0
                || ch == 'v' && flags.contains('u')
                || ch == 'u' && flags.contains('v')
            {
                return Err(Error::new(
                    ErrorKind::Syntax,
                    "invalid regular expression flags",
                ));
            }
            seen |= bit;
        }
        let flags: String = "dgimsuvy"
            .chars()
            .filter(|&ch| flags.contains(ch))
            .collect();
        let unicode_sets = flags.contains('v');
        let unicode = unicode_sets || flags.contains('u');
        if unicode && let Some(translated) = surrogate_class(&source) {
            return Ok(Self {
                matching: Some(compile_pattern(&translated, &flags)?),
                source,
                flags,
                encoding: MatchEncoding::SurrogateClass,
            });
        }
        let mut translated = String::with_capacity(source.len());
        let mut chars = source.chars().peekable();
        let mut in_class = false;
        let mut class_start = 0;
        let mut string_sets = false;
        let captures = if !unicode && source.contains('\\') {
            capture_count(&source)
        } else {
            0
        };
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                if unicode_sets {
                    match ch {
                        '[' => {
                            in_class = true;
                            class_start = translated.len() + 1;
                        }
                        ']' => in_class = false,
                        _ => {}
                    }
                } else {
                    match ch {
                        '[' if in_class => translated.push('\\'),
                        '[' => {
                            class_start = translated.len() + 1;
                            if chars.next_if_eq(&']').is_some() {
                                translated.push_str(r"[^\s\S]");
                                continue;
                            }
                            if chars.next_if_eq(&'^').is_some() {
                                if chars.next_if_eq(&']').is_some() {
                                    translated.push_str(r"[\s\S]");
                                    continue;
                                }
                                translated.push_str("[^");
                                class_start += 1;
                                in_class = true;
                                continue;
                            }
                            in_class = true;
                        }
                        ']' => in_class = false,
                        '&' | '~' if in_class => translated.push('\\'),
                        _ => {}
                    }
                }
                if !unicode && ch.len_utf16() == 2 {
                    translated.extend(ch.encode_utf16(&mut [0; 2]).iter().copied().map(code_unit));
                } else {
                    translated.push(ch);
                }
                continue;
            }
            let Some(escaped) = chars.next() else {
                return Err(Error::new(
                    ErrorKind::Syntax,
                    "incomplete regular expression escape",
                ));
            };
            // A class escape represents a set, never an endpoint. Validate
            // before translating escapes into the backend's nested classes.
            if unicode
                && !unicode_sets
                && in_class
                && matches!(escaped, 's' | 'S' | 'd' | 'D' | 'w' | 'W' | 'p' | 'P')
            {
                let prefix = &translated[class_start..];
                let follows_dash = prefix.len() > 1
                    && prefix.ends_with('-')
                    && prefix[..prefix.len() - 1]
                        .bytes()
                        .rev()
                        .take_while(|&b| b == b'\\')
                        .count()
                        % 2
                        == 0;
                let mut after = chars.clone();
                if matches!(escaped, 'p' | 'P') {
                    after.by_ref().find(|c| *c == '}');
                }
                if follows_dash || (after.next() == Some('-') && after.next() != Some(']')) {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        "invalid character class range",
                    ));
                }
            }
            match escaped {
                '/' => translated.push('/'),
                '0' if !chars.peek().is_some_and(char::is_ascii_digit) => {
                    translated.push_str(r"\x00")
                }
                '0'..='9' if !unicode => {
                    // A decimal escape is a reference only if its entire number names a capture.
                    let first = escaped.to_digit(10).unwrap() as usize;
                    let reference =
                        chars
                            .clone()
                            .take_while(char::is_ascii_digit)
                            .fold(first, |number, ch| {
                                number
                                    .saturating_mul(10)
                                    .saturating_add(ch.to_digit(10).unwrap() as usize)
                            });
                    if !in_class && first != 0 && reference <= captures {
                        translated.push('\\');
                        translated.push(escaped);
                        while chars.peek().is_some_and(char::is_ascii_digit) {
                            translated.push(chars.next().unwrap());
                        }
                    } else if first >= 8 {
                        translated.push(escaped);
                    } else {
                        let mut value = first;
                        let extra = if first <= 3 { 2 } else { 1 };
                        for _ in 0..extra {
                            let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(8)) else {
                                break;
                            };
                            chars.next();
                            value = value * 8 + digit as usize;
                        }
                        translated.push_str(&format!("\\x{value:02x}"));
                    }
                }
                'p' | 'P' if unicode => {
                    let invalid =
                        || Error::new(ErrorKind::Syntax, "invalid Unicode property escape");
                    chars.next_if_eq(&'{').ok_or_else(invalid)?;
                    let name: String =
                        std::iter::from_fn(|| chars.next_if(|c| *c != '}')).collect();
                    chars.next_if_eq(&'}').ok_or_else(invalid)?;
                    let negative = escaped == 'P';
                    if unicode_sets
                        && matches!(
                            name.as_str(),
                            "Basic_Emoji"
                                | "Emoji_Keycap_Sequence"
                                | "RGI_Emoji"
                                | "RGI_Emoji_Flag_Sequence"
                                | "RGI_Emoji_Modifier_Sequence"
                                | "RGI_Emoji_Tag_Sequence"
                                | "RGI_Emoji_ZWJ_Sequence"
                        )
                    {
                        if negative
                            || (in_class
                                && translated
                                    .get(class_start..)
                                    .is_some_and(|s| s.starts_with('^')))
                        {
                            return Err(invalid());
                        }
                        string_sets = true;
                        continue;
                    }
                    let class = property_class(&name, negative).ok_or_else(invalid)?;
                    if translated.len() + class.len() > 8 * 1024 * 1024 {
                        return Err(Error::new(
                            ErrorKind::Limit,
                            "regular expression expansion limit",
                        ));
                    }
                    translated.push_str(&class);
                }
                'q' if unicode_sets && in_class => {
                    string_sets = true;
                }
                'p' | 'P' => translated.push(escaped),
                's' => translated.push_str(
                    r"[\x09-\x0d\x20\xa0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff]",
                ),
                'S' => translated.push_str(
                    r"[^\x09-\x0d\x20\xa0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff]",
                ),
                'd' => translated.push_str("[0-9]"),
                'D' => translated.push_str("[^0-9]"),
                'w' => translated.push_str("[a-zA-Z0-9_]"),
                'W' => translated.push_str("[^a-zA-Z0-9_]"),
                'u' if !unicode => {
                    let digits: String = chars.clone().take(4).collect();
                    let surrogate = (digits.len() == 4
                        && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                    .then(|| u16::from_str_radix(&digits, 16).unwrap())
                    .filter(|unit| (0xd800..=0xdfff).contains(unit));
                    if let Some(unit) = surrogate {
                        chars.by_ref().take(4).for_each(drop);
                        translated.push(code_unit(unit));
                    } else {
                        translated.push_str(r"\u");
                    }
                }
                _ => {
                    translated.push(ch);
                    translated.push(escaped);
                }
            }
        }
        let matching = if string_sets {
            None
        } else {
            Some(compile_pattern(&translated, &flags)?)
        };
        Ok(Self {
            source,
            flags,
            matching,
            encoding: if unicode {
                MatchEncoding::Unicode
            } else {
                MatchEncoding::CodeUnits
            },
        })
    }

    fn escaped_source(&self) -> String {
        if self.source.is_empty() {
            return "(?:)".to_owned();
        }
        let mut source = String::new();
        let mut escaped = false;
        for ch in self.source.chars() {
            match ch {
                '\n' => source.push_str("\\n"),
                '\r' => source.push_str("\\r"),
                '\u{2028}' => source.push_str("\\u2028"),
                '\u{2029}' => source.push_str("\\u2029"),
                '/' if !escaped => source.push_str("\\/"),
                _ => source.push(ch),
            }
            escaped = ch == '\\' && !escaped;
        }
        source
    }
}

impl Realm {
    pub(super) fn install_regexp(&mut self) {
        let constructor = self.builtin(ObjectKind::Native(Native::RegExp(Method::Constructor)));
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(constructor, prototype);
        self.intrinsics.regexp_prototype = Some(prototype);
        let escape = self.function_builtin("escape", 1, Native::RegExp(Method::Escape));
        self.install_builtin_method(constructor, "escape", escape);
        for (name, method) in [
            ("exec", Method::Exec),
            ("test", Method::Test),
            ("toString", Method::ToString),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::RegExp(method)));
            self.install_builtin_method(prototype, name, function);
        }
        for (name, symbol, method) in [
            ("[Symbol.match]", WellKnown::Match, Method::Match),
            ("[Symbol.matchAll]", WellKnown::MatchAll, Method::MatchAll),
            ("[Symbol.split]", WellKnown::Split, Method::Split),
            ("[Symbol.replace]", WellKnown::Replace, Method::Replace),
            ("[Symbol.search]", WellKnown::Search, Method::Search),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::RegExp(method)));
            self.objects[function.0]
                .properties
                .insert("name".into(), Value::String(name.into()));
            self.objects[function.0].properties.insert(
                "length".into(),
                Value::Number(if matches!(method, Method::Match | Method::MatchAll) {
                    1.0
                } else {
                    2.0
                }),
            );
            let key = self.symbol_key(symbol);
            self.objects[prototype.0]
                .properties
                .insert(key.clone(), Value::Object(function));
            self.objects[prototype.0]
                .descriptors
                .insert(key, Attributes::data(true, false, true));
        }
        for index in 0..9 {
            let key = format!("${}", index + 1);
            let get = self.function_builtin(
                &format!("get {key}"),
                0,
                Native::RegExp(Method::LegacyCapture(index)),
            );
            self.objects[constructor.0].descriptors.insert(
                key.as_str().into(),
                Attributes::accessor(Value::Object(get), Value::Undefined),
            );
        }
        let tag = self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("RegExp".into()));
        self.objects[prototype.0].descriptors.insert(
            tag,
            crate::js::runtime::properties::Attributes::data(false, false, true),
        );
        self.define_global("RegExp", constructor);
    }

    pub(super) fn regexp_value(&mut self, pattern: Pattern) -> RuntimeResult<Value> {
        let source = pattern.escaped_source();
        let flags = pattern.flags.clone();
        let id = self.object(ObjectKind::RegExp(Box::new(pattern)))?;
        let object = &mut self.objects[id.0];
        object.prototype = self.intrinsics.regexp_prototype;
        for (name, value) in [
            ("source", Value::String(source.as_str().into())),
            ("flags", Value::String(flags.as_str().into())),
            ("global", Value::Boolean(flags.contains('g'))),
            ("ignoreCase", Value::Boolean(flags.contains('i'))),
            ("multiline", Value::Boolean(flags.contains('m'))),
            ("dotAll", Value::Boolean(flags.contains('s'))),
            ("unicode", Value::Boolean(flags.contains('u'))),
            ("unicodeSets", Value::Boolean(flags.contains('v'))),
            ("sticky", Value::Boolean(flags.contains('y'))),
            ("hasIndices", Value::Boolean(flags.contains('d'))),
            ("lastIndex", Value::Number(0.0)),
        ] {
            object.properties.insert(name.into(), value);
            object.descriptors.insert(
                name.into(),
                Attributes::data(name == "lastIndex", false, false),
            );
        }
        Ok(Value::Object(id))
    }

    pub(super) fn regexp_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let input = args.first().cloned().unwrap_or(Value::Undefined);
        if matches!(method, Method::Escape) {
            let Value::String(text) = input else {
                return Err(Error::new(ErrorKind::Type, "RegExp.escape requires a string").into());
            };
            self.charge(text.units().len())?;
            return Ok(Value::String(escape_pattern_text(&text)));
        }
        if let Method::LegacyCapture(index) = method {
            return Ok(Value::String(
                self.intrinsics.regexp_captures[index].clone(),
            ));
        }
        if matches!(method, Method::Constructor) {
            let flags = args.get(1).cloned().unwrap_or(Value::Undefined);
            if let Value::Object(id) = input
                && let ObjectKind::RegExp(pattern) = &self.objects[id.0].kind
            {
                let pattern = (**pattern).clone();
                if flags == Value::Undefined {
                    return self.regexp_value(pattern);
                }
                let flags = self.as_string(flags)?.to_string_lossy();
                return self.regexp_value(Pattern::parse(pattern.source, flags)?);
            }
            let source = if input == Value::Undefined {
                String::new()
            } else {
                self.as_string(input)?.to_string_lossy()
            };
            let flags = if flags == Value::Undefined {
                String::new()
            } else {
                self.as_string(flags)?.to_string_lossy()
            };
            return self.regexp_value(Pattern::parse(source, flags)?);
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
        };
        if matches!(method, Method::Match) {
            return self.match_regexp(id, input);
        }
        if matches!(method, Method::Search) {
            return self.search_regexp(id, input);
        }
        if matches!(method, Method::MatchAll) {
            let text = self.as_string(input)?;
            let flags = self.read_property(&Value::Object(id), &"flags".into())?;
            let flags = self.as_string(flags)?.to_string_lossy();
            let last_index = self.read_property(&Value::Object(id), &"lastIndex".into())?;
            let last_index = self
                .as_number(last_index)?
                .clamp(0.0, 9_007_199_254_740_991.0)
                .trunc();
            let matcher = self.regexp_native(
                Method::Constructor,
                Value::Undefined,
                vec![Value::Object(id), Value::String(flags.as_str().into())],
            )?;
            let Value::Object(matcher) = matcher else {
                unreachable!()
            };
            self.set_property(matcher, "lastIndex".into(), Value::Number(last_index))?;
            return self.new_cursor(super::iterators::Cursor::RegexMatches {
                matcher: Some(matcher),
                text,
                global: flags.contains('g'),
                unicode: flags.contains(['u', 'v']),
            });
        }
        let ObjectKind::RegExp(pattern) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
        };
        let pattern = (**pattern).clone();
        if matches!(method, Method::ToString) {
            return Ok(Value::String(
                format!("/{}/{}", pattern.escaped_source(), pattern.flags)
                    .as_str()
                    .into(),
            ));
        }
        let Some(matching) = pattern.matching else {
            return Err(Error::new(
                ErrorKind::Syntax,
                "regular expression feature is not supported",
            )
            .into());
        };
        let original = self.as_string(input)?;
        let encoding = pattern.encoding;
        if matches!(method, Method::Split) {
            let limit = self.split_limit(args.get(1).cloned().unwrap_or(Value::Undefined))?;
            return self.split_regexp(matching, original, encoding, limit);
        }
        if matches!(method, Method::Replace) {
            let replacement =
                self.prepare_replacement(args.get(1).cloned().unwrap_or(Value::Undefined))?;
            return self.replace_regexp(
                id,
                matching,
                original,
                replacement,
                &pattern.flags,
                encoding,
            );
        }
        let text = encoding.text(&original);
        let unit_position = |byte| encoding.units(&text[..byte]);
        let capture_value = |m: Match<'_>| {
            let units = if !matches!(encoding, MatchEncoding::CodeUnits) {
                let units = unit_position(m.start())..unit_position(m.end());
                original.units()[units].to_vec()
            } else {
                m.as_str()
                    .chars()
                    .map(|ch| {
                        let encoded = u32::from(ch);
                        if encoded >= SURROGATE_BASE {
                            (encoded - SURROGATE_BASE + 0xd800) as u16
                        } else {
                            encoded as u16
                        }
                    })
                    .collect()
            };
            Value::String(JsString::from_units(units))
        };
        self.charge(1 + text.len() / 16)?;
        let sticky = pattern.flags.contains('y');
        let stateful = sticky || pattern.flags.contains('g');
        let start = if stateful {
            let last = self.read_property(&Value::Object(id), &"lastIndex".into())?;
            self.as_number(last)?.max(0.0) as usize
        } else {
            0
        };
        let captures = match byte_offset(&text, start, encoding) {
            Some(at) => matching
                .captures_from_pos(&text, at)
                .map_err(matching_error)?
                .filter(|hit| !sticky || hit.get(0).is_some_and(|m| m.start() == at)),
            None => None,
        };
        if stateful {
            let end = captures
                .as_ref()
                .and_then(|hit| hit.get(0))
                .map_or(0, |m| unit_position(m.end()));
            self.set_property(id, "lastIndex".into(), Value::Number(end as f64))?;
        }
        if let Some(captures) = &captures {
            self.intrinsics.regexp_captures = std::array::from_fn(|index| {
                if let Some(hit) = captures.get(index + 1)
                    && let Value::String(text) = capture_value(hit)
                {
                    text
                } else {
                    "".into()
                }
            });
        }
        if matches!(method, Method::Test) {
            return Ok(Value::Boolean(captures.is_some()));
        }
        let Some(captures) = captures else {
            return Ok(Value::Null);
        };
        let first = captures
            .get(0)
            .expect("matching captures include the full match");
        let array = self.array_values(
            captures
                .iter()
                .map(|capture| capture.map_or(Value::Undefined, capture_value)),
        )?;
        let Value::Object(array_id) = array else {
            unreachable!()
        };
        self.set_property(
            array_id,
            "index".into(),
            Value::Number(unit_position(first.start()) as f64),
        )?;
        let groups = if matching.capture_names().flatten().next().is_some() {
            let groups = self.object(ObjectKind::Ordinary)?;
            self.objects[groups.0].prototype = None;
            for name in matching.capture_names().flatten() {
                let value = captures.name(name).map_or(Value::Undefined, capture_value);
                self.set_property(groups, name.into(), value)?;
            }
            Value::Object(groups)
        } else {
            Value::Undefined
        };
        self.set_property(array_id, "input".into(), Value::String(original))?;
        self.set_property(array_id, "groups".into(), groups)?;
        Ok(array)
    }

    fn regexp_exec(&mut self, receiver: Value, text: JsString) -> RuntimeResult<Value> {
        let exec = self.read_property(&receiver, &"exec".into())?;
        let arguments = vec![Value::String(text)];
        let result = if self.callable(&exec) {
            self.call(exec, receiver, arguments)?
        } else {
            self.regexp_native(Method::Exec, receiver, arguments)?
        };
        if !matches!(result, Value::Null | Value::Object(_)) {
            return Err(
                Error::new(ErrorKind::Type, "RegExp exec must return an object or null").into(),
            );
        }
        Ok(result)
    }

    fn search_regexp(&mut self, id: ObjectId, input: Value) -> RuntimeResult<Value> {
        let receiver = Value::Object(id);
        let text = self.as_string(input)?;
        let index = "lastIndex".into();
        let previous = self.read_property(&receiver, &index)?;
        let zero = Value::Number(0.0);
        if !same_value(&previous, &zero) {
            self.assign_property_checked(id, index.clone(), zero, true)?;
        }
        let result = self.regexp_exec(receiver.clone(), text)?;
        let current = self.read_property(&receiver, &index)?;
        if !same_value(&current, &previous) {
            self.assign_property_checked(id, index, previous, true)?;
        }
        if result == Value::Null {
            return Ok(Value::Number(-1.0));
        }
        self.read_property(&result, &"index".into())
    }

    fn match_regexp(&mut self, id: ObjectId, input: Value) -> RuntimeResult<Value> {
        let receiver = Value::Object(id);
        let text = self.as_string(input)?;
        let flags = self.read_property(&receiver, &"flags".into())?;
        let flags = self.as_string(flags)?.to_string_lossy();
        let global = flags.contains('g');
        let unicode = flags.contains(['u', 'v']);
        if global {
            self.assign_property_checked(id, "lastIndex".into(), Value::Number(0.0), true)?;
        }
        let mut matches = Vec::new();
        loop {
            self.charge(1)?;
            let result = self.regexp_exec(receiver.clone(), text.clone())?;
            if !global {
                return Ok(result);
            }
            if result == Value::Null {
                return if matches.is_empty() {
                    Ok(Value::Null)
                } else {
                    self.array_values(matches.into_iter())
                };
            }
            let matched = self.read_property(&result, &"0".into())?;
            let matched = self.as_string(matched)?;
            self.advance_empty_match(id, &text, &matched, unicode)?;
            matches.push(Value::String(matched));
        }
    }

    pub(super) fn advance_empty_match(
        &mut self,
        matcher: super::ObjectId,
        text: &JsString,
        matched: &JsString,
        unicode: bool,
    ) -> RuntimeResult<()> {
        if matched.units().is_empty() {
            let index = self.read_property(&Value::Object(matcher), &"lastIndex".into())?;
            let index = self.as_number(index)?.clamp(0.0, 9_007_199_254_740_991.0) as usize;
            let width = if unicode
                && matches!(
                    text.units().get(index..index.saturating_add(2)),
                    Some([0xd800..=0xdbff, 0xdc00..=0xdfff])
                ) {
                2
            } else {
                1
            };
            self.assign_property_checked(
                matcher,
                "lastIndex".into(),
                Value::Number(index.saturating_add(width) as f64),
                true,
            )?;
        }
        Ok(())
    }

    fn split_regexp(
        &mut self,
        matching: Arc<Regex>,
        original: JsString,
        encoding: MatchEncoding,
        limit: usize,
    ) -> RuntimeResult<Value> {
        if limit == 0 {
            return self.array_values(std::iter::empty());
        }
        self.charge(1 + original.units().len())?;
        let text = encoding.text(&original);
        if text.is_empty() {
            return if matching.is_match("").map_err(matching_error)? {
                self.array_values(std::iter::empty())
            } else {
                self.array_values(std::iter::once(Value::String(original)))
            };
        }
        // Captures may span text outside the matched separator. Without
        // captures we only need a forward cursor, even for non-ASCII strings.
        if matching.captures_len() == 1 {
            let mut parts = Vec::new();
            let mut start = 0;
            let mut unit_start = 0;
            for separator in matching.find_iter(&text) {
                self.charge(2)?;
                let separator = separator.map_err(matching_error)?;
                if separator.end() == start || separator.start() == text.len() {
                    continue;
                }
                let unit_end = unit_start + encoding.units(&text[start..separator.start()]);
                parts.push(Value::String(JsString::from_slice(
                    &original.units()[unit_start..unit_end],
                )));
                if parts.len() == limit {
                    return self.array_values(parts.into_iter());
                }
                start = separator.end();
                unit_start = unit_end + encoding.units(separator.as_str());
            }
            parts.push(Value::String(JsString::from_slice(
                &original.units()[unit_start..],
            )));
            return self.array_values(parts.into_iter());
        }
        let offsets = offsets_in_units(&text, encoding);
        let part = |start, end| {
            Value::String(JsString::from_units(
                original.units()[unit_position(&offsets, start)..unit_position(&offsets, end)]
                    .to_vec(),
            ))
        };
        let mut parts = Vec::new();
        let mut start = 0;
        let mut separators = matching.captures_iter(&text);
        loop {
            self.charge(1 + (text.len() - start) / 128)?;
            let Some(captures) = separators.next() else {
                break;
            };
            let captures = captures.map_err(matching_error)?;
            let separator = captures.get(0).expect("capture 0 is the separator");
            if separator.end() == start || separator.start() == text.len() {
                continue;
            }
            self.charge(1 + captures.len())?;
            parts.push(part(start, separator.start()));
            for capture in captures.iter().skip(1) {
                if parts.len() == limit {
                    break;
                }
                parts.push(capture.map_or(Value::Undefined, |capture| {
                    part(capture.start(), capture.end())
                }));
            }
            if parts.len() == limit {
                return self.array_values(parts.into_iter());
            }
            start = separator.end();
        }
        parts.push(part(start, text.len()));
        self.array_values(parts.into_iter())
    }

    fn replace_regexp(
        &mut self,
        id: ObjectId,
        matching: Arc<Regex>,
        original: JsString,
        replacement: Value,
        flags: &str,
        encoding: MatchEncoding,
    ) -> RuntimeResult<Value> {
        let global = flags.contains('g');
        let sticky = flags.contains('y');
        self.charge(1 + original.units().len())?;
        let text = encoding.text(&original);
        let offsets = offsets_in_units(&text, encoding);
        let input = Value::Object(id);
        let mut position = 0;
        if global {
            self.assign_property_checked(id, "lastIndex".into(), Value::Number(0.0), true)?;
        } else if sticky {
            let start = self.read_property(&input, &"lastIndex".into())?;
            position = self.as_number(start)?.max(0.0) as usize;
        }
        let mut next = byte_offset(&text, position, encoding);
        let mut results = Vec::new();
        while let Some(at) = next {
            self.charge(1 + (text.len() - at) / 128)?;
            let Some(captures) = matching
                .captures_from_pos(&text, at)
                .map_err(matching_error)?
            else {
                break;
            };
            let found = captures.get(0).expect("capture 0 is the match");
            if sticky && found.start() != at {
                break;
            }
            self.charge(1 + captures.len())?;
            let span = |capture: Match<'_>| {
                unit_position(&offsets, capture.start())..unit_position(&offsets, capture.end())
            };
            let range = span(found);
            results.push(ReplacementMatch {
                start: range.start,
                end: range.end,
                captures: captures.iter().skip(1).map(|item| item.map(span)).collect(),
            });
            if !global {
                break;
            }
            next = if found.start() == found.end() {
                text[found.end()..]
                    .chars()
                    .next()
                    .map(|ch| found.end() + ch.len_utf8())
            } else {
                Some(found.end())
            };
        }
        if sticky && !global {
            let end = results.first().map_or(0.0, |result| result.end as f64);
            self.assign_property_checked(id, "lastIndex".into(), Value::Number(end), true)?;
        }
        let names = matching
            .capture_names()
            .enumerate()
            .filter_map(|(index, name)| name.map(|name| (name.into(), index)))
            .collect::<Vec<_>>();
        self.replace_matches(original, replacement, results.into_iter(), &names)
    }
}

fn matching_error(error: fancy_regex::Error) -> Error {
    let kind = match error {
        fancy_regex::Error::RuntimeError(
            RuntimeError::BacktrackLimitExceeded | RuntimeError::StackOverflow,
        ) => ErrorKind::Limit,
        _ => ErrorKind::Syntax,
    };
    Error::new(kind, error.to_string())
}

fn offsets_in_units(text: &str, encoding: MatchEncoding) -> Vec<(usize, usize)> {
    let mut units = 0;
    let mut offsets = text
        .char_indices()
        .map(|(byte, ch)| {
            let entry = (byte, units);
            units += encoding.width(ch);
            entry
        })
        .collect::<Vec<_>>();
    offsets.push((text.len(), units));
    offsets
}

fn unit_position(offsets: &[(usize, usize)], byte: usize) -> usize {
    let entry = offsets
        .binary_search_by_key(&byte, |&(offset, _)| offset)
        .expect("regular expression offsets are character boundaries");
    offsets[entry].1
}

fn code_unit(unit: u16) -> char {
    // Map surrogate code units outside the BMP. In legacy mode all real
    // supplementary characters are split into two units, so they cannot collide.
    char::from_u32(u32::from(unit))
        .unwrap_or_else(|| char::from_u32(SURROGATE_BASE + u32::from(unit - 0xd800)).unwrap())
}

fn byte_offset(text: &str, units: usize, encoding: MatchEncoding) -> Option<usize> {
    let mut position = 0;
    for (offset, ch) in text.char_indices() {
        if position == units {
            return Some(offset);
        }
        position += encoding.width(ch);
        if position > units {
            return None;
        }
    }
    (position == units).then_some(text.len())
}
