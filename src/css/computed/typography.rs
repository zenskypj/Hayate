//! Infrequent properties use a shared inherited map. Store canonical computed
//! values so that inheritance never re-evaluates lengths in the child's units.
use super::{
    Component, Token, Units, css_px, ident, non_negative_length, non_space,
    serialized::serialize_components,
};
use crate::hash::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, Default)]
pub(super) struct Properties {
    inherited: Option<Rc<HashMap<String, String>>>,
    local: Option<Rc<HashMap<String, String>>>,
}

const SYNTHESIS: [&str; 4] = [
    "font-synthesis-weight",
    "font-synthesis-style",
    "font-synthesis-small-caps",
    "font-synthesis-position",
];
const WRAP: &str = "auto balance stable pretty avoid-orphans";
fn keywords(name: &str) -> Option<&'static str> {
    Some(match name {
        "font-kerning" => "auto normal none",
        "font-synthesis-weight"
        | "font-synthesis-small-caps"
        | "font-synthesis-position"
        | "font-optical-sizing" => "auto none",
        "font-synthesis-style" => "auto none oblique-only",
        "font-variant-caps" => {
            "normal small-caps all-small-caps petite-caps all-petite-caps unicase titling-caps"
        }
        "font-variant-position" => "normal sub super",
        "font-variant-emoji" => "normal text emoji unicode",
        "line-break" => "auto loose normal strict anywhere",
        "hyphens" => "none manual auto",
        "text-group-align" => "none start end left right center",
        "text-justify" => "auto none inter-word inter-character",
        "text-spacing-trim" => "normal auto space-all trim-both trim-all trim-start space-first",
        "text-wrap-style" => WRAP,
        "text-combine-upright" => "none all",
        "text-orientation" => "mixed upright sideways",
        "text-decoration-skip-ink" => "auto none all",
        "text-decoration-style" => "solid double dotted dashed wavy",
        "transform-box" => "content-box border-box fill-box stroke-box view-box",
        "transform-style" => "flat preserve-3d",
        "backface-visibility" => "visible hidden",
        "text-anchor" => "start middle end",
        _ => return None,
    })
}

pub(super) fn inherited(name: &str) -> Option<bool> {
    Some(match name {
        "outline-color"
        | "column-rule-color"
        | "text-decoration-color"
        | "flood-color"
        | "lighting-color" => false,
        "accent-color" | "caret-color" | "text-emphasis-color" | "fill-color" => true,
        // Only references to paint servers. Colors have their own fields.
        "fill" | "stroke" => true,
        "margin-trim"
        | "perspective"
        | "will-change"
        | "transform-box"
        | "transform-style"
        | "backface-visibility"
        | "text-decoration-style" => false,
        "font-family"
        | "font-style"
        | "font-width"
        | "font-weight"
        | "font-size-adjust"
        | "font-variant-numeric"
        | "font-variant-ligatures"
        | "font-variant-east-asian"
        | "font-variant-alternates"
        | "font-synthesis"
        | "font-feature-settings"
        | "font-variation-settings"
        | "font-language-override"
        | "font-palette"
        | "hanging-punctuation"
        | "word-space-transform"
        | "hyphenate-character"
        | "hyphenate-limit-chars"
        | "hyphenate-limit-lines"
        | "text-fit" => true,
        _ => {
            return super::decorations::inherited(name)
                .or_else(|| super::svg::inherited(name))
                .or_else(|| super::keywords::inherited(name))
                .or_else(|| keywords(name).map(|_| true));
        }
    })
}

impl Properties {
    pub(super) fn inherited(&self) -> Self {
        Self {
            inherited: self.inherited.clone(),
            local: None,
        }
    }
    /// Whether both use the same maps, without comparing their contents.
    pub(super) fn shares(&self, other: &Self) -> bool {
        let same = |a: &Option<Rc<_>>, b: &Option<Rc<_>>| match (a, b) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same(&self.inherited, &other.inherited) && same(&self.local, &other.local)
    }
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.inherited
            .as_ref()
            .and_then(|m| m.get(name))
            .or_else(|| self.local.as_ref()?.get(name))
            .map(String::as_str)
    }
    pub(super) fn store(&mut self, name: &str, value: Option<String>) {
        let slot = if inherited(name) == Some(true) {
            &mut self.inherited
        } else {
            &mut self.local
        };
        if let Some(value) = value {
            Rc::make_mut(slot.get_or_insert_with(Default::default)).insert(name.into(), value);
        } else if let Some(map) = slot
            && map.contains_key(name)
        {
            Rc::make_mut(map).remove(name);
        }
    }
    pub(super) fn reset_font(&mut self, source: &Self) {
        for &name in super::font::LONGHANDS {
            self.store(name, source.get(name).map(str::to_owned));
        }
    }
    pub(super) fn set(
        &mut self,
        name: &str,
        input: &[Component],
        units: Units,
        wide: Option<&Self>,
    ) -> bool {
        if name == "font-synthesis" {
            if let Some(source) = wide {
                for key in SYNTHESIS {
                    self.store(key, source.get(key).map(str::to_owned));
                }
            } else {
                let Some(parsed) = specified(name, input) else {
                    return false;
                };
                let list: Vec<_> = parsed.split_whitespace().collect();
                for key in SYNTHESIS {
                    let part = key.strip_prefix("font-synthesis-").unwrap();
                    let value = if list.contains(&part) {
                        "auto"
                    } else if part == "style" && list.contains(&"oblique-only") {
                        "oblique-only"
                    } else {
                        "none"
                    };
                    self.store(key, Some(value.into()));
                }
            }
        } else if let Some(source) = wide {
            self.store(name, source.get(name).map(str::to_owned));
        } else if super::svg::inherited(name).is_some() {
            let Some(value) = super::svg::value(name, input, Some(units)) else {
                return false;
            };
            self.store(name, Some(value));
        } else if super::decorations::inherited(name).is_some() {
            let Some(value) = super::decorations::extra(name, input, Some(units)) else {
                return false;
            };
            self.store(name, Some(value));
        } else if name == "font-palette" {
            let values = non_space(input);
            let [value] = values.as_slice() else {
                return false;
            };
            let Some(result) = super::color_space::palette(value, Some(units)) else {
                return false;
            };
            self.store(name, Some(result));
        } else if matches!(name, "font-feature-settings" | "font-variation-settings") {
            let Some(result) = settings(input, name == "font-variation-settings", Some(units))
                .or_else(|| {
                    (non_space(input).len() == 1
                        && non_space(input)
                            .first()
                            .and_then(|v| ident(v))
                            .is_some_and(|s| s.eq_ignore_ascii_case("normal")))
                    .then(|| "normal".into())
                })
            else {
                return false;
            };
            self.store(name, Some(result));
        } else if name == "caret-color" {
            let values = non_space(input);
            if !(1..=2).contains(&values.len()) {
                return false;
            }
            let mut out = Vec::new();
            for (index, v) in values.iter().enumerate() {
                if ident(v).is_some_and(|s| s.eq_ignore_ascii_case("auto")) {
                    if index == 0 && values.len() != 1 {
                        return false;
                    }
                    if index == 0 {
                        out.push("auto".to_owned())
                    }
                } else if let Some(color) = super::border_color(v, super::Color::BLACK) {
                    out.push(color.map_or_else(|| "currentcolor".into(), super::serialized::color));
                } else {
                    return false;
                }
            }
            self.store(name, Some(out.join(" ")));
        } else if name.ends_with("-color") {
            let values = non_space(input);
            let [value] = values.as_slice() else {
                return false;
            };
            let result = match ident(value).map(str::to_ascii_lowercase).as_deref() {
                Some("auto") if matches!(name, "accent-color" | "outline-color") => "auto".into(),
                Some("currentcolor") => "currentcolor".into(),
                _ => {
                    let Some(color) = super::color(value, super::Color::BLACK) else {
                        return false;
                    };
                    super::serialized::color(color)
                }
            };
            self.store(name, Some(result));
        } else if name == "will-change" {
            let Some(names) = will_change(input) else {
                return false;
            };
            self.store(name, Some(names));
        } else if name == "perspective" {
            let values = non_space(input);
            let [value] = values.as_slice() else {
                return false;
            };
            let result = if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
                "none".into()
            } else if !matches!(value, Component::Token(Token::Percentage(_)))
                && let Some(p) = non_negative_length(value, units)
                && p.percent == 0.0
            {
                css_px(p.pixels.max(0.0))
            } else {
                return false;
            };
            self.store(name, Some(result));
        } else if let Some(result) = specified(name, input) {
            self.store(name, Some(result));
        } else {
            return false;
        }
        true
    }
    pub(super) fn synthesis(&self) -> String {
        let mut parts = vec![];
        for key in SYNTHESIS {
            match self.get(key) {
                Some("none") => {}
                Some("oblique-only") => parts.push("oblique-only"),
                _ => parts.push(key.strip_prefix("font-synthesis-").unwrap()),
            }
        }
        if parts.is_empty() {
            "none".into()
        } else {
            parts.join(" ")
        }
    }
    pub(super) fn wrap(&self, nowrap: bool) -> String {
        wrap_value(nowrap, self.get("text-wrap-style").unwrap_or("auto"))
    }
    pub(super) fn font_features(&self) -> String {
        let Some(props) = self.inherited.as_ref() else {
            return String::new();
        };
        let mut tags = Vec::new();
        for name in [
            "font-kerning",
            "font-variant-ligatures",
            "font-variant-position",
            "font-variant-caps",
            "font-variant-numeric",
            "font-variant-east-asian",
            "font-variant-alternates",
        ] {
            let Some(value) = props.get(name) else {
                continue;
            };
            for word in value.split_whitespace() {
                let tag = match word {
                    "normal" if name == "font-kerning" => "kern=1",
                    "none" if name == "font-kerning" => "kern=0",
                    "none" if name == "font-variant-ligatures" => {
                        "liga=0,clig=0,dlig=0,hlig=0,calt=0"
                    }
                    "common-ligatures" => "liga=1,clig=1",
                    "no-common-ligatures" => "liga=0,clig=0",
                    "discretionary-ligatures" => "dlig=1",
                    "no-discretionary-ligatures" => "dlig=0",
                    "historical-ligatures" => "hlig=1",
                    "no-historical-ligatures" => "hlig=0",
                    "contextual" => "calt=1",
                    "no-contextual" => "calt=0",
                    "historical-forms" => "hist=1",
                    "sub" => "subs=1",
                    "super" => "sups=1",
                    "small-caps" => "smcp=1",
                    "all-small-caps" => "c2sc=1,smcp=1",
                    "petite-caps" => "pcap=1",
                    "all-petite-caps" => "c2pc=1,pcap=1",
                    "unicase" => "unic=1",
                    "titling-caps" => "titl=1",
                    "lining-nums" => "lnum=1",
                    "oldstyle-nums" => "onum=1",
                    "proportional-nums" => "pnum=1",
                    "tabular-nums" => "tnum=1",
                    "diagonal-fractions" => "frac=1",
                    "stacked-fractions" => "afrc=1",
                    "ordinal" => "ordn=1",
                    "slashed-zero" => "zero=1",
                    "jis78" => "jp78=1",
                    "jis83" => "jp83=1",
                    "jis90" => "jp90=1",
                    "jis04" => "jp04=1",
                    "simplified" => "smpl=1",
                    "traditional" => "trad=1",
                    "full-width" => "fwid=1",
                    "proportional-width" => "pwid=1",
                    "ruby" => "ruby=1",
                    _ => continue,
                };
                tags.push(tag.to_owned());
            }
        }
        if let Some(explicit) = props.get("font-feature-settings") {
            for setting in explicit.split(", ") {
                let (tag, value) = setting.split_once(' ').unwrap_or((setting, "1"));
                let tag = tag.trim_matches('"');
                if tag.len() == 4
                    && tag.bytes().all(|c| c.is_ascii_alphanumeric())
                    && value.parse::<u32>().is_ok()
                {
                    tags.push(format!("{tag}={value}"));
                }
            }
        }
        tags.join(",")
    }
}

fn will_change(input: &[Component]) -> Option<String> {
    let mut names = Vec::new();
    for item in input.split(|t| matches!(t, Component::Token(Token::Comma))) {
        let values = non_space(item);
        let [value] = values.as_slice() else {
            return None;
        };
        let word = ident(value)?.to_ascii_lowercase();
        match word.as_str() {
            "none" | "all" | "will-change" | "default" | "inherit" | "initial" | "unset"
            | "revert" | "revert-layer" => return None,
            "auto" if non_space(input).len() > 1 => return None,
            _ => names.push(word),
        }
    }
    Some(names.join(", "))
}

fn ordered(values: &[&Component], categories: &[&str]) -> Option<String> {
    if values.is_empty() || values.len() > categories.len() {
        return None;
    }
    let mut parts = vec![None; categories.len()];
    for token in values {
        let s = ident(token)?.to_ascii_lowercase();
        let index = categories
            .iter()
            .position(|list| list.split_whitespace().any(|v| v == s))?;
        if parts[index].replace(s).is_some() {
            return None;
        }
    }
    Some(parts.into_iter().flatten().collect::<Vec<_>>().join(" "))
}

fn wrap_value(nowrap: bool, style: &str) -> String {
    match (nowrap, style) {
        (false, "auto") => "wrap".into(),
        (true, "auto") => "nowrap".into(),
        (true, style) => format!("nowrap {style}"),
        (false, style) => style.into(),
    }
}
pub(super) fn parse_wrap(values: &[&Component]) -> Option<(bool, String)> {
    let parts = ordered(values, &["wrap nowrap", WRAP])?;
    let mut style = "auto";
    let mut nowrap = false;
    for p in parts.split_whitespace() {
        match p {
            "wrap" => {}
            "nowrap" => nowrap = true,
            v => style = v,
        }
    }
    Some((nowrap, style.into()))
}

fn string(value: &str) -> String {
    serialize_components(&[Component::Token(Token::String(value.into()))])
}

fn settings(input: &[Component], variations: bool, computed: Option<Units>) -> Option<String> {
    let mut sorted = std::collections::BTreeMap::new();
    let mut result = Vec::new();
    for item in input.split(|t| matches!(t, Component::Token(Token::Comma))) {
        let values = non_space(item);
        let [Component::Token(Token::String(tag)), rest @ ..] = values.as_slice() else {
            return None;
        };
        if tag.len() != 4 || !tag.bytes().all(|b| (32..=126).contains(&b)) {
            return None;
        }
        let value = match rest {
            [] if !variations => 1.0,
            [Component::Token(Token::Number(n))]
                if n.value.is_finite() && (variations || (n.integer && n.value >= 0.0)) =>
            {
                n.value
            }
            [v @ Component::Function { .. }] => {
                let Some(units) = computed else {
                    result.push(format!(
                        "{} {}",
                        string(tag),
                        super::math_serialization::math(v)
                    ));
                    continue;
                };
                let super::values::Numeric::Scalar(n) = super::values::numeric(v, units)? else {
                    return None;
                };
                if variations {
                    n
                } else {
                    (n + 0.5).floor().max(0.0)
                }
            }
            [v] if !variations => match ident(v)?.to_ascii_lowercase().as_str() {
                "on" => 1.0,
                "off" => 0.0,
                _ => return None,
            },
            _ => return None,
        };
        let key = tag;
        let tag = string(tag);
        let entry = if !variations && value == 1.0 {
            tag
        } else {
            format!("{tag} {}", super::math_serialization::number(value))
        };
        if computed.is_some() {
            sorted.insert(key, entry);
        } else {
            result.push(entry);
        }
    }
    result.extend(sorted.into_values());
    Some(result.join(", "))
}

fn alternates(values: &[&Component]) -> Option<String> {
    let keys = [
        "stylistic",
        "historical-forms",
        "styleset",
        "character-variant",
        "swash",
        "ornaments",
        "annotation",
    ];
    let mut out = vec![None; keys.len()];
    if values.is_empty() {
        return None;
    }
    for v in values {
        let (key, text) = match v {
            Component::Token(Token::Ident(s)) if s.eq_ignore_ascii_case("historical-forms") => {
                ("historical-forms".to_owned(), "historical-forms".to_owned())
            }
            Component::Function { name, arguments } => {
                let name = name.to_ascii_lowercase();
                if name == "historical-forms" {
                    return None;
                }
                let mut params = vec![];
                for part in arguments.split(|t| matches!(t, Component::Token(Token::Comma))) {
                    let group = non_space(part);
                    let [token] = group.as_slice() else {
                        return None;
                    };
                    let id = ident(token)?;
                    if matches!(
                        id.to_ascii_lowercase().as_str(),
                        "default" | "inherit" | "unset" | "initial" | "revert" | "revert-layer"
                    ) {
                        return None;
                    }
                    params.push(serialize_components(std::slice::from_ref(*token)));
                }
                if params.len() > 1 && !matches!(name.as_str(), "character-variant" | "styleset") {
                    return None;
                }
                let value = format!("{name}({})", params.join(", "));
                (name, value)
            }
            _ => return None,
        };
        let slot = keys.iter().position(|&name| name == key)?;
        if out[slot].replace(text).is_some() {
            return None;
        }
    }
    Some(out.into_iter().flatten().collect::<Vec<_>>().join(" "))
}

pub(in crate::css) fn specified(name: &str, input: &[Component]) -> Option<String> {
    if super::decorations::inherited(name).is_some() {
        return super::decorations::extra(name, input, None);
    }
    if super::keywords::inherited(name).is_some() {
        return super::keywords::specified(name, input);
    }
    if super::svg::inherited(name).is_some() {
        return super::svg::value(name, input, None);
    }
    if name != "text-wrap" {
        inherited(name)?;
    }
    let values = non_space(input);
    let single = match values.as_slice() {
        [one] => Some(*one),
        _ => None,
    };
    let word = single.and_then(ident).map(str::to_ascii_lowercase);
    let key = word.as_deref().unwrap_or("");
    if let Some(allowed) = keywords(name) {
        return allowed
            .split_whitespace()
            .any(|s| s == key)
            .then(|| key.into());
    }
    if key == "normal" && name.starts_with("font-") && name != "font-synthesis" {
        return Some(key.into());
    }
    match name {
        "font-palette" => super::color_space::palette(single?, None),
        "font-language-override" => {
            let Component::Token(Token::String(s)) = single? else {
                return None;
            };
            ((1..=4).contains(&s.len()) && s.bytes().all(|b| (32..=126).contains(&b)))
                .then(|| string(s.trim_end_matches(' ')))
        }
        "font-feature-settings" | "font-variation-settings" => {
            settings(input, name == "font-variation-settings", None)
        }
        "font-variant-alternates" => alternates(&values),
        "font-variant-numeric" => ordered(
            &values,
            &[
                "lining-nums oldstyle-nums",
                "proportional-nums tabular-nums",
                "diagonal-fractions stacked-fractions",
                "ordinal",
                "slashed-zero",
            ],
        ),
        "font-variant-east-asian" => ordered(
            &values,
            &[
                "jis78 jis83 jis90 jis04 simplified traditional",
                "full-width proportional-width",
                "ruby",
            ],
        ),
        "font-variant-ligatures"
        | "font-synthesis"
        | "hanging-punctuation"
        | "word-space-transform"
        | "text-fit"
            if key == "none" =>
        {
            Some(key.into())
        }
        "font-variant-ligatures" => ordered(
            &values,
            &[
                "common-ligatures no-common-ligatures",
                "discretionary-ligatures no-discretionary-ligatures",
                "historical-ligatures no-historical-ligatures",
                "contextual no-contextual",
            ],
        ),
        "font-synthesis" => ordered(
            &values,
            &["weight", "style oblique-only", "small-caps", "position"],
        ),
        "margin-trim" if matches!(key, "none" | "block") => Some(key.into()),
        "margin-trim" => {
            let value = ordered(&values, &["block-start", "block-end"])?;
            Some(if values.len() == 2 {
                "block".into()
            } else {
                value
            })
        }
        "hanging-punctuation" | "word-space-transform" => {
            // Validate mutually exclusive groups without reordering the author’s keywords.
            if name == "hanging-punctuation" {
                ordered(&values, &["first", "force-end allow-end", "last"])?;
            } else if ordered(&values, &["space ideographic-space", "auto-phrase"])?
                == "auto-phrase"
            {
                return None;
            }
            Some(
                values
                    .iter()
                    .map(|v| ident(v).map(str::to_ascii_lowercase))
                    .collect::<Option<Vec<_>>>()?
                    .join(" "),
            )
        }
        "hyphenate-character" => match single? {
            Component::Token(Token::String(s)) => Some(string(s)),
            _ if key == "auto" => Some(key.into()),
            _ => None,
        },
        "hyphenate-limit-lines" if key == "no-limit" => Some(key.into()),
        "hyphenate-limit-lines" | "hyphenate-limit-chars" => {
            let chars = name == "hyphenate-limit-chars";
            if values.is_empty() || values.len() > if chars { 3 } else { 1 } {
                return None;
            }
            let mut result = Vec::new();
            for token in values {
                match token {
                    Component::Token(Token::Number(n))
                        if n.integer
                            && n.value.is_finite()
                            && n.value >= if chars { 1.0 } else { 0.0 } =>
                    {
                        result.push(n.value.to_string())
                    }
                    _ if chars && ident(token)?.eq_ignore_ascii_case("auto") => {
                        result.push("auto".into())
                    }
                    _ => return None,
                }
            }
            if result.len() == 3 && result[1] == result[2] {
                result.pop();
            }
            if result.len() == 2 && result[1] == "auto" {
                result.pop();
            }
            Some(result.join(" "))
        }
        "text-wrap" => {
            let (mode, style) = parse_wrap(&values)?;
            Some(wrap_value(mode, &style))
        }
        "text-fit" => {
            let (kind, mut rest) = values.split_first()?;
            let mut result = ordered(&[*kind], &["grow shrink"])?;
            if let Some((&v, tail)) = rest.split_first()
                && ident(v).is_some()
            {
                result.push(' ');
                result.push_str(&ordered(&[v], &["consistent per-line per-line-all"])?);
                rest = tail;
            }
            match rest {
                [] => {}
                [Component::Token(Token::Percentage(n))] if n.value >= 0.0 => {
                    result.push_str(&format!(" {}%", n.value))
                }
                _ => return None,
            }
            Some(result)
        }
        _ => None,
    }
}
