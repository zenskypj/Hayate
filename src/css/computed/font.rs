//! CSS Fonts shorthand grammar and serialization. The four optional slots
//! preceding the size are unordered. "normal" occupies an otherwise empty
//! slot, so assigning one before reading the other tokens is ambiguous.
use super::{
    Component, ComputedStyle, Token, Units, ident,
    math_serialization::{math, number, raw},
    non_space, typography,
    values::{Numeric, numeric},
};
use crate::css::{Tokenizer, syntax};

pub(in crate::css) const VARIANT: &[&str] = &[
    "font-variant-ligatures",
    "font-variant-caps",
    "font-variant-alternates",
    "font-variant-numeric",
    "font-variant-east-asian",
    "font-variant-position",
    "font-variant-emoji",
];

pub(in crate::css) const LONGHANDS: &[&str] = &[
    "font-style",
    "font-weight",
    "font-width",
    "font-size",
    "line-height",
    "font-family",
    VARIANT[0],
    VARIANT[1],
    VARIANT[2],
    VARIANT[3],
    VARIANT[4],
    VARIANT[5],
    VARIANT[6],
    "font-size-adjust",
    "font-kerning",
    "font-optical-sizing",
    "font-feature-settings",
    "font-variation-settings",
    "font-language-override",
    "font-palette",
];
const RESET: &[&str] = &[
    "none", "auto", "auto", "normal", "normal", "normal", "normal",
];

const WIDTHS: &[(&str, &str)] = &[
    ("ultra-condensed", "50%"),
    ("extra-condensed", "62.5%"),
    ("condensed", "75%"),
    ("semi-condensed", "87.5%"),
    ("normal", "100%"),
    ("semi-expanded", "112.5%"),
    ("expanded", "125%"),
    ("extra-expanded", "150%"),
    ("ultra-expanded", "200%"),
];

fn keyword(v: &Component) -> Option<String> {
    ident(v).map(str::to_ascii_lowercase)
}
fn function(v: &Component) -> bool {
    matches!(v, Component::Function { .. })
}
fn ident_value(word: &str) -> Vec<Component> {
    vec![Component::Token(Token::Ident(word.into()))]
}

fn reserved(word: &str) -> bool {
    matches!(
        word,
        "initial" | "inherit" | "unset" | "default" | "revert" | "revert-layer" | "revert-rule"
    )
}
pub(in crate::css) fn generic(word: &str) -> bool {
    matches!(
        word,
        "serif"
            | "sans-serif"
            | "monospace"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
            | "ui-rounded"
            | "math"
            | "emoji"
            | "fangsong"
    )
}

// Preserve quotes around strings which would acquire a different meaning as
// a sequence of identifiers. The platform font lookup takes unquoted names.
pub(in crate::css) fn family(input: &[Component]) -> Option<(String, String)> {
    let mut paint = Vec::new();
    let mut css = Vec::new();
    for group in input.split(|t| matches!(t, Component::Token(Token::Comma))) {
        let values = non_space(group);
        if let [string @ Component::Token(Token::String(name))] = values.as_slice() {
            paint.push(name.replace(['\0', ','], " "));
            let printable = !name.is_empty()
                && name.split(' ').all(|word| {
                    let mut tokens = Tokenizer::new(word);
                    matches!(tokens.next(), Some(Token::Ident(id)) if id == word)
                        && tokens.next().is_none()
                        && !generic(&word.to_ascii_lowercase())
                        && !reserved(&word.to_ascii_lowercase())
                });
            css.push(if printable { name.clone() } else { raw(string) });
        } else {
            if values.is_empty() {
                return None;
            }
            let mut words = Vec::new();
            let mut names = Vec::new();
            for value in &values {
                let text = ident(value)?;
                let lower = text.to_ascii_lowercase();
                if generic(&lower) {
                    if values.len() != 1 {
                        return None;
                    }
                    words.push(lower.clone());
                    names.push(lower);
                } else {
                    if values.len() == 1 && reserved(&lower) {
                        return None;
                    }
                    words.push(text.to_owned());
                    names.push(raw(value));
                }
            }
            paint.push(words.join(" "));
            css.push(names.join(" "));
        }
    }
    let paint = paint.join(", ");
    (paint.len() <= 4096).then(|| (paint, css.join(", ")))
}

fn style(values: &[&Component], computed: Option<Units>) -> Option<String> {
    match values {
        [one] => {
            let name = keyword(one)?;
            matches!(name.as_str(), "normal" | "italic" | "oblique").then_some(name)
        }
        [word, angle] if ident(word)?.eq_ignore_ascii_case("oblique") => {
            if let Some(units) = computed {
                let Numeric::Angle(deg) = numeric(angle, units)? else {
                    return None;
                };
                if !function(angle) && !(-90.0..=90.0).contains(&deg) {
                    return None;
                }
                let value = deg.clamp(-90.0, 90.0);
                return Some(if value == 0.0 {
                    "normal".into()
                } else {
                    format!("oblique {}deg", number(value))
                });
            }
            if function(angle) {
                return Some(format!("oblique {}", math(angle)));
            }
            let Component::Token(Token::Dimension(n, unit)) = angle else {
                return None;
            };
            Some(if n.value == 0.0 {
                "normal".into()
            } else {
                format!("oblique {}{}", number(n.value), unit.to_ascii_lowercase())
            })
        }
        _ => None,
    }
}

fn weight(value: &Component, units: Units, parent: f64) -> Option<f64> {
    if let Some(word) = keyword(value) {
        return match word.as_str() {
            "normal" => Some(400.0),
            "bold" => Some(700.0),
            "bolder" => Some(if parent < 350.0 {
                400.0
            } else if parent < 550.0 {
                700.0
            } else {
                parent.max(900.0)
            }),
            "lighter" => Some(if parent < 550.0 {
                parent.min(100.0)
            } else if parent < 750.0 {
                400.0
            } else {
                700.0
            }),
            _ => None,
        };
    }
    let Numeric::Scalar(n) = numeric(value, units)? else {
        return None;
    };
    (function(value) || (1.0..=1000.0).contains(&n)).then(|| n.clamp(1.0, 1000.0))
}

fn width(value: &Component, units: Units) -> Option<String> {
    if let Some(word) = keyword(value) {
        return WIDTHS
            .iter()
            .find(|(name, _)| word == *name)
            .map(|(_, p)| (*p).into());
    }
    let Numeric::Percentage(p) = numeric(value, units)? else {
        return None;
    };
    (function(value) || p >= 0.0).then(|| format!("{}%", number(p.max(0.0) * 100.0)))
}

fn adjust(values: &[&Component], units: Option<Units>) -> Option<String> {
    let (basis, factor) = match values {
        [one] if ident(one).is_some_and(|s| s.eq_ignore_ascii_case("none")) => {
            return Some("none".into());
        }
        [one] => (String::from("ex-height"), *one),
        [name, n] => (keyword(name)?, *n),
        _ => return None,
    };
    if !matches!(
        basis.as_str(),
        "ex-height" | "cap-height" | "ch-width" | "ic-width" | "ic-height"
    ) {
        return None;
    }
    let value = if ident(factor).is_some_and(|s| s.eq_ignore_ascii_case("from-font")) {
        String::from("from-font")
    } else if let Some(units) = units {
        if ident(factor).is_some() {
            return None;
        }
        let Numeric::Scalar(n) = numeric(factor, units)? else {
            return None;
        };
        if n < 0.0 && !function(factor) {
            return None;
        }
        number(n.max(0.0))
    } else if function(factor) {
        math(factor)
    } else {
        raw(factor)
    };
    Some(if basis == "ex-height" {
        value
    } else {
        format!("{basis} {value}")
    })
}

pub(in crate::css) fn specified(name: &str, input: &[Component]) -> Option<String> {
    let values = non_space(input);
    match name {
        "font-family" => Some(family(input)?.1),
        "font-style" => style(&values, None),
        "font-width" | "font-weight" | "font-stretch" => match values.as_slice() {
            [v] if function(v) => Some(math(v)),
            [v] => keyword(v),
            _ => None,
        },
        "font-size-adjust" => adjust(&values, None),
        _ => None,
    }
}

pub(super) fn apply(
    target: &mut ComputedStyle,
    parent: &ComputedStyle,
    name: &str,
    input: &[Component],
    units: Units,
    wide: Option<&ComputedStyle>,
) -> Option<()> {
    let name = if name == "font-stretch" {
        "font-width"
    } else {
        name
    };
    if let Some(source) = wide {
        match name {
            "font-family" => target.font.family.clone_from(&source.font.family),
            "font-style" => target.font.italic = source.font.italic,
            "font-weight" => target.font.weight = source.font.weight,
            _ => {}
        }
        target
            .typography
            .store(name, source.typography.get(name).map(str::to_owned));
        return Some(());
    }
    let values = non_space(input);
    let precise = match (name, values.as_slice()) {
        ("font-family", _) => {
            let (paint, css) = family(input)?;
            let different = paint != css;
            target.font.family = paint.into();
            different.then_some(css)
        }
        ("font-style", _) => {
            let result = style(&values, Some(units))?;
            target.font.italic = result != "normal";
            result.starts_with("oblique").then_some(result)
        }
        ("font-weight", [v]) => {
            let parent_weight = parent
                .typography
                .get(name)
                .and_then(|s| s.parse().ok())
                .unwrap_or(f64::from(parent.font.weight));
            let weight = weight(v, units, parent_weight)?;
            target.font.weight = weight.round() as i32;
            (weight.fract() != 0.0).then(|| number(weight))
        }
        ("font-width", [v]) => Some(width(v, units)?),
        ("font-size-adjust", _) => Some(adjust(&values, Some(units))?),
        _ => return None,
    };
    target.typography.store(name, precise);
    Some(())
}

// Parse every group independently after assigning tokens, to catch conflicts
// such as two numeric spacing choices even when separated by other groups.
fn variant(values: &[&Component]) -> Option<Vec<Vec<Component>>> {
    let mut groups = vec![Vec::new(); VARIANT.len()];
    if values.is_empty() {
        return None;
    }
    for &value in values {
        if let Some(name) = keyword(value)
            && matches!(name.as_str(), "normal" | "none")
        {
            if values.len() != 1 {
                return None;
            }
            groups[0] = ident_value(&name);
            break;
        }
        let i = VARIANT
            .iter()
            .position(|key| typography::specified(key, std::slice::from_ref(value)).is_some())?;
        if !groups[i].is_empty() {
            groups[i].push(Component::Token(Token::Whitespace));
        }
        groups[i].push(value.clone());
    }
    for (group, &name) in groups.iter_mut().zip(VARIANT) {
        if group.is_empty() {
            *group = ident_value("normal");
        } else {
            typography::specified(name, group)?;
        }
    }
    Some(groups)
}

pub(in crate::css) fn expand(name: &str, input: &[Component]) -> Option<Vec<Vec<Component>>> {
    let values = non_space(input);
    if let [one] = values.as_slice()
        && let Some(word) = keyword(one)
    {
        if reserved(&word) && word != "default" {
            let count = if name == "font" {
                LONGHANDS.len()
            } else {
                VARIANT.len()
            };
            return Some(vec![ident_value(&word); count]);
        }
        // The UA uses its system-ui family for all system font roles.
        if name == "font"
            && matches!(
                word.as_str(),
                "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
            )
        {
            let system = if word == "small-caption" {
                "11px system-ui"
            } else {
                "13px system-ui"
            };
            return expand("font", &syntax::group(system));
        }
    }
    if name == "font-variant" {
        return variant(&values);
    }
    let mut result = vec![ident_value("normal"); 6 + VARIANT.len()];
    let mut seen = [false; 4];
    let mut i = 0;
    let mut slots = 0;
    while let Some(&value) = values.get(i) {
        let key = keyword(value);
        let slot = match key.as_deref() {
            Some("normal") => None,
            Some("italic" | "oblique") => Some(0),
            Some("bold" | "bolder" | "lighter") => Some(1),
            Some(word) if WIDTHS.iter().any(|&(w, _)| word == w) => Some(2),
            Some("small-caps") => Some(3),
            None if matches!(value, Component::Token(Token::Number(n)) if n.value != 0.0) => {
                Some(1)
            }
            None if function(value) && super::number(value).is_some() => Some(1),
            _ => break,
        };
        slots += 1;
        if slots > 4 {
            return None;
        }
        i += 1;
        if let Some(slot) = slot {
            if std::mem::replace(&mut seen[slot], true) {
                return None;
            }
            let index = if slot == 3 { 7 } else { slot };
            result[index] = vec![value.clone()];
            if key.as_deref() == Some("oblique")
                && let Some(&angle) = values.get(i)
                && (super::values::angle(angle).is_some()
                    && !matches!(angle, Component::Token(Token::Number(_))))
            {
                result[index].extend([Component::Token(Token::Whitespace), angle.clone()]);
                i += 1;
            }
        }
    }
    result[3] = vec![(*values.get(i)?).clone()];
    i += 1;
    if let Some(Component::Token(Token::Delim('/'))) = values.get(i) {
        result[4] = vec![(*values.get(i + 1)?).clone()];
        i += 2;
    }
    let rest = values.get(i..)?;
    if rest.is_empty() {
        return None;
    }
    result[5].clear();
    for (j, &v) in rest.iter().enumerate() {
        if j > 0 && !matches!(v, Component::Token(Token::Comma)) {
            result[5].push(Component::Token(Token::Whitespace));
        }
        result[5].push(v.clone());
    }
    result.extend(RESET.iter().map(|s| ident_value(s)));
    Some(result)
}

fn variant_string(parts: &[String]) -> Option<String> {
    if parts[0] == "none" && parts[1..].iter().any(|v| v != "normal") {
        return None;
    }
    let parts: Vec<_> = parts
        .iter()
        .filter(|v| *v != "normal")
        .map(String::as_str)
        .collect();
    Some(if parts.is_empty() {
        "normal".into()
    } else {
        parts.join(" ")
    })
}

pub(in crate::css) fn compose(name: &str, parts: &[String], computed: bool) -> Option<String> {
    if name == "font-variant" {
        return variant_string(parts);
    }
    let end = 6 + VARIANT.len();
    if parts[end..] != *RESET {
        return None;
    }
    let variant = variant_string(&parts[6..end])?;
    if !matches!(variant.as_str(), "normal" | "small-caps") {
        return None;
    }
    let width = if computed {
        WIDTHS.iter().find(|(_, percent)| parts[2] == *percent)?.0
    } else {
        WIDTHS.iter().find(|(name, _)| parts[2] == *name)?.0
    };
    let mut words = Vec::new();
    for word in [parts[0].as_str(), &variant, &parts[1], width] {
        if word != "normal" && !(computed && word == "400") {
            words.push(word);
        }
    }
    words.push(&parts[3]);
    if parts[4] != "normal" {
        words.extend(["/", &parts[4]]);
    }
    words.push(&parts[5]);
    Some(words.join(" "))
}

pub(super) fn serialized(style: &ComputedStyle, name: &str) -> String {
    let keys = if name == "font" { LONGHANDS } else { VARIANT };
    let values: Vec<_> = keys
        .iter()
        .map(|key| style.serialized(key).unwrap_or_default())
        .collect();
    compose(name, &values, true).unwrap_or_default()
}

pub(super) fn resolve_metrics(style: &mut ComputedStyle) {
    let Some(value) = style.typography.get("font-size-adjust") else {
        return;
    };
    let Some(prefix) = value.strip_suffix("from-font") else {
        return;
    };
    let metric = if prefix.is_empty() {
        "ex-height"
    } else {
        prefix.trim()
    };
    if let Some(fonts) = style
        .font
        .web_context
        .and_then(crate::fonts::WebFonts::lookup)
        && let Some(aspect) = fonts.aspect(&style.font, metric)
    {
        let result = format!("{prefix}{}", number(aspect));
        style.typography.store("font-size-adjust", Some(result));
    }
}
