use super::{
    Error, ErrorKind, JsString, Native, ObjectId, ObjectKind, PropertyKey, Realm, RuntimeResult,
    Value, primitive_kind, symbols::WellKnown, to_u32,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Concat,
    StringConcat,
    IndexOf,
    LastIndexOf,
    Includes,
    StartsWith,
    EndsWith,
    CharAt,
    CharCodeAt,
    Split,
    FromCharCode,
    FromCodePoint,
    ToUpperCase,
    ToLowerCase,
    ToLocaleLowerCase,
    ToLocaleUpperCase,
    Normalize,
    LocaleCompare,
    Substring,
    Substr,
    Slice,
    Replace,
    Match,
    MatchAll,
    Trim,
    TrimStart,
    TrimEnd,
    PadStart,
    PadEnd,
    StringAt,
    IsWellFormed,
    ToWellFormed,
    StringRepeat,
    StringCodePointAt,
    ReplaceAll,
    StringSearch,
    CreateHtml(&'static HtmlMethod),
}

#[derive(Debug)]
pub(super) struct HtmlMethod(&'static str, &'static str, Option<&'static str>);

// Annex B.2.2. Keep these legacy string formatters separate from the DOM
// serializer. Only double quotes in the attribute value are escaped here.
const HTML_METHODS: &[HtmlMethod] = &[
    HtmlMethod("anchor", "a", Some("name")),
    HtmlMethod("big", "big", None),
    HtmlMethod("blink", "blink", None),
    HtmlMethod("bold", "b", None),
    HtmlMethod("fixed", "tt", None),
    HtmlMethod("fontcolor", "font", Some("color")),
    HtmlMethod("fontsize", "font", Some("size")),
    HtmlMethod("italics", "i", None),
    HtmlMethod("link", "a", Some("href")),
    HtmlMethod("small", "small", None),
    HtmlMethod("strike", "strike", None),
    HtmlMethod("sub", "sub", None),
    HtmlMethod("sup", "sup", None),
];

fn integer_or_infinity(value: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value.trunc() }
}

impl Realm {
    pub(super) fn is_regexp_value(&mut self, value: &Value) -> RuntimeResult<bool> {
        let Value::Object(id) = value else {
            return Ok(false);
        };
        let matcher = self.read_property(value, &self.symbol_key(WellKnown::Match))?;
        if matcher != Value::Undefined {
            return Ok(matcher.truthy());
        }
        Ok(matches!(self.objects[id.0].kind, ObjectKind::RegExp { .. }))
    }

    fn normalize_string(&mut self, text: JsString, form: Value) -> RuntimeResult<Value> {
        use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
        let form = if form == Value::Undefined {
            "NFC".into()
        } else {
            self.as_string(form)?
        };
        let form = form.to_string_lossy();
        let normalize = |units: &[u16], result: &mut Vec<u16>| {
            let characters = char::decode_utf16(units.iter().copied()).map(Result::unwrap);
            let append =
                |character: char| result.extend_from_slice(character.encode_utf16(&mut [0; 2]));
            match form.as_str() {
                "NFC" => ComposingNormalizerBorrowed::new_nfc()
                    .normalize_iter(characters)
                    .for_each(append),
                "NFD" => DecomposingNormalizerBorrowed::new_nfd()
                    .normalize_iter(characters)
                    .for_each(append),
                "NFKC" => ComposingNormalizerBorrowed::new_nfkc()
                    .normalize_iter(characters)
                    .for_each(append),
                "NFKD" => DecomposingNormalizerBorrowed::new_nfkd()
                    .normalize_iter(characters)
                    .for_each(append),
                _ => {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "invalid Unicode normalization form",
                    ));
                }
            }
            Ok(())
        };
        let units = text.units();
        self.charge(1 + units.len())?;
        let mut result = Vec::with_capacity(units.len());
        let mut start = 0;
        let mut offset = 0;
        for scalar in char::decode_utf16(units.iter().copied()) {
            match scalar {
                Ok(character) => offset += character.len_utf16(),
                Err(error) => {
                    normalize(&units[start..offset], &mut result)?;
                    result.push(error.unpaired_surrogate());
                    offset += 1;
                    start = offset;
                }
            }
        }
        normalize(&units[start..], &mut result)?;
        self.string_from_units(result)
    }

    pub(super) fn install_sequence_methods(&mut self) {
        let array = self.intrinsics.array_prototype.unwrap();
        let string = self.intrinsics.primitive_prototypes
            [primitive_kind(&Value::String("".into())).unwrap()]
        .unwrap();
        let Some(Value::Object(constructor)) = self.own_property(string, &"constructor".into())
        else {
            unreachable!("String prototype has a constructor");
        };
        for (prototype, name, length, method) in [
            (array, "concat", 1, Method::Concat),
            (string, "concat", 1, Method::StringConcat),
            (string, "indexOf", 1, Method::IndexOf),
            (string, "lastIndexOf", 1, Method::LastIndexOf),
            (string, "includes", 1, Method::Includes),
            (string, "startsWith", 1, Method::StartsWith),
            (string, "endsWith", 1, Method::EndsWith),
            (string, "charAt", 1, Method::CharAt),
            (string, "charCodeAt", 1, Method::CharCodeAt),
            (string, "split", 2, Method::Split),
            (string, "toUpperCase", 0, Method::ToUpperCase),
            (string, "toLowerCase", 0, Method::ToLowerCase),
            (string, "toLocaleLowerCase", 0, Method::ToLocaleLowerCase),
            (string, "toLocaleUpperCase", 0, Method::ToLocaleUpperCase),
            (string, "normalize", 0, Method::Normalize),
            (string, "localeCompare", 1, Method::LocaleCompare),
            (string, "substring", 2, Method::Substring),
            (string, "substr", 2, Method::Substr),
            (string, "slice", 2, Method::Slice),
            (string, "replace", 2, Method::Replace),
            (string, "replaceAll", 2, Method::ReplaceAll),
            (string, "isWellFormed", 0, Method::IsWellFormed),
            (string, "toWellFormed", 0, Method::ToWellFormed),
            (string, "at", 1, Method::StringAt),
            (string, "repeat", 1, Method::StringRepeat),
            (string, "codePointAt", 1, Method::StringCodePointAt),
            (string, "search", 1, Method::StringSearch),
            (string, "match", 1, Method::Match),
            (string, "matchAll", 1, Method::MatchAll),
            (string, "trim", 0, Method::Trim),
            (string, "trimStart", 0, Method::TrimStart),
            (string, "trimEnd", 0, Method::TrimEnd),
            (string, "padStart", 1, Method::PadStart),
            (string, "padEnd", 1, Method::PadEnd),
            (constructor, "fromCharCode", 1, Method::FromCharCode),
            (constructor, "fromCodePoint", 1, Method::FromCodePoint),
        ] {
            let function = self.function_builtin(name, length, Native::Sequence(method));
            self.install_builtin_method(prototype, name, function);
            if matches!(method, Method::TrimStart | Method::TrimEnd) {
                let alias = if matches!(method, Method::TrimStart) {
                    "trimLeft"
                } else {
                    "trimRight"
                };
                self.install_builtin_method(prototype, alias, function);
            }
        }
        for method in HTML_METHODS {
            let function = self.function_builtin(
                method.0,
                u8::from(method.2.is_some()),
                Native::Sequence(Method::CreateHtml(method)),
            );
            self.install_builtin_method(string, method.0, function);
        }
    }

    fn create_html(
        &mut self,
        method: &HtmlMethod,
        text: JsString,
        arg: Value,
    ) -> RuntimeResult<Value> {
        let HtmlMethod(_, tag, attribute) = *method;
        let mut length = 5 + 2 * tag.len() + text.units().len();
        let value = if let Some(name) = attribute {
            let value = self.as_string(arg)?;
            self.charge(1 + value.units().len() / 16)?;
            let quotes = value.units().iter().filter(|&&unit| unit == 34).count();
            length += 4 + name.len() + value.units().len() + 5 * quotes;
            Some((name, value))
        } else {
            None
        };
        if length > self.string_units {
            return Err(Error::new(ErrorKind::Limit, "string exceeds the code unit limit").into());
        }
        self.charge(1 + length / 16)?;
        let mut units = Vec::with_capacity(length);
        units.push(b'<' as u16);
        units.extend(tag.encode_utf16());
        if let Some((name, value)) = value {
            units.push(b' ' as u16);
            units.extend(name.encode_utf16());
            units.extend("=\"".encode_utf16());
            for &unit in value.units() {
                if unit == b'"' as u16 {
                    units.extend("&quot;".encode_utf16());
                } else {
                    units.push(unit);
                }
            }
            units.push(b'"' as u16);
        }
        units.push(b'>' as u16);
        units.extend_from_slice(text.units());
        units.extend("</".encode_utf16());
        units.extend(tag.encode_utf16());
        units.push(b'>' as u16);
        debug_assert_eq!(length, units.len());
        self.string_from_units(units)
    }

    pub(super) fn sequence_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::FromCharCode | Method::FromCodePoint) {
            return self.string_from_codes(method, args);
        }
        if receiver.nullish() {
            return Err(Error::new(ErrorKind::Type, "method requires a non-null receiver").into());
        }
        if matches!(method, Method::Concat) {
            return self.concat_arrays(receiver, args);
        }
        if matches!(method, Method::StringConcat) {
            let mut units = Vec::new();
            for value in std::iter::once(receiver).chain(args) {
                let text = self.as_string(value)?;
                if units.len().saturating_add(text.units().len()) > self.string_units {
                    return Err(
                        Error::new(ErrorKind::Limit, "string exceeds the code unit limit").into(),
                    );
                }
                self.charge(1 + text.units().len() / 16)?;
                units.extend_from_slice(text.units());
            }
            return self.string_from_units(units);
        }
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        if matches!(
            method,
            Method::Match | Method::MatchAll | Method::StringSearch
        ) {
            let all = matches!(method, Method::MatchAll);
            let key = self.symbol_key(match method {
                Method::StringSearch => WellKnown::Search,
                Method::MatchAll => WellKnown::MatchAll,
                _ => WellKnown::Match,
            });
            if matches!(first, Value::Object(_)) {
                if all && self.is_regexp_value(&first)? {
                    let flags = self.read_property(&first, &"flags".into())?;
                    if flags.nullish() || !self.as_string(flags)?.units().contains(&(b'g' as u16)) {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "matchAll requires a global regular expression",
                        )
                        .into());
                    }
                }
                let matcher = self.read_property(&first, &key)?;
                if !matcher.nullish() {
                    return self.call(matcher, first, vec![receiver]);
                }
            }
            let text = self.as_string(receiver)?;
            let pattern = self.create_regexp(
                first,
                if all {
                    Value::String("g".into())
                } else {
                    Value::Undefined
                },
            )?;
            let matcher = self.read_property(&pattern, &key)?;
            return self.call(matcher, pattern, vec![Value::String(text)]);
        }
        if matches!(method, Method::Split) {
            let limit = args.get(1).cloned().unwrap_or(Value::Undefined);
            return self.split_string(receiver, first, limit);
        }
        if matches!(method, Method::Replace) {
            let replacement = args.get(1).cloned().unwrap_or(Value::Undefined);
            if matches!(first, Value::Object(_)) {
                let method = self.read_property(&first, &self.symbol_key(WellKnown::Replace))?;
                if !method.nullish() {
                    return self.call(method, first, vec![receiver, replacement]);
                }
            }
            let text = self.as_string(receiver)?;
            let needle = self.as_string(first)?;
            let replacement = self.prepare_replacement(replacement)?;
            self.charge(1 + text.units().len() + needle.units().len())?;
            let found = find_utf16(text.units(), needle.units()).map(|start| ReplacementMatch {
                start,
                end: start + needle.units().len(),
                captures: Vec::new(),
            });
            return self.replace_matches(text, replacement, found.into_iter(), &[]);
        }
        if matches!(method, Method::ReplaceAll) {
            let replacement = args.get(1).cloned().unwrap_or(Value::Undefined);
            if matches!(first, Value::Object(_)) {
                if self.is_regexp_value(&first)? {
                    let flags = self.read_property(&first, &"flags".into())?;
                    if flags.nullish() || !self.as_string(flags)?.units().contains(&(b'g' as u16)) {
                        return Err(Error::new(
                            ErrorKind::Type,
                            "replaceAll requires a global regular expression",
                        )
                        .into());
                    }
                }
                let method = self.read_property(&first, &self.symbol_key(WellKnown::Replace))?;
                if !method.nullish() {
                    return self.call(method, first, vec![receiver, replacement]);
                }
            }
            let text = self.as_string(receiver)?;
            let needle = self.as_string(first)?;
            let replacement = self.prepare_replacement(replacement)?;
            self.charge(1 + text.units().len())?;
            // The source and needle are immutable. Stream the non-overlapping
            // matches, even when the replacement calls back into JavaScript.
            let needle = needle.units();
            if needle.is_empty() {
                let matches = (0..=text.units().len()).map(|start| ReplacementMatch {
                    start,
                    end: start,
                    captures: Vec::new(),
                });
                return self.replace_matches(text, replacement, matches, &[]);
            }
            let fallback = prefix_table(needle);
            let mut input = text.units().iter().enumerate();
            let matches = std::iter::from_fn(|| {
                let mut equal = 0;
                for (index, &unit) in input.by_ref() {
                    while equal > 0 && needle[equal] != unit {
                        equal = fallback[equal - 1];
                    }
                    equal += usize::from(needle[equal] == unit);
                    if equal == needle.len() {
                        return Some(ReplacementMatch {
                            start: index + 1 - equal,
                            end: index + 1,
                            captures: Vec::new(),
                        });
                    }
                }
                None
            });
            return self.replace_matches(text.clone(), replacement, matches, &[]);
        }
        let text = self.as_string(receiver)?;
        if let Method::CreateHtml(definition) = method {
            return self.create_html(definition, text, first);
        }
        if matches!(
            method,
            Method::StartsWith | Method::EndsWith | Method::Includes
        ) && self.is_regexp_value(&first)?
        {
            return Err(Error::new(ErrorKind::Type, "search string cannot be a RegExp").into());
        }
        if matches!(method, Method::IsWellFormed | Method::ToWellFormed) {
            self.charge(1 + text.units().len() / 16)?;
            let valid = char::decode_utf16(text.units().iter().copied()).all(|c| c.is_ok());
            if matches!(method, Method::IsWellFormed) {
                return Ok(Value::Boolean(valid));
            }
            if valid {
                return Ok(Value::String(text));
            }
            return self.string_from_units(text.to_string_lossy().encode_utf16().collect());
        }
        if matches!(method, Method::StringAt) {
            let index = integer_or_infinity(self.as_number(first)?);
            let length = text.units().len() as f64;
            let index = if index < 0.0 { length + index } else { index };
            if index < 0.0 || index >= length {
                return Ok(Value::Undefined);
            }
            return Ok(Value::String(JsString::from_code_unit(
                text.units()[index as usize],
            )));
        }
        if matches!(method, Method::StringRepeat) {
            let count = integer_or_infinity(self.as_number(first)?);
            if !count.is_finite() || count < 0.0 {
                return Err(Error::new(ErrorKind::Range, "invalid repeat count").into());
            }
            let count = count as usize;
            let units = text.units();
            if units.is_empty() || count == 1 {
                return Ok(Value::String(text));
            }
            let total = units.len().saturating_mul(count);
            if total > self.string_units {
                return Err(Error::new(ErrorKind::Range, "repeated string is too large").into());
            }
            self.charge(1 + total / 16)?;
            return self.string_from_units(units.repeat(count));
        }
        if matches!(method, Method::StringCodePointAt) {
            let index = integer_or_infinity(self.as_number(first)?);
            if index < 0.0 || index >= text.units().len() as f64 {
                return Ok(Value::Undefined);
            }
            let index = index as usize;
            let units = &text.units()[index..];
            let code = char::decode_utf16(units.iter().copied()).next().unwrap();
            return Ok(Value::Number(match code {
                Ok(ch) => f64::from(u32::from(ch)),
                Err(error) => f64::from(error.unpaired_surrogate()),
            }));
        }
        if matches!(method, Method::PadStart | Method::PadEnd) {
            let length = self.as_number(first)?.trunc() as usize;
            if length <= text.units().len() {
                return Ok(Value::String(text));
            }
            let fill = match args.get(1).cloned().unwrap_or(Value::Undefined) {
                Value::Undefined => JsString::from(" "),
                value => self.as_string(value)?,
            };
            if fill.units().is_empty() {
                return Ok(Value::String(text));
            }
            if length > self.string_units {
                return Err(
                    Error::new(ErrorKind::Limit, "string exceeds the code unit limit").into(),
                );
            }
            self.charge(length)?;
            let padding = fill
                .units()
                .iter()
                .copied()
                .cycle()
                .take(length - text.units().len());
            let text = text.units().iter().copied();
            return self.string_from_units(if matches!(method, Method::PadStart) {
                padding.chain(text).collect()
            } else {
                text.chain(padding).collect()
            });
        }
        if matches!(method, Method::Trim | Method::TrimStart | Method::TrimEnd) {
            let units = text.units();
            let whitespace = |unit| {
                char::from_u32(u32::from(unit)).is_some_and(|ch| {
                    crate::js::lexer::whitespace(ch) || crate::js::lexer::line_terminator(ch)
                })
            };
            self.charge(1 + units.len() / 16)?;
            let start = if matches!(method, Method::TrimEnd) {
                0
            } else {
                units
                    .iter()
                    .copied()
                    .position(|unit| !whitespace(unit))
                    .unwrap_or(units.len())
            };
            let end = if matches!(method, Method::TrimStart) {
                units.len()
            } else {
                units[start..]
                    .iter()
                    .copied()
                    .rposition(|unit| !whitespace(unit))
                    .map_or(start, |index| start + index + 1)
            };
            return self.string_from_units(units[start..end].to_vec());
        }
        if matches!(method, Method::Substring | Method::Substr | Method::Slice) {
            let length = text.units().len();
            let relative = !matches!(method, Method::Substring);
            let start = string_index(self.as_number(first)?, length, relative);
            let end = match args.get(1) {
                None | Some(Value::Undefined) => length,
                Some(value) if matches!(method, Method::Substr) => {
                    start + string_index(self.as_number(value.clone())?, length - start, false)
                }
                Some(value) => string_index(self.as_number(value.clone())?, length, relative),
            };
            let (start, end) = if relative {
                (start, end.max(start))
            } else {
                (start.min(end), start.max(end))
            };
            self.charge(1 + (end - start) / 16)?;
            return self.string_from_units(text.units()[start..end].to_vec());
        }
        if matches!(method, Method::Normalize) {
            return self.normalize_string(text, first);
        }
        if matches!(method, Method::LocaleCompare) {
            return self.compare_localized(
                text,
                first,
                args.get(1).cloned().unwrap_or(Value::Undefined),
                args.get(2).cloned().unwrap_or(Value::Undefined),
            );
        }
        if matches!(
            method,
            Method::ToUpperCase
                | Method::ToLowerCase
                | Method::ToLocaleUpperCase
                | Method::ToLocaleLowerCase
        ) {
            self.charge(1 + text.units().len())?;
            let uppercase = matches!(method, Method::ToUpperCase | Method::ToLocaleUpperCase);
            let locale = if matches!(
                method,
                Method::ToLocaleUpperCase | Method::ToLocaleLowerCase
            ) {
                Some(self.first_requested_locale(first)?.id)
            } else {
                None
            };
            let mut result = Vec::with_capacity(text.units().len());
            let mut run = String::new();
            let flush = |run: &mut String, result: &mut Vec<u16>| {
                let converted = match (&locale, uppercase) {
                    (Some(id), true) => icu_casemap::CaseMapper::new().uppercase_to_string(run, id),
                    (Some(id), false) => {
                        icu_casemap::CaseMapper::new().lowercase_to_string(run, id)
                    }
                    (None, true) => run.to_uppercase().into(),
                    (None, false) => run.to_lowercase().into(),
                };
                result.extend(converted.encode_utf16());
                run.clear();
            };
            for scalar in char::decode_utf16(text.units().iter().copied()) {
                match scalar {
                    Ok(ch) => run.push(ch),
                    Err(error) => {
                        flush(&mut run, &mut result);
                        result.push(error.unpaired_surrogate());
                    }
                }
            }
            flush(&mut run, &mut result);
            return self.string_from_units(result);
        }
        if matches!(method, Method::CharAt | Method::CharCodeAt) {
            let index = integer_or_infinity(self.as_number(first)?);
            let unit = (index >= 0.0)
                .then(|| text.units().get(index as usize).copied())
                .flatten();
            return Ok(match (method, unit) {
                (Method::CharAt, Some(unit)) => Value::String(JsString::from_code_unit(unit)),
                (Method::CharAt, None) => Value::String("".into()),
                (_, unit) => Value::Number(unit.map_or(f64::NAN, f64::from)),
            });
        }
        let needle = self.as_string(first)?;
        let length = text.units().len();
        if matches!(method, Method::LastIndexOf) {
            let position = self.as_number(args.get(1).cloned().unwrap_or(Value::Undefined))?;
            let position = if position.is_nan() {
                length
            } else {
                position.trunc().clamp(0.0, length as f64) as usize
            };
            let needle = needle.units();
            let units = text.units();
            let end = position.saturating_add(needle.len()).min(length);
            self.charge(1 + end + needle.len())?;
            let found = if needle.is_empty() {
                Some(position)
            } else {
                rfind_utf16(&units[..end], needle)
            };
            return Ok(Value::Number(found.map_or(-1.0, |index| index as f64)));
        }
        let position = match args.get(1) {
            None | Some(Value::Undefined) if matches!(method, Method::EndsWith) => length,
            Some(value) => self
                .as_number(value.clone())?
                .trunc()
                .clamp(0.0, length as f64) as usize,
            None => 0,
        };
        let units = text.units();
        let needle = needle.units();
        self.charge(1 + needle.len())?;
        Ok(match method {
            Method::StartsWith => Value::Boolean(units[position..].starts_with(needle)),
            Method::EndsWith => Value::Boolean(units[..position].ends_with(needle)),
            Method::IndexOf | Method::Includes => {
                self.charge(units.len() - position)?;
                let found = find_utf16(&units[position..], needle);
                if matches!(method, Method::IndexOf) {
                    Value::Number(found.map_or(-1.0, |offset| (position + offset) as f64))
                } else {
                    Value::Boolean(found.is_some())
                }
            }
            _ => unreachable!(),
        })
    }

    fn string_from_codes(&mut self, method: Method, args: Vec<Value>) -> RuntimeResult<Value> {
        self.charge(1 + args.len())?;
        let mut units = Vec::with_capacity(args.len());
        for value in args {
            let code = self.as_number(value)?;
            if matches!(method, Method::FromCharCode) {
                units.push(to_u32(code) as u16);
            } else if (0.0..=0x10ffff as f64).contains(&code) && code.fract() == 0.0 {
                if let Some(ch) = char::from_u32(code as u32) {
                    units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
                } else {
                    units.push(code as u16);
                }
            } else {
                return Err(Error::new(ErrorKind::Range, "invalid Unicode code point").into());
            }
        }
        self.string_from_units(units)
    }

    pub(super) fn string_from_units(&self, units: Vec<u16>) -> RuntimeResult<Value> {
        if units.len() > self.string_units {
            return Err(Error::new(ErrorKind::Limit, "string exceeds the code unit limit").into());
        }
        Ok(Value::String(JsString::from_units(units)))
    }

    fn split_string(
        &mut self,
        receiver: Value,
        separator: Value,
        limit: Value,
    ) -> RuntimeResult<Value> {
        if matches!(separator, Value::Object(_)) {
            let method = self.read_property(&separator, &self.symbol_key(WellKnown::Split))?;
            if !method.nullish() {
                return self.call(method, separator, vec![receiver, limit]);
            }
        }
        let text = self.as_string(receiver)?;
        let limit = self.split_limit(limit)?;
        let omitted = separator == Value::Undefined;
        let separator = self.as_string(separator)?;
        if limit == 0 {
            return self.array_values(std::iter::empty());
        }
        if omitted {
            return self.array_values(std::iter::once(Value::String(text)));
        }
        let units = text.units();
        let separator = separator.units();
        if separator.is_empty() {
            return self.array_values(
                units
                    .iter()
                    .take(limit)
                    .map(|&unit| Value::String(JsString::from_code_unit(unit))),
            );
        }
        self.charge(units.len() + separator.len())?;
        let fallback = prefix_table(separator);
        let mut input = units.iter().enumerate();
        let mut start = Some(0);
        let parts = std::iter::from_fn(|| {
            let part_start = start.take()?;
            let mut equal = 0;
            for (index, &unit) in input.by_ref() {
                while equal > 0 && separator[equal] != unit {
                    equal = fallback[equal - 1];
                }
                equal += usize::from(separator[equal] == unit);
                if equal == separator.len() {
                    let end = index + 1;
                    start = Some(end);
                    return Some(Value::String(JsString::from_units(
                        units[part_start..end - equal].to_vec(),
                    )));
                }
            }
            Some(Value::String(JsString::from_units(
                units[part_start..].to_vec(),
            )))
        });
        self.array_values(parts.take(limit))
    }

    pub(super) fn split_limit(&mut self, value: Value) -> RuntimeResult<usize> {
        if value == Value::Undefined {
            Ok(u32::MAX as usize)
        } else {
            self.as_number(value).map(|number| to_u32(number) as usize)
        }
    }
}

#[derive(Default)]
pub(super) struct ReplacementMatch {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) captures: Vec<Option<std::ops::Range<usize>>>,
}

// The ordinary matcher can borrow its capture text directly. A user
// supplied exec method may instead return values unrelated to the input.
enum Captures<'a> {
    Ranges(
        &'a [Option<std::ops::Range<usize>>],
        &'a [(JsString, usize)],
    ),
    Values(&'a [Value], Option<ObjectId>),
}

impl Realm {
    pub(super) fn prepare_replacement(&mut self, value: Value) -> RuntimeResult<Value> {
        if self.callable(&value) {
            Ok(value)
        } else {
            self.as_string(value).map(Value::String)
        }
    }

    pub(super) fn replace_matches(
        &mut self,
        text: JsString,
        replacement: Value,
        matches: impl Iterator<Item = ReplacementMatch>,
        names: &[(JsString, usize)],
    ) -> RuntimeResult<Value> {
        let units = text.units();
        let mut result = Vec::new();
        let mut end = 0;
        for found in matches {
            self.charge(1 + found.captures.len())?;
            self.append_replacement(&mut result, &units[end..found.start])?;
            if let Value::String(template) = &replacement {
                self.expand_match(&mut result, units, &found, template, names)?;
            } else {
                let mut args =
                    Vec::with_capacity(3 + found.captures.len() + usize::from(!names.is_empty()));
                let matched = |start, end| Value::String(JsString::from_slice(&units[start..end]));
                args.push(matched(found.start, found.end));
                args.extend(found.captures.iter().map(|capture| {
                    capture
                        .as_ref()
                        .map_or(Value::Undefined, |span| matched(span.start, span.end))
                }));
                args.push(Value::Number(found.start as f64));
                args.push(Value::String(text.clone()));
                if !names.is_empty() {
                    let groups = self.object(ObjectKind::Ordinary)?;
                    self.objects[groups.0].prototype = None;
                    for (name, index) in names {
                        let key = PropertyKey::from(name.clone());
                        if args[*index] != Value::Undefined
                            || !self.objects[groups.0].properties.contains_key(&key)
                        {
                            self.create_data_property(groups, key, args[*index].clone())?;
                        }
                    }
                    args.push(Value::Object(groups));
                }
                let value = self.call(replacement.clone(), Value::Undefined, args)?;
                let value = self.as_string(value)?;
                self.append_replacement(&mut result, value.units())?;
            }
            end = found.end;
        }
        self.append_replacement(&mut result, &units[end..])?;
        self.string_from_units(result)
    }

    pub(super) fn replace_exec_results(
        &mut self,
        text: JsString,
        replacement: Value,
        results: &[ObjectId],
    ) -> RuntimeResult<Value> {
        let mut output = Vec::new();
        let mut end = 0;
        let input = text.units();
        let mut substitution = Vec::new();
        for &id in results {
            let result = Value::Object(id);
            let count =
                usize::try_from((self.array_like_length(id)? - 1).max(0)).unwrap_or(usize::MAX);
            let matched = self.read_property(&result, &PropertyKey::index(0))?;
            let matched = self.as_string(matched)?;
            let index = self.read_property(&result, &"index".into())?;
            let start = (self.as_number(index)? as usize).min(input.len());
            let mut values = vec![Value::String(matched.clone())];
            for i in 1..=count {
                self.charge(1)?;
                if i > self.limits.value_units() {
                    return Err(Error::new(ErrorKind::Limit, "too many RegExp captures").into());
                }
                let value = self.read_property(&result, &PropertyKey::index(i))?;
                values.push(if value == Value::Undefined {
                    value
                } else {
                    Value::String(self.as_string(value)?)
                });
            }
            let groups = self.read_property(&result, &"groups".into())?;
            // A result can move backwards. Its replacement is still evaluated
            // (including getters), but it contributes no text to the output.
            substitution.clear();
            let replaced = if let Value::String(template) = &replacement {
                let groups = if groups == Value::Undefined {
                    None
                } else {
                    Some(self.to_object(groups)?)
                };
                self.expand_replacement(
                    &mut substitution,
                    input,
                    start,
                    matched.units(),
                    template.units(),
                    Captures::Values(&values[1..], groups),
                )?;
                None
            } else {
                values.push(Value::Number(start as f64));
                values.push(Value::String(text.clone()));
                if groups != Value::Undefined {
                    values.push(groups);
                }
                let value = self.call(replacement.clone(), Value::Undefined, values)?;
                Some(self.as_string(value)?)
            };
            if start >= end {
                self.append_replacement(&mut output, &input[end..start])?;
                self.append_replacement(
                    &mut output,
                    replaced
                        .as_ref()
                        .map_or(substitution.as_slice(), JsString::units),
                )?;
                end = start.saturating_add(matched.units().len());
            }
        }
        self.append_replacement(&mut output, &input[end.min(input.len())..])?;
        self.string_from_units(output)
    }

    pub(super) fn append_replacement(
        &mut self,
        result: &mut Vec<u16>,
        units: &[u16],
    ) -> RuntimeResult<()> {
        if result.len().saturating_add(units.len()) > self.string_units {
            return Err(
                Error::new(ErrorKind::Limit, "replacement exceeds the code unit limit").into(),
            );
        }
        self.charge(1 + units.len() / 16)?;
        result.extend_from_slice(units);
        Ok(())
    }

    pub(super) fn expand_match(
        &mut self,
        output: &mut Vec<u16>,
        units: &[u16],
        found: &ReplacementMatch,
        template: &JsString,
        names: &[(JsString, usize)],
    ) -> RuntimeResult<()> {
        self.expand_replacement(
            output,
            units,
            found.start,
            &units[found.start..found.end],
            template.units(),
            Captures::Ranges(&found.captures, names),
        )
    }

    fn expand_replacement(
        &mut self,
        result: &mut Vec<u16>,
        input: &[u16],
        start: usize,
        matched: &[u16],
        template: &[u16],
        captures: Captures<'_>,
    ) -> RuntimeResult<()> {
        self.charge(1 + template.len())?;
        let (count, named) = match &captures {
            Captures::Ranges(values, names) => (values.len(), !names.is_empty()),
            Captures::Values(values, groups) => (values.len(), groups.is_some()),
        };
        let capture = |index: usize| match &captures {
            Captures::Ranges(values, _) => values
                .get(index - 1)
                .and_then(Option::as_ref)
                .map_or(&[][..], |span| &input[span.clone()]),
            Captures::Values(values, _) => match &values[index - 1] {
                Value::String(value) => value.units(),
                _ => &[][..],
            },
        };
        let mut cursor = 0;
        while cursor < template.len() {
            let rest = &template[cursor..];
            if rest[0] != u16::from(b'$') || rest.len() < 2 {
                let len = rest[1..]
                    .iter()
                    .position(|&ch| ch == u16::from(b'$'))
                    .map_or(rest.len(), |i| i + 1);
                self.append_replacement(result, &rest[..len])?;
                cursor += len;
                continue;
            }
            let (part, used) = match rest[1] {
                36 => (&rest[..1], 2),
                38 => (matched, 2),
                96 => (&input[..start], 2),
                39 => (
                    &input[start.saturating_add(matched.len()).min(input.len())..],
                    2,
                ),
                48..=57 => {
                    let first = usize::from(rest[1] - 48);
                    let pair = rest
                        .get(2)
                        .filter(|&&unit| (48..=57).contains(&unit))
                        .map(|&unit| first * 10 + usize::from(unit - 48));
                    match pair.filter(|&index| (1..=count).contains(&index)) {
                        Some(index) => (capture(index), 3),
                        None if (1..=count).contains(&first) => (capture(first), 2),
                        None => (&rest[..1], 1),
                    }
                }
                60 if named => {
                    self.charge(1 + rest.len() / 16)?;
                    if let Some(close) = rest[2..].iter().position(|&unit| unit == u16::from(b'>'))
                    {
                        let name = &rest[2..2 + close];
                        let part = match &captures {
                            Captures::Ranges(values, names) => names
                                .iter()
                                .find(|(key, index)| {
                                    key.units() == name && values[*index - 1].is_some()
                                })
                                .map_or(&[][..], |(_, index)| capture(*index)),
                            Captures::Values(_, Some(groups)) => {
                                let key = JsString::from_slice(name);
                                let value =
                                    self.read_property(&Value::Object(*groups), &key.into())?;
                                if value != Value::Undefined {
                                    let value = self.as_string(value)?;
                                    self.append_replacement(result, value.units())?;
                                }
                                cursor += close + 3;
                                continue;
                            }
                            Captures::Values(_, None) => unreachable!(),
                        };
                        (part, close + 3)
                    } else {
                        (&rest[..1], 1)
                    }
                }
                _ => (&rest[..1], 1),
            };
            self.append_replacement(result, part)?;
            cursor += used;
        }
        Ok(())
    }
}

// Match UTF-16 units in linear time, including unpaired surrogates.
fn find_utf16(haystack: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let fallback = prefix_table(needle);
    let mut equal = 0;
    for (index, &unit) in haystack.iter().enumerate() {
        while equal > 0 && needle[equal] != unit {
            equal = fallback[equal - 1];
        }
        equal += usize::from(needle[equal] == unit);
        if equal == needle.len() {
            return Some(index + 1 - equal);
        }
    }
    None
}

fn rfind_utf16(haystack: &[u16], needle: &[u16]) -> Option<usize> {
    let fallback = prefix_table(needle);
    let mut equal = 0;
    let mut found = None;
    for (index, &unit) in haystack.iter().enumerate() {
        while equal > 0 && needle[equal] != unit {
            equal = fallback[equal - 1];
        }
        equal += usize::from(needle[equal] == unit);
        if equal == needle.len() {
            found = Some(index + 1 - equal);
            equal = fallback[equal - 1];
        }
    }
    found
}

fn prefix_table(needle: &[u16]) -> Vec<usize> {
    let mut fallback = vec![0; needle.len()];
    let mut equal = 0;
    for index in 1..needle.len() {
        while equal > 0 && needle[equal] != needle[index] {
            equal = fallback[equal - 1];
        }
        equal += usize::from(needle[equal] == needle[index]);
        fallback[index] = equal;
    }
    fallback
}

fn string_index(index: f64, length: usize, relative: bool) -> usize {
    let index = index.trunc();
    let length = length as f64;
    let index = if relative && index < 0.0 {
        length + index
    } else {
        index
    };
    index.clamp(0.0, length) as usize
}
