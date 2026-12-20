use std::sync::atomic::{AtomicBool, Ordering};

use super::{Component, Token, Viewport, syntax::group};

static PREFERS_DARK: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_prefers_dark(value: bool) {
    PREFERS_DARK.store(value, Ordering::Relaxed);
}

pub(super) fn prefers_dark() -> bool {
    PREFERS_DARK.load(Ordering::Relaxed)
}

pub(super) fn prefers_reduced_motion() -> bool {
    static REDUCED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REDUCED.get_or_init(|| {
        std::env::var("KAZE_REDUCED_MOTION")
            .is_ok_and(|value| matches!(value.as_str(), "1" | "true" | "reduce"))
    })
}

#[derive(Debug)]
pub(crate) struct MediaQueries(Vec<Query>);

#[derive(Debug)]
struct Query {
    condition: Condition,
    text: String,
}

#[derive(Debug)]
enum Condition {
    Constant(Option<bool>),
    Not(Box<Condition>),
    Group { terms: Vec<Condition>, all: bool },
    Feature(Feature, Vec<(Comparison, Quantity)>),
    Discrete(Discrete, bool),
    Orientation(bool),
}

#[derive(Clone, Copy, Debug)]
enum Discrete {
    PrefersColorScheme,
    PrefersReducedMotion,
    PrefersContrast,
    Hover,
    Pointer,
    CoarsePointer,
    Scripting,
}

impl Discrete {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "prefers-color-scheme" => Some(Self::PrefersColorScheme),
            "prefers-reduced-motion" => Some(Self::PrefersReducedMotion),
            "prefers-contrast" => Some(Self::PrefersContrast),
            "hover" | "any-hover" => Some(Self::Hover),
            "pointer" | "any-pointer" => Some(Self::Pointer),
            "scripting" => Some(Self::Scripting),
            _ => None,
        }
    }

    fn parse_value(self, word: &str) -> Option<bool> {
        let value = match (self, word) {
            (Self::PrefersColorScheme, "light") => false,
            (Self::PrefersColorScheme, "dark") => true,
            (Self::PrefersReducedMotion, "no-preference") => false,
            (Self::PrefersReducedMotion, "reduce") => true,
            (Self::PrefersContrast, "no-preference") => false,
            (Self::PrefersContrast, "more" | "less" | "custom") => true,
            (Self::Hover, "none") => false,
            (Self::Hover, "hover") => true,
            (Self::Pointer, "none") => false,

            (Self::Scripting, "none") => false,
            (Self::Scripting, "enabled") => true,
            _ => return None,
        };
        Some(value)
    }

    fn resolve(self, dark: bool) -> bool {
        match self {
            Self::PrefersColorScheme => dark,
            Self::PrefersReducedMotion => prefers_reduced_motion(),
            Self::PrefersContrast => false,
            Self::Hover => !touch_input(),
            Self::CoarsePointer => touch_input(),
            Self::Pointer | Self::Scripting => true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Feature {
    Width,
    Height,
    Ratio,
    Resolution,
    PixelRatio,
}

#[derive(Clone, Copy, Debug)]
enum Comparison {
    Less,
    AtMost,
    Equal,
    AtLeast,
    Greater,
}

#[derive(Debug)]
enum Quantity {
    Fixed(f64),
    Relative(f64, Feature),
    Calculation(Component),
}

impl MediaQueries {
    pub(crate) fn parse(source: &str) -> Self {
        Self::from_components(&group(source))
    }

    fn from_components(components: &[Component]) -> Self {
        if components.iter().all(whitespace) {
            return Self(Vec::new());
        }
        Self(
            components
                .split(|part| matches!(part, Component::Token(Token::Comma)))
                .map(|query| {
                    let parts = query
                        .iter()
                        .filter(|part| !whitespace(part))
                        .collect::<Vec<_>>();
                    parse_query(&parts).unwrap_or_else(|| Query {
                        condition: Condition::Constant(Some(false)),
                        text: "not all".into(),
                    })
                })
                .collect(),
        )
    }

    pub(crate) fn matches(&self, viewport: Viewport) -> bool {
        self.matches_with_color_scheme(viewport, prefers_dark())
    }

    fn matches_with_color_scheme(&self, viewport: Viewport, dark: bool) -> bool {
        self.0.is_empty()
            || self
                .0
                .iter()
                .any(|query| query.condition.evaluate(viewport, dark) == Some(true))
    }

    pub(crate) fn serialized(&self) -> String {
        self.0
            .iter()
            .map(|query| query.text.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(super) fn media_matches(prelude: &[Component], viewport: Viewport) -> bool {
    MediaQueries::from_components(prelude).matches(viewport)
}

pub(crate) fn image_source_size(source: &str, viewport: Viewport) -> f64 {
    let components = group(source);
    for part in components.split(|item| matches!(item, Component::Token(Token::Comma))) {
        let Some(index) = part.iter().rposition(|value| !whitespace(value)) else {
            continue;
        };
        if let Some(width) = super::computed::media_length(&part[index], viewport)
            && width > 0.0
            && media_matches(&part[..index], viewport)
        {
            return width;
        }
    }
    viewport.width
}

impl Condition {
    fn evaluate(&self, viewport: Viewport, dark: bool) -> Option<bool> {
        match self {
            Self::Constant(value) => *value,
            Self::Not(condition) => condition.evaluate(viewport, dark).map(|value| !value),
            Self::Group { terms, all } => {
                let mut unknown = false;
                for term in terms {
                    match term.evaluate(viewport, dark) {
                        Some(result) if result != *all => return Some(result),
                        Some(_) => (),
                        None => unknown = true,
                    }
                }
                (!unknown).then_some(*all)
            }
            Self::Feature(feature, comparisons) => {
                let value = feature.value(viewport);
                Some(if comparisons.is_empty() {
                    value > 0.0
                } else {
                    comparisons
                        .iter()
                        .all(|(operator, target)| operator.compare(value, target.value(viewport)))
                })
            }
            Self::Discrete(feature, requested) => Some(feature.resolve(dark) == *requested),
            Self::Orientation(landscape) => Some((viewport.width > viewport.height) == *landscape),
        }
    }
}

impl Feature {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "resolution" => Some(Self::Resolution),
            "-webkit-device-pixel-ratio" => Some(Self::PixelRatio),
            "width" | "device-width" => Some(Self::Width),
            "height" | "device-height" => Some(Self::Height),
            "aspect-ratio" | "device-aspect-ratio" => Some(Self::Ratio),
            _ => None,
        }
    }

    fn value(self, viewport: Viewport) -> f64 {
        match self {
            Self::Resolution | Self::PixelRatio => device_pixel_ratio(),
            Self::Width => viewport.width,
            Self::Height => viewport.height,
            Self::Ratio => viewport.width / viewport.height,
        }
    }
}

impl Comparison {
    fn compare(self, a: f64, b: f64) -> bool {
        match self {
            Self::Less => a < b,
            Self::AtMost => a <= b,
            Self::Equal => a == b,
            Self::AtLeast => a >= b,
            Self::Greater => a > b,
        }
    }

    fn reverse(self) -> Self {
        match self {
            Self::Less => Self::Greater,
            Self::AtMost => Self::AtLeast,
            Self::Equal => Self::Equal,
            Self::AtLeast => Self::AtMost,
            Self::Greater => Self::Less,
        }
    }

    fn parse(tokens: &[&Component]) -> Option<(Self, &'static str, usize)> {
        let Component::Token(Token::Delim(operator)) = *tokens.first()? else {
            return None;
        };
        let equal = matches!(tokens.get(1), Some(Component::Token(Token::Delim('='))));
        match (operator, equal) {
            ('<', false) => Some((Self::Less, "<", 1)),
            ('<', true) => Some((Self::AtMost, "<=", 2)),
            ('>', false) => Some((Self::Greater, ">", 1)),
            ('>', true) => Some((Self::AtLeast, ">=", 2)),
            ('=', false) => Some((Self::Equal, "=", 1)),
            _ => None,
        }
    }
}

impl Quantity {
    fn value(&self, viewport: Viewport) -> f64 {
        match self {
            Self::Fixed(value) => *value,
            Self::Relative(percent, axis) => percent * axis.value(viewport) / 100.0,
            Self::Calculation(value) => {
                super::computed::media_length(value, viewport).unwrap_or(f64::NAN)
            }
        }
    }
}

pub(crate) fn device_pixel_ratio() -> f64 {
    #[cfg(target_os = "android")]
    {
        crate::android::density()
    }
    #[cfg(not(target_os = "android"))]
    {
        1.0
    }
}

fn touch_input() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::android::touch_input()
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

fn whitespace(part: &Component) -> bool {
    matches!(part, Component::Token(Token::Whitespace))
}

fn ident(part: &Component) -> Option<String> {
    match part {
        Component::Token(Token::Ident(name)) => Some(name.to_ascii_lowercase()),
        _ => None,
    }
}

fn parse_query(parts: &[&Component]) -> Option<Query> {
    let first = ident(parts.first()?);
    let modifier = first
        .as_deref()
        .filter(|word| matches!(*word, "not" | "only"));
    let start = usize::from(modifier.is_some());
    if let Some(kind) = parts.get(start).and_then(|part| ident(part)) {
        if matches!(kind.as_str(), "not" | "only" | "and" | "or") {
            return None;
        }
        let negated = modifier == Some("not");
        let mut condition = Condition::Constant(Some(matches!(kind.as_str(), "all" | "screen")));
        let mut text = if negated {
            format!("not {kind}")
        } else {
            kind.clone()
        };
        if let [and, tail @ ..] = &parts[start + 1..] {
            if ident(and).as_deref() != Some("and") {
                return None;
            }
            let right = parse_condition(tail, false)?;
            condition = Condition::Group {
                terms: vec![condition, right.condition],
                all: true,
            };
            if kind == "all" && !negated {
                text = right.text;
            } else {
                text.push_str(" and ");
                text.push_str(&right.text);
            }
        }
        if negated {
            condition = Condition::Not(Box::new(condition));
        }
        Some(Query { condition, text })
    } else {
        parse_condition(parts, true)
    }
}

fn parse_condition(parts: &[&Component], allow_or: bool) -> Option<Query> {
    match parts {
        [part] => parse_term(part),
        [not, part] if ident(not).as_deref() == Some("not") => {
            let query = parse_term(part)?;
            Some(Query {
                condition: Condition::Not(Box::new(query.condition)),
                text: format!("not {}", query.text),
            })
        }
        [first, op, tail @ ..] => {
            let keyword = ident(op)?;
            let all = match keyword.as_str() {
                "and" => true,
                "or" if allow_or => false,
                _ => return None,
            };
            let first = parse_term(first)?;
            let mut text = first.text;
            let mut terms = vec![first.condition];
            let mut part = *tail.first()?;
            let mut rest = &tail[1..];
            loop {
                let query = parse_term(part)?;
                text.push(' ');
                text.push_str(&keyword);
                text.push(' ');
                text.push_str(&query.text);
                terms.push(query.condition);
                if rest.is_empty() {
                    break;
                }
                let [op, next, after @ ..] = rest else {
                    return None;
                };
                if ident(op).as_deref() != Some(&keyword) {
                    return None;
                }
                part = next;
                rest = after;
            }
            Some(Query {
                condition: Condition::Group { terms, all },
                text,
            })
        }
        _ => None,
    }
}

fn parse_term(part: &Component) -> Option<Query> {
    if let Component::Block { open: '(', values } = part {
        let parts = values
            .iter()
            .filter(|part| !whitespace(part))
            .collect::<Vec<_>>();
        if let Some(query) = parse_feature(&parts).or_else(|| parse_condition(&parts, true)) {
            return Some(Query {
                condition: query.condition,
                text: format!("({})", query.text),
            });
        }
    } else if !matches!(part, Component::Function { .. }) {
        return None;
    }
    let text = super::computed::serialize_components(std::slice::from_ref(part));
    Some(Query {
        condition: Condition::Constant(None),
        text,
    })
}

fn parse_feature(parts: &[&Component]) -> Option<Query> {
    match parts {
        [name] => {
            let name = ident(name)?;
            if let Some(feature @ (Discrete::Hover | Discrete::Pointer)) = Discrete::parse(&name) {
                return Some(Query {
                    condition: Condition::Discrete(feature, true),
                    text: name,
                });
            }
            if name == "orientation" {
                return Some(Query {
                    condition: Condition::Constant(Some(true)),
                    text: name,
                });
            }
            Some(Query {
                condition: Condition::Feature(Feature::parse(&name)?, Vec::new()),
                text: name,
            })
        }
        [name, Component::Token(Token::Colon), value @ ..] => {
            let name = ident(name)?;
            if name == "orientation" {
                let [value] = value else { return None };
                let orientation = ident(value)?;
                let landscape = match orientation.as_str() {
                    "landscape" => true,
                    "portrait" => false,
                    _ => return None,
                };
                return Some(Query {
                    condition: Condition::Orientation(landscape),
                    text: format!("{name}: {orientation}"),
                });
            }
            if let Some(discrete) = Discrete::parse(&name) {
                let [value] = value else { return None };
                let word = ident(value)?;
                let (discrete, requested) = match (discrete, word.as_str()) {
                    (Discrete::Pointer, "coarse") => (Discrete::CoarsePointer, true),
                    (Discrete::Pointer, "fine") => (Discrete::CoarsePointer, false),
                    _ => (discrete, discrete.parse_value(&word)?),
                };
                return Some(Query {
                    condition: Condition::Discrete(discrete, requested),
                    text: format!("{name}: {word}"),
                });
            }
            let (feature, comparison) = if name == "-webkit-min-device-pixel-ratio" {
                (Feature::PixelRatio, Comparison::AtLeast)
            } else if name == "-webkit-max-device-pixel-ratio" {
                (Feature::PixelRatio, Comparison::AtMost)
            } else if let Some(base) = name.strip_prefix("min-") {
                (Feature::parse(base)?, Comparison::AtLeast)
            } else if let Some(base) = name.strip_prefix("max-") {
                (Feature::parse(base)?, Comparison::AtMost)
            } else {
                (Feature::parse(&name)?, Comparison::Equal)
            };
            let (target, value_text, used) = quantity(value, feature)?;
            (used == value.len()).then(|| Query {
                condition: Condition::Feature(feature, vec![(comparison, target)]),
                text: format!("{name}: {value_text}"),
            })
        }
        _ => parse_range(parts),
    }
}

fn parse_range(parts: &[&Component]) -> Option<Query> {
    let (index, name, feature) = parts.iter().enumerate().find_map(|(index, part)| {
        let name = ident(part)?;
        let feature = Feature::parse(&name)?;
        Some((index, name, feature))
    })?;
    let mut comparisons = Vec::new();
    let mut text = name;
    if index > 0 {
        let (target, spelling, used) = quantity(&parts[..index], feature)?;
        let (operator, symbol, size) = Comparison::parse(&parts[used..index])?;
        if used + size != index {
            return None;
        }
        comparisons.push((operator.reverse(), target));
        text = format!("{spelling} {symbol} {text}");
    }
    if index + 1 < parts.len() {
        let (operator, symbol, size) = Comparison::parse(&parts[index + 1..])?;
        let rest = &parts[index + 1 + size..];
        let (target, spelling, used) = quantity(rest, feature)?;
        if used != rest.len() {
            return None;
        }
        if let Some((first, _)) = comparisons.first()
            && !matches!(
                (first, operator),
                (
                    Comparison::AtLeast | Comparison::Greater,
                    Comparison::AtMost | Comparison::Less
                ) | (
                    Comparison::AtMost | Comparison::Less,
                    Comparison::AtLeast | Comparison::Greater
                )
            )
        {
            return None;
        }
        comparisons.push((operator, target));
        text = format!("{text} {symbol} {spelling}");
    }
    Some(Query {
        condition: Condition::Feature(feature, comparisons),
        text,
    })
}

fn quantity(parts: &[&Component], feature: Feature) -> Option<(Quantity, String, usize)> {
    let number = |number: f64| number.is_finite().then_some(number);
    if matches!(feature, Feature::Resolution) {
        let Component::Token(Token::Dimension(value, unit)) = *parts.first()? else {
            return None;
        };
        let value = number(value.value)?;
        let unit = unit.to_ascii_lowercase();
        let ratio = match unit.as_str() {
            "dppx" | "x" => value,
            "dpi" => value / 96.,
            "dpcm" => value * 2.54 / 96.,
            _ => return None,
        };
        return Some((Quantity::Fixed(ratio), format!("{value}{unit}"), 1));
    }
    if matches!(feature, Feature::PixelRatio) {
        let Component::Token(Token::Number(value)) = *parts.first()? else {
            return None;
        };
        let value = number(value.value)?;
        return Some((Quantity::Fixed(value), value.to_string(), 1));
    }
    if matches!(feature, Feature::Ratio) {
        let Component::Token(Token::Number(a)) = *parts.first()? else {
            return None;
        };
        let numerator = number(a.value)?;
        if numerator < 0.0 {
            return None;
        }
        if let [
            _,
            Component::Token(Token::Delim('/')),
            Component::Token(Token::Number(b)),
            ..,
        ] = parts
        {
            let denominator = number(b.value)?;
            return (denominator >= 0.0).then(|| {
                (
                    Quantity::Fixed(numerator / denominator),
                    format!("{numerator} / {denominator}"),
                    3,
                )
            });
        }
        return Some((Quantity::Fixed(numerator), format!("{numerator} / 1"), 1));
    }
    match *parts.first()? {
        value @ Component::Function { name, .. } if name.eq_ignore_ascii_case("calc") => {
            super::computed::media_length(value, Viewport::default())?;
            Some((
                Quantity::Calculation(value.clone()),
                super::computed::serialize_components(std::slice::from_ref(value)),
                1,
            ))
        }
        Component::Token(Token::Number(value)) if value.value == 0.0 => {
            Some((Quantity::Fixed(0.0), "0".into(), 1))
        }
        Component::Token(Token::Dimension(value, unit)) => {
            let value = number(value.value)?;
            let unit = unit.to_ascii_lowercase();
            let quantity = match unit.as_str() {
                "vw" | "svw" | "dvw" | "lvw" | "vi" => Quantity::Relative(value, Feature::Width),
                "vh" | "svh" | "dvh" | "lvh" | "vb" => Quantity::Relative(value, Feature::Height),
                unit => Quantity::Fixed(
                    value
                        * match unit {
                            "px" => 1.0,
                            "em" | "rem" => 16.0,
                            "in" => 96.0,
                            "cm" => 96.0 / 2.54,
                            "mm" => 96.0 / 25.4,
                            "q" => 96.0 / 101.6,
                            "pt" => 96.0 / 72.0,
                            "pc" => 16.0,
                            _ => return None,
                        },
                ),
            };
            Some((quantity, format!("{value}{unit}"), 1))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_and_legacy_device_queries() {
        let vp = Viewport {
            width: 360.,
            height: 640.,
        };
        for q in [
            "(resolution: 96dpi)",
            "(0.5x < resolution <= 1dppx)",
            "(min-resolution: 37dpcm)",
            "(-webkit-max-device-pixel-ratio: 1)",
            "(max-device-width: 360px) and (height: 100dvh)",
        ] {
            assert!(MediaQueries::parse(q).matches(vp), "{q}");
        }
        for q in [
            "(resolution: 1px)",
            "(resolution: 1)",
            "(min-resolution: 2dppx)",
            "(-webkit-min-device-pixel-ratio: 2)",
        ] {
            assert!(!MediaQueries::parse(q).matches(vp), "{q}");
        }
    }

    #[test]
    fn discrete_features_follow_preferences() {
        let dark = MediaQueries::parse("(prefers-color-scheme: dark)");
        let light = MediaQueries::parse("(prefers-color-scheme: light)");
        let hover = MediaQueries::parse("(hover: hover)");
        assert!(MediaQueries::parse("(pointer: fine) and (hover)").matches(Viewport::default()));
        assert!(!MediaQueries::parse("(any-pointer: coarse)").matches(Viewport::default()));
        let viewport = Viewport::default();
        assert!(dark.matches_with_color_scheme(viewport, true));
        assert!(!light.matches_with_color_scheme(viewport, true));
        assert!(!dark.matches_with_color_scheme(viewport, false));
        assert!(light.matches_with_color_scheme(viewport, false));
        assert!(hover.matches_with_color_scheme(viewport, true));
    }
}
