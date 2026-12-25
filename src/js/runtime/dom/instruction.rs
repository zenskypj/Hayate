//! XML processing instruction pseudo-attributes. Parse on access to avoid
//! storing a second copy of the data or keeping it in sync with Range edits.

use super::*;
use crate::hash::IndexMap;
use std::borrow::Cow;

type Attributes<'a> = IndexMap<&'a str, Cow<'a, str>>;

// XML 1.0 (Fifth Edition), Char, NameStartChar and NameChar.
fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn name_start(c: char) -> bool {
    matches!(c, ':' | 'A'..='Z' | '_' | 'a'..='z'
        | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}'
        | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}'
        | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
        | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

fn xml_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(name_start) && chars.all(|ch| name_start(ch) ||
        matches!(ch, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}'))
}

fn space(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | ' ')
}

fn reference(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let (digits, radix) = number.strip_prefix('x').map_or((number, 10), |s| (s, 16));
            if digits.is_empty() || !digits.chars().all(|ch| ch.is_digit(radix)) {
                return None;
            }
            char::from_u32(u32::from_str_radix(digits, radix).ok()?).filter(|c| xml_char(*c))
        }
    }
}

fn decode(value: &str) -> Option<Cow<'_, str>> {
    if value.contains('<') || !value.chars().all(xml_char) {
        return None;
    }
    if !value.contains('&') {
        return Some(Cow::Borrowed(value));
    }
    let mut text = String::with_capacity(value.len());
    let mut rest = value;
    while let Some((before, entity)) = rest.split_once('&') {
        let (name, tail) = entity.split_once(';')?;
        text.push_str(before);
        text.push(reference(name)?);
        rest = tail;
    }
    text.push_str(rest);
    Some(Cow::Owned(text))
}

// The complete string must satisfy PseudoAtts. In particular, a duplicate
// name or trailing garbage invalidates all preceding pairs.
fn parse(data: &str) -> Option<Attributes<'_>> {
    let mut attrs = Attributes::default();
    let mut rest = data.trim_start_matches(space);
    while !rest.is_empty() {
        let (raw, after) = rest.split_once('=')?;
        let name = raw.trim_end_matches(space);
        if !xml_name(name) {
            return None;
        }
        let after = after.trim_start_matches(space);
        let quote @ ('\'' | '"') = after.chars().next()? else {
            return None;
        };
        let (literal, tail) = after[1..].split_once(quote)?;
        if attrs.insert(name, decode(literal)?).is_some()
            || (!tail.is_empty() && !tail.starts_with(space))
        {
            return None;
        }
        rest = tail.trim_start_matches(space);
    }
    Some(attrs)
}

fn serialize(attrs: &Attributes<'_>, limit: usize) -> Result<String, Error> {
    let mut out = String::new();
    let mut left = limit;
    let too_long = || Error::new(ErrorKind::Limit, "processing instruction data too long");
    for (name, value) in attrs {
        left = left
            .checked_sub(name.encode_utf16().count() + 3 + usize::from(!out.is_empty()))
            .ok_or_else(too_long)?;
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(name);
        out.push_str("=\"");
        for ch in value.chars() {
            let entity = match ch {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                _ => {
                    left = left.checked_sub(ch.len_utf16()).ok_or_else(too_long)?;
                    out.push(ch);
                    continue;
                }
            };
            left = left.checked_sub(entity.len()).ok_or_else(too_long)?;
            out.push_str(entity);
        }
        out.push('"');
    }
    Ok(out)
}

impl Realm {
    pub(super) fn install_processing_instruction(&mut self, prototype: ObjectId) {
        let constructor = self.function_builtin(
            "ProcessingInstruction",
            2,
            Native::Instruction(DomMethod::CreateProcessingInstruction),
        );
        self.link_constructor(constructor, prototype);
        self.define_global("ProcessingInstruction", constructor);
        self.dom_interface_tag(prototype, "ProcessingInstruction");
        for (method, arity) in [
            (DomMethod::HasAttributes, 0),
            (DomMethod::GetAttributeNames, 0),
            (DomMethod::GetAttribute, 1),
            (DomMethod::HasAttribute, 1),
            (DomMethod::SetAttribute, 2),
            (DomMethod::RemoveAttribute, 1),
            (DomMethod::ToggleAttribute, 1),
        ] {
            let function = self.function_builtin(method.name(), arity, Native::Instruction(method));
            self.install_builtin_method(prototype, method.name(), function);
        }
    }

    fn invalid_instruction(&mut self) -> RuntimeResult<Value> {
        Err(Fault::Throw(self.dom_exception(
            "InvalidCharacterError".into(),
            "invalid processing instruction".into(),
        )?))
    }

    pub(in crate::js::runtime) fn create_instruction(
        &mut self,
        document: NodeId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if arguments.len() < 2 {
            return Err(Error::new(ErrorKind::Type, "target and data are required").into());
        }
        let mut args = arguments.into_iter();
        let target = self.as_string(args.next().unwrap())?;
        let data = self.as_string(args.next().unwrap())?.to_string_lossy();
        let Ok(target) = String::from_utf16(target.units()) else {
            return self.invalid_instruction();
        };
        if !xml_name(&target) || data.contains("?>") {
            return self.invalid_instruction();
        }
        self.create_dom_value(NodeKind::ProcessingInstruction { target, data }, document)
    }

    pub(in crate::js::runtime) fn instruction_call(
        &mut self,
        method: DomMethod,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use DomMethod::*;
        if method == CreateProcessingInstruction {
            return Err(Error::new(ErrorKind::Type, "ProcessingInstruction requires new").into());
        }
        let node = self.node_id(&receiver)?;
        if !matches!(
            self.dom.as_ref().unwrap().document.node(node).kind,
            NodeKind::ProcessingInstruction { .. }
        ) {
            return Err(Error::new(ErrorKind::Type, "expected a ProcessingInstruction").into());
        }
        let mut args = arguments.into_iter();
        let missing = || {
            Error::new(
                ErrorKind::Type,
                "missing processing instruction attribute argument",
            )
        };
        let name = if matches!(method, HasAttributes | GetAttributeNames) {
            None
        } else {
            Some(self.as_string(args.next().ok_or_else(missing)?)?)
        };
        let value = if method == SetAttribute {
            Some(self.as_string(args.next().ok_or_else(missing)?)?)
        } else {
            None
        };
        let force = args
            .next()
            .filter(|v| *v != Value::Undefined)
            .map(|v| v.truthy());
        let name = match name {
            None => String::new(),
            Some(key) => match String::from_utf16(key.units()) {
                Ok(s) => s,
                Err(_) => {
                    return match method {
                        GetAttribute => Ok(Value::Null),
                        HasAttribute => Ok(Value::Boolean(false)),
                        RemoveAttribute => Ok(Value::Undefined),
                        _ => self.invalid_instruction(),
                    };
                }
            },
        };
        if matches!(method, SetAttribute | ToggleAttribute) && !xml_name(&name) {
            return self.invalid_instruction();
        }
        let value = if let Some(text) = value {
            let Ok(text) = String::from_utf16(text.units()) else {
                return self.invalid_instruction();
            };
            if !text.chars().all(xml_char) {
                return self.invalid_instruction();
            }
            text
        } else {
            String::new()
        };
        let data = |realm: &Realm| match &realm.dom.as_ref().unwrap().document.node(node).kind {
            NodeKind::ProcessingInstruction { data, .. } => data.len(),
            _ => unreachable!(),
        };
        self.charge(1 + data(self) / 8 + value.len() / 8)?;
        let NodeKind::ProcessingInstruction { data, .. } =
            &self.dom.as_ref().unwrap().document.node(node).kind
        else {
            unreachable!()
        };
        let mut attrs = parse(data).unwrap_or_default();
        let result = match method {
            HasAttributes => return Ok(Value::Boolean(!attrs.is_empty())),
            HasAttribute => return Ok(Value::Boolean(attrs.contains_key(name.as_str()))),
            GetAttribute => {
                return Ok(attrs
                    .get(name.as_str())
                    .map_or(Value::Null, |s| Value::String(s.as_ref().into())));
            }
            GetAttributeNames => {
                let names = attrs
                    .keys()
                    .map(|&s| Value::String(s.into()))
                    .collect::<Vec<_>>();
                return self.array_values(names.into_iter());
            }
            SetAttribute => {
                attrs.insert(&name, Cow::Borrowed(&value));
                Value::Undefined
            }
            RemoveAttribute => {
                if attrs.shift_remove(name.as_str()).is_none() {
                    return Ok(Value::Undefined);
                }
                Value::Undefined
            }
            ToggleAttribute => {
                let present = attrs.contains_key(name.as_str());
                let keep = force.unwrap_or(!present);
                if keep == present {
                    return Ok(Value::Boolean(present));
                }
                if keep {
                    attrs.insert(&name, Cow::Borrowed(""));
                } else {
                    attrs.shift_remove(name.as_str());
                }
                Value::Boolean(keep)
            }
            _ => unreachable!(),
        };
        let text = serialize(&attrs, self.string_units)?;
        drop(attrs);
        self.allocate()?;
        self.dom.as_mut().unwrap().document.replace_text(node, text);
        Ok(result)
    }
}
