//! JavaScript regular expressions with a bounded backtracking budget.

mod groups;
mod legacy;
mod protocol;
mod syntax;

pub(super) use legacy::LegacyMatch;
use legacy::LegacyProperty;

use fancy_regex::{Match, Regex, RegexBuilder, RuntimeError};
use std::sync::{Arc, LazyLock};

use super::{
    Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult,
    properties::{AttributeKind, Attributes, same_value},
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

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Match,
    MatchAll,
    Constructor,
    Escape,
    Flag(char),
    Flags,
    Source,
    Species,
    Exec,
    Test,
    ToString,
    Split,
    Replace,
    Search,
    Compile,
    Legacy(LegacyProperty),
    SetInput,
}

// Immutable patterns are shared between the parser, bytecode, repeated
// evaluations of a literal, and structured clones. lastIndex lives on the
// individual JavaScript object.
#[derive(Debug)]
pub(in crate::js) struct Pattern {
    source: String,
    flags: String,
    matching: Option<Regex>,
    names: Box<[(JsString, usize)]>,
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

fn compile_pattern(pattern: &str, flags: &str) -> Result<Regex, Error> {
    RegexBuilder::new(pattern)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .delegate_size_limit(8 * 1024 * 1024)
        .backtrack_limit(1_000_000)
        .build()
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
        if unicode_sets {
            syntax::validate_sets(&source)?;
        }
        if unicode && let Some(translated) = surrogate_class(&source) {
            return Ok(Self {
                matching: Some(compile_pattern(&translated, &flags)?),
                names: Box::default(),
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
        let mut surrogate = false;
        let mut set_depth = 0usize;
        let mut groups = groups::Groups::scan(&source, unicode_sets);
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                if !in_class && matches!(ch, '(' | ')' | '|') {
                    groups.token(ch, &mut chars)?;
                }
                if unicode_sets {
                    match ch {
                        '[' => {
                            if chars.next_if_eq(&']').is_some() {
                                translated.push_str(r"[^\s\S]");
                                continue;
                            }
                            let mut rest = chars.clone();
                            if rest.next() == Some('^') && rest.next() == Some(']') {
                                chars = rest;
                                translated.push_str(r"[\s\S]");
                                continue;
                            }
                            set_depth += 1;
                            in_class = true;
                            class_start = translated.len() + 1;
                        }
                        ']' => {
                            set_depth = set_depth.saturating_sub(1);
                            in_class = set_depth > 0;
                        }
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
                '0'..='9' => {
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
                    if !in_class && first != 0 && reference <= groups.count {
                        while chars.next_if(char::is_ascii_digit).is_some() {}
                        groups.reference(reference, &mut translated)?;
                    } else if unicode {
                        return Err(Error::new(ErrorKind::Syntax, "invalid decimal escape"));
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
                'x' | 'u' => {
                    let value = if escaped == 'x' {
                        syntax::hex(&mut chars, 2)
                    } else {
                        syntax::unicode_escape(&mut chars, unicode)
                    };
                    match value {
                        None if !unicode => translated.push(escaped),
                        None => {
                            return Err(Error::new(ErrorKind::Syntax, "invalid character escape"));
                        }
                        Some(cp @ 0xd800..=0xdfff) => {
                            surrogate = unicode;
                            translated.push(code_unit(cp as u16));
                        }
                        Some(cp) => {
                            use std::fmt::Write;
                            write!(translated, r"\x{{{cp:x}}}").unwrap();
                        }
                    }
                }
                'c' => {
                    let control = chars.next_if(|ch| {
                        ch.is_ascii_alphabetic()
                            || !unicode && in_class && (ch.is_ascii_digit() || *ch == '_')
                    });
                    match control {
                        Some(ch) => translated.push((ch as u8 & 31) as char),
                        None if !unicode => translated.push_str(r"\\c"),
                        None => {
                            return Err(Error::new(ErrorKind::Syntax, "invalid control escape"));
                        }
                    }
                }
                'b' if in_class => translated.push_str(r"\x08"),
                'v' => translated.push_str(r"\x0b"),
                'f' => translated.push_str(r"\x0c"),
                'b' | 'B' if !in_class => {
                    translated.push('\\');
                    translated.push(escaped);
                }
                'n' | 'r' | 't' | '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '['
                | ']' | '{' | '}' | '|' => {
                    translated.push('\\');
                    translated.push(escaped);
                }
                '-' if in_class => translated.push_str(r"\-"),
                'k' if groups.named && !in_class => {
                    groups.named_reference(&mut chars, &mut translated)?;
                }
                'k' if groups.named => {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        "invalid named reference in class",
                    ));
                }
                _ if unicode_sets && in_class && "&-!#%,:;<=>?@`~".contains(escaped) => {
                    use std::fmt::Write;
                    write!(translated, r"\x{:02x}", escaped as u32).unwrap();
                }
                _ if !unicode => translated.push(escaped),
                _ => {
                    return Err(Error::new(
                        ErrorKind::Syntax,
                        "invalid regular expression escape",
                    ));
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
            names: groups.finish()?,
            encoding: if surrogate {
                MatchEncoding::SurrogateClass
            } else if unicode {
                MatchEncoding::Unicode
            } else {
                MatchEncoding::CodeUnits
            },
        })
    }

    fn escaped_source(&self) -> JsString {
        if self.source.is_empty() {
            return "(?:)".into();
        }
        let mut source = String::with_capacity(self.source.len());
        let mut escaped = false;
        let mut class = false;
        for ch in self.source.chars() {
            if !escaped {
                match ch {
                    '[' => class = true,
                    ']' => class = false,
                    '/' if !class => source.push('\\'),
                    '\n' | '\r' | '\u{2028}' | '\u{2029}' => source.push('\\'),
                    _ => {}
                }
            }
            match ch {
                '\n' => source.push('n'),
                '\r' => source.push('r'),
                '\u{2028}' => source.push_str("u2028"),
                '\u{2029}' => source.push_str("u2029"),
                _ => source.push(ch),
            }
            escaped = ch == '\\' && !escaped;
        }
        source.as_str().into()
    }
}

const FLAG_NAMES: [(char, &str); 8] = [
    ('d', "hasIndices"),
    ('g', "global"),
    ('i', "ignoreCase"),
    ('m', "multiline"),
    ('s', "dotAll"),
    ('u', "unicode"),
    ('v', "unicodeSets"),
    ('y', "sticky"),
];
static FLAG_KEYS: LazyLock<[(char, PropertyKey); 8]> =
    LazyLock::new(|| FLAG_NAMES.map(|(flag, name)| (flag, name.into())));
static EXEC: LazyLock<PropertyKey> = LazyLock::new(|| "exec".into());
static FLAGS: LazyLock<PropertyKey> = LazyLock::new(|| "flags".into());
static LAST_INDEX: LazyLock<PropertyKey> = LazyLock::new(|| "lastIndex".into());

impl Realm {
    fn regexp_getter(&mut self, owner: ObjectId, key: PropertyKey, name: &str, method: Method) {
        let getter = self.function_builtin(&format!("get {name}"), 0, Native::RegExp(method));
        let mut attributes = Attributes::getter(Value::Object(getter));
        attributes.enumerable = false;
        self.symbol_property(owner, key, Value::Undefined, attributes);
    }

    pub(super) fn install_regexp(&mut self) {
        let constructor = self.function_builtin("RegExp", 2, Native::RegExp(Method::Constructor));
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.link_constructor(constructor, prototype);
        self.intrinsics.regexp_constructor = Some(constructor);
        self.intrinsics.regexp_prototype = Some(prototype);
        let escape = self.function_builtin("escape", 1, Native::RegExp(Method::Escape));
        self.install_builtin_method(constructor, "escape", escape);
        self.regexp_getter(
            constructor,
            self.symbol_key(WellKnown::Species),
            "[Symbol.species]",
            Method::Species,
        );
        for (flag, name) in FLAG_NAMES {
            self.regexp_getter(prototype, name.into(), name, Method::Flag(flag));
        }
        self.regexp_getter(prototype, "flags".into(), "flags", Method::Flags);
        self.regexp_getter(prototype, "source".into(), "source", Method::Source);
        for (name, length, method) in [
            ("compile", 2, Method::Compile),
            ("exec", 1, Method::Exec),
            ("test", 1, Method::Test),
            ("toString", 0, Method::ToString),
        ] {
            let function = self.function_builtin(name, length, Native::RegExp(method));
            self.install_builtin_method(prototype, name, function);
        }
        for (name, symbol, length, method) in [
            ("[Symbol.match]", WellKnown::Match, 1, Method::Match),
            (
                "[Symbol.matchAll]",
                WellKnown::MatchAll,
                1,
                Method::MatchAll,
            ),
            ("[Symbol.split]", WellKnown::Split, 2, Method::Split),
            ("[Symbol.replace]", WellKnown::Replace, 2, Method::Replace),
            ("[Symbol.search]", WellKnown::Search, 1, Method::Search),
        ] {
            let function = self.function_builtin(name, length, Native::RegExp(method));
            self.symbol_property(
                prototype,
                self.symbol_key(symbol),
                Value::Object(function),
                Attributes::data(true, false, true),
            );
        }
        self.install_regexp_legacy(constructor);
        self.define_global("RegExp", constructor);
    }

    pub(super) fn initialize_regexp_index(&mut self, id: ObjectId) {
        let object = &mut self.objects[id.0];
        object
            .properties
            .insert(LAST_INDEX.clone(), Value::Number(0.0));
        object.descriptors.regexp_index();
    }

    pub(super) fn regexp_value(&mut self, pattern: Arc<Pattern>) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::RegExp {
            pattern,
            legacy: true,
        })?;
        self.objects[id.0].prototype = self.intrinsics.regexp_prototype;
        self.initialize_regexp_index(id);
        Ok(Value::Object(id))
    }

    // Skip calls only when all eight lookups still reach their original
    // native accessors. A shadowing property, subclass or Proxy must observe
    // the complete sequence of Gets in canonical order.
    fn regexp_flags(&mut self, id: ObjectId) -> RuntimeResult<Value> {
        let object = &self.objects[id.0];
        if let ObjectKind::RegExp { pattern, .. } = &object.kind
            && let Some(proto) = object.prototype
            && Some(proto) == self.intrinsics.regexp_prototype
            && object.properties.len() == 1
            && FLAG_KEYS.iter().all(|(flag, key)| {
                matches!(self.objects[proto.0].descriptors.get(key),
                    Some(Attributes { kind: AttributeKind::Accessor {get: Value::Object(get), ..}, .. })
                        if matches!(self.objects[get.0].kind, ObjectKind::Native(Native::RegExp(Method::Flag(ch))) if ch == *flag))
            })
        {
            return Ok(Value::String(pattern.flags.as_str().into()));
        }
        let mut flags = Vec::with_capacity(8);
        for (flag, key) in FLAG_KEYS.iter() {
            if self.read_property(&Value::Object(id), key)?.truthy() {
                flags.push(*flag as u16);
            }
        }
        Ok(Value::String(JsString::from_units(flags)))
    }

    fn regexp_text(&mut self, value: Value) -> RuntimeResult<String> {
        if value == Value::Undefined {
            Ok(String::new())
        } else {
            Ok(self.as_string(value)?.to_string_lossy())
        }
    }

    pub(super) fn create_regexp(&mut self, source: Value, flags: Value) -> RuntimeResult<Value> {
        let source = self.regexp_text(source)?;
        let flags = self.regexp_text(flags)?;
        self.regexp_value(Arc::new(Pattern::parse(source, flags)?))
    }

    pub(super) fn construct_regexp(
        &mut self,
        arguments: Vec<Value>,
        new_target: Option<ObjectId>,
    ) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        let mut input = args.next().unwrap_or(Value::Undefined);
        let mut flags = args.next().unwrap_or(Value::Undefined);
        let is_regexp = self.is_regexp_value(&input)?;
        if new_target.is_none()
            && is_regexp
            && flags == Value::Undefined
            && self.read_property(&input, &"constructor".into())?
                == Value::Object(self.intrinsics.regexp_constructor.unwrap())
        {
            return Ok(input);
        }
        let original = if let Value::Object(id) = &input
            && let ObjectKind::RegExp { pattern, .. } = &self.objects[id.0].kind
        {
            Some(pattern.clone())
        } else {
            if is_regexp {
                let source = self.read_property(&input, &"source".into())?;
                if flags == Value::Undefined {
                    flags = self.read_property(&input, &FLAGS)?;
                }
                input = source;
            }
            None
        };
        let prototype = match new_target {
            Some(target) if Some(target) != self.intrinsics.regexp_constructor => {
                self.prototype_with_default(target, self.intrinsics.regexp_prototype)?
            }
            _ => self.intrinsics.regexp_prototype,
        };
        let value = if let Some(pattern) = original {
            if flags == Value::Undefined {
                self.regexp_value(pattern)?
            } else {
                let flags = self.regexp_text(flags)?;
                if flags == pattern.flags {
                    self.regexp_value(pattern)?
                } else {
                    self.regexp_value(Arc::new(Pattern::parse(pattern.source.clone(), flags)?))?
                }
            }
        } else {
            self.create_regexp(input, flags)?
        };
        if let Value::Object(id) = value {
            let object = &mut self.objects[id.0];
            object.prototype = prototype;
            if let ObjectKind::RegExp { legacy, .. } = &mut object.kind {
                *legacy = new_target.is_none() || new_target == self.intrinsics.regexp_constructor;
            }
        }
        Ok(value)
    }

    fn regexp_species(&mut self, receiver: &Value) -> RuntimeResult<Value> {
        let constructor = self.read_property(receiver, &"constructor".into())?;
        if let Value::Object(_) = constructor {
            let species = self.read_property(&constructor, &self.symbol_key(WellKnown::Species))?;
            if !species.nullish() {
                if let Value::Object(id) = species
                    && self.is_constructible(id)?
                {
                    return Ok(species);
                }
                return Err(
                    Error::new(ErrorKind::Type, "RegExp species must be a constructor").into(),
                );
            }
        } else if constructor != Value::Undefined {
            return Err(Error::new(ErrorKind::Type, "invalid RegExp constructor").into());
        }
        Ok(Value::Object(self.intrinsics.regexp_constructor.unwrap()))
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
        if matches!(method, Method::Legacy(_) | Method::SetInput) {
            return self.regexp_legacy(method, receiver, input);
        }
        if matches!(method, Method::Species) {
            return Ok(receiver);
        }
        if matches!(method, Method::Constructor) {
            return self.construct_regexp(args, None);
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
        };
        match method {
            Method::Compile => {
                let flags = args.get(1).cloned().unwrap_or(Value::Undefined);
                return self.compile_regexp(id, input, flags);
            }
            Method::Flags => return self.regexp_flags(id),
            Method::Flag(_) | Method::Source => {
                if Some(id) == self.intrinsics.regexp_prototype {
                    return Ok(if matches!(method, Method::Source) {
                        Value::String("(?:)".into())
                    } else {
                        Value::Undefined
                    });
                }
                let ObjectKind::RegExp { pattern, .. } = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "incompatible RegExp receiver").into());
                };
                return Ok(if let Method::Flag(flag) = method {
                    Value::Boolean(pattern.flags.contains(flag))
                } else {
                    Value::String(pattern.escaped_source())
                });
            }
            Method::ToString => {
                let source = self.read_property(&receiver, &"source".into())?;
                let source = self.as_string(source)?;
                let flags = self.read_property(&receiver, &FLAGS)?;
                let flags = self.as_string(flags)?;
                let len = source
                    .units()
                    .len()
                    .saturating_add(flags.units().len())
                    .saturating_add(2);
                if len > self.string_units {
                    return Err(Error::new(ErrorKind::Limit, "RegExp string too long").into());
                }
                let mut units = Vec::with_capacity(len);
                units.push(b'/' as u16);
                units.extend_from_slice(source.units());
                units.push(b'/' as u16);
                units.extend_from_slice(flags.units());
                return Ok(Value::String(JsString::from_units(units)));
            }
            _ => {}
        }
        if matches!(method, Method::Match) {
            return self.match_regexp(id, input);
        }
        if matches!(method, Method::Search) {
            return self.search_regexp(id, input);
        }
        if matches!(method, Method::MatchAll) {
            let text = self.as_string(input)?;
            let constructor = self.regexp_species(&receiver)?;
            let flags = self.read_property(&receiver, &FLAGS)?;
            let flags = self.as_string(flags)?;
            let matcher = self.construct(
                constructor,
                vec![receiver.clone(), Value::String(flags.clone())],
            )?;
            let Value::Object(matcher) = matcher else {
                return Err(
                    Error::new(ErrorKind::Type, "RegExp species returned a primitive").into(),
                );
            };
            let last_index = self.read_property(&receiver, &LAST_INDEX)?;
            let last_index = self
                .as_number(last_index)?
                .max(0.0)
                .min(9_007_199_254_740_991.0)
                .trunc();
            self.assign_property_checked(
                matcher,
                LAST_INDEX.clone(),
                Value::Number(last_index),
                true,
            )?;
            let flags = flags.to_string_lossy();
            return self.new_cursor(super::iterators::Cursor::RegexMatches {
                matcher: Some(matcher),
                text,
                global: flags.contains('g'),
                unicode: flags.contains(['u', 'v']),
            });
        }
        if matches!(method, Method::Split | Method::Replace) {
            let second = args.get(1).cloned().unwrap_or(Value::Undefined);
            return if matches!(method, Method::Split) {
                self.split_protocol(id, input, second)
            } else {
                self.replace_protocol(id, input, second)
            };
        }
        let test = matches!(method, Method::Test);
        if !test && !matches!(self.objects[id.0].kind, ObjectKind::RegExp { .. }) {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
        }
        let text = self.as_string(input)?;
        if test {
            let exec = self.read_property(&receiver, &EXEC)?;
            if self.callable(&exec)
                && !matches!(exec, Value::Object(f) if self.objects[f.0].realm == self.intrinsics.id &&
                matches!(self.objects[f.0].kind, ObjectKind::Native(Native::RegExp(Method::Exec))))
            {
                let result = self.call_regexp_exec(exec, receiver, text)?;
                return Ok(Value::Boolean(result != Value::Null));
            }
        }
        self.builtin_regexp_exec(id, text, test)
    }

    fn builtin_regexp_exec(
        &mut self,
        id: ObjectId,
        original: JsString,
        test: bool,
    ) -> RuntimeResult<Value> {
        if !matches!(self.objects[id.0].kind, ObjectKind::RegExp { .. }) {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
        }
        // Even non-global expressions must coerce lastIndex. The conversion
        // can reinitialize the matcher via RegExp.prototype.compile.
        // Every initialized matcher has this non-configurable data property.
        let last = self.objects[id.0]
            .properties
            .get(&LAST_INDEX)
            .cloned()
            .unwrap_or(Value::Undefined);
        let last = self.as_number(last)?.max(0.0) as usize;
        let ObjectKind::RegExp { pattern, .. } = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
        };
        let pattern = pattern.clone();
        let Some(matching) = &pattern.matching else {
            return Err(Error::new(
                ErrorKind::Syntax,
                "regular expression feature is not supported",
            )
            .into());
        };
        let encoding = pattern.encoding;
        let text = encoding.text(&original);
        self.charge(1 + text.len() / 16)?;
        let sticky = pattern.flags.contains('y');
        let stateful = sticky || pattern.flags.contains('g');
        let start = if stateful { last } else { 0 };
        let captures = match byte_offset(&text, start, encoding) {
            Some(at) => matching
                .captures_from_pos(text.as_str(), at)
                .map_err(matching_error)?
                .filter(|hit| !sticky || hit.get(0).is_some_and(|m| m.start() == at)),
            None => None,
        };
        let Some(captures) = captures else {
            if stateful {
                self.assign_property_checked(id, LAST_INDEX.clone(), Value::Number(0.0), true)?;
            }
            return Ok(if test {
                Value::Boolean(false)
            } else {
                Value::Null
            });
        };
        let first = captures.get(0).expect("capture 0 is the full match");
        // A single match normally needs only a handful of offsets. Index a
        // long input sparsely only if there are many capture boundaries.
        let indices = pattern.flags.contains('d');
        let offsets = UnitOffsets::new(&text, encoding, captures.len() > 4 || indices);
        if stateful {
            self.assign_property_checked(
                id,
                LAST_INDEX.clone(),
                Value::Number(offsets.position(first.end()) as f64),
                true,
            )?;
        }
        let capture_text = |m: Match<'_>| {
            JsString::from_slice(
                &original.units()[offsets.position(m.start())..offsets.position(m.end())],
            )
        };
        self.remember_regexp_match(id, &original, &captures, &offsets);
        if test {
            return Ok(Value::Boolean(true));
        }
        let array =
            self.array_values(captures.iter().map(|capture| {
                capture.map_or(Value::Undefined, |m| Value::String(capture_text(m)))
            }))?;
        let Value::Object(array_id) = array else {
            unreachable!()
        };
        self.create_data_property(
            array_id,
            "index".into(),
            Value::Number(offsets.position(first.start()) as f64),
        )?;
        self.create_data_property(array_id, "input".into(), Value::String(original.clone()))?;
        self.regexp_groups(array_id, &pattern.names)?;
        if indices {
            self.charge(captures.len())?;
            let mut entries = Vec::with_capacity(captures.len());
            for capture in captures.iter() {
                entries.push(if let Some(m) = capture {
                    self.array_values(
                        [
                            Value::Number(offsets.position(m.start()) as f64),
                            Value::Number(offsets.position(m.end()) as f64),
                        ]
                        .into_iter(),
                    )?
                } else {
                    Value::Undefined
                });
            }
            let Value::Object(ranges) = self.array_values(entries.into_iter())? else {
                unreachable!()
            };
            self.regexp_groups(ranges, &pattern.names)?;
            self.create_data_property(array_id, "indices".into(), Value::Object(ranges))?;
        }
        Ok(array)
    }

    // Named entries must share identity with the numbered entries, in
    // particular for the mutable [start, end] pairs of an indices array.
    fn regexp_groups(&mut self, array: ObjectId, names: &[(JsString, usize)]) -> RuntimeResult<()> {
        let mut groups = None;
        for (name, i) in names {
            let group = match groups {
                Some(id) => id,
                None => {
                    let id = self.object(ObjectKind::Ordinary)?;
                    self.objects[id.0].prototype = None;
                    groups = Some(id);
                    id
                }
            };
            let value = self.objects[array.0]
                .properties
                .get(&PropertyKey::index(*i))
                .cloned()
                .unwrap_or(Value::Undefined);
            let key = PropertyKey::from(name.clone());
            if value != Value::Undefined || !self.objects[group.0].properties.contains_key(&key) {
                self.create_data_property(group, key, value)?;
            }
        }
        self.create_data_property(
            array,
            "groups".into(),
            groups.map_or(Value::Undefined, Value::Object),
        )
    }

    pub(super) fn regexp_exec(&mut self, receiver: Value, text: JsString) -> RuntimeResult<Value> {
        let exec = self.read_property(&receiver, &EXEC)?;
        self.call_regexp_exec(exec, receiver, text)
    }

    fn call_regexp_exec(
        &mut self,
        exec: Value,
        receiver: Value,
        text: JsString,
    ) -> RuntimeResult<Value> {
        let result = if self.callable(&exec) {
            self.call(exec, receiver, vec![Value::String(text)])?
        } else if let Value::Object(id) = receiver
            && matches!(self.objects[id.0].kind, ObjectKind::RegExp { .. })
        {
            self.builtin_regexp_exec(id, text, false)?
        } else {
            return Err(Error::new(ErrorKind::Type, "expected RegExp receiver").into());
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
        let index = LAST_INDEX.clone();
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
        let flags = self.read_property(&receiver, &FLAGS)?;
        let flags = self.as_string(flags)?.to_string_lossy();
        let global = flags.contains('g');
        let unicode = flags.contains(['u', 'v']);
        if global && let Some(pattern) = self.native_matcher(id, &flags) {
            let mut matches = Vec::new();
            self.scan_regexp(id, &pattern, &text, |realm, _, _, span| {
                if matches.len() >= realm.limits.value_units() {
                    return Err(Error::new(ErrorKind::Limit, "too many RegExp matches").into());
                }
                matches.push(Value::String(JsString::from_slice(&text.units()[span])));
                Ok(())
            })?;
            return if matches.is_empty() {
                Ok(Value::Null)
            } else {
                self.array_values(matches.into_iter())
            };
        }
        if global {
            self.assign_property_checked(id, LAST_INDEX.clone(), Value::Number(0.0), true)?;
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
            if matches.len() >= self.limits.value_units() {
                return Err(Error::new(ErrorKind::Limit, "too many RegExp matches").into());
            }
            matches.push(Value::String(matched));
        }
    }

    fn split_regexp(
        &mut self,
        matching: &Regex,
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
            return if let Some(hit) = matching.captures("").map_err(matching_error)? {
                self.remember_split(&original, &hit, &UnitOffsets::new("", encoding, false));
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
                if separator.start() == text.len() {
                    break;
                }
                let unit_end = unit_start + encoding.units(&text[start..separator.start()]);
                let next = unit_end + encoding.units(separator.as_str());
                self.remember_separator(&original, (unit_end, next));
                if separator.end() == start {
                    continue;
                }
                parts.push(Value::String(JsString::from_slice(
                    &original.units()[unit_start..unit_end],
                )));
                if parts.len() == limit {
                    return self.array_values(parts.into_iter());
                }
                start = separator.end();
                unit_start = next;
            }
            parts.push(Value::String(JsString::from_slice(
                &original.units()[unit_start..],
            )));
            return self.array_values(parts.into_iter());
        }
        let offsets = UnitOffsets::new(&text, encoding, true);
        let part = |start, end| {
            Value::String(JsString::from_slice(
                &original.units()[offsets.position(start)..offsets.position(end)],
            ))
        };
        let mut parts = Vec::new();
        let mut start = 0;
        let mut separators = matching.captures_iter(text.as_str());
        loop {
            self.charge(1 + (text.len() - start) / 128)?;
            let Some(captures) = separators.next() else {
                break;
            };
            let captures = captures.map_err(matching_error)?;
            let separator = captures.get(0).expect("capture 0 is the separator");
            if separator.start() == text.len() {
                break;
            }
            self.remember_split(&original, &captures, &offsets);
            if separator.end() == start {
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

    // Intrinsic match and replace share the same pass over the encoded input.
    // No getter or user code runs during the pass. Only callable replacements
    // must keep all the ranges until exec has completed and lastIndex is final.
    fn scan_regexp(
        &mut self,
        id: ObjectId,
        pattern: &Pattern,
        original: &JsString,
        mut visit: impl FnMut(
            &mut Self,
            &fancy_regex::Captures<'_, str>,
            &UnitOffsets<'_>,
            std::ops::Range<usize>,
        ) -> RuntimeResult<()>,
    ) -> RuntimeResult<()> {
        let matching = pattern.matching.as_ref().expect("compiled pattern");
        let encoding = pattern.encoding;
        let global = pattern.flags.contains('g');
        let sticky = pattern.flags.contains('y');
        self.charge(1 + original.units().len())?;
        let text = encoding.text(original);
        let offsets = UnitOffsets::new(&text, encoding, global);
        let mut position = 0;
        if global {
            self.assign_property_checked(id, LAST_INDEX.clone(), Value::Number(0.0), true)?;
        } else if sticky {
            let start = self.read_property(&Value::Object(id), &LAST_INDEX)?;
            position = self.as_number(start)?.max(0.0) as usize;
        }
        let mut next = byte_offset(&text, position, encoding);
        let mut last = None;
        let mut end = 0;
        while let Some(at) = next {
            self.charge(1 + (text.len() - at) / 128)?;
            let Some(captures) = matching
                .captures_from_pos(text.as_str(), at)
                .map_err(matching_error)?
            else {
                break;
            };
            let found = captures.get(0).expect("capture 0 is the match");
            if sticky && found.start() != at {
                break;
            }
            self.charge(1 + captures.len())?;
            end = offsets.position(found.end());
            visit(
                self,
                &captures,
                &offsets,
                offsets.position(found.start())..end,
            )?;
            last = Some(captures);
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
            self.assign_property_checked(id, LAST_INDEX.clone(), Value::Number(end as f64), true)?;
        }
        if let Some(found) = last {
            self.remember_regexp_match(id, original, &found, &offsets);
        }
        Ok(())
    }

    fn replace_regexp(
        &mut self,
        id: ObjectId,
        pattern: &Pattern,
        original: JsString,
        replacement: Value,
    ) -> RuntimeResult<Value> {
        let mut results = Vec::new();
        let mut output = Vec::new();
        let mut previous = None;
        let mut found = ReplacementMatch::default();
        let plain =
            matches!(&replacement, Value::String(s) if !s.units().contains(&u16::from(b'$')));
        self.scan_regexp(id, pattern, &original, |realm, captures, offsets, range| {
            found.start = range.start;
            found.end = range.end;
            found.captures.clear();
            if !plain {
                found.captures.extend(captures.iter().skip(1).map(|item| {
                    item.map(|m| offsets.position(m.start())..offsets.position(m.end()))
                }));
            }
            if let Value::String(template) = &replacement {
                realm.charge(captures.len())?;
                let units = original.units();
                realm
                    .append_replacement(&mut output, &units[previous.unwrap_or(0)..range.start])?;
                realm.expand_match(&mut output, units, &found, template, &pattern.names)?;
            } else {
                results.push(std::mem::take(&mut found));
            }
            previous = Some(range.end);
            Ok(())
        })?;
        let Some(end) = previous else {
            return Ok(Value::String(original));
        };
        if matches!(replacement, Value::String(_)) {
            self.append_replacement(&mut output, &original.units()[end..])?;
            self.string_from_units(output)
        } else {
            self.replace_matches(original, replacement, results.into_iter(), &pattern.names)
        }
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

/// Regex matches are UTF-8 byte offsets. JavaScript exposes UTF-16 offsets.
/// ASCII needs no table. For many lookups on non-ASCII text store just one
/// prefix length per block, with the boundary rounded to a full scalar.
struct UnitOffsets<'a> {
    text: &'a str,
    encoding: MatchEncoding,
    blocks: Vec<usize>,
    ascii: bool,
}

impl<'a> UnitOffsets<'a> {
    const BLOCK: usize = 128;

    fn new(text: &'a str, encoding: MatchEncoding, index: bool) -> Self {
        let ascii = text.is_ascii();
        let mut blocks = Vec::new();
        if index && !ascii && text.len() >= Self::BLOCK {
            blocks.reserve_exact(text.len() / Self::BLOCK);
            let (mut start, mut units) = (0, 0);
            for i in (Self::BLOCK..=text.len()).step_by(Self::BLOCK) {
                let end = text.floor_char_boundary(i);
                units += encoding.units(&text[start..end]);
                blocks.push(units);
                start = end;
            }
        }
        Self {
            text,
            encoding,
            blocks,
            ascii,
        }
    }

    fn position(&self, byte: usize) -> usize {
        if self.ascii {
            return byte;
        }
        let block = byte / Self::BLOCK;
        if block == 0 || self.blocks.is_empty() {
            return self.encoding.units(&self.text[..byte]);
        }
        let start = self.text.floor_char_boundary(block * Self::BLOCK);
        self.blocks[block - 1] + self.encoding.units(&self.text[start..byte])
    }
}

fn code_unit(unit: u16) -> char {
    // Map surrogate code units outside the BMP. In legacy mode all real
    // supplementary characters are split into two units, so they cannot collide.
    char::from_u32(u32::from(unit))
        .unwrap_or_else(|| char::from_u32(SURROGATE_BASE + u32::from(unit - 0xd800)).unwrap())
}

fn byte_offset(text: &str, units: usize, encoding: MatchEncoding) -> Option<usize> {
    if units == 0 || text.is_ascii() {
        return (units <= text.len()).then_some(units);
    }
    let mut position = 0;
    for (offset, ch) in text.char_indices() {
        if position == units {
            return Some(offset);
        }
        position += encoding.width(ch);
        if position > units {
            // A unicode-mode lastIndex in the middle of a surrogate pair
            // addresses the beginning of the corresponding code point.
            return Some(offset);
        }
    }
    (position == units).then_some(text.len())
}
