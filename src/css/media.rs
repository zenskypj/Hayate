mod container;
pub(crate) use container::ContainerQueries;

use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    Component, Token, Viewport,
    computed::{Numeric, Units, numeric},
    syntax::group,
};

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
    Discrete(Discrete, Option<&'static str>),
    Orientation(Option<bool>),
    Style(container::StyleTest),
    DeferredSize(Feature, Vec<Component>),
}

#[derive(Clone, Copy, Debug)]
enum Discrete {
    ColorScheme,
    Motion,
    Hover,
    Pointer,
    Fixed(&'static str),
}

impl Discrete {
    // A recognized but inactive value evaluates to false. Unknown values
    // remain unknown, even under "not" (Media Queries 4, three-valued logic).
    fn parse(name: &str, requested: Option<&str>) -> Option<Condition> {
        use Discrete::*;
        let (feature, allowed): (Self, &'static [&str]) = match name {
            "prefers-color-scheme" => (ColorScheme, &["dark", "light"]),
            "prefers-reduced-motion" => (Motion, &["reduce", "no-preference"]),
            "prefers-contrast" => (
                Fixed("no-preference"),
                &["no-preference", "more", "less", "custom"],
            ),
            "prefers-reduced-data" | "prefers-reduced-transparency" => {
                (Fixed("no-preference"), &["no-preference", "reduce"])
            }
            "prefers-bold-text" => (Fixed("no-preference"), &["no-preference", "bold"]),
            "forced-colors" => (Fixed("none"), &["none", "active"]),
            "inverted-colors" => (Fixed("none"), &["none", "inverted"]),
            "hover" | "any-hover" => (Hover, &["hover", "none"]),
            "pointer" | "any-pointer" => (Pointer, &["none", "coarse", "fine"]),
            "scripting" => (Fixed("enabled"), &["none", "initial-only", "enabled"]),
            "overflow-block" => (Fixed("scroll"), &["none", "scroll", "paged"]),
            "overflow-inline" => (Fixed("scroll"), &["none", "scroll"]),
            "update" => (Fixed("fast"), &["none", "slow", "fast"]),
            "display-mode" => (
                Fixed("browser"),
                &[
                    "browser",
                    "minimal-ui",
                    "standalone",
                    "fullscreen",
                    "picture-in-picture",
                    "window-controls-overlay",
                    "unframed",
                    "application",
                ],
            ),
            "display-state" => (
                Fixed("normal"),
                &["normal", "minimized", "maximized", "fullscreen"],
            ),
            "navigation-controls" => (Fixed("none"), &["none", "back-button"]),
            "color-gamut" | "video-color-gamut" => (Fixed("srgb"), &["srgb", "p3", "rec2020"]),
            "dynamic-range" | "video-dynamic-range" => (Fixed("standard"), &["standard", "high"]),
            "scan" => (Fixed("none"), &["interlace", "progressive"]),
            "environment-blending" => (Fixed("opaque"), &["opaque", "additive", "subtractive"]),
            _ => return None,
        };
        let word = match requested {
            None => None,
            Some(word) => Some(allowed.iter().copied().find(|&v| v == word)?),
        };
        Some(Condition::Discrete(feature, word))
    }

    fn resolve(self, dark: bool) -> &'static str {
        match self {
            Self::ColorScheme => {
                if dark {
                    "dark"
                } else {
                    "light"
                }
            }
            Self::Motion => {
                if prefers_reduced_motion() {
                    "reduce"
                } else {
                    "no-preference"
                }
            }
            Self::Hover => {
                if touch_input() {
                    "none"
                } else {
                    "hover"
                }
            }
            Self::Pointer => {
                if touch_input() {
                    "coarse"
                } else {
                    "fine"
                }
            }
            Self::Fixed(value) => value,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Feature {
    Width,
    Height,
    InlineSize,
    BlockSize,
    Ratio,
    Resolution,
    PixelRatio,
    Color,
    ColorIndex,
    Monochrome,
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
    Calculation(Component, Kind),
    Ratio(Box<(Self, Self)>),
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Length,
    Number,
    Integer,
    Resolution,
    RatioPart,
}

impl MediaQueries {
    pub(crate) fn parse(source: &str) -> Self {
        Self::from_components(&group(source))
    }

    pub(crate) fn from_components(components: &[Component]) -> Self {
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
        let context = Context {
            size: viewport,
            units: Units::media(viewport),
            dark,
            container: None,
        };
        self.0.is_empty()
            || self
                .0
                .iter()
                .any(|query| query.condition.evaluate(&context) == Some(true))
    }

    pub(crate) fn into_texts(self) -> Vec<String> {
        self.0.into_iter().map(|query| query.text).collect()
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

pub(crate) fn image_source_size(source: &str, viewport: Viewport, auto_width: Option<f64>) -> f64 {
    let components = group(source);
    for part in components.split(|item| matches!(item, Component::Token(Token::Comma))) {
        let Some(index) = part.iter().rposition(|value| !whitespace(value)) else {
            continue;
        };
        // A bare auto token is valid only on its own. A preceding
        // media condition makes this entry invalid, not the entire list.
        if matches!(&part[index], Component::Token(Token::Ident(s)) if s.eq_ignore_ascii_case("auto"))
        {
            if part[..index].iter().all(whitespace)
                && let Some(width) = auto_width
            {
                return width;
            }
            continue;
        }
        if let Some(width) = super::computed::media_length(&part[index], viewport)
            && width >= 0.0
            && media_matches(&part[..index], viewport)
        {
            return width;
        }
    }
    viewport.width
}

struct Context<'a> {
    size: Viewport,
    units: Units,
    dark: bool,
    container: Option<container::Container<'a>>,
}

impl Condition {
    fn evaluate(&self, context: &Context<'_>) -> Option<bool> {
        let viewport = context.size;
        let units = context.units;
        match self {
            Self::Constant(value) => *value,
            Self::Not(condition) => condition.evaluate(context).map(|value| !value),
            Self::Group { terms, all } => {
                let mut unknown = false;
                for term in terms {
                    match term.evaluate(context) {
                        Some(result) if result != *all => return Some(result),
                        Some(_) => (),
                        None => unknown = true,
                    }
                }
                (!unknown).then_some(*all)
            }
            Self::Feature(feature, comparisons) => {
                let value = feature.value(
                    viewport,
                    context.container.as_ref().is_some_and(|c| c.vertical),
                );
                Some(if comparisons.is_empty() {
                    value > 0.0
                } else {
                    comparisons
                        .iter()
                        .all(|(operator, target)| operator.compare(value, target.value(units)))
                })
            }
            Self::Discrete(feature, requested) => {
                let value = feature.resolve(context.dark);
                Some(match requested {
                    Some(word) => value == *word,
                    None => !matches!(value, "none" | "no-preference"),
                })
            }
            Self::Orientation(landscape) => {
                Some(landscape.is_none_or(|wide| (viewport.width > viewport.height) == wide))
            }
            Self::DeferredSize(_, values) => container::evaluate_size(values, context),
            Self::Style(test) => test.matches(context.container.as_ref()?, units),
        }
    }
}

impl Feature {
    fn parse(name: &str, domain: Domain) -> Option<Self> {
        if domain == Domain::Container {
            return match name {
                "inline-size" => Some(Self::InlineSize),
                "block-size" => Some(Self::BlockSize),
                "width" => Some(Self::Width),
                "height" => Some(Self::Height),
                "aspect-ratio" => Some(Self::Ratio),
                _ => None,
            };
        }
        match name {
            "resolution" => Some(Self::Resolution),
            "color" => Some(Self::Color),
            "color-index" => Some(Self::ColorIndex),
            "monochrome" => Some(Self::Monochrome),
            "-webkit-device-pixel-ratio" => Some(Self::PixelRatio),
            "width" | "device-width" => Some(Self::Width),
            "height" | "device-height" => Some(Self::Height),
            "aspect-ratio" | "device-aspect-ratio" => Some(Self::Ratio),
            _ => None,
        }
    }

    fn value(self, viewport: Viewport, vertical: bool) -> f64 {
        match self {
            Self::Resolution | Self::PixelRatio => device_pixel_ratio(),
            Self::Width => viewport.width,
            Self::Height => viewport.height,
            Self::InlineSize => {
                if vertical {
                    viewport.height
                } else {
                    viewport.width
                }
            }
            Self::BlockSize => {
                if vertical {
                    viewport.width
                } else {
                    viewport.height
                }
            }
            Self::Ratio => ratio(viewport.width, viewport.height),
            Self::Color => 8.0,
            Self::ColorIndex | Self::Monochrome => 0.0,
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

fn ratio(width: f64, height: f64) -> f64 {
    if height == 0.0 {
        f64::INFINITY
    } else {
        width / height
    }
}

impl Quantity {
    fn value(&self, units: Units) -> f64 {
        match self {
            Self::Fixed(value) => *value,
            Self::Calculation(value, kind) => kind.resolve(value, units).unwrap_or(f64::NAN),
            Self::Ratio(pair) => ratio(pair.0.value(units), pair.1.value(units)),
        }
    }
}

impl Kind {
    fn resolve(self, value: &Component, units: Units) -> Option<f64> {
        let calc = matches!(value, Component::Function { .. });
        match (self, numeric(value, units)?) {
            (Self::Resolution, Numeric::Resolution(dppx)) => Some(dppx),
            (Self::Length, Numeric::Measure(len)) if len.percent == 0.0 => Some(len.pixels),
            (Self::Length, Numeric::Scalar(0.0)) if !calc => Some(0.0),
            (Self::Number, Numeric::Scalar(n)) => Some(n),
            (Self::Integer, Numeric::Scalar(n)) if calc => Some((n + 0.5).floor()),
            (Self::Integer, Numeric::Scalar(n)) if matches!(value, Component::Token(Token::Number(number)) if number.integer) => {
                Some(n)
            }
            (Self::RatioPart, Numeric::Scalar(n)) if n >= 0.0 || calc => Some(n.max(0.0)),
            _ => None,
        }
    }

    fn parse(self, value: &Component) -> Option<(Quantity, String)> {
        if !matches!(
            value,
            Component::Token(Token::Number(_) | Token::Dimension(_, _))
                | Component::Function { .. }
        ) {
            return None;
        }
        let result = self.resolve(value, Units::media(Viewport::default()))?;
        let (quantity, text) = match value {
            Component::Token(Token::Dimension(number, unit)) => {
                let unit = unit.to_ascii_lowercase();
                let quantity = if matches!(self, Self::Length) && unit != "px" {
                    Quantity::Calculation(value.clone(), self)
                } else {
                    Quantity::Fixed(result)
                };
                (quantity, format!("{}{unit}", number.value))
            }
            Component::Function { .. } => (
                Quantity::Calculation(value.clone(), self),
                super::computed::media_math_text(value),
            ),
            _ => (Quantity::Fixed(result), result.to_string()),
        };
        Some((quantity, text))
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
        if matches!(kind.as_str(), "not" | "only" | "and" | "or" | "layer") {
            return None;
        }
        let negated = modifier == Some("not");
        let mut condition = Condition::Constant(Some(matches!(kind.as_str(), "all" | "screen")));
        let escaped = super::serialize_components(&[Component::Token(Token::Ident(kind.clone()))]);
        let mut text = if let Some(modifier) = modifier {
            format!("{modifier} {escaped}")
        } else {
            escaped
        };
        if let [and, tail @ ..] = &parts[start + 1..] {
            if ident(and).as_deref() != Some("and") {
                return None;
            }
            let right = parse_condition(tail, false, Domain::Media)?;
            condition = Condition::Group {
                terms: vec![condition, right.condition],
                all: true,
            };
            if kind == "all" && modifier.is_none() {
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
        parse_condition(parts, true, Domain::Media)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Domain {
    Media,
    Container,
    Style,
}

fn parse_condition(parts: &[&Component], allow_or: bool, domain: Domain) -> Option<Query> {
    match parts {
        [part] => parse_term(part, domain),
        [not, part] if ident(not).as_deref() == Some("not") => {
            let query = parse_term(part, domain)?;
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
            let first = parse_term(first, domain)?;
            let mut text = first.text;
            let mut terms = vec![first.condition];
            let mut part = *tail.first()?;
            let mut rest = &tail[1..];
            loop {
                let query = parse_term(part, domain)?;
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

fn parse_term(part: &Component, domain: Domain) -> Option<Query> {
    if let Component::Block { open: '(', values } = part {
        let parts = values
            .iter()
            .filter(|part| !whitespace(part))
            .collect::<Vec<_>>();
        let feature = match domain {
            Domain::Style => container::style_feature(values),
            Domain::Container => {
                parse_feature(&parts, domain).or_else(|| container::deferred_size(values))
            }
            Domain::Media => parse_feature(&parts, domain),
        };
        if let Some(query) = feature.or_else(|| parse_condition(&parts, true, domain)) {
            return Some(Query {
                condition: query.condition,
                text: format!("({})", query.text),
            });
        }
    } else if domain == Domain::Container
        && let Component::Function { name, arguments } = part
        && name.eq_ignore_ascii_case("style")
        && let Some(query) = container::style_condition(arguments)
    {
        return Some(Query {
            condition: query.condition,
            text: format!("style({})", query.text),
        });
    } else if !matches!(part, Component::Function { .. }) {
        return None;
    }
    // General-enclosed is available in container and media conditions,
    // but not inside a style condition. An unknown style operand makes
    // the whole style() function general-enclosed in its outer grammar.
    if domain == Domain::Style {
        return None;
    }
    let text = super::computed::serialize_components(std::slice::from_ref(part));
    Some(Query {
        condition: Condition::Constant(None),
        text,
    })
}

fn parse_feature(parts: &[&Component], domain: Domain) -> Option<Query> {
    match parts {
        [name] => {
            let name = ident(name)?;
            if domain == Domain::Media
                && let Some(condition) = Discrete::parse(&name, None)
            {
                return Some(Query {
                    condition,
                    text: name,
                });
            }
            if domain == Domain::Media && name == "grid" {
                return Some(Query {
                    condition: Condition::Constant(Some(false)),
                    text: name,
                });
            }
            if name == "orientation" {
                return Some(Query {
                    condition: Condition::Orientation(None),
                    text: name,
                });
            }
            Some(Query {
                condition: Condition::Feature(Feature::parse(&name, domain)?, Vec::new()),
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
                    condition: Condition::Orientation(Some(landscape)),
                    text: format!("{name}: {orientation}"),
                });
            }
            if domain == Domain::Media
                && let [value] = value
            {
                if let Some(word) = ident(value)
                    && let Some(condition) = Discrete::parse(&name, Some(&word))
                {
                    return Some(Query {
                        condition,
                        text: format!("{name}: {word}"),
                    });
                }
                if name == "grid"
                    && let Component::Token(Token::Number(n)) = value
                    && n.integer
                    && matches!(n.value, 0.0 | 1.0)
                {
                    return Some(Query {
                        condition: Condition::Constant(Some(n.value == 0.0)),
                        text: format!("grid: {}", n.value),
                    });
                }
            }
            let (feature, comparison) =
                if domain == Domain::Media && name == "-webkit-min-device-pixel-ratio" {
                    (Feature::PixelRatio, Comparison::AtLeast)
                } else if domain == Domain::Media && name == "-webkit-max-device-pixel-ratio" {
                    (Feature::PixelRatio, Comparison::AtMost)
                } else if let Some(base) = name.strip_prefix("min-") {
                    (Feature::parse(base, domain)?, Comparison::AtLeast)
                } else if let Some(base) = name.strip_prefix("max-") {
                    (Feature::parse(base, domain)?, Comparison::AtMost)
                } else {
                    (Feature::parse(&name, domain)?, Comparison::Equal)
                };
            let (target, value_text, used) = quantity(value, feature)?;
            (used == value.len()).then(|| Query {
                condition: Condition::Feature(feature, vec![(comparison, target)]),
                text: format!("{name}: {value_text}"),
            })
        }
        _ => parse_range(parts, domain),
    }
}

fn parse_range(parts: &[&Component], domain: Domain) -> Option<Query> {
    let (index, name, feature) = parts.iter().enumerate().find_map(|(index, part)| {
        let name = ident(part)?;
        let feature = Feature::parse(&name, domain)?;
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
    let kind = match feature {
        Feature::Resolution => Kind::Resolution,
        Feature::PixelRatio => Kind::Number,
        Feature::Color | Feature::ColorIndex | Feature::Monochrome => Kind::Integer,
        Feature::Ratio => Kind::RatioPart,
        Feature::Width | Feature::Height | Feature::InlineSize | Feature::BlockSize => Kind::Length,
    };
    let (value, text) = kind.parse(parts.first()?)?;
    if !matches!(feature, Feature::Ratio) {
        return Some((value, text, 1));
    }
    if let [_, Component::Token(Token::Delim('/')), denominator, ..] = parts {
        let (second, other) = kind.parse(denominator)?;
        let result = match (value, second) {
            (Quantity::Fixed(a), Quantity::Fixed(b)) => Quantity::Fixed(ratio(a, b)),
            pair => Quantity::Ratio(Box::new(pair)),
        };
        Some((result, format!("{text} / {other}"), 3))
    } else {
        Some((value, format!("{text} / 1"), 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_features_distinguish_inactive_and_unknown_values() {
        let viewport = Viewport {
            width: 360.,
            height: 720.,
        };
        for query in [
            "(color) and (min-color: 8) and (grid: 0)",
            "(color-gamut: srgb) and (display-mode: browser)",
            "(scripting) and (overflow-block: scroll) and (update: fast)",
            "(min-color-index: -1) and (monochrome: 0)",
            "not (forced-colors: active)",
            "(prefers-color-scheme) and (dynamic-range: standard)",
            "(width: clamp(20em, 100vmin, 30rem))",
            "(resolution >= calc(2x - 96dpi))",
            "(min-aspect-ratio: calc(-1) / 2) and (max-aspect-ratio: 0/0)",
            "(aspect-ratio = calc(sign(17px - 1rem)) / 2)",
        ] {
            assert!(MediaQueries::parse(query).matches(viewport), "{query}");
        }
        for query in [
            "(grid)",
            "(color-index)",
            "(monochrome)",
            "(forced-colors)",
            "not (grid: 2)",
            "not (color: 1.5)",
            "not (aspect-ratio > -1)",
            "not (color-gamut: unknown)",
            "not (resolution: calc(2x + 1px))",
            "not (scripting: invalid)",
            "not (prefers-color-scheme: none)",
        ] {
            assert!(!MediaQueries::parse(query).matches(viewport), "{query}");
        }
        assert_eq!(
            MediaQueries::parse(" ( COLOR ), layer, (resolution: calc(1x + 96dpi))").serialized(),
            "(color), not all, (resolution: calc(2dppx))"
        );
    }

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
