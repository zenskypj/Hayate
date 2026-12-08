//! `Intl.Segmenter`.
//!
//! Full UAX #29 tables are out of scope here, but the segmenter has to be
//! good enough for the jobs pages use it for: counting user-perceived
//! characters, splitting words for search highlighting, and iterating
//! sentences. The rules below approximate the standard without extra data
//! tables.

use super::super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::js::runtime::symbols::WellKnown;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::js::runtime) enum Granularity {
    Grapheme,
    Word,
    Sentence,
}

impl Granularity {
    fn name(self) -> &'static str {
        match self {
            Self::Grapheme => "grapheme",
            Self::Word => "word",
            Self::Sentence => "sentence",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "grapheme" => Some(Self::Grapheme),
            "word" => Some(Self::Word),
            "sentence" => Some(Self::Sentence),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::js::runtime) struct Segmenter {
    granularity: Granularity,
    locale: String,
}

#[derive(Clone, Debug)]
pub(in crate::js::runtime) struct Segments {
    text: String,
    granularity: Granularity,
    /// Byte offset of the next segment to produce.
    offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    Interface,
    Segment,
    Containing,
    ResolvedOptions,
    Iterator,
    Next,
    SupportedLocales,
}

/// A produced segment: byte range plus whether it counts as a word.
type Span = (usize, usize, bool);

impl Realm {
    pub(super) fn install_segmenter(&mut self, intl: ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor =
            self.segmenter_function("Segmenter", 0, Native::IntlSegmenter(Method::Constructor));
        self.link_constructor(constructor, prototype);
        for (name, method) in [
            ("segment", Method::Segment),
            ("resolvedOptions", Method::ResolvedOptions),
        ] {
            let function = self.segmenter_method(name, method);
            self.install_builtin_method(prototype, name, function);
        }

        let segments = self.builtin(ObjectKind::Ordinary);
        for (name, method) in [
            ("containing", Method::Containing),
            ("next", Method::Next),
        ] {
            let function = self.segmenter_method(name, method);
            self.install_builtin_method(segments, name, function);
        }
        let iterator = self.segmenter_method("@@iterator", Method::Iterator);
        let key = self.symbol_key(WellKnown::Iterator);
        self.symbol_property(
            segments,
            key,
            Value::Object(iterator),
            Attributes::data(false, false, true),
        );
        self.segments_prototype = Some(segments);

        let supported =
            self.segmenter_method("supportedLocalesOf", Method::SupportedLocales);
        self.objects[constructor.0]
            .properties
            .insert("supportedLocalesOf".into(), Value::Object(supported));
        self.objects[constructor.0]
            .descriptors
            .insert("supportedLocalesOf".into(), Attributes::data(false, true, true));

        let tag = self.symbol_key(WellKnown::ToStringTag);
        for (owner, name) in [(prototype, "Intl.Segmenter"), (segments, "Intl.Segments")] {
            self.objects[owner.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[owner.0]
                .descriptors
                .insert(tag.clone(), Attributes::data(false, false, true));
        }
        self.install_builtin_method(intl, "Segmenter", constructor);
    }

    fn segmenter_method(&mut self, name: &str, method: Method) -> ObjectId {
        self.segmenter_function(name, 0, Native::IntlSegmenter(method))
    }

    fn segmenter_function(&mut self, name: &str, arity: u8, native: Native) -> ObjectId {
        let id = self.function_builtin(name, arity, native);
        self.set_property(id, "name".into(), Value::String(name.into()))
            .ok();
        id
    }

    pub(in crate::js::runtime) fn construct_segmenter(
        &mut self,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let locales = arguments.first().cloned().unwrap_or(Value::Undefined);
        let locale = self
            .requested_locales(&locales)?
            .into_iter()
            .next()
            .unwrap_or_else(|| "en".into());
        let options = arguments.get(1).cloned().unwrap_or(Value::Undefined);
        let mut granularity = Granularity::Grapheme;
        if matches!(options, Value::Object(_)) {
            let value = self.read_property(&options, &"granularity".into())?;
            if !value.nullish() {
                let text = self.as_string(value)?.to_string_lossy();
                let Some(parsed) = Granularity::parse(&text) else {
                    return Err(Error::new(
                        ErrorKind::Range,
                        format!("unsupported granularity {text}"),
                    )
                    .into());
                };
                granularity = parsed;
            }
        }
        let object = self.object(ObjectKind::Segmenter(Box::new(Segmenter {
            granularity,
            locale,
        })))?;
        if let Value::Object(id) = receiver
            && let Value::Object(prototype) =
                self.read_property(&Value::Object(id), &"prototype".into())?
        {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    pub(in crate::js::runtime) fn segmenter_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Constructor => Err(Error::new(
                ErrorKind::Type,
                "Intl.Segmenter must be constructed with new",
            )
            .into()),
            Method::Interface => {
                Err(Error::new(ErrorKind::Type, "Illegal constructor").into())
            }
            Method::SupportedLocales => Ok(arguments
                .first()
                .cloned()
                .unwrap_or_else(|| Value::Undefined)),
            Method::Segment => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Intl.Segmenter receiver required",
                    )
                    .into());
                };
                let ObjectKind::Segmenter(segmenter) = &self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Intl.Segmenter receiver required",
                    )
                    .into());
                };
                let granularity = segmenter.granularity;
                let text = self
                    .as_string(arguments.first().cloned().unwrap_or(Value::Undefined))?
                    .to_string_lossy();
                let segments = self.object(ObjectKind::Segments(Box::new(Segments {
                    text,
                    granularity,
                    offset: 0,
                })))?;
                if let Some(prototype) = self.segments_prototype {
                    self.objects[segments.0].prototype = Some(prototype);
                }
                Ok(Value::Object(segments))
            }
            Method::ResolvedOptions => {
                let mut granularity = Granularity::Grapheme;
                let mut locale = "en".to_string();
                if let Value::Object(id) = &receiver
                    && let ObjectKind::Segmenter(segmenter) = &self.objects[id.0].kind
                {
                    granularity = segmenter.granularity;
                    locale = segmenter.locale.clone();
                }
                let options = self.builtin(ObjectKind::Ordinary);
                for (name, value) in [
                    ("locale", Value::String(locale.as_str().into())),
                    ("granularity", Value::String(granularity.name().into())),
                ] {
                    self.objects[options.0].properties.insert(name.into(), value);
                }
                Ok(Value::Object(options))
            }
            Method::Iterator => {
                if let Value::Object(id) = &receiver
                    && matches!(self.objects[id.0].kind, ObjectKind::Segments(_))
                {
                    let key = self.symbol_key(WellKnown::Iterator);
                    self.objects[id.0]
                        .properties
                        .insert(key, receiver.clone());
                    return Ok(receiver);
                }
                Err(Error::new(ErrorKind::Type, "Intl.Segments receiver required").into())
            }
            Method::Next => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Intl.Segments receiver required",
                    )
                    .into());
                };
                let ObjectKind::Segments(segments) = &mut self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Intl.Segments receiver required",
                    )
                    .into());
                };
                let span = next_span(&segments.text, segments.offset, segments.granularity);
                let Some((start, end, word_like)) = span else {
                    return self.iterator_result(Value::Undefined, true);
                };
                segments.offset = end;
                let segment = segments.text[start..end].to_string();
                let index = segments.text[..start].encode_utf16().count() as f64;
                let text = segments.text.clone();
                let granularity = segments.granularity;
                let result = self.builtin(ObjectKind::Ordinary);
                for (name, value) in [
                    ("segment", Value::String(segment.as_str().into())),
                    ("index", Value::Number(index)),
                    ("input", Value::String(text.as_str().into())),
                ] {
                    self.objects[result.0].properties.insert(name.into(), value);
                    self.objects[result.0]
                        .descriptors
                        .insert(name.into(), Attributes::data(false, true, true));
                }
                if granularity == Granularity::Word {
                    self.objects[result.0]
                        .properties
                        .insert("isWordLike".into(), Value::Boolean(word_like));
                    self.objects[result.0]
                        .descriptors
                        .insert("isWordLike".into(), Attributes::data(false, true, true));
                }
                self.iterator_result(Value::Object(result), false)
            }
            Method::Containing => {
                let Value::Object(id) = &receiver else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Intl.Segments receiver required",
                    )
                    .into());
                };
                let input = self
                    .as_string(arguments.first().cloned().unwrap_or(Value::Undefined))?
                    .to_string_lossy();
                let ObjectKind::Segments(segments) = &self.objects[id.0].kind else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Intl.Segments receiver required",
                    )
                    .into());
                };
                let granularity = segments.granularity;
                let text = segments.text.clone();
                let target = input.encode_utf16().count();
                let mut offset = 0;
                while let Some((start, end, word_like)) = next_span(&text, offset, granularity) {
                    let from = text[..start].encode_utf16().count();
                    let to = text[..end].encode_utf16().count();
                    if target >= from && target < to {
                        let result = self.builtin(ObjectKind::Ordinary);
                        for (name, value) in [
                            (
                                "segment",
                                Value::String(text[start..end].to_string().as_str().into()),
                            ),
                            ("index", Value::Number(from as f64)),
                            ("input", Value::String(text.as_str().into())),
                        ] {
                            self.objects[result.0]
                                .properties
                                .insert(name.into(), value);
                        }
                        if granularity == Granularity::Word {
                            self.objects[result.0]
                                .properties
                                .insert("isWordLike".into(), Value::Boolean(word_like));
                        }
                        return Ok(Value::Object(result));
                    }
                    offset = end;
                }
                Ok(Value::Undefined)
            }
        }
    }
}

fn next_span(text: &str, offset: usize, granularity: Granularity) -> Option<Span> {
    let rest = text.get(offset..)?;
    if rest.is_empty() {
        return None;
    }
    match granularity {
        Granularity::Grapheme => {
            let mut end = offset;
            let mut previous = None;
            for (index, ch) in rest.char_indices() {
                if index == 0 {
                    previous = Some(ch);
                    end = offset + ch.len_utf8();
                    continue;
                }
                if continues_cluster(previous, ch) {
                    end = offset + index + ch.len_utf8();
                    previous = Some(ch);
                    continue;
                }
                break;
            }
            Some((offset, end, false))
        }
        Granularity::Word => {
            let (_, first) = rest.char_indices().next()?;
            let class = char_class(first);
            let mut end = offset + first.len_utf8();
            for (index, ch) in rest.char_indices().skip(1) {
                if char_class(ch) != class || class == Class::Other {
                    break;
                }
                end = offset + index + ch.len_utf8();
            }
            Some((offset, end, class == Class::Word))
        }
        Granularity::Sentence => {
            let mut end = offset;
            let mut terminator = false;
            for (index, ch) in rest.char_indices() {
                end = offset + index + ch.len_utf8();
                if terminator && !ch.is_whitespace() {
                    end = offset + index;
                    break;
                }
                if ends_sentence(ch) {
                    terminator = true;
                } else if terminator && !ch.is_whitespace() {
                    // Keep trailing whitespace with the sentence just ended.
                    break;
                }
            }
            Some((offset, end.max(offset + rest.chars().next()?.len_utf8()), false))
        }
    }
}

fn ends_sentence(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '\u{3002}' | '\u{FF01}' | '\u{FF1F}')
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Word,
    Space,
    Other,
}

fn char_class(ch: char) -> Class {
    if ch.is_alphanumeric() || ch == '_' {
        Class::Word
    } else if ch.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

/// Approximates the extended grapheme cluster continuation rules: combining
/// marks, variation selectors, emoji modifiers, ZWJ sequences and regional
/// indicator pairs stay with the base character.
fn continues_cluster(previous: Option<char>, ch: char) -> bool {
    let Some(previous) = previous else {
        return false;
    };
    if previous == '\r' && ch == '\n' {
        return true;
    }
    if ch == '\u{200D}' || previous == '\u{200D}' {
        return true;
    }
    if is_extend(ch) {
        return true;
    }
    if is_regional(previous) && is_regional(ch) {
        // Only pair flags: two regional indicators form one cluster.
        return true;
    }
    false
}

fn is_regional(ch: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&ch)
}

fn is_extend(ch: char) -> bool {
    matches!(ch,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{094F}'
        | '\u{0E31}'..='\u{0E3A}'
        | '\u{0E47}'..='\u{0E4E}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{1F3FB}'..='\u{1F3FF}'
        | '\u{E0100}'..='\u{E01EF}'
    )
}