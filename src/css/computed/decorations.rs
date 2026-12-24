//! Shared grammars for the declaration block and computed style. Shorthand
//! expansion preserves units and functions until the element's units are known.
use super::{Component, Token, Units, ident, math_serialization as math, non_space, serialized};
use crate::css::syntax;

pub(in crate::css) fn longhands(name: &str) -> &'static [&'static str] {
    match name {
        "vertical-align" | "text-decoration" | "text-emphasis" | "outline" | "column-rule"
        | "columns" | "list-style" | "border-image" => crate::css::cssom::group(name),
        _ => &[],
    }
}

fn defaults(name: &str) -> &'static [&'static str] {
    match name {
        "vertical-align" => &["auto", "baseline", "0px"],
        "outline" | "column-rule" => &["medium", "none", "currentcolor"],
        "text-decoration" => &["none", "auto", "solid", "currentcolor"],
        "text-emphasis" => &["none", "currentcolor"],
        "list-style" => &["outside", "none", "disc"],
        "columns" => &["auto", "auto", "auto"],
        _ => &[],
    }
}

pub(in crate::css) fn compose(name: &str, values: &[String]) -> String {
    if name == "border-image" {
        return super::borders::compose(name, values).unwrap_or_default();
    }
    if name == "list-style" && matches!(values[2].as_str(), "outside" | "inside") {
        return values
            .iter()
            .filter(|s| *s != "none")
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
    }
    let default = defaults(name);
    let mut parts = vec![];
    for (i, value) in values.iter().enumerate() {
        if value == default[i] {
            continue;
        }
        if name == "columns" && i == 2 {
            if parts.is_empty() {
                parts.push("auto");
            }
            parts.push("/");
        }
        parts.push(value);
    }
    if parts.is_empty() {
        if name == "vertical-align" {
            "baseline".into()
        } else {
            default[0].into()
        }
    } else {
        parts.join(" ")
    }
}

pub(in crate::css) fn expand(name: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    if name == "border-image" {
        return super::borders::expand(name, input);
    }
    let names = longhands(name);
    let values = non_space(input);
    if values.is_empty() {
        return None;
    }
    if matches!(values.as_slice(), [v] if ident(v).is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "initial"|"inherit"|"unset"|"revert"|"revert-layer")))
    {
        return Some(vec![input.to_vec(); names.len()]);
    }
    let mut result: Vec<_> = defaults(name).iter().map(|v| syntax::group(v)).collect();
    let units = super::validation_units();
    if name == "list-style" {
        return super::markers::expand(&values);
    }
    if name == "vertical-align" {
        let mut seen = [false; 3];
        for &v in &values {
            let word = ident(v).map(str::to_ascii_lowercase);
            let i = match word.as_deref() {
                Some("first" | "last") => 0,
                Some("auto") => return None,
                _ if super::keywords::specified("alignment-baseline", std::slice::from_ref(v))
                    .is_some() =>
                {
                    1
                }
                _ => {
                    extra("baseline-shift", std::slice::from_ref(v), None)?;
                    2
                }
            };
            if seen[i] {
                return None;
            }
            seen[i] = true;
            result[i] = vec![v.clone()];
        }
        return Some(result);
    }
    if name == "columns" {
        let mut parts = values.split(|v| matches!(v, Component::Token(Token::Delim('/'))));
        let pair = parts.next()?;
        super::columns(pair, units)?;
        for v in pair {
            if ident(v).is_some() {
                continue;
            }
            let i = usize::from(super::column_count(v).is_some());
            result[i] = vec![(*v).clone()];
        }
        if let Some([height]) = parts.next() {
            let h = std::slice::from_ref(*height);
            extra("column-height", h, Some(units))?;
            result[2] = h.to_vec();
        } else if pair.len() != values.len() {
            return None;
        }
        return parts.next().is_none().then_some(result);
    }
    let mut seen = [false; 4];
    let mut i = 0;
    while i < values.len() {
        let v = values[i];
        let single = std::slice::from_ref(v);
        let mut part = single.to_vec();
        let slot = if matches!(name, "outline" | "column-rule")
            && super::border_width(v, units).is_some()
        {
            0
        } else if name == "text-decoration"
            && extra("text-decoration-thickness", single, Some(units)).is_some()
        {
            1
        } else if name != "text-emphasis"
            && super::typography::specified(names[names.len() - 2], single).is_some()
        {
            names.len() - 2
        } else if super::border_color(v, super::Color::BLACK).is_some() {
            names.len() - 1
        } else if matches!(name, "text-decoration" | "text-emphasis") {
            let mut end = i + 1;
            while end < values.len()
                && (end - i) < 4
                && super::typography::specified(names[0], std::slice::from_ref(values[end]))
                    .is_some()
            {
                part.push(Component::Token(Token::Whitespace));
                part.push(values[end].clone());
                end += 1;
            }
            super::typography::specified(names[0], &part)?;
            i = end - 1;
            0
        } else {
            return None;
        };
        if std::mem::replace(&mut seen[slot], true) {
            return None;
        }
        result[slot] = part;
        i += 1;
    }
    Some(result)
}

pub(super) fn inherited(name: &str) -> Option<bool> {
    if super::borders::IMAGE.contains(&name) {
        return Some(false);
    }
    Some(match name {
        "list-style-type"
        | "list-style-image"
        | "orphans"
        | "widows"
        | "text-emphasis-style"
        | "text-underline-offset" => true,
        "baseline-shift"
        | "column-rule-width"
        | "outline-width"
        | "outline-offset"
        | "column-height"
        | "counter-increment"
        | "counter-reset"
        | "counter-set"
        | "text-decoration-inset"
        | "text-decoration-thickness" => false,
        _ => return None,
    })
}

fn integer(v: &Component, units: Option<Units>, positive: bool) -> Option<String> {
    match v {
        Component::Token(Token::Number(n)) if n.integer && (!positive || n.value >= 1.) => {
            Some(math::number(n.value))
        }
        Component::Function { .. } => {
            let super::Numeric::Scalar(n) =
                super::numeric(v, units.unwrap_or_else(super::validation_units))?
            else {
                return None;
            };
            if units.is_none() {
                return Some(math::math(v));
            }
            let n = (n + 0.5).floor();
            Some(math::number(if positive { n.max(1.) } else { n }))
        }
        _ => None,
    }
}

fn counter(name: &str, values: &[&Component], units: Option<Units>) -> Option<String> {
    let mut output = Vec::new();
    let mut it = values.iter().copied().peekable();
    while let Some(v) = it.next() {
        let reversed = matches!(v,Component::Function{name:n,..} if name=="counter-reset" && n.eq_ignore_ascii_case("reversed"));
        let id = if let Component::Function { arguments, .. } = v {
            if !reversed {
                return None;
            }
            let args = non_space(arguments);
            if args.len() != 1 {
                return None;
            }
            args[0]
        } else {
            v
        };
        let word = ident(id)?.to_ascii_lowercase();
        if word == "none" && values.len() == 1 && !reversed {
            return Some(word);
        }
        if matches!(
            word.as_str(),
            "none" | "initial" | "inherit" | "unset" | "default" | "revert" | "revert-layer"
        ) {
            return None;
        }
        let id = math::raw(id);
        output.push(if reversed {
            format!("reversed({id})")
        } else {
            id
        });
        if let Some(n) = it.peek().and_then(|v| integer(v, units, false)) {
            it.next();
            output.push(n);
        } else if !reversed {
            output.push(
                if name == "counter-increment" {
                    "1"
                } else {
                    "0"
                }
                .into(),
            )
        }
    }
    (!output.is_empty()).then(|| output.join(" "))
}

pub(super) fn extra(name: &str, input: &[Component], units: Option<Units>) -> Option<String> {
    let values = non_space(input);
    if super::borders::IMAGE.contains(&name) {
        return super::borders::value(name, input, units);
    }
    if name == "baseline-shift" {
        let [v] = values.as_slice() else { return None };
        if let Some(word) = ident(v) {
            let word = word.to_ascii_lowercase();
            return matches!(word.as_str(), "sub" | "super" | "top" | "center" | "bottom")
                .then_some(word);
        }
        let offset = super::length(v, units.unwrap_or_else(super::validation_units))?;
        return Some(if units.is_some() {
            serialized::length(offset)
        } else {
            specified_length(v)
        });
    }
    if matches!(name, "list-style-type" | "list-style-image") {
        let [v] = values.as_slice() else { return None };
        return if name == "list-style-type" {
            super::markers::kind(v)
        } else {
            super::markers::image(v)
        };
    }
    if name.starts_with("counter-") {
        return counter(name, &values, units);
    }
    if name == "text-emphasis-style" {
        if matches!(values.as_slice(), [Component::Token(Token::String(_))]) {
            return Some(math::raw(values[0]));
        }
        let mut shape = None;
        let mut fill = None;
        for v in &values {
            let s = ident(v)?.to_ascii_lowercase();
            match s.as_str() {
                "none" if values.len() == 1 => return Some(s),
                "open" | "filled" if fill.is_none() => fill = Some(s),
                "dot" | "circle" | "triangle" | "double-circle" | "sesame" if shape.is_none() => {
                    shape = Some(s)
                }
                _ => return None,
            }
        }
        return match (fill, shape) {
            (Some(f), Some(s)) if f == "open" => Some(format!("open {s}")),
            (_, Some(s)) => Some(s),
            (f, None) => f,
        };
    }
    let first = *values.first()?;
    if values.len() > 1 && (name != "text-decoration-inset" || values.len() != 2) {
        return None;
    }
    if matches!(name, "orphans" | "widows") {
        return integer(first, units, true);
    }
    if let Some(word) = ident(first) {
        let word = word.to_ascii_lowercase();
        if name == "outline-offset" && word == "inset" {
            return Some(word);
        }
        if values.len() == 1
            && (word == "auto"
                && matches!(
                    name,
                    "column-height"
                        | "text-decoration-inset"
                        | "text-decoration-thickness"
                        | "text-underline-offset"
                )
                || word == "from-font" && name == "text-decoration-thickness")
        {
            return Some(word);
        }
    }
    let mut result = Vec::new();
    for v in values {
        let u = units.unwrap_or_else(super::validation_units);
        let width = matches!(name, "outline-width" | "column-rule-width");
        let mut length = if width {
            super::border_width(v, u)?
        } else if name == "column-height" {
            super::column_width(v, u)?
        } else {
            super::length(v, u)?
        };
        if name == "outline-offset"
            && (length.percent != 0. || matches!(v, Component::Token(Token::Percentage(_))))
        {
            return None;
        }
        if width && length.pixels > 0. {
            length.pixels = length.pixels.floor().max(1.);
        }
        let text = if units.is_some() {
            serialized::length(length)
        } else {
            specified_length(v)
        };
        if result.last() != Some(&text) {
            result.push(text)
        }
    }
    Some(result.join(" "))
}

impl super::ComputedStyle {
    /// The outline to paint, if any.
    pub(crate) fn outline(&self) -> Option<super::Outline> {
        let get = |name| self.typography.get(name);
        let style = match get("outline-style")? {
            "none" | "hidden" => return None,
            "auto" => None,
            name => super::BorderStyle::parse(&Component::Token(Token::Ident(name.into()))),
        };
        let pixels = |name, initial| {
            get(name).map_or(initial, |value| {
                value.trim_end_matches("px").parse().unwrap_or(initial)
            })
        };
        let width: f64 = pixels("outline-width", 3.0);
        if width <= 0.0 || !self.visible {
            return None;
        }
        let color = match get("outline-color") {
            None | Some("auto") if style.is_none() => {
                if self.color_scheme.is_dark() {
                    super::Color(153, 200, 255, 255)
                } else {
                    super::Color(0, 95, 204, 255)
                }
            }
            None | Some("auto" | "currentcolor") => self.color,
            Some(color) => super::canvas_color(color).unwrap_or(self.color),
        };
        Some(super::Outline {
            width: if style.is_none() { 2.0 } else { width },
            offset: pixels("outline-offset", 0.0),
            color,
            style,
        })
    }
}

pub(in crate::css) fn specified_length(v: &Component) -> String {
    match v {
        Component::Token(Token::Number(n)) if n.value == 0. => "0px".into(),
        Component::Function { name, arguments } if name.eq_ignore_ascii_case("calc") => {
            let parts = non_space(arguments);
            match parts.as_slice() {
                [
                    Component::Token(Token::Dimension(a, u)),
                    Component::Token(Token::Delim(op @ ('+' | '-'))),
                    b,
                ] => {
                    let (n, unit) = match b {
                        Component::Token(Token::Percentage(b)) => (b.value, "%"),
                        Component::Token(Token::Dimension(b, w)) if w < u => (b.value, w.as_str()),
                        _ => return math::raw(v),
                    };
                    let x = if *op == '-' { -n } else { n };
                    format!(
                        "calc({}{} {} {}{})",
                        math::number(x),
                        unit,
                        if a.value < 0. { "-" } else { "+" },
                        math::number(a.value.abs()),
                        u
                    )
                }
                [
                    Component::Token(Token::Dimension(a, u)),
                    Component::Token(Token::Delim('/')),
                    Component::Token(Token::Number(n)),
                ] if n.value != 0. => format!("calc({}{u})", math::number(a.value / n.value)),
                _ => math::raw(v),
            }
        }
        _ => math::raw(v),
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
    Wavy,
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Decoration {
    pub overline: bool,
    pub color: Option<super::Color>,
    pub thickness: Option<f64>,
    pub offset: Option<f64>,
    pub style: LineStyle,
}

impl super::ComputedStyle {
    pub(super) fn resolve_decoration(&mut self) {
        let Some(lines) = self.typography.get("text-decoration-line") else {
            return;
        };
        let resolve = |name| {
            let text = self.typography.get(name)?;
            let units = super::validation_units();
            let value = super::length(&syntax::group(text).pop()?, units)?;
            Some(value.resolve(self.font.size))
        };
        self.decoration = Decoration {
            overline: lines.split_ascii_whitespace().any(|s| s == "overline"),
            color: self
                .typography
                .get("text-decoration-color")
                .filter(|s| *s != "currentcolor")
                .and_then(super::canvas_color),
            thickness: resolve("text-decoration-thickness"),
            offset: resolve("text-underline-offset"),
            style: match self.typography.get("text-decoration-style") {
                Some("dashed") => LineStyle::Dashed,
                Some("dotted") => LineStyle::Dotted,
                Some("double") => LineStyle::Double,
                Some("wavy") => LineStyle::Wavy,
                _ => LineStyle::Solid,
            },
        }
    }
}
