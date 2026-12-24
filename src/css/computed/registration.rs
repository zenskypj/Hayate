//! CSS Properties and Values. A registration belongs to a document or to
//! the active set of style sheets. Parsing is shared by both entry points.
use super::{
    Color, Component, Token, Units, Viewport, ident, non_space, paint_image, serialized,
    transform_ops, values,
};
use crate::css::{parse_declarations, serialize_components, syntax};

#[derive(Debug, Clone)]
pub(crate) struct Registration {
    pub(crate) name: String,
    pub(crate) syntax: String,
    pub(crate) inherits: bool,
    pub(crate) initial: Option<Vec<Component>>,
    alternatives: Vec<Alternative>,
}
#[derive(Debug, Clone)]
struct Alternative {
    ty: String,
    multiplier: Option<char>,
}

fn wide(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "revert-rule"
    )
}
fn custom(s: &str) -> bool {
    !wide(s) && !s.eq_ignore_ascii_case("default")
}
fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\n', '\r', '\t', '\x0c'])
}

fn parse_alternative(raw: &str) -> Option<Alternative> {
    let raw = trim(raw);
    let (raw, multiplier) = if let Some(last @ ('+' | '#')) = raw.chars().last() {
        (&raw[..raw.len() - 1], Some(last))
    } else {
        (raw, None)
    };
    let ty = if raw.starts_with('<') {
        match raw {
            "<length>"
            | "<length-percentage>"
            | "<percentage>"
            | "<number>"
            | "<integer>"
            | "<angle>"
            | "<time>"
            | "<resolution>"
            | "<color>"
            | "<image>"
            | "<url>"
            | "<string>"
            | "<custom-ident>"
            | "<transform-function>" => raw.to_owned(),
            "<transform-list>" if multiplier.is_none() => raw.to_owned(),
            _ => return None,
        }
    } else {
        let items = syntax::group(raw);
        let [Component::Token(Token::Ident(s))] = items.as_slice() else {
            return None;
        };
        if !custom(s) {
            return None;
        }
        s.clone()
    };
    Some(Alternative { ty, multiplier })
}

fn independent(values: &[Component], top: bool) -> bool {
    values.iter().all(|item| match item {
        Component::Token(Token::Dimension(_, unit)) => !matches!(
            unit.to_ascii_lowercase().as_str(),
            "em" | "rem"
                | "ex"
                | "rex"
                | "ch"
                | "rch"
                | "cap"
                | "rcap"
                | "ic"
                | "ric"
                | "lh"
                | "rlh"
                | "cqw"
                | "cqh"
                | "cqi"
                | "cqb"
                | "cqmin"
                | "cqmax"
        ),
        Component::Token(Token::Delim('!') | Token::Semicolon) => !top,
        Component::Token(Token::BadString | Token::BadUrl | Token::Close(_)) => false,
        Component::Function { name, arguments } => {
            !matches!(name.to_ascii_lowercase().as_str(), "var" | "attr" | "env")
                && independent(arguments, false)
        }
        Component::Block { values, .. } => independent(values, false),
        _ => true,
    })
}

impl Registration {
    pub(crate) fn new(
        name: String,
        syntax: String,
        inherits: bool,
        initial: Option<Vec<Component>>,
    ) -> Option<Self> {
        if !name.starts_with("--") {
            return None;
        }
        let alternatives = if trim(&syntax) == "*" {
            Vec::new()
        } else {
            syntax
                .split('|')
                .map(parse_alternative)
                .collect::<Option<Vec<_>>>()?
        };
        let result = Self {
            name,
            syntax,
            inherits,
            initial,
            alternatives,
        };
        if let Some(value) = &result.initial {
            if !independent(value, true) {
                return None;
            }
            result.computed(
                value,
                Units {
                    zoom: 1.0,
                    length_percentage: true,
                    font: 16.,
                    root: 16.,
                    container: None,
                    viewport: Viewport::default(),
                },
                Color::BLACK,
                false,
            )?;
        }
        Some(result)
    }
    pub(crate) fn from_script(
        name: String,
        syntax: String,
        inherits: bool,
        initial: Option<&str>,
    ) -> Option<Self> {
        Self::new(name, syntax, inherits, initial.map(syntax::group))
    }
    pub(crate) fn from_rule(prelude: &[Component], block: &[Component]) -> Option<Self> {
        let parts = non_space(prelude);
        let [name] = parts.as_slice() else {
            return None;
        };
        let name = ident(name)?.to_owned();
        let mut syntax = None;
        let mut inherits = true;
        let mut initial = None;
        for d in parse_declarations(block) {
            if d.important {
                continue;
            }
            match d.name.as_str() {
                "syntax" => {
                    if let [Component::Token(Token::String(s))] = non_space(&d.value).as_slice() {
                        syntax = Some(s.clone())
                    }
                }
                "inherits" => {
                    if let [word] = non_space(&d.value).as_slice()
                        && let Some(word) = ident(word)
                    {
                        if word.eq_ignore_ascii_case("true") {
                            inherits = true
                        }
                        if word.eq_ignore_ascii_case("false") {
                            inherits = false
                        }
                    }
                }
                "initial-value" => initial = Some(d.value),
                _ => {}
            }
        }
        Self::new(name, syntax?, inherits, initial)
    }

    pub(crate) fn rule_text(&self) -> String {
        let syntax = serialize_components(&[Component::Token(Token::String(self.syntax.clone()))]);
        let initial = self
            .initial
            .as_deref()
            .map(|v| format!("initial-value: {}; ", serialize_components(v)))
            .unwrap_or_default();
        format!(
            "@property {} {{ syntax: {syntax}; inherits: {}; {initial}}}",
            self.name, self.inherits
        )
    }

    pub(super) fn computed(
        &self,
        input: &[Component],
        units: Units,
        current: Color,
        dark: bool,
    ) -> Option<Vec<Component>> {
        let parts = non_space(input);
        if matches!(parts.as_slice(),[v] if ident(v).is_some_and(wide)) {
            return None;
        }
        if self.alternatives.is_empty() {
            return Some(input.to_vec());
        }
        for item in &self.alternatives {
            let resolved;
            let parts = if item.ty == "<color>" {
                let mut colors = input.to_vec();
                for token in &mut colors {
                    if let Some((light, shade)) = ident(token).and_then(super::system_color) {
                        *token = Component::Token(Token::Hash {
                            value: if dark { shade } else { light }.into(),
                            id: false,
                        });
                    }
                }
                resolved = super::resolve_light_dark(&colors, dark)?;
                non_space(&resolved)
            } else {
                parts.clone()
            };
            if let Some(text) = item.compute(&parts, units, current) {
                return Some(syntax::group(&text));
            }
        }
        None
    }
}

impl Alternative {
    fn compute(&self, parts: &[&Component], units: Units, current: Color) -> Option<String> {
        if parts.is_empty() {
            return None;
        }
        if self.ty == "<transform-list>" {
            transform_ops(parts, units).filter(|v| !v.is_empty())?;
            return parts
                .iter()
                .map(|value| transform(value, units))
                .collect::<Option<Vec<_>>>()
                .map(|s| s.join(" "));
        }
        let evaluate = |value: &Component| self.single(value, units, current);
        match self.multiplier {
            Some('+') => parts
                .iter()
                .map(|part| evaluate(part))
                .collect::<Option<Vec<_>>>()
                .map(|v| v.join(" ")),
            Some('#') => parts
                .split(|v| matches!(v, Component::Token(Token::Comma)))
                .map(|part| {
                    let [value] = part else { return None };
                    evaluate(value)
                })
                .collect::<Option<Vec<_>>>()
                .map(|v| v.join(", ")),
            _ => {
                if let [value] = parts {
                    evaluate(value)
                } else {
                    None
                }
            }
        }
    }
    fn single(&self, value: &Component, units: Units, current: Color) -> Option<String> {
        use values::Numeric;
        let as_text = || serialize_components(std::slice::from_ref(value));
        match self.ty.as_str() {
            "<length>" | "<length-percentage>" => {
                let len = values::length(value, units)?;
                if self.ty == "<length>" && (len.percent != 0. || contains_percent(value)) {
                    return None;
                }
                if len.pixels == 0.
                    && len.percent == 0.
                    && matches!(value, Component::Token(Token::Percentage(_)))
                {
                    return Some("0%".into());
                }
                Some(serialized::length(len))
            }
            "<percentage>" => match values::numeric(value, units)? {
                Numeric::Percentage(p) => Some(format!("{}%", p * 100.)),
                _ => None,
            },
            "<angle>" => match values::numeric(value, units)? {
                Numeric::Angle(p) => Some(format!("{p}deg")),
                _ => None,
            },
            "<number>" | "<integer>" => {
                let mut n = values::number(value)?;
                if self.ty == "<integer>" {
                    if matches!(value,Component::Token(Token::Number(v)) if !v.integer) {
                        return None;
                    }
                    n = (n + 0.5).floor()
                }
                Some(n.to_string())
            }
            "<resolution>" | "<time>" => {
                let time = self.ty == "<time>";
                let mut value = value.clone();
                convert_dimension(&mut value, time)?;
                let Numeric::Measure(length) = values::numeric(&value, units)? else {
                    return None;
                };
                if length.percent != 0. || (!time && length.pixels < 0.) {
                    return None;
                }
                Some(format!(
                    "{}{}",
                    length.pixels,
                    if time { "s" } else { "dppx" }
                ))
            }
            "<color>" if ident(value).is_some_and(|s| s.eq_ignore_ascii_case("currentcolor")) => {
                Some("currentcolor".into())
            }
            "<color>" => values::color(value, current).map(serialized::color),
            "<image>"
                if super::gradient::parse(value, current, units).is_some()
                    || matches!(value,Component::Function{name,arguments} if name.eq_ignore_ascii_case("light-dark") && arguments.iter().any(|a| matches!(a,Component::Token(Token::Comma)))) =>
            {
                Some(as_text())
            }
            "<image>" | "<url>" => paint_image::source(value)?.map(|url| {
                format!(
                    "url({})",
                    serialize_components(&[Component::Token(Token::String(url.to_string()))])
                )
            }),
            "<custom-ident>" => custom(ident(value)?).then(as_text),
            "<string>" => matches!(value, Component::Token(Token::String(_))).then(as_text),
            "<transform-function>" => transform(value, units),
            literal => (ident(value)? == literal).then(as_text),
        }
    }
}

fn contains_percent(item: &Component) -> bool {
    match item {
        Component::Token(Token::Percentage(_)) => true,
        Component::Function { arguments, .. }
        | Component::Block {
            values: arguments, ..
        } => arguments.iter().any(contains_percent),
        _ => false,
    }
}

fn transform(value: &Component, units: Units) -> Option<String> {
    let Component::Function { name, arguments } = value else {
        return None;
    };
    transform_ops(&[value], units).filter(|v| v.len() == 1)?;
    let mut text = String::new();
    for part in arguments {
        if matches!(part, Component::Token(Token::Dimension(..)))
            && let Some(length) = values::length(part, units)
        {
            text.push_str(&serialized::length(length))
        } else {
            text.push_str(&serialize_components(std::slice::from_ref(part)))
        }
    }
    Some(format!("{name}({text})"))
}

// Convert a single independent dimensional family into canonical units before
// passing a calculation to the shared dimensional arithmetic evaluator.
fn convert_dimension(value: &mut Component, time: bool) -> Option<()> {
    match value {
        Component::Token(Token::Dimension(n, unit)) => {
            n.value *= match (time, unit.to_ascii_lowercase().as_str()) {
                (true, "s") | (false, "dppx" | "x") => 1.,
                (true, "ms") => 0.001,
                (false, "dpi") => 1. / 96.,
                (false, "dpcm") => 2.54 / 96.,
                _ => return None,
            };
            *unit = "px".into();
        }
        Component::Function { arguments, .. }
        | Component::Block {
            values: arguments, ..
        } => {
            for value in arguments {
                convert_dimension(value, time)?
            }
        }
        Component::Token(Token::Percentage(_)) => return None,
        _ => {}
    }
    Some(())
}

fn references<'a>(input: &'a [Component], out: &mut Vec<&'a str>) {
    for item in input {
        match item {
            Component::Function { name, arguments } => {
                if name.eq_ignore_ascii_case("var")
                    && let Some(name) = arguments.iter().find_map(ident)
                {
                    out.push(name)
                }
                references(arguments, out);
            }
            Component::Block { values, .. } => references(values, out),
            _ => {}
        }
    }
}

use super::CustomProperties;
use crate::hash::{HashMap, HashSet};
use std::rc::Rc;
type Fallbacks<'a> = HashMap<&'a str, Option<Rc<Vec<Component>>>>;

pub(super) fn resolve_one<'a>(
    name: &str,
    values: &mut CustomProperties,
    pending: &mut HashSet<String>,
    active: &mut Vec<String>,
    registration: &impl Fn(&str) -> Option<&'a Registration>,
    defaults: &Fallbacks<'_>,
    units: Units,
    current: Color,
    dark: bool,
) {
    if let Some(index) = active.iter().position(|v| v == name) {
        for key in &active[index..] {
            values.local.insert(key.clone(), None);
        }
        return;
    }
    if !pending.remove(name) {
        return;
    }
    let Some(raw) = values.lookup(name).cloned() else {
        return;
    };
    let mut result = None;
    if active.len() < 32 {
        active.push(name.into());
        let mut refs = Vec::new();
        references(&raw, &mut refs);
        for dep in refs {
            resolve_one(
                dep,
                values,
                pending,
                active,
                registration,
                defaults,
                units,
                current,
                dark,
            );
        }
        active.pop();
        if values.get(name).is_some() {
            let substituted;
            let resolved = if super::contains_var(&raw) {
                substituted = super::substitute(
                    &raw,
                    values,
                    &mut HashSet::from_iter([name.to_owned()]),
                    &mut 8192,
                    0,
                );
                substituted.as_deref()
            } else {
                Some(raw.as_slice())
            };
            result = resolved
                .and_then(|v| {
                    if let Some(reg) = registration(name) {
                        reg.computed(v, units, current, dark)
                    } else {
                        Some(v.to_vec())
                    }
                })
                .map(Rc::new);
        }
    }
    values.local.insert(
        name.into(),
        result.or_else(|| defaults.get(name).cloned().flatten()),
    );
}
