use std::{
    fmt,
    hash::{Hash, Hasher},
    sync::{Arc, OnceLock},
};

use super::lexer::{line_terminator, whitespace};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JsString(Arc<[u16]>);

impl JsString {
    pub fn from_units(units: Vec<u16>) -> Self {
        Self(units.into())
    }

    pub(super) fn from_slice(units: &[u16]) -> Self {
        match units {
            [] => {
                static EMPTY: OnceLock<JsString> = OnceLock::new();
                EMPTY.get_or_init(|| Self(Arc::new([]))).clone()
            }
            [unit] => Self::from_code_unit(*unit),
            _ => Self(Arc::from(units)),
        }
    }

    pub(super) fn from_code_unit(unit: u16) -> Self {
        static ASCII: [OnceLock<JsString>; 128] = [const { OnceLock::new() }; 128];
        if let Some(entry) = ASCII.get(usize::from(unit)) {
            entry.get_or_init(|| Self(Arc::new([unit]))).clone()
        } else {
            Self(Arc::new([unit]))
        }
    }

    pub(crate) fn weak_units(&self) -> std::sync::Weak<[u16]> {
        Arc::downgrade(&self.0)
    }

    pub fn units(&self) -> &[u16] {
        &self.0
    }

    pub fn to_string_lossy(&self) -> String {
        String::from_utf16_lossy(&self.0)
    }
}

impl From<&str> for JsString {
    fn from(value: &str) -> Self {
        Self::from_units(value.encode_utf16().collect())
    }
}

impl fmt::Debug for JsString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for scalar in char::decode_utf16(self.0.iter().copied()) {
            match scalar {
                Ok(ch) => write!(f, "{}", ch.escape_debug())?,
                Err(ch) => write!(f, "\\u{:04x}", ch.unpaired_surrogate())?,
            }
        }
        f.write_str("\"")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub(super) usize, bool);

impl ObjectId {
    pub(super) const GLOBAL: Self = Self::new(0);

    pub(super) const fn new(index: usize) -> Self {
        Self(index, false)
    }

    // ToBoolean is also used outside a realm. Keep the immutable
    // [[IsHTMLDDA]] bit on the handle, never on a proxy wrapping it.
    pub(super) fn with_html_dda(self) -> Self {
        Self(self.0, true)
    }

    pub(super) fn is_html_dda(self) -> bool {
        self.1
    }
}

#[derive(Clone, Debug)]
pub struct Symbol(Arc<SymbolData>);

#[derive(Debug)]
struct SymbolData {
    id: u64,
    description: Option<JsString>,
}

impl Symbol {
    pub(super) fn new(id: u64, description: Option<JsString>) -> Self {
        Self(Arc::new(SymbolData { id, description }))
    }

    pub(super) fn id(&self) -> u64 {
        self.0.id
    }

    pub(super) fn description(&self) -> Option<&JsString> {
        self.0.description.as_ref()
    }
}

impl PartialEq for Symbol {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Symbol {}

impl PartialOrd for Symbol {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Symbol {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.id().cmp(&other.id())
    }
}

impl Hash for Symbol {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum PropertyKey {
    String(JsString),
    Symbol(Symbol),
}

impl PropertyKey {
    /// Common array indices are reused by indexed reads, iterator operations
    /// and new arrays. Store their canonical decimal spelling only once.
    pub(super) fn index(index: usize) -> Self {
        Self::cached_index(index)
            .cloned()
            .unwrap_or_else(|| Self::decimal_index(index))
    }

    pub(super) const CACHED_INDEX_COUNT: usize = 4096;

    pub(super) fn cached_index(index: usize) -> Option<&'static Self> {
        static SMALL: [OnceLock<PropertyKey>; PropertyKey::CACHED_INDEX_COUNT] =
            [const { OnceLock::new() }; PropertyKey::CACHED_INDEX_COUNT];
        SMALL
            .get(index)
            .map(|slot| slot.get_or_init(|| Self::decimal_index(index)))
    }

    fn decimal_index(mut number: usize) -> Self {
        let mut units = [0u16; 20];
        let mut cursor = units.len();
        loop {
            cursor -= 1;
            units[cursor] = b'0' as u16 + (number % 10) as u16;
            number /= 10;
            if number == 0 {
                break;
            }
        }
        Self::String(JsString::from_slice(&units[cursor..]))
    }

    pub(super) fn as_string(&self) -> Option<&JsString> {
        match self {
            Self::String(value) => Some(value),
            Self::Symbol(_) => None,
        }
    }

    // Symbol keys are never array indices or built-in string property names.
    pub(super) fn units(&self) -> &[u16] {
        self.as_string().map_or(&[], JsString::units)
    }
}

impl From<JsString> for PropertyKey {
    fn from(value: JsString) -> Self {
        Self::String(value)
    }
}

impl From<&str> for PropertyKey {
    fn from(value: &str) -> Self {
        // Every constructible function defines both of these immutable keys.
        static PROTOTYPE: OnceLock<JsString> = OnceLock::new();
        static CONSTRUCTOR: OnceLock<JsString> = OnceLock::new();
        Self::String(match value {
            "prototype" => PROTOTYPE.get_or_init(|| value.into()).clone(),
            "constructor" => CONSTRUCTOR.get_or_init(|| value.into()).clone(),
            _ => value.into(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    BigInt(crate::js::BigInt),
    String(JsString),
    Symbol(Symbol),
    Object(ObjectId),
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Boolean(value) => *value,
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::BigInt(value) => !value.is_zero(),
            Self::String(value) => !value.units().is_empty(),
            Self::Object(id) => !id.is_html_dda(),
            Self::Symbol(_) => true,
        }
    }

    pub(super) fn nullish(&self) -> bool {
        matches!(self, Self::Null | Self::Undefined)
    }
}

pub(super) fn number_text(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        }
        .to_string();
    }
    let magnitude = value.abs();
    if magnitude == 0.0 {
        "0".to_string()
    } else if !(1e-6..1e21).contains(&magnitude) {
        let formatted = format!("{value:e}");
        let (mantissa, exponent) = formatted.split_once('e').unwrap();
        let sign = if exponent.starts_with('-') { "" } else { "+" };
        format!("{mantissa}e{sign}{exponent}")
    } else {
        value.to_string()
    }
}

pub(super) fn string_number(value: &JsString) -> f64 {
    let text = value.to_string_lossy();
    let text = text.trim_matches(|ch| whitespace(ch) || line_terminator(ch));
    if text.is_empty() {
        return 0.0;
    }
    match text {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if let Some(radix) = match text.as_bytes().get(..2) {
        Some(b"0x" | b"0X") => Some(16),
        Some(b"0o" | b"0O") => Some(8),
        Some(b"0b" | b"0B") => Some(2),
        _ => None,
    } {
        let digits = &text[2..];
        if digits.is_empty() {
            return f64::NAN;
        }
        return digits
            .chars()
            .try_fold(0.0, |value, ch| {
                Some(value * f64::from(radix) + f64::from(ch.to_digit(radix)?))
            })
            .unwrap_or(f64::NAN);
    }
    if !text
        .bytes()
        .all(|ch| ch.is_ascii_digit() || matches!(ch, b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
}

#[inline]
pub(super) fn to_u32(value: f64) -> u32 {
    // Signed and unsigned 32-bit operands need only truncation. Avoid
    // floating-point remainder in the common bitwise/shift path.
    if (-2147483648.0..4294967296.0).contains(&value) {
        value as i64 as u32
    } else if value.is_finite() {
        value.trunc().rem_euclid(4294967296.0) as u32
    } else {
        0
    }
}
