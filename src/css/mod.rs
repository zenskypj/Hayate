mod syntax;
mod tokenizer;
mod worker;
mod worker_protocol;

pub use syntax::{Component, Declaration, Rule, Stylesheet, parse_declarations, parse_stylesheet};
pub(crate) use syntax::{import_prelude, stylesheet_url};
pub use tokenizer::{Number, Token, Tokenizer};
pub(crate) use worker::parse_isolated_stylesheet;
pub use worker_protocol::run_stylesheet_worker;

mod cascade;
pub(crate) mod cssom;
pub(crate) mod font_descriptors;
mod hints;
mod invalidation;
mod layers;
mod media;
mod name;
pub(crate) mod nesting;
mod quirks;
pub use layers::LayerName;
pub(crate) use layers::{layer_block, layer_statement};
pub(crate) use media::{ContainerQueries, MediaQueries, device_pixel_ratio, image_source_size};
pub use name::Name;
mod selectors;
mod supports;
pub(crate) use supports::{supports_property, supports_text};

pub(crate) use cascade::{CANDIDATES, MATCH_NANOS, ORDERED_CALLS, ORDERED_NANOS, SELECTORS};
pub use cascade::{Cascade, Viewport};
pub(crate) use cascade::{LayoutCascade, PseudoStyles, ShadowStyles, StyleRecord};
pub(crate) use selectors::PseudoElement;
pub use selectors::{Selector, Specificity, parse_selector_list};

pub fn compile_selectors(selector: &str) -> Option<Vec<Selector>> {
    let (parts, balanced) = syntax::group_with_balance(selector);
    if !balanced {
        return None;
    }
    parse_selector_list(&parts)
}

pub fn parse_inline_declarations(text: &str) -> Vec<Declaration> {
    let mut declarations = parse_declarations(&syntax::group(text));
    declarations.retain_mut(|declaration| match declaration.name.as_str() {
        "direction" | "unicode-bidi" | "writing-mode" => {
            computed::supports_declaration(&declaration.name, &declaration.value)
        }
        "overflow-wrap" | "word-wrap" => {
            declaration.name = "overflow-wrap".into();
            computed::supports_declaration(&declaration.name, &declaration.value)
        }
        _ => true,
    });
    declarations
}

pub(crate) fn canvas_color(text: &str) -> Option<Color> {
    computed::canvas_color(text)
}

pub fn serialize_declarations(declarations: &[Declaration]) -> String {
    let mut result = String::new();
    for declaration in declarations {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(&declaration.name);
        result.push_str(": ");
        result.push_str(&serialize_components(&declaration.value));
        if declaration.important {
            result.push_str(" !important");
        }
        result.push(';');
    }
    result
}

pub fn serialize_components(values: &[Component]) -> String {
    computed::serialize_components(values)
}

pub fn parse_inline_declaration(name: &str, value: &str) -> Option<Declaration> {
    let text = format!("{name}: {value}");
    let mut declarations = parse_inline_declarations(&text);
    (declarations.len() == 1 && !declarations[0].important).then(|| declarations.remove(0))
}

mod computed;
pub(crate) use computed::Registration;
pub(crate) use computed::TextTransform;
pub use computed::{
    Alignment, AspectRatio, Border, BorderStyle, BoxShadow, BoxSizing, Clear, Color, ComputedStyle,
    Display, FlexDirection, FlexWrap, Float, Font, GridArea, GridAreas, GridAutoFlow, GridLine,
    GridPlacement, Length, LineHeight, LinearGradient, ListStylePosition, ListStyleType, ObjectFit,
    Overflow, OverflowWrap, Position, Size, TextAlign, TextOverflow, Track, TrackBreadth,
    TransformOp, UnicodeBidi, WhiteSpace, WordBreak, WritingMode,
};
pub(crate) use computed::{
    Cursor, Decoration, LineStyle, Outline, PaintAnimation, TransitionState,
};

pub(crate) use computed::{
    BackgroundBox, CaptionSide, ClipShape, ColorFilter, GradientShape, InkShadow, MAX_TRACKS,
    PaintImage, PaintSize, PaintStop, RadialSize, Repeat, STYLE_NAMES, SVG_ATTRIBUTES,
    VerticalAlign, canvas_font_needs_source, canvas_letter_spacing, canvas_text_font, css_px,
    mix_colors, svg_intrinsic_length,
};
pub(crate) use media::set_prefers_dark;

pub(crate) use computed::{ContainerType, GridRepeat, UserSelect};

pub(crate) use cascade::QueryContainer;
