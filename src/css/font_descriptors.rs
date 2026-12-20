//! CSS Fonts descriptors have their own grammar. They never participate in
//! the cascade as declarations of the same name on a document element.
use super::{
    Component, Declaration, Token, computed, cssom, parse_declarations, serialize_components,
    syntax,
};

fn values(input: &[Component]) -> Vec<&Component> {
    input
        .iter()
        .filter(|c| !matches!(c, Component::Token(Token::Whitespace)))
        .collect()
}

fn word(v: &Component) -> Option<String> {
    match v {
        Component::Token(Token::Ident(s)) => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}
fn single(v: &[Component]) -> Option<&Component> {
    let list = values(v);
    let [value] = list.as_slice() else {
        return None;
    };
    Some(*value)
}

pub(crate) fn palette_name(prelude: &[Component]) -> Option<&str> {
    let Component::Token(Token::Ident(s)) = single(prelude)? else {
        return None;
    };
    s.starts_with("--").then_some(s)
}

fn families(input: &[Component], list: bool) -> Option<String> {
    for item in input.split(|v| matches!(v, Component::Token(Token::Comma))) {
        if let Some(value) = single(item) {
            if let Some(name) = word(value)
                && computed::font::generic(&name)
            {
                return None;
            }
        }
    }
    if !list
        && input
            .iter()
            .any(|v| matches!(v, Component::Token(Token::Comma)))
    {
        return None;
    }
    Some(computed::font::family(input)?.1)
}

fn integer(value: &Component) -> Option<String> {
    match value {
        Component::Token(Token::Number(n))
            if n.integer && n.value >= 0.0 && n.value.is_finite() =>
        {
            Some(n.value.to_string())
        }
        _ => None,
    }
}
fn absolute(value: &Component) -> bool {
    match value {
        Component::Function { name, arguments } => {
            !matches!(
                name.to_ascii_lowercase().as_str(),
                "light-dark" | "var" | "env" | "attr" | "sibling-index" | "sibling-count"
            ) && arguments.iter().all(absolute)
        }
        Component::Block { values, .. } => values.iter().all(absolute),
        Component::Token(Token::Ident(s)) => {
            !s.eq_ignore_ascii_case("currentcolor") && computed::system_color(s).is_none()
        }
        _ => true,
    }
}

fn palette_value(name: &str, input: &[Component]) -> Option<String> {
    match name {
        "font-family" => families(input, true),
        "base-palette" => {
            let value = single(input)?;
            integer(value)
                .or_else(|| word(value).filter(|s| matches!(s.as_str(), "dark" | "light")))
        }
        "override-colors" => {
            let mut entries = Vec::new();
            for item in input.split(|v| matches!(v, Component::Token(Token::Comma))) {
                let parts = values(item);
                let [index, color] = parts.as_slice() else {
                    return None;
                };
                if !absolute(color)
                    || !computed::supports_declaration("color", std::slice::from_ref(*color))
                {
                    return None;
                }
                entries.push(format!(
                    "{} {}",
                    integer(index)?,
                    computed::specified_color(color)?
                ));
            }
            Some(entries.join(", "))
        }
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Palette {
    pub family: String,
    pub base: String,
    pub overrides: String,
}
impl Palette {
    pub fn parse(block: &[Component]) -> Self {
        let mut result = Self::default();
        for d in parse_declarations(block) {
            if d.important {
                continue;
            }
            let Some(value) = palette_value(&d.name, &d.value) else {
                continue;
            };
            match d.name.as_str() {
                "font-family" => result.family = value,
                "base-palette" => result.base = value,
                "override-colors" => result.overrides = value,
                _ => {}
            }
        }
        result
    }
    pub fn text(&self, prelude: &[Component]) -> String {
        let mut text = format!(
            "@font-palette-values {} {{",
            serialize_components(prelude).trim()
        );
        for (name, value) in [
            ("font-family", &self.family),
            ("base-palette", &self.base),
            ("override-colors", &self.overrides),
        ] {
            if !value.is_empty() {
                text.push_str(&format!(" {name}: {value};"));
            }
        }
        text.push_str(" }");
        text
    }
}

fn source(input: &[Component]) -> Option<String> {
    let parts = values(input);
    let (first, mut qualifiers) = parts.split_first()?;
    let mut result = match first {
        Component::Function { name, arguments }
            if name.eq_ignore_ascii_case("local") && qualifiers.is_empty() =>
        {
            let local = match single(arguments) {
                Some(Component::Token(Token::String(_))) => {
                    serialize_components(arguments).trim().to_owned()
                }
                _ => families(arguments, false)?,
            };
            return Some(format!("local({local})"));
        }
        Component::Token(Token::Url(_)) => serialize_components(std::slice::from_ref(*first)),
        Component::Function { name, arguments }
            if name.eq_ignore_ascii_case("url")
                && matches!(single(arguments), Some(Component::Token(Token::String(_)))) =>
        {
            serialize_components(std::slice::from_ref(*first))
        }
        _ => return None,
    };
    if let [Component::Function { name, arguments }, rest @ ..] = qualifiers
        && name.eq_ignore_ascii_case("format")
    {
        let argument = single(arguments)?;
        let format = if matches!(argument, Component::Token(Token::String(_))) {
            serialize_components(std::slice::from_ref(argument))
        } else {
            word(argument).filter(|s| {
                matches!(
                    s.as_str(),
                    "collection"
                        | "opentype"
                        | "truetype"
                        | "woff"
                        | "woff2"
                        | "embedded-opentype"
                        | "svg"
                )
            })?
        };
        result.push_str(&format!(" format({format})"));
        qualifiers = rest;
    }
    if let [Component::Function { name, arguments }] = qualifiers
        && name.eq_ignore_ascii_case("tech")
    {
        let mut tech = Vec::new();
        for item in arguments.split(|v| matches!(v, Component::Token(Token::Comma))) {
            let value = word(single(item)?)?;
            if !matches!(
                value.as_str(),
                "features-opentype"
                    | "features-aat"
                    | "features-graphite"
                    | "color-colrv0"
                    | "color-colrv1"
                    | "color-svg"
                    | "color-sbix"
                    | "color-cbdt"
                    | "variations"
                    | "variations-avarv2"
                    | "palettes"
                    | "incremental"
            ) {
                return None;
            }
            tech.push(value);
        }
        result.push_str(&format!(" tech({})", tech.join(", ")));
    } else if !qualifiers.is_empty() {
        return None;
    }
    Some(result)
}

pub(crate) fn known(name: &str) -> bool {
    matches!(
        name,
        "src"
            | "font-family"
            | "font-style"
            | "font-weight"
            | "font-width"
            | "font-stretch"
            | "font-feature-settings"
            | "font-variation-settings"
            | "font-display"
            | "unicode-range"
            | "size-adjust"
            | "ascent-override"
            | "descent-override"
            | "line-gap-override"
    )
}

fn face_value(name: &str, input: &[Component]) -> Option<String> {
    let parts = values(input);
    let keyword = single(input).and_then(word);
    if matches!(
        keyword.as_deref(),
        Some("initial" | "inherit" | "revert" | "revert-layer" | "unset")
    ) {
        return None;
    }
    match name {
        "src" => {
            // The src descriptor is a forgiving list. An unsupported source
            // does not invalidate the remaining alternatives.
            let sources = input
                .split(|v| matches!(v, Component::Token(Token::Comma)))
                .filter_map(source)
                .collect::<Vec<_>>();
            (!sources.is_empty()).then(|| sources.join(", "))
        }
        "font-family" => families(input, false),
        "font-display" => keyword.filter(|s| {
            matches!(
                s.as_str(),
                "auto" | "block" | "swap" | "fallback" | "optional"
            )
        }),
        "ascent-override" | "descent-override" | "line-gap-override" | "size-adjust" => match parts
            .as_slice()
        {
            [Component::Token(Token::Percentage(n))] if n.value.is_finite() && n.value >= 0.0 => {
                Some(format!("{}%", n.value))
            }
            [_] if name != "size-adjust" && keyword.as_deref() == Some("normal") => keyword,
            _ => None,
        },
        "font-width" | "font-style" | "font-weight" if keyword.as_deref() == Some("auto") => {
            keyword
        }
        "font-width" | "font-weight" if (1..=2).contains(&parts.len()) => {
            let mut entries = Vec::new();
            for &value in &parts {
                if word(value).is_some_and(|key| {
                    matches!(
                        key.as_str(),
                        "bolder"
                            | "lighter"
                            | "inherit"
                            | "initial"
                            | "unset"
                            | "revert"
                            | "revert-layer"
                    )
                }) {
                    return None;
                }
                if !computed::supports_declaration(name, std::slice::from_ref(value)) {
                    return None;
                }
                entries
                    .push(serialize_components(std::slice::from_ref(value)).to_ascii_lowercase());
            }
            Some(entries.join(" "))
        }
        "font-style" | "font-feature-settings" | "font-variation-settings"
            if computed::supports_declaration(name, input) =>
        {
            Some(serialize_components(input).trim().to_owned())
        }
        "unicode-range" => {
            let text = serialize_components(input).to_ascii_uppercase();
            text.split(',')
                .all(|item| {
                    let Some(t) = item.trim().strip_prefix("U+") else {
                        return false;
                    };
                    let (a, b) = t.split_once('-').unwrap_or((t, t));
                    if a.is_empty()
                        || a.len() > 6
                        || b.len() > 6
                        || (a != b && t.contains('?'))
                        || a.trim_end_matches('?').contains('?')
                    {
                        return false;
                    }
                    match (
                        u32::from_str_radix(&a.replace('?', "0"), 16),
                        u32::from_str_radix(&b.replace('?', "F"), 16),
                    ) {
                        (Ok(low), Ok(high)) => low <= high && high <= 0x10ffff,
                        _ => false,
                    }
                })
                .then_some(text)
        }
        _ => None,
    }
}

pub(crate) fn set(entries: &mut Vec<Declaration>, name: &str, text: &str, important: bool) -> bool {
    if text.is_empty() {
        return cssom::remove(entries, name);
    }
    if important {
        return false;
    }
    let (input, valid) = syntax::group_with_balance(text);
    if !valid {
        return false;
    }
    insert(entries, name, &input)
}

fn insert(entries: &mut Vec<Declaration>, name: &str, input: &[Component]) -> bool {
    let Some(value) = face_value(name, input) else {
        return false;
    };
    let declaration = Declaration {
        name: name.into(),
        value: syntax::group(&value),
        important: false,
    };
    if let Some(old) = entries.iter_mut().find(|d| d.name == name) {
        if *old == declaration {
            return false;
        }
        *old = declaration;
    } else {
        entries.push(declaration);
    }
    true
}
pub(crate) fn face(block: &[Component]) -> Vec<Declaration> {
    let mut result = Vec::new();
    for item in block.split(|v| matches!(v, Component::Token(Token::Semicolon))) {
        let parts = values(item);
        // Bad URLs invalidate their list entry only. The general declaration
        // parser would discard the entire descriptor before splitting it.
        if let [key, Component::Token(Token::Colon), ..] = parts.as_slice()
            && word(key).as_deref() == Some("src")
        {
            let rest = &item[item
                .iter()
                .position(|v| matches!(v, Component::Token(Token::Colon)))
                .unwrap()
                + 1..];
            if !rest
                .iter()
                .any(|v| matches!(v, Component::Token(Token::Delim('!'))))
            {
                insert(&mut result, "src", rest);
            }
        } else if let Some(d) = syntax::parse_declaration(item)
            && !d.important
        {
            insert(&mut result, &cssom::property(&d.name), &d.value);
        }
    }
    result
}

pub(crate) fn parse_face(text: &str) -> Vec<Declaration> {
    face(&syntax::group(text))
}
