//! Mutable CSS declarations. Keep tokenization, validation and serialization
//! here so style attributes, CSSOM setters and typed style maps agree.
use super::computed::{borders, decorations, font};
use super::{
    Component, Declaration, STYLE_NAMES, Token, Tokenizer, computed::supports_declaration,
    serialize_components, syntax,
};
use crate::hash::{HashMap, HashSet};

pub(super) fn flex_alias(name: &str) -> &str {
    match name.strip_prefix("-webkit-") {
        Some(
            alias @ ("align-content" | "align-items" | "align-self" | "flex" | "flex-basis"
            | "flex-direction" | "flex-flow" | "flex-grow" | "flex-shrink" | "flex-wrap"
            | "justify-content" | "order"),
        ) => alias,
        _ => name,
    }
}

pub(crate) fn property(name: &str) -> String {
    if name.starts_with("--") {
        return name.to_owned();
    }
    match name.to_ascii_lowercase().as_str() {
        "font-stretch" => "font-width",
        "word-wrap" => "overflow-wrap",
        "grid-gap" => "gap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        "-webkit-mask-position" => "mask-position",
        "-webkit-mask-repeat" => "mask-repeat",
        "-webkit-mask-image" => "mask-image",
        "-webkit-mask-size" => "mask-size",
        "-webkit-border-radius" => "border-radius",
        "-webkit-border-top-left-radius" => "border-top-left-radius",
        "-webkit-border-top-right-radius" => "border-top-right-radius",
        "-webkit-border-bottom-left-radius" => "border-bottom-left-radius",
        "-webkit-border-bottom-right-radius" => "border-bottom-right-radius",
        "-webkit-transform" => "transform",
        "-webkit-transform-origin" => "transform-origin",
        "-webkit-background-clip" => "background-clip",
        "-webkit-user-select" => "user-select",
        "-webkit-writing-mode" => "writing-mode",
        "-webkit-appearance" => "appearance",
        other => flex_alias(other),
    }
    .to_owned()
}

pub(crate) fn known(name: &str) -> bool {
    if name.starts_with("--") {
        let mut tokens = Tokenizer::new(name);
        return name.len() > 2
            && matches!(tokens.next(), Some(Token::Ident(v)) if v == name)
            && tokens.next().is_none();
    }
    !decorations::longhands(name).is_empty()
        || STYLE_NAMES.contains(&name)
        || matches!(
            name,
            "size"
                | "min-size"
                | "max-size"
                | "background"
                | "animation"
                | "font"
                | "outline"
                | "list-style"
                | "text-decoration"
                | "margin-inline"
                | "margin-block"
                | "padding-inline"
                | "padding-block"
                | "inset-inline"
                | "inset-block"
                | "border-inline"
                | "border-block"
                | "border-inline-start"
                | "border-inline-end"
                | "border-block-start"
                | "border-block-end"
                | "border-inline-color"
                | "border-block-color"
                | "border-inline-style"
                | "border-block-style"
                | "border-inline-width"
                | "border-block-width"
                | "scroll-padding-inline"
                | "scroll-padding-block"
                | "scroll-margin-inline"
                | "scroll-margin-block"
        )
}

// These shorthands use the same two- or four-side omission rules. Expanding
// before resolving priority also handles longhand/shorthand conflicts.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "vertical-align",
        &["baseline-source", "alignment-baseline", "baseline-shift"],
    ),
    (
        "text-decoration",
        &[
            "text-decoration-line",
            "text-decoration-thickness",
            "text-decoration-style",
            "text-decoration-color",
        ],
    ),
    (
        "text-emphasis",
        &["text-emphasis-style", "text-emphasis-color"],
    ),
    (
        "columns",
        &["column-width", "column-count", "column-height"],
    ),
    (
        "outline",
        &["outline-width", "outline-style", "outline-color"],
    ),
    (
        "column-rule",
        &[
            "column-rule-width",
            "column-rule-style",
            "column-rule-color",
        ],
    ),
    (
        "list-style",
        &["list-style-position", "list-style-image", "list-style-type"],
    ),
    ("border-image", borders::IMAGE),
    (
        "border-radius",
        &[
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ],
    ),
    (
        "border",
        &[
            "border-top-width",
            "border-top-style",
            "border-top-color",
            "border-right-width",
            "border-right-style",
            "border-right-color",
            "border-bottom-width",
            "border-bottom-style",
            "border-bottom-color",
            "border-left-width",
            "border-left-style",
            "border-left-color",
            "border-image-source",
            "border-image-slice",
            "border-image-width",
            "border-image-outset",
            "border-image-repeat",
        ],
    ),
    (
        "border-top",
        &["border-top-width", "border-top-style", "border-top-color"],
    ),
    (
        "border-right",
        &[
            "border-right-width",
            "border-right-style",
            "border-right-color",
        ],
    ),
    (
        "border-bottom",
        &[
            "border-bottom-width",
            "border-bottom-style",
            "border-bottom-color",
        ],
    ),
    (
        "border-left",
        &[
            "border-left-width",
            "border-left-style",
            "border-left-color",
        ],
    ),
    (
        "grid",
        &[
            "grid-template-rows",
            "grid-template-columns",
            "grid-template-areas",
            "grid-auto-flow",
            "grid-auto-rows",
            "grid-auto-columns",
        ],
    ),
    (
        "grid-template",
        &[
            "grid-template-rows",
            "grid-template-columns",
            "grid-template-areas",
        ],
    ),
    ("grid-row", &["grid-row-start", "grid-row-end"]),
    ("grid-column", &["grid-column-start", "grid-column-end"]),
    (
        "grid-area",
        &[
            "grid-row-start",
            "grid-column-start",
            "grid-row-end",
            "grid-column-end",
        ],
    ),
    (
        "contain-intrinsic-size",
        &["contain-intrinsic-width", "contain-intrinsic-height"],
    ),
    ("flex", &["flex-grow", "flex-shrink", "flex-basis"]),
    ("flex-flow", &["flex-direction", "flex-wrap"]),
    ("font", font::LONGHANDS),
    ("font-variant", font::VARIANT),
    ("size", &["width", "height"]),
    ("min-size", &["min-width", "min-height"]),
    ("max-size", &["max-width", "max-height"]),
    (
        "margin",
        &["margin-top", "margin-right", "margin-bottom", "margin-left"],
    ),
    (
        "padding",
        &[
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
        ],
    ),
    ("inset", &["top", "right", "bottom", "left"]),
    (
        "border-color",
        &[
            "border-top-color",
            "border-right-color",
            "border-bottom-color",
            "border-left-color",
        ],
    ),
    (
        "border-style",
        &[
            "border-top-style",
            "border-right-style",
            "border-bottom-style",
            "border-left-style",
        ],
    ),
    (
        "border-width",
        &[
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
        ],
    ),
    (
        "scroll-padding",
        &[
            "scroll-padding-top",
            "scroll-padding-right",
            "scroll-padding-bottom",
            "scroll-padding-left",
        ],
    ),
    (
        "scroll-margin",
        &[
            "scroll-margin-top",
            "scroll-margin-right",
            "scroll-margin-bottom",
            "scroll-margin-left",
        ],
    ),
    (
        "scroll-margin-inline",
        &["scroll-margin-inline-start", "scroll-margin-inline-end"],
    ),
    (
        "scroll-margin-block",
        &["scroll-margin-block-start", "scroll-margin-block-end"],
    ),
    (
        "scroll-padding-inline",
        &["scroll-padding-inline-start", "scroll-padding-inline-end"],
    ),
    (
        "scroll-padding-block",
        &["scroll-padding-block-start", "scroll-padding-block-end"],
    ),
    (
        "margin-inline",
        &["margin-inline-start", "margin-inline-end"],
    ),
    ("margin-block", &["margin-block-start", "margin-block-end"]),
    (
        "padding-inline",
        &["padding-inline-start", "padding-inline-end"],
    ),
    (
        "padding-block",
        &["padding-block-start", "padding-block-end"],
    ),
    ("inset-inline", &["inset-inline-start", "inset-inline-end"]),
    ("inset-block", &["inset-block-start", "inset-block-end"]),
    (
        "border-inline-color",
        &["border-inline-start-color", "border-inline-end-color"],
    ),
    (
        "border-block-color",
        &["border-block-start-color", "border-block-end-color"],
    ),
    (
        "border-inline-style",
        &["border-inline-start-style", "border-inline-end-style"],
    ),
    (
        "border-block-style",
        &["border-block-start-style", "border-block-end-style"],
    ),
    (
        "border-inline-width",
        &["border-inline-start-width", "border-inline-end-width"],
    ),
    (
        "border-block-width",
        &["border-block-start-width", "border-block-end-width"],
    ),
    ("gap", &["row-gap", "column-gap"]),
    ("overflow", &["overflow-x", "overflow-y"]),
    (
        "overscroll-behavior",
        &["overscroll-behavior-x", "overscroll-behavior-y"],
    ),
];

pub(super) fn group(name: &str) -> &'static [&'static str] {
    GROUPS
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(&[], |(_, v)| v)
}

fn expand(declaration: Declaration) -> Vec<Declaration> {
    let names = group(&declaration.name);
    let border = matches!(
        declaration.name.as_str(),
        "border"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-radius"
    );
    let decoration = !decorations::longhands(&declaration.name).is_empty();
    if matches!(
        declaration.name.as_str(),
        "font"
            | "font-variant"
            | "flex"
            | "flex-flow"
            | "contain-intrinsic-size"
            | "grid"
            | "grid-template"
            | "grid-area"
            | "grid-row"
            | "grid-column"
    ) || decoration
        || border
    {
        let expand = if border {
            borders::expand
        } else if decoration {
            decorations::expand
        } else if declaration.name == "contain-intrinsic-size" {
            super::computed::contain::expand
        } else if matches!(declaration.name.as_str(), "grid" | "grid-template") {
            super::computed::grid::template::expand
        } else if declaration.name.starts_with("grid-") {
            super::computed::grid::expand
        } else if declaration.name.starts_with("flex") {
            super::computed::flex::expand
        } else {
            font::expand
        };
        if !["var", "env", "attr"]
            .iter()
            .any(|key| super::computed::contains_function(&declaration.value, key))
            && let Some(parts) = expand(&declaration.name, &declaration.value)
        {
            return names
                .iter()
                .zip(parts)
                .map(|(&name, value)| Declaration {
                    name: name.into(),
                    value,
                    important: declaration.important,
                })
                .collect();
        }
        return vec![declaration];
    }
    if names.is_empty() {
        return vec![declaration];
    }
    let parts: Vec<_> = declaration
        .value
        .iter()
        .filter(|part| !matches!(part, Component::Token(Token::Whitespace)))
        .collect();
    // A substitution can yield any number of components. Keep the original
    // shorthand until the computed-value phase in that case.
    if parts.is_empty() || parts.len() > names.len() || parts.iter().any(|v|
        matches!(v, Component::Function { name, .. } if name.eq_ignore_ascii_case("var") || name.eq_ignore_ascii_case("env")))
    {
        return vec![declaration];
    }
    names
        .iter()
        .enumerate()
        .map(|(index, &name)| {
            let i = match (index, parts.len()) {
                (_, 1) => 0,
                (2, 2) => 0,
                (3, 2 | 3) => 1,
                (i, _) => i,
            };
            Declaration {
                name: name.into(),
                value: vec![parts[i].clone()],
                important: declaration.important,
            }
        })
        .collect()
}

pub(crate) fn parse(text: &str) -> Vec<Declaration> {
    parse_in(text, false)
}

pub(crate) fn parse_in(text: &str, quirks: bool) -> Vec<Declaration> {
    parse_components(&syntax::group(text), quirks)
}

pub(crate) fn parse_components(input: &[Component], quirks: bool) -> Vec<Declaration> {
    let mut result: Vec<Option<Declaration>> = Vec::new();
    let mut positions = HashMap::<String, usize>::default();
    for mut decl in super::quirks::declarations(input, quirks) {
        decl.name = property(&decl.name);
        if !known(&decl.name) || !supports_declaration(&decl.name, &decl.value) {
            continue;
        }
        for item in expand(decl) {
            if let Some(&old) = positions.get(&item.name) {
                if !item.important && result[old].as_ref().is_some_and(|d| d.important) {
                    continue;
                }
                result[old] = None;
            }
            positions.insert(item.name.clone(), result.len());
            result.push(Some(item));
        }
    }
    result.into_iter().flatten().collect()
}

// Composite shorthands that the cascade represents as a single declaration.
// Setting one replaces its constituent longhands even if their current
// importance differs or they were appended after a previous shorthand.
fn constituent(name: &str, longhand: &str) -> bool {
    match name {
        "background" => matches!(
            longhand,
            "background-color"
                | "background-image"
                | "background-position"
                | "background-size"
                | "background-repeat"
                | "background-origin"
                | "background-clip"
                | "background-attachment"
        ),
        "font" => matches!(longhand, "font-variant" | "font-stretch"),
        "flex" => matches!(longhand, "flex-grow" | "flex-shrink" | "flex-basis"),
        "flex-flow" => matches!(longhand, "flex-direction" | "flex-wrap"),
        "columns" => matches!(longhand, "column-count" | "column-width"),
        "place-content" => matches!(longhand, "align-content" | "justify-content"),
        "place-items" => matches!(longhand, "align-items" | "justify-items"),
        "place-self" => matches!(longhand, "align-self" | "justify-self"),
        "animation" | "transition" | "list-style" | "border-top" | "border-left"
        | "border-right" | "border-bottom" => longhand
            .strip_prefix(name)
            .is_some_and(|s| s.starts_with('-')),
        "border" => ["border-top", "border-left", "border-right", "border-bottom"]
            .iter()
            .any(|&edge| {
                longhand == edge
                    || matches!(
                        longhand.strip_prefix(edge),
                        Some("-color" | "-style" | "-width")
                    )
            }),
        _ => false,
    }
}

pub(crate) fn set(
    declarations: &mut Vec<Declaration>,
    name: &str,
    value: &str,
    important: bool,
    quirks: bool,
) -> bool {
    if !known(name) {
        return false;
    }
    if value.is_empty() {
        return remove(declarations, name);
    }
    let (components, balanced) = syntax::group_with_balance(value);
    if !balanced
        || components
            .iter()
            .any(|v| matches!(v, Component::Token(Token::Semicolon)))
    {
        return false;
    }
    let mut input = vec![
        Component::Token(Token::Ident(name.into())),
        Component::Token(Token::Colon),
    ];
    input.extend(components);
    let Some(mut decl) = syntax::parse_declaration(&input) else {
        return false;
    };
    if quirks {
        super::quirks::adjust(&mut decl);
    }
    if decl.important || !supports_declaration(name, &decl.value) {
        return false;
    }
    decl.important = important;
    let parts = expand(decl);
    let names = group(name);
    let old = declarations.len();
    declarations.retain(|d| !constituent(name, &d.name));
    let mut changed = old != declarations.len();
    if !names.is_empty() {
        let old_len = declarations.len();
        declarations.retain(|d| {
            if parts.len() == 1 {
                !names.contains(&d.name.as_str())
            } else {
                d.name != name
            }
        });
        changed |= old_len != declarations.len();
    }
    for part in parts {
        if let Some(old) = declarations.iter_mut().find(|item| item.name == part.name) {
            changed |= part != *old;
            *old = part;
        } else {
            declarations.push(part);
            changed = true;
        }
    }
    changed
}

pub(crate) fn remove(declarations: &mut Vec<Declaration>, name: &str) -> bool {
    let names = group(name);
    let old = declarations.len();
    declarations.retain(|item| {
        item.name != name && !names.contains(&item.name.as_str()) && !constituent(name, &item.name)
    });
    old != declarations.len()
}

fn wide_keyword(s: &str) -> bool {
    matches!(
        s,
        "revert" | "revert-layer" | "unset" | "initial" | "inherit"
    )
}

// CSSOM converts a literal opacity percentage to a number in the
// serialized declaration. Typed OM reifies the unit of the authored token.
pub(crate) fn typed(declarations: &[Declaration], property: &str) -> Option<String> {
    if property == "opacity"
        && let Some(d) = declarations.iter().find(|d| d.name == property)
        && let [Component::Token(Token::Percentage(n))] = d.value.as_slice()
    {
        return Some(format!("{}%", n.value));
    }
    get(declarations, property).map(|(value, _)| value)
}

pub(crate) fn get(declarations: &[Declaration], property: &str) -> Option<(String, bool)> {
    if let Some(item) = declarations.iter().find(|d| d.name == property) {
        return Some((specified(item), item.important));
    }
    let names = group(property);
    let &first_name = names.first()?;
    let first = declarations.iter().find(|d| d.name == first_name)?;
    let mut values = Vec::with_capacity(names.len());
    for &name in names {
        let item = declarations.iter().find(|d| d.name == name)?;
        if first.important != item.important {
            return None;
        }
        values.push(specified(item));
    }
    if values.iter().any(|s| wide_keyword(s)) && values.iter().any(|s| s != &values[0]) {
        return None;
    }
    if wide_keyword(&values[0]) {
        return Some((values[0].clone(), first.important));
    }
    if matches!(
        property,
        "border"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-radius"
    ) {
        return Some((borders::compose(property, &values)?, first.important));
    }
    if !decorations::longhands(property).is_empty() {
        return Some((decorations::compose(property, &values), first.important));
    }
    if matches!(property, "grid" | "grid-template") {
        return Some((
            super::computed::grid::template::compose(&values)?,
            first.important,
        ));
    }
    if matches!(property, "grid-area" | "grid-row" | "grid-column") {
        return Some((super::computed::grid::compose(&values), first.important));
    }
    if property == "flex-flow" {
        return Some((
            super::computed::flex::flow_text(&values[0], &values[1]),
            first.important,
        ));
    }
    if matches!(property, "font" | "font-variant") {
        let value = font::compose(property, &values, false)?;
        return Some((value, first.important));
    }
    if values.len() == 4 && values[1] == values[3] {
        values.pop();
        if values[0] == values[2] {
            values.pop();
        }
    }
    if values.len() == 2 && values[0] == values[1] {
        values.pop();
    }
    Some((values.join(" "), first.important))
}

fn specified(item: &Declaration) -> String {
    if matches!(
        item.name.as_str(),
        "border-block"
            | "border-inline"
            | "border-block-start"
            | "border-block-end"
            | "border-inline-start"
            | "border-inline-end"
    ) && !item
        .value
        .iter()
        .any(|v| matches!(v,Component::Function{name,..} if name.eq_ignore_ascii_case("var")))
        && let Some(parts) = borders::expand(&item.name, &item.value)
        && parts.len() == 3
    {
        let text = [
            decorations::specified_length(&parts[0][0]),
            serialize_components(&parts[1]),
            super::computed::specified_color(&parts[2][0]).unwrap_or_default(),
        ];
        return decorations::compose("column-rule", &text);
    }
    if item.name.starts_with("grid-")
        && let Some(value) = super::computed::grid::specified(&item.name, &item.value)
    {
        return value;
    }
    if item.name == "contain"
        && let Some(value) = super::computed::contain::specified(&item.value)
    {
        return value;
    }
    if item.name == "flex-basis"
        && let [part @ Component::Function { name, .. }] = item.value.as_slice()
        && name.eq_ignore_ascii_case("calc")
        && let Component::Function { arguments, .. } = part
        && !arguments
            .iter()
            .any(|v| matches!(v, Component::Function { .. } | Component::Block { .. }))
    {
        return decorations::specified_length(part);
    }
    if item.name.starts_with("flex-")
        && let Some(value) = super::computed::flex::specified(&item.value)
    {
        return value;
    }
    if item.name == "aspect-ratio"
        && let Some(value) = super::computed::aspect::specified(&item.value)
    {
        return value;
    }
    if item.name.starts_with("font-")
        && let Some(v) = font::specified(&item.name, &item.value)
    {
        return v;
    }
    if item.name == "opacity"
        && let Some(v) = super::computed::specified_opacity(&item.value)
    {
        return v;
    }
    if let Some(value) = super::computed::typography::specified(&item.name, &item.value) {
        return value;
    }
    if let Some(value) = super::computed::alignment::specified(&item.name, &item.value) {
        return value;
    }
    if item.name.starts_with("--") {
        return serialize_components(&item.value);
    }
    let mut output = String::new();
    for part in &item.value {
        match part {
            Component::Function { name, .. }
                if name.eq_ignore_ascii_case("calc")
                    && (zero_length(&item.name) || item.name == "border-spacing") =>
            {
                output.push_str(&decorations::specified_length(part))
            }
            Component::Token(Token::Number(v)) if v.value.is_finite() => {
                if v.value == 0.0 && zero_length(&item.name) {
                    output.push_str("0px");
                } else {
                    output.push_str(&v.value.to_string());
                }
            }
            Component::Token(Token::Percentage(v)) if v.value.is_finite() => {
                output.push_str(&v.value.to_string());
                output.push('%');
            }
            Component::Token(Token::Dimension(v, unit)) if v.value.is_finite() => {
                output.push_str(&v.value.to_string());
                output.push_str(&unit.to_ascii_lowercase());
            }
            Component::Token(Token::Hash { .. } | Token::Ident(_)) | Component::Function { .. }
                if item.name.ends_with("color")
                    || matches!(item.name.as_str(), "background" | "border") =>
            {
                output.push_str(
                    &super::computed::specified_color(part)
                        .unwrap_or_else(|| serialize_components(std::slice::from_ref(part))),
                );
            }
            Component::Token(Token::Comma) => {
                if output.ends_with(' ') {
                    output.pop();
                }
                output.push_str(", ");
            }
            Component::Token(Token::Whitespace) if output.ends_with(' ') => {}
            _ => output.push_str(&serialize_components(std::slice::from_ref(part))),
        }
    }
    output
}

fn zero_length(name: &str) -> bool {
    name.starts_with("margin-")
        || name.starts_with("padding-")
        || name.starts_with("inset-")
        || name.starts_with("scroll-padding-")
        || name.starts_with("scroll-margin-")
        || name.ends_with("-width")
        || name.ends_with("-height") && name != "line-height"
        || matches!(
            name,
            "top"
                | "left"
                | "bottom"
                | "right"
                | "width"
                | "height"
                | "font-size"
                | "letter-spacing"
                | "word-spacing"
                | "row-gap"
                | "column-gap"
                | "flex-basis"
                | "contain-intrinsic-width"
                | "contain-intrinsic-height"
                | "contain-intrinsic-block-size"
                | "contain-intrinsic-inline-size"
                | "inline-size"
                | "block-size"
                | "text-indent"
                | "outline-offset"
        )
}

pub(crate) fn serialize(declarations: &[Declaration]) -> String {
    let mut output = String::new();
    let mut used = HashSet::default();
    for (index, item) in declarations.iter().enumerate() {
        if used.contains(&item.name.as_str()) {
            continue;
        }
        let mut name = item.name.as_str();
        let mut value = None;
        // Only combine consecutive sides. Moving a physical declaration past
        // a logical one can change its effect in a different writing mode.
        // Preserve physical dimensions in cssText and nested declarations.
        // The size shorthands remain queryable via getPropertyValue().
        if let Some((short, names, shorthand)) = GROUPS.iter().find_map(|&(short, names)| {
            if matches!(short, "size" | "min-size" | "max-size")
                || names[0] != name
                || !declarations[index..]
                    .iter()
                    .take(names.len())
                    .map(|v| v.name.as_str())
                    .eq(names.iter().copied())
            {
                return None;
            }
            get(declarations, short).map(|(value, _)| (short, names, value))
        }) {
            name = short;
            value = Some(shorthand);
            used.extend(names.iter().copied());
        }
        if !output.is_empty() {
            output.push(' ');
        }
        output.push_str(name);
        output.push_str(": ");
        output.push_str(&value.unwrap_or_else(|| specified(item)));
        if item.important {
            output.push_str(" !important");
        }
        output.push(';');
    }
    output
}

pub(crate) fn valid_selector_text(text: &str, nested: bool) -> Option<String> {
    let (parts, balanced) = syntax::group_with_balance(text);
    if !balanced {
        return None;
    }
    if nested {
        super::selectors::nested_selectors(&parts, &std::sync::Arc::from([]))?;
    } else {
        super::parse_selector_list(&parts)?;
    }
    Some(selector_text(&parts, nested))
}

pub(crate) fn selector_text(parts: &[Component], nested: bool) -> String {
    fn contains_parent(items: &[Component]) -> bool {
        items.iter().any(|v| match v {
            Component::Token(Token::Delim('&')) => true,
            Component::Function { arguments, .. } => contains_parent(arguments),
            _ => false,
        })
    }
    parts
        .split(|v| matches!(v, Component::Token(Token::Comma)))
        .map(|items| {
            let text = serialize_components(items);
            let text = text.trim();
            if nested && (text.starts_with(['>', '+', '~']) || !contains_parent(items)) {
                format!("& {text}")
            } else {
                text.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}
