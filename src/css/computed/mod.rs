pub(super) mod alignment;
mod animation;
pub(super) mod aspect;
mod attributes;
pub use aspect::AspectRatio;
mod background;
pub(super) mod borders;
pub(crate) use animation::PaintAnimation;
pub(crate) use background::BackgroundBox;
mod transition;
pub(crate) use transition::TransitionState;
pub(super) mod contain;
pub(super) mod decorations;
pub(crate) use decorations::{Decoration, LineStyle};
mod filter;
pub use filter::InkShadow;
mod gradient;
mod shapes;
mod motion_path;
pub(crate) use shapes::{ClipPath, ClipShape};
pub(crate) use gradient::{PaintStop, mix as mix_colors};
pub use gradient::{GradientShape, LinearGradient, RadialSize};
pub(super) mod flex;
pub(super) mod font;
pub(super) mod grid;
mod keywords;
mod markers;
mod math_serialization;
pub(crate) use filter::ColorFilter;
mod paint_image;
mod playback;
mod query;
mod registration;
pub(super) use query::QueryStyle;
mod rollback;
pub(crate) use registration::Registration;
mod serialized;
mod svg;
mod text;
pub(crate) use svg::ATTRIBUTES as SVG_ATTRIBUTES;
pub(super) mod typography;
pub(crate) use serialized::{STYLE_NAMES, css_px};
use text::{TabSize, TextIndent};
use values::color_space::{self, FloatColor};
pub(super) use values::{is_named_color, specified_opacity};
mod values;

use crate::hash::{HashMap, HashSet};
use std::{rc::Rc, sync::Arc};

use super::{
    Cascade, Component, Token, Viewport,
    cascade::{Entry, Rollback, SharedStyle},
};
use crate::html::{Document, NodeId, forms::FormState};

pub use grid::{GridArea, GridAreas, GridAutoFlow, GridLine, GridPlacement, Track, TrackBreadth};
pub(crate) use grid::{GridRepeat, MAX_TRACKS};
pub(crate) use playback::MotionEvent;
pub(crate) use paint_image::{PaintImage, PaintSize, Repeat};
pub use values::{BoxShadow, Color, Length, ObjectFit, Outline, Size, TransformOp};
use values::{
    box_shadow as box_shadow_value, color, corner_radius, deferred_size, ident, length, non_space,
    number, opacity, radius, size, transform_ops, transform_origin,
};

pub(crate) fn svg_intrinsic_length(
    value: &str,
    font: f64,
    root: f64,
    viewport: Viewport,
) -> Option<f64> {
    let value = value.trim();
    let absolute = if let Ok(number) = value.parse::<f64>() {
        number
    } else {
        let values = super::syntax::group(value);
        let values = non_space(&values);
        let [value] = values.as_slice() else {
            return None;
        };
        size(
            value,
            Units {
                zoom: 1.0,
                length_percentage: true,
                font,
                root,
                viewport,
                container: None,
            },
        )?
        .definite(None)?
    };
    (absolute.is_finite() && absolute >= 0.0).then(|| absolute.min(100_000.0))
}

macro_rules! keywords {
    ($(#[$attr:meta])* $name:ident: $($word:literal => $variant:ident),+ $(,)?) => {
        $(#[$attr])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),+ }
        impl $name {
            #[allow(dead_code)]
            pub(crate) fn as_css(self) -> &'static str {
                match self { $(Self::$variant => $word,)+ }
            }
            fn parse(value: &Component) -> Option<Self> {
                match ident(value)?.to_ascii_lowercase().as_str() {
                    $($word => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    }
}

keywords!(Display: "none" => None, "contents" => Contents, "inline" => Inline, "block" => Block,
    "inline-block" => InlineBlock, "flow-root" => FlowRoot, "flex" => Flex, "inline-flex" => InlineFlex, "grid" => Grid, "inline-grid" => InlineGrid, "table" => Table, "inline-table" => InlineTable,
    "table-row-group" => TableRowGroup, "table-header-group" => TableRowGroupHeader,
    "table-footer-group" => TableRowGroupFooter, "table-row" => TableRow, "table-cell" => TableCell,
    "table-column" => TableColumn, "table-column-group" => TableColumnGroup,
    "table-caption" => TableCaption, "list-item" => ListItem, "ruby" => Ruby, "ruby-text" => RubyText);
impl Display {
    fn parse_list(values: &[&Component]) -> Option<Self> {
        let [a, b] = values else {
            let [v] = values else { return None };
            return match ident(v)?.to_ascii_lowercase().as_str() {
                "flow" => Some(Self::Block),
                "-webkit-flex" => Some(Self::Flex),
                "-webkit-inline-flex" => Some(Self::InlineFlex),
                _ => Self::parse(v),
            };
        };
        let a = ident(a)?.to_ascii_lowercase();
        let b = ident(b)?.to_ascii_lowercase();
        let (outside, inside) = if matches!(b.as_str(), "inline" | "block") {
            (b.as_str(), a.as_str())
        } else {
            (a.as_str(), b.as_str())
        };
        Some(match (outside, inside) {
            ("block", "flow") => Self::Block,
            ("inline", "flow") => Self::Inline,
            ("block", "flow-root") => Self::FlowRoot,
            ("inline", "flow-root") => Self::InlineBlock,
            ("block", "flex") => Self::Flex,
            ("inline", "flex") => Self::InlineFlex,
            ("block", "grid") => Self::Grid,
            ("inline", "grid") => Self::InlineGrid,
            ("block", "table") => Self::Table,
            ("inline", "table") => Self::InlineTable,
            ("inline", "ruby") => Self::Ruby,
            ("block", "list-item") | ("flow", "list-item") | ("list-item", "flow") => {
                Self::ListItem
            }
            _ => return None,
        })
    }
}

keywords!(BoxSizing: "content-box" => Content, "border-box" => Border);
keywords!(TextTransform: "none" => None, "uppercase" => Uppercase, "lowercase" => Lowercase, "capitalize" => Capitalize);
keywords!(WhiteSpace: "normal" => Normal, "nowrap" => NoWrap, "pre" => Pre, "pre-wrap" => PreWrap, "pre-line" => PreLine, "break-spaces" => BreakSpaces, "preserve-breaks nowrap" => PreserveBreaksNoWrap, "break-spaces nowrap" => BreakSpacesNoWrap);
keywords!(ContentVisibility: "visible" => Visible, "auto" => Auto, "hidden" => Hidden);
keywords!(TextOverflow: "clip" => Clip, "ellipsis" => Ellipsis);
keywords!(OverflowWrap: "normal" => Normal, "break-word" => BreakWord, "anywhere" => Anywhere);
keywords!(WordBreak: "normal" => Normal, "break-word" => BreakWord, "break-all" => BreakAll,
    "keep-all" => KeepAll, "keep-hangul" => KeepHangul, "manual" => Manual, "auto-phrase" => AutoPhrase);
keywords!(UserSelect: "contain" => Contain, "auto" => Auto, "none" => None, "text" => Text, "all" => All);
keywords!(Cursor: "auto" => Auto, "default" => Default, "pointer" => Pointer, "text" => Text,
    "vertical-text" => VerticalText, "crosshair" => Crosshair, "move" => Move, "grab" => Grab,
    "grabbing" => Grabbing, "not-allowed" => NotAllowed, "no-drop" => NoDrop, "wait" => Wait,
    "progress" => Progress, "help" => Help, "none" => None, "zoom-in" => ZoomIn, "zoom-out" => ZoomOut,
    "col-resize" => ColResize, "row-resize" => RowResize, "ew-resize" => EwResize,
    "ns-resize" => NsResize, "nesw-resize" => NeswResize, "nwse-resize" => NwseResize,
    "n-resize" => NResize, "s-resize" => SResize, "e-resize" => EResize, "w-resize" => WResize,
    "ne-resize" => NeResize, "nw-resize" => NwResize, "se-resize" => SeResize, "sw-resize" => SwResize,
    "alias" => Alias, "copy" => Copy, "cell" => Cell, "context-menu" => ContextMenu,
    "all-scroll" => AllScroll);
keywords!(TextAlignLast: "auto" => Auto, "start" => Start, "end" => End, "left" => Left, "right" => Right, "center" => Center, "justify" => Justify, "match-parent" => MatchParent);
keywords!(TextAlign: "start" => Start, "end" => End, "left" => Left, "right" => Right,
    "center" => Center, "justify" => Justify,
    "-webkit-center" => WebkitCenter, "-webkit-left" => WebkitLeft, "-webkit-right" => WebkitRight);
keywords!(FlexDirection: "row" => Row, "row-reverse" => RowReverse, "column" => Column, "column-reverse" => ColumnReverse);
keywords!(FlexWrap: "nowrap" => NoWrap, "wrap" => Wrap, "wrap-reverse" => WrapReverse);
keywords!(Alignment: "stretch" => Stretch, "normal" => Normal, "auto" => Auto, "start" => Start, "end" => End,
    "flex-start" => FlexStart, "flex-end" => FlexEnd, "center" => Center, "space-between" => SpaceBetween,
    "space-around" => SpaceAround, "space-evenly" => SpaceEvenly, "baseline" => Baseline, "left" => Left, "right" => Right,
    "self-start" => SelfStart, "self-end" => SelfEnd, "flow-start" => FlowStart,
    "flow-end" => FlowEnd, "legacy" => Legacy);
keywords!(Position: "static" => Static, "relative" => Relative, "absolute" => Absolute, "fixed" => Fixed, "sticky" => Sticky);
keywords!(Overflow: "visible" => Visible, "hidden" => Hidden, "clip" => Clip, "auto" => Auto, "scroll" => Scroll);
impl Overflow {
    pub(crate) fn scrollable(self) -> bool {
        !matches!(self, Self::Visible | Self::Clip)
    }
}

keywords!(ListStyleType: "none" => None, "disc" => Disc, "circle" => Circle, "square" => Square,
    "disclosure-open" => DisclosureOpen, "disclosure-closed" => DisclosureClosed,
    "decimal" => Decimal, "decimal-leading-zero" => DecimalLeadingZero,
    "lower-alpha" => LowerAlpha, "lower-latin" => LowerLatin,
    "upper-alpha" => UpperAlpha, "upper-latin" => UpperLatin,
    "lower-roman" => LowerRoman, "upper-roman" => UpperRoman);
keywords!(ListStylePosition: "outside" => Outside, "inside" => Inside);

keywords!(UnicodeBidi: "normal" => Normal, "embed" => Embed, "isolate" => Isolate, "bidi-override" => Override, "isolate-override" => IsolateOverride, "plaintext" => Plaintext);
keywords!(WritingMode: "horizontal-tb" => HorizontalTb, "vertical-lr" => VerticalLr, "vertical-rl" => VerticalRl);
keywords!(Float: "none" => None, "left" => Left, "right" => Right);
keywords!(Clear: "none" => None, "left" => Left, "right" => Right, "both" => Both);
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum VerticalAlign {
    Baseline,
    Top,
    Bottom,
    TextTop,
    TextBottom,
    Middle,
    BaselineMiddle,
    Sub,
    Super,
    Shift(Length),
}

impl VerticalAlign {
    fn parse(value: &Component, units: Units) -> Option<Self> {
        Some(match ident(value).map(str::to_ascii_lowercase).as_deref() {
            Some("baseline") => Self::Baseline,
            Some("top") => Self::Top,
            Some("bottom") => Self::Bottom,
            Some("text-top") => Self::TextTop,
            Some("text-bottom") => Self::TextBottom,
            Some("middle") => Self::Middle,
            Some("-webkit-baseline-middle") => Self::BaselineMiddle,
            Some("sub") => Self::Sub,
            Some("super") => Self::Super,
            _ => Self::Shift(length(value, units)?),
        })
    }
}
keywords!(CaptionSide: "top" => Top, "bottom" => Bottom);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Factor(f64),
    Pixels(f64),
}

pub(super) fn canvas_color(text: &str) -> Option<Color> {
    let components = super::syntax::group(text);
    let values = non_space(&components);
    match values.as_slice() {
        [value] => color(value, Color::BLACK),
        _ => None,
    }
}

pub(super) use values::{Numeric, Units, numeric};

pub(super) fn media_math_text(value: &Component) -> String {
    math_serialization::math(value)
}

pub(super) fn media_length(value: &Component, viewport: Viewport) -> Option<f64> {
    let length = length(value, Units::media(viewport))?;
    (length.percent == 0.0).then_some(length.pixels)
}

impl Units {
    pub(super) fn media(viewport: Viewport) -> Self {
        Self {
            zoom: 1.0,
            length_percentage: false,
            font: 16.0,
            root: 16.0,
            container: None,
            viewport,
        }
    }
}

impl LineHeight {
    pub fn resolve(self, font_size: f64, normal: f64) -> f64 {
        match self {
            Self::Normal => normal,
            Self::Factor(factor) => factor * font_size,
            Self::Pixels(pixels) => pixels,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Font {
    #[serde(default)]
    pub(crate) web_context: Option<u64>,
    pub family: super::Name,
    pub size: f64,
    pub weight: i32,
    pub italic: bool,
    pub(crate) language: Option<super::Name>,
    #[serde(default)]
    pub(crate) features: super::Name,
    #[serde(default)]
    pub letter_spacing: f64,
    #[serde(default)]
    pub word_spacing: f64,
}

keywords!(
    #[derive(serde::Serialize, serde::Deserialize)]
    BorderStyle: "none" => None, "hidden" => Hidden, "solid" => Solid, "dashed" => Dashed,
    "dotted" => Dotted, "double" => Double, "groove" => Groove, "ridge" => Ridge,
    "inset" => Inset, "outset" => Outset,
);

impl BorderStyle {
    pub fn visible(self) -> bool {
        !matches!(self, Self::None | Self::Hidden)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: Length,
    pub style: BorderStyle,
    pub color: Option<Color>,
}

impl Default for Border {
    fn default() -> Self {
        Self {
            width: Length::px(3.0),
            style: BorderStyle::None,
            color: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ContainerType {
    #[default]
    Normal,
    InlineSize,
    Size,
}

impl ContainerType {
    fn parse(value: &Component) -> Option<Self> {
        let keyword = ident(value)?;
        if keyword.eq_ignore_ascii_case("normal") {
            Some(Self::Normal)
        } else if keyword.eq_ignore_ascii_case("inline-size") {
            Some(Self::InlineSize)
        } else if keyword.eq_ignore_ascii_case("size") {
            Some(Self::Size)
        } else {
            None
        }
    }
}

fn container_names(values: &[&Component]) -> Option<Vec<String>> {
    if values.len() == 1 && ident(values[0]).is_some_and(|name| name.eq_ignore_ascii_case("none")) {
        return Some(Vec::new());
    }
    if values.is_empty() {
        return None;
    }
    values
        .iter()
        .map(|value| {
            let name = ident(value)?;
            (!["none", "and", "or", "not", "default"]
                .iter()
                .any(|word| name.eq_ignore_ascii_case(word)))
            .then(|| name.to_owned())
        })
        .collect()
}

/// Inherit the parent's resolved variables by reference. A local None masks
/// an inherited value (initial or invalid at computed-value time).
#[derive(Debug, Default)]
pub(super) struct CustomProperties {
    parent: Option<Rc<Self>>,
    local: HashMap<String, Option<Rc<Vec<Component>>>>,
    depth: usize,
}

impl CustomProperties {
    fn inherit(parent: &Rc<Self>) -> Self {
        if parent.depth >= 32 {
            // Bound lookup and drop depth even for adversarial nesting.
            let local = parent
                .keys()
                .map(|key| (key.clone(), parent.lookup(key).cloned()))
                .collect();
            return Self {
                local,
                ..Self::default()
            };
        }
        Self {
            parent: Some(Rc::clone(parent)),
            depth: parent.depth + 1,
            ..Self::default()
        }
    }

    fn lookup(&self, name: &str) -> Option<&Rc<Vec<Component>>> {
        let mut current = Some(self);
        while let Some(layer) = current {
            if let Some(value) = layer.local.get(name) {
                return value.as_ref();
            }
            current = layer.parent.as_deref();
        }
        None
    }

    fn get(&self, name: &str) -> Option<&Vec<Component>> {
        self.lookup(name).map(Rc::as_ref)
    }

    fn keys(&self) -> impl Iterator<Item = &String> {
        let mut visible = HashMap::default();
        let mut current = Some(self);
        while let Some(layer) = current {
            for (key, value) in &layer.local {
                visible.entry(key).or_insert(value.is_some());
            }
            current = layer.parent.as_deref();
        }
        visible
            .into_iter()
            .filter_map(|(key, present)| present.then_some(key))
    }
}

#[derive(Clone, Debug)]
pub struct ComputedStyle {
    pub display: Display,
    pub(crate) container_names: Vec<String>,
    pub(crate) container_type: ContainerType,
    pub list_style_type: ListStyleType,
    pub list_style_position: ListStylePosition,
    pub font: Font,
    font_size_basis: FontSizeBasis,
    pub color: Color,
    pub(crate) svg_fill: Option<Color>,
    pub(crate) svg_stroke: Option<Color>,
    pub background: Color,
    // CSSOM and currentcolor must retain coordinates before gamut mapping.
    precise_color: Option<Rc<FloatColor>>,
    precise_background: Option<Rc<FloatColor>>,
    pub background_image: Option<LinearGradient>,
    pub(crate) background_clip_text: bool,
    pub(crate) text_gradient: Option<Arc<LinearGradient>>,
    background_layers: Option<Rc<background::Background>>,
    pub(crate) mask_image: PaintImage,
    pub opacity: f64,
    pub(crate) filters: Vec<ColorFilter>,
    pub(crate) scrollbar_width: ScrollbarWidth,
    pub(crate) isolate: bool,
    animation: animation::Animation,
    more_animations: animation::Others,
    pub(crate) paint_animation: Option<Arc<PaintAnimation>>,
    transition: transition::Transitions,
    pub radius: [[Length; 2]; 4],
    pub object_fit: ObjectFit,
    pub object_position: [Length; 2],
    pub translate: Option<[Length; 2]>,
    pub rotate: Option<f64>,
    pub scale: Option<[f64; 2]>,
    pub transform: Vec<TransformOp>,
    pub transform_origin: [Length; 2],
    pub box_shadows: Vec<BoxShadow>,
    pub aspect_ratio: AspectRatio,
    pub text_transform: TextTransform,
    pub(crate) text_indent: TextIndent,
    pub(crate) tab_size: TabSize,
    pub line_height: LineHeight,
    pub white_space: WhiteSpace,
    pub text_overflow: TextOverflow,
    pub line_clamp: Option<usize>,
    pub(crate) legacy_line_clamp: Option<usize>,
    pub(crate) legacy_box: bool,
    pub(crate) legacy_box_vertical: bool,
    pub(crate) color_scheme: ColorScheme,
    pub overflow_wrap: OverflowWrap,
    pub word_break: WordBreak,
    pub writing_mode: WritingMode,
    pub(crate) right_to_left: bool,
    pub unicode_bidi: UnicodeBidi,
    pub text_align: TextAlign,
    pub text_align_last: TextAlignLast,
    pub(crate) user_select: UserSelect,
    pub(crate) cursor: Cursor,
    pub underline: bool,
    pub line_through: bool,
    pub(crate) decoration: Decoration,
    pub width: Size,
    pub height: Size,
    pub min_width: Size,
    pub min_height: Size,
    pub max_width: Size,
    pub max_height: Size,
    pub margin: [Size; 4],
    pub(crate) scroll_margin: [Size; 4],
    pub(crate) scroll_padding: [Size; 4],
    content_visibility: ContentVisibility,
    contain: contain::Containment,
    contain_intrinsic: [contain::IntrinsicSize; 2],
    pub padding: [Size; 4],
    pub border: [Border; 4],
    pub box_sizing: BoxSizing,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_basis: Size,
    pub flex_grow: f64,
    pub flex_shrink: f64,
    pub order: i32,
    alignment: [alignment::Value; 6],
    pub align_items: Alignment,
    pub align_self: Alignment,
    pub align_content: Alignment,
    pub justify_content: Alignment,
    pub row_gap: Length,
    pub column_gap: Length,
    pub(crate) column_gap_normal: bool,
    pub(crate) row_gap_normal: bool,
    pub(crate) column_count: Option<usize>,
    pub(crate) column_width: Option<Length>,
    pub(crate) keep_with_next_column: bool,
    pub(crate) subgrid_columns: bool,
    pub(crate) subgrid_rows: bool,
    pub grid_columns: Vec<Track>,
    pub grid_rows: Vec<Track>,
    pub(crate) grid_column_lines: Vec<Vec<String>>,
    pub(crate) grid_row_lines: Vec<Vec<String>>,
    pub(crate) grid_column_repeat: Option<GridRepeat>,
    pub(crate) grid_row_repeat: Option<GridRepeat>,
    pub grid_areas: GridAreas,
    pub auto_columns: Vec<Track>,
    pub auto_rows: Vec<Track>,
    pub grid_column: GridPlacement,
    pub grid_row: GridPlacement,
    pub grid_auto_flow: GridAutoFlow,
    pub justify_items: Alignment,
    pub justify_self: Alignment,
    pub border_spacing: [Length; 2],
    pub border_collapse: bool,
    pub(crate) vertical_align: VerticalAlign,
    pub(crate) caption_side: CaptionSide,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub z_index: Option<i32>,
    pub inset: [Size; 4],
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub(crate) overflow_clip_margin: (BackgroundBox, f64),
    pub clip_rect: Option<[Option<Length>; 4]>,
    pub(crate) clip_path: Option<Arc<ClipPath>>,
    pub(crate) text_shadows: Option<Arc<Vec<InkShadow>>>,
    pub(crate) backdrop_filters: Vec<ColorFilter>,
    pub(crate) transform_origin_z: f64,
    pub(crate) perspective_origin: [Length; 2],
    offset_path: Option<Arc<motion_path::OffsetPath>>,
    offset_distance: Length,
    offset_rotate: motion_path::OffsetRotate,
    pub(crate) float_shape: Option<Arc<shapes::FloatShape>>,
    pub(crate) shape_margin: Length,
    pub(crate) zoom: Zoom,
    pub visible: bool,
    pub(crate) content: Option<String>,
    pub(crate) pointer_events: bool,
    custom: Rc<CustomProperties>,
    typography: typography::Properties,
}

/// The `zoom` of an element, multiplied with those of its ancestors, and the
/// part of that which root-relative units already include.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Zoom {
    pub own: f64,
    pub total: f64,
    root: f64,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            own: 1.0,
            total: 1.0,
            root: 1.0,
        }
    }
}

fn zoom_factor(value: &[Component]) -> Option<f64> {
    let values = non_space(value);
    let [value] = values.as_slice() else {
        return None;
    };
    match value {
        Component::Token(Token::Percentage(share)) => Some(share.value / 100.0),
        Component::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("normal") => Some(1.0),
        _ => number(value),
    }
    .filter(|factor| factor.is_finite() && *factor >= 0.0)
    // Zero means no zoom, for compatibility.
    .map(|factor| if factor == 0.0 { 1.0 } else { factor })
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Inline,
            container_names: Vec::new(),
            container_type: ContainerType::Normal,
            list_style_type: ListStyleType::Disc,
            list_style_position: ListStylePosition::Outside,
            font_size_basis: FontSizeBasis::Keyword(3),
            font: Font {
                web_context: None,
                family: "serif".into(),
                size: 16.0,
                weight: 400,
                italic: false,
                language: None,
                letter_spacing: 0.0,
                word_spacing: 0.0,
                features: super::Name::default(),
            },
            color: Color::BLACK,
            svg_fill: None,
            svg_stroke: None,
            background: Color::TRANSPARENT,
            precise_color: None,
            precise_background: None,
            background_image: None,
            background_clip_text: false,
            text_gradient: None,
            background_layers: None,
            mask_image: PaintImage::default(),
            opacity: 1.0,
            filters: Vec::new(),
            scrollbar_width: ScrollbarWidth::Auto,
            isolate: false,
            animation: animation::Animation::default(),
            more_animations: None,
            paint_animation: None,
            transition: transition::Transitions::default(),
            radius: [[Length::ZERO; 2]; 4],
            object_fit: ObjectFit::Fill,
            object_position: [Length::percent(0.5), Length::percent(0.5)],
            translate: None,
            rotate: None,
            scale: None,
            transform: Vec::new(),
            transform_origin: [Length::percent(0.5), Length::percent(0.5)],
            box_shadows: Vec::new(),
            aspect_ratio: AspectRatio::default(),
            text_transform: TextTransform::None,
            text_indent: TextIndent::default(),
            tab_size: TabSize::Spaces(8.0),
            line_height: LineHeight::Normal,
            white_space: WhiteSpace::Normal,
            text_overflow: TextOverflow::Clip,
            line_clamp: None,
            legacy_line_clamp: None,
            legacy_box: false,
            legacy_box_vertical: false,
            color_scheme: ColorScheme::Normal,
            overflow_wrap: OverflowWrap::Normal,
            word_break: WordBreak::Normal,
            writing_mode: WritingMode::HorizontalTb,
            right_to_left: false,
            unicode_bidi: UnicodeBidi::Normal,
            text_align: TextAlign::Start,
            text_align_last: TextAlignLast::Auto,
            user_select: UserSelect::Auto,
            cursor: Cursor::Auto,
            underline: false,
            line_through: false,
            decoration: Decoration::default(),
            width: Size::Auto,
            height: Size::Auto,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_width: Size::Auto,
            max_height: Size::Auto,
            margin: [Size::Length(Length::ZERO); 4],
            scroll_margin: [Size::Length(Length::ZERO); 4],
            scroll_padding: [Size::Auto; 4],
            content_visibility: ContentVisibility::Visible,
            contain: Default::default(),
            contain_intrinsic: Default::default(),
            padding: [Size::Length(Length::ZERO); 4],
            border: [Border::default(); 4],
            box_sizing: BoxSizing::Content,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_basis: Size::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            order: 0,
            alignment: alignment::INITIAL,
            align_items: Alignment::Normal,
            align_self: Alignment::Auto,
            align_content: Alignment::Normal,
            justify_content: Alignment::Normal,
            row_gap: Length::ZERO,
            column_gap: Length::ZERO,
            column_gap_normal: true,
            row_gap_normal: true,
            column_count: None,
            column_width: None,
            keep_with_next_column: false,
            subgrid_columns: false,
            subgrid_rows: false,
            grid_columns: Vec::new(),
            grid_rows: Vec::new(),
            grid_column_lines: Vec::new(),
            grid_row_lines: Vec::new(),
            grid_column_repeat: None,
            grid_row_repeat: None,
            grid_areas: GridAreas::default(),
            auto_columns: Vec::new(),
            auto_rows: Vec::new(),
            grid_column: GridPlacement::default(),
            grid_row: GridPlacement::default(),
            grid_auto_flow: GridAutoFlow::default(),
            justify_items: Alignment::Normal,
            justify_self: Alignment::Auto,
            border_spacing: [Length::ZERO; 2],
            border_collapse: false,
            vertical_align: VerticalAlign::Baseline,
            caption_side: CaptionSide::Top,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            z_index: None,
            inset: [Size::Auto; 4],
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            overflow_clip_margin: (BackgroundBox::Padding, 0.),
            clip_rect: None,
            clip_path: None,
            text_shadows: None,
            backdrop_filters: Vec::new(),
            transform_origin_z: 0.0,
            perspective_origin: [Length::percent(0.5); 2],
            offset_path: None,
            offset_distance: Length::ZERO,
            offset_rotate: motion_path::OffsetRotate {
                auto: true,
                degrees: 0.0,
            },
            float_shape: None,
            shape_margin: Length::ZERO,
            zoom: Zoom::default(),
            visible: true,
            content: None,
            pointer_events: true,
            custom: Rc::default(),
            typography: Default::default(),
        }
    }
}

impl Cascade {
    pub fn computed(
        &self,
        document: &Document,
        node: NodeId,
        parent: &ComputedStyle,
        root_font: f64,
        viewport: Viewport,
    ) -> ComputedStyle {
        self.computed_with_forms(document, node, parent, root_font, viewport, None)
    }

    /// Computes (or reuses) the style for a node. Elements that match the same
    /// rules under the same parent style share one computed style, which is the
    /// common case for list rows, table cells and repeated components.
    pub(crate) fn computed_for_host(
        &self,
        shadow: &Cascade,
        document: &Document,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        root_font: f64,
        viewport: Viewport,
        forms: Option<&FormState>,
    ) -> Rc<ComputedStyle> {
        let entries = self.with_host_rules(shadow, document, node, forms);
        let style = self.share_entries(
            entries,
            shadow.serial,
            document,
            node,
            parent,
            root_font,
            viewport,
            None,
        );
        let result = self.sample_transitions(node, style);
        for scope in [self, shadow] {
            scope.record_query_style(document, node, &result, parent, root_font, viewport);
        }
        result
    }

    pub(crate) fn computed_shared(
        &self,
        document: &Document,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        root_font: f64,
        viewport: Viewport,
        forms: Option<&FormState>,
    ) -> Rc<ComputedStyle> {
        let target = self.computed_target(document, node, parent, root_font, viewport, forms);
        let style = self.sample_transitions(node, target);
        self.record_query_style(document, node, &style, parent, root_font, viewport);
        style
    }

    /// The style before transitions.
    pub(crate) fn computed_target(
        &self,
        document: &Document,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        root_font: f64,
        viewport: Viewport,
        forms: Option<&FormState>,
    ) -> Rc<ComputedStyle> {
        let entries = self.ordered(document, node, forms);
        self.share_entries(entries, 0, document, node, parent, root_font, viewport, None)
    }

    fn share_entries(
        &self,
        entries: Vec<Entry<'_>>,
        host: u64,
        document: &Document,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        root_font: f64,
        viewport: Viewport,
        pseudo: Option<super::PseudoElement>,
    ) -> Rc<ComputedStyle> {
        if !self.share_styles {
            return Rc::new(self.compute_entries(
                entries, document, node, parent, root_font, viewport, pseudo,
            ));
        }
        let (signature, signature_high) = style_signature(document, node, &entries, host, pseudo);
        let key = (
            Rc::as_ptr(parent) as usize,
            root_font.to_bits(),
            signature,
            signature_high,
        );
        let pass = self.style_pass.get();
        let shared = self.style_cache.borrow_mut().get_mut(&key).map(|shared| {
            shared.pass = pass;
            Rc::clone(&shared.style)
        });
        if let Some(shared) = shared {
            return shared;
        }
        self.unshared.set(false);
        let computed = Rc::new(self.compute_entries(
            entries, document, node, parent, root_font, viewport, pseudo,
        ));
        let mut cache = self.style_cache.borrow_mut();
        if cache.len() < 8192 && !self.unshared.get() {
            let moving = computed.animated_by(&self.keyframes);
            cache.insert(
                key,
                SharedStyle {
                    style: Rc::clone(&computed),
                    _parent: Rc::clone(parent),
                    pass,
                    moving,
                },
            );
        }
        computed
    }

    pub(crate) fn sample_transitions(&self, node: NodeId, style: Rc<ComputedStyle>) -> Rc<ComputedStyle> {
        let Some(transitions) = &self.transitions else {
            return style;
        };
        let (style, active) = transitions.borrow_mut().sample_shared(
            node,
            style,
            self.animation_time,
            super::media::prefers_reduced_motion(),
        );
        if active {
            self.pending_animation.set(true);
        }
        style
    }

    pub(crate) fn computed_with_forms(
        &self,
        document: &Document,
        node: NodeId,
        parent: &ComputedStyle,
        root_font: f64,
        viewport: Viewport,
        forms: Option<&FormState>,
    ) -> ComputedStyle {
        let entries = self.ordered(document, node, forms);
        let style =
            self.compute_entries(entries, document, node, parent, root_font, viewport, None);
        let style = if self.transitions.is_some() {
            (*self.sample_transitions(node, Rc::new(style))).clone()
        } else {
            style
        };
        self.record_query_style(document, node, &style, parent, root_font, viewport);
        style
    }

    pub(crate) fn computed_pseudo(
        &self,
        document: &Document,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        root_font: f64,
        viewport: Viewport,
        forms: &FormState,
        pseudo: super::PseudoElement,
    ) -> Option<Rc<ComputedStyle>> {
        let entries = self.ordered_for(document, node, Some(forms), Some(pseudo));
        let placeholder = pseudo == super::PseudoElement::Placeholder;
        let marker = matches!(
            pseudo,
            super::PseudoElement::Marker
                | super::PseudoElement::Backdrop
                | super::PseudoElement::FileSelectorButton
        );
        if entries.is_empty()
            || !placeholder
                && !marker
                && !entries
                    .iter()
                    .any(|entry| entry.declaration.name == "content")
        {
            return None;
        }
        let result = self.share_entries(
            entries,
            0,
            document,
            node,
            parent,
            root_font,
            viewport,
            Some(pseudo),
        );
        (placeholder || marker || result.display != Display::None && result.content.is_some())
            .then_some(result)
    }

    fn compute_entries(
        &self,
        entries: Vec<Entry<'_>>,
        document: &Document,
        node: NodeId,
        parent: &ComputedStyle,
        root_font: f64,
        viewport: Viewport,
        pseudo: Option<super::PseudoElement>,
    ) -> ComputedStyle {
        let mut result = ComputedStyle::anonymous(parent);
        let is_root = pseudo.is_none() && document.node(node).parent == Some(Document::ROOT);
        let container = self.container_units(
            document,
            node,
            viewport,
            pseudo.is_some(),
            parent.writing_mode != WritingMode::HorizontalTb,
        );
        // Every other length depends on the zoom.
        let zoom = entries
            .iter()
            .rev()
            .filter(|entry| entry.declaration.name == "zoom")
            .find_map(|entry| {
                let word = non_space(&entry.declaration.value);
                match word.as_slice() {
                    [word] if ident(word).is_some_and(|w| w.eq_ignore_ascii_case("inherit")) => {
                        Some(parent.zoom.own)
                    }
                    [word] if matches!(ident(word), Some("initial" | "unset")) => Some(1.0),
                    _ => zoom_factor(&entry.declaration.value),
                }
            })
            .unwrap_or(1.0);
        let zoom = Zoom {
            own: zoom,
            total: parent.zoom.total * zoom,
            root: if is_root { zoom } else { parent.zoom.root },
        };
        result.zoom = zoom;
        if zoom.own != 1.0 {
            // Inherited lengths follow the zoom too.
            result.font.size *= zoom.own;
            result.font.letter_spacing *= zoom.own;
            result.font.word_spacing *= zoom.own;
            if let LineHeight::Pixels(height) = &mut result.line_height {
                *height *= zoom.own;
            }
        }
        let preliminary = Units {
            zoom: zoom.total,
            length_percentage: true,
            font: parent.font.size,
            root: if is_root { 16. } else { root_font } * zoom.total / zoom.root,
            container,
            viewport,
        };
        result.custom = self.custom_properties(
            node,
            &entries,
            parent,
            document,
            preliminary,
            parent.color,
            parent.color_scheme.is_dark(),
        );
        let initial = ComputedStyle::default();
        let resolve = |custom: &CustomProperties| {
            entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| !entry.declaration.name.starts_with("--"))
                .map(|(index, entry)| {
                    let declaration = &entry.declaration.value;
                    let mut value: std::borrow::Cow<'_, [Component]> = if contains_var(declaration)
                    {
                        let mut remaining = 8192;
                        std::borrow::Cow::Owned(
                            substitute(
                                declaration,
                                custom,
                                &mut HashSet::default(),
                                &mut remaining,
                                0,
                            )
                            .unwrap_or_else(|| {
                                vec![Component::Token(Token::Ident("unset".to_owned()))]
                            }),
                        )
                    } else {
                        std::borrow::Cow::Borrowed(declaration.as_slice())
                    };
                    if attributes::used_in(&value) {
                        self.unshared.set(true);
                        value = std::borrow::Cow::Owned(
                            attributes::substitute(&value, document.node(node), preliminary, 0)
                                .unwrap_or_else(|| {
                                    vec![Component::Token(Token::Ident("unset".to_owned()))]
                                }),
                        );
                    }
                    if has_sibling_function(&value) {
                        self.unshared.set(true);
                        self.positional.set(true);
                        let (before, after) = document.sibling_slices(node);
                        let count = |nodes: &[NodeId]| {
                            nodes
                                .iter()
                                .filter(|id| document.node(**id).name().is_some())
                                .count()
                        };
                        let index = count(before) + 1;
                        resolve_sibling_functions(value.to_mut(), index, index + count(after));
                    }
                    if let Some(pseudo) = pseudo
                        && entry.declaration.name == "content"
                    {
                        if pseudo == super::PseudoElement::Marker
                            && non_space(&value)
                                .as_slice()
                                .first()
                                .and_then(|token| ident(token))
                                .is_some_and(|keyword| keyword.eq_ignore_ascii_case("none"))
                        {
                            value = std::borrow::Cow::Owned(vec![Component::Token(Token::String(
                                String::new(),
                            ))]);
                        }
                        for part in value.to_mut() {
                            if let Component::Function { name, arguments } = part
                                && name.eq_ignore_ascii_case("attr")
                                && let [attribute] = non_space(arguments).as_slice()
                                && let Some(attribute) = ident(attribute)
                            {
                                self.unshared.set(true);
                                *part = Component::Token(Token::String(
                                    document
                                        .node(node)
                                        .attribute(attribute)
                                        .unwrap_or("")
                                        .to_owned(),
                                ));
                            }
                        }
                    }
                    let rollback = entry.rollback(&entries, value.as_ref());
                    rollback::Resolved {
                        index,
                        name: &entry.declaration.name,
                        value,
                        rollback,
                        inline: entry.inline,
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut resolved = resolve(&result.custom);
        rollback::apply(
            &mut result,
            &resolved,
            parent,
            &initial,
            Units {
                zoom: zoom.total,
                length_percentage: true,
                font: parent.font.size * zoom.own,
                root: root_font * zoom.total / zoom.root,
                container,
                viewport,
            },
            rollback::Pass::ColorScheme,
        );
        if result.color_scheme.is_dark() != parent.color_scheme.is_dark()
            && !(document.registered_properties.is_empty() && self.registrations.is_empty())
        {
            // Resolve typed colors before consumers such as color: var(--ink).
            result.custom = self.custom_properties(
                node,
                &entries,
                parent,
                document,
                preliminary,
                parent.color,
                result.color_scheme.is_dark(),
            );
            resolved = resolve(&result.custom);
        }
        rollback::apply(
            &mut result,
            &resolved,
            parent,
            &initial,
            Units {
                zoom: zoom.total,
                length_percentage: true,
                font: parent.font.size * zoom.own,
                root: if is_root { 16.0 } else { root_font } * zoom.total / zoom.root,
                container,
                viewport,
            },
            rollback::Pass::FontAndColor,
        );
        result.adjust_generic_font_size(parent);
        let units = Units {
            zoom: zoom.total,
            length_percentage: true,
            font: result.font.size,
            root: if is_root {
                result.font.size
            } else {
                root_font * zoom.total / zoom.root
            },
            container,
            viewport,
        };
        if !(document.registered_properties.is_empty() && self.registrations.is_empty())
            && (units.font != preliminary.font
                || units.root != preliminary.root
                || result.color != parent.color)
        {
            // Resolve relative units in registered values in the element's own
            // font context. Inheriting children then receive absolute lengths.
            result.custom = self.custom_properties(
                node,
                &entries,
                parent,
                document,
                units,
                result.color,
                result.color_scheme.is_dark(),
            );
            resolved = resolve(&result.custom);
        }
        rollback::apply(
            &mut result,
            &resolved,
            parent,
            &initial,
            units,
            rollback::Pass::Remainder,
        );
        let others = result.more_animations.clone();
        let others = others.iter().flat_map(|list| list.iter());
        let animations = std::iter::once(&result.animation)
            .chain(others)
            .filter(|animation| {
                animation
                    .name
                    .as_ref()
                    .is_some_and(|name| self.keyframes.contains_key(name))
            })
            .cloned()
            .collect::<Vec<_>>();
        let times = if let Some((state, now)) = self.transitions.as_ref().zip(self.animation_time) {
            let shown = result.display != Display::None;
            let list = if shown { animations.as_slice() } else { &[] };
            if !list.is_empty() {
                // Equal styles can be at different times.
                self.unshared.set(true);
            }
            let times = state.borrow_mut().play(node, pseudo, list, now);
            times.into_iter().map(Some).collect::<Vec<_>>()
        } else {
            animations
                .iter()
                .map(|animation| {
                    self.animation_time
                        .map(|time| if animation.paused { 0.0 } else { time })
                })
                .collect()
        };
        for (current, time) in animations.into_iter().zip(times) {
            let Some(frames) = current.name.as_ref().and_then(|name| self.keyframes.get(name))
            else {
                continue;
            };
            let (progress, active) = current.sample(time);
            // Only properties we can actually sample need another layout.
            let animated = active
                && result.display != Display::None
                && frames.iter().any(|(_, declaration)| {
                    animation::PROPERTIES.iter().any(|property| {
                        animation::covers(&declaration.name, property)
                            && !entries.iter().any(|entry| {
                                entry.declaration.important
                                    && animation::covers(&entry.declaration.name, property)
                            })
                    })
                });
            // An infinite decorative pulse can be sampled by the painter.
            // Leave geometry, event targets and finite completion to layout.
            let mut paint = (animated
                && progress.is_some()
                && result.more_animations.is_none()
                && current.iterations.is_infinite()
                && current.delay <= time.unwrap_or_default()
                && matches!(
                    pseudo,
                    Some(super::PseudoElement::Before | super::PseudoElement::After)
                )
                && frames
                    .iter()
                    .all(|(_, d)| matches!(d.name.as_str(), "opacity" | "transform")))
            .then(|| {
                PaintAnimation::new(current.clone(), time.unwrap_or_default())
            });
            if animated && paint.is_none() {
                self.pending_animation.set(true);
            }
            if let Some(progress) = progress {
                let base = result.clone();
                for &name in animation::PROPERTIES {
                    if entries
                        .iter()
                        .any(|entry| {
                            entry.declaration.important
                                && animation::covers(&entry.declaration.name, name)
                        })
                    {
                        continue;
                    }
                    let mut before = None;
                    let mut after = None;
                    for (offset, declaration) in frames
                        .iter()
                        .filter(|(_, declaration)| animation::covers(&declaration.name, name))
                    {
                        if *offset <= progress {
                            before = Some((*offset, declaration));
                        } else if after.is_none_or(|(position, _)| *offset == position) {
                            after = Some((*offset, declaration));
                        } else {
                            break;
                        }
                    }
                    if before.is_none() && after.is_none() {
                        continue;
                    }
                    let apply_frame = |frame: Option<(f64, &super::Declaration)>, fallback| {
                        let mut style = base.clone();
                        let offset = if let Some((offset, declaration)) = frame {
                            let mut remaining = 16_384;
                            if let Some(value) = substitute(
                                &declaration.value,
                                &base.custom,
                                &mut HashSet::default(),
                                &mut remaining,
                                0,
                            ) {
                                style.apply(
                                    &declaration.name,
                                    &value,
                                    parent,
                                    &initial,
                                    units,
                                );
                            }
                            offset
                        } else {
                            fallback
                        };
                        (offset, style)
                    };
                    if let Some(paint) = &mut paint {
                        for (offset, declaration) in frames.iter().filter(|(_, d)| d.name == name) {
                            let (_, style) = apply_frame(Some((*offset, declaration)), 0.0);
                            match name {
                                "opacity" => paint.opacity.push((*offset, style.opacity)),
                                "transform" => paint.transform.push((*offset, style.transform)),
                                _ => unreachable!(),
                            }
                        }
                    }
                    let (start, from) = apply_frame(before, 0.0);
                    let (end, to) = apply_frame(after, 1.0);
                    let position = if end > start && progress != start {
                        // A keyframe can choose the pace until the next one.
                        frames
                            .iter()
                            .rfind(|(offset, declaration)| {
                                before.is_some()
                                    && *offset == start
                                    && declaration.name == "animation-timing-function"
                            })
                            .and_then(|(_, declaration)| {
                                animation::Timing::parse(non_space(&declaration.value).first()?)
                            })
                            .unwrap_or_else(|| current.timing.clone())
                            .map((progress - start) / (end - start))
                    } else {
                        0.0
                    };
                    animation::interpolate(&mut result, name, &from, &to, position);
                }
                if let Some(mut paint) = paint {
                    paint.complete(&base);
                    result.paint_animation = Some(Arc::new(paint));
                }
            }
        }
        if result.background_clip_text {
            result.text_gradient = result.background_image.clone().map(Arc::new);
        }
        // Legacy HTML alignment places the table wrapper, but does not
        // change the alignment of ordinary text and blocks inside its cells.
        if pseudo.is_none()
            && crate::html::forms::is_html(document.node(node), "table")
            && matches!(
                result.text_align,
                TextAlign::WebkitCenter | TextAlign::WebkitLeft | TextAlign::WebkitRight
            )
        {
            result.text_align = TextAlign::Start;
        }
        if result.scrolls_content() {
            let compute = |axis| match axis {
                Overflow::Visible => Overflow::Auto,
                value => value,
            };
            result.overflow_x = compute(result.overflow_x);
            result.overflow_y = compute(result.overflow_y);
        }
        result.font.web_context = self.web_font_context;
        font::resolve_metrics(&mut result);
        result.font.language = document
            .node(node)
            .attribute("lang")
            .or_else(|| document.node(node).attribute("xml:lang"))
            .map(|tag| {
                let tag = tag.trim();
                (!tag.is_empty()
                    && tag.len() <= 63
                    && tag
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
                .then(|| tag.to_ascii_lowercase().into())
            })
            .unwrap_or_else(|| parent.font.language.clone());
        result.font.features = result.typography.font_features().into();
        result.resolve_decoration();
        result
    }
}

impl ComputedStyle {
    pub(super) fn animated_by(&self, keyframes: &HashMap<String, Vec<(f64, super::Declaration)>>) -> bool {
        self.animation
            .name
            .as_ref()
            .is_some_and(|name| keyframes.contains_key(name))
            || self
                .more_animations
                .iter()
                .flat_map(|list| list.iter())
                .any(|animation| {
                    animation
                        .name
                        .as_ref()
                        .is_some_and(|name| keyframes.contains_key(name))
                })
    }

    fn inherited_last_alignment(&self) -> TextAlignLast {
        let value = self.text_align_last;
        match value {
            TextAlignLast::Start if self.right_to_left => TextAlignLast::Right,
            TextAlignLast::End if self.right_to_left => TextAlignLast::Left,
            TextAlignLast::Start => TextAlignLast::Left,
            TextAlignLast::End => TextAlignLast::Right,
            other => other,
        }
    }

    pub(crate) fn physical_last_text_alignment(&self, rtl: bool) -> TextAlign {
        let value = self.text_align_last;
        match value {
            TextAlignLast::Auto if self.text_align == TextAlign::Justify => {
                if rtl {
                    TextAlign::Right
                } else {
                    TextAlign::Left
                }
            }
            TextAlignLast::Auto => self.physical_text_alignment(rtl),
            TextAlignLast::Start if rtl => TextAlign::Right,
            TextAlignLast::End if rtl => TextAlign::Left,
            TextAlignLast::End | TextAlignLast::Right => TextAlign::Right,
            TextAlignLast::Center => TextAlign::Center,
            TextAlignLast::Justify => TextAlign::Justify,
            _ => TextAlign::Left,
        }
    }

    pub(crate) fn physical_text_alignment(&self, rtl: bool) -> TextAlign {
        match self.text_align {
            TextAlign::WebkitCenter => TextAlign::Center,
            TextAlign::WebkitLeft => TextAlign::Left,
            TextAlign::WebkitRight => TextAlign::Right,
            TextAlign::Start if rtl => TextAlign::Right,
            TextAlign::End if rtl => TextAlign::Left,
            TextAlign::Start => TextAlign::Left,
            TextAlign::End => TextAlign::Right,
            physical => physical,
        }
    }

    /// Form controls keep their native look until an author removes it.
    pub(crate) fn native_appearance(&self) -> bool {
        !matches!(self.typography.get("appearance"), None | Some("none"))
    }

    pub(crate) fn accent_color(&self) -> Option<Color> {
        canvas_color(self.typography.get("accent-color")?)
    }

    pub(crate) fn fixed_table_layout(&self) -> bool {
        self.width != Size::Auto && self.typography.get("table-layout") == Some("fixed")
    }

    pub(crate) fn break_anywhere(&self) -> bool {
        self.typography.get("line-break") == Some("anywhere")
    }
    pub(crate) fn inert(&self) -> bool {
        self.typography.get("interactivity") == Some("inert")
    }
    pub(crate) fn overflow_marker(&self) -> Option<String> {
        let input = self.typography.get("text-overflow")?;
        match super::syntax::group(input).pop()? {
            Component::Token(Token::String(s)) => Some(s),
            _ => None,
        }
    }
    pub(crate) fn text_wrap_style(&self) -> &str {
        self.typography.get("text-wrap-style").unwrap_or("auto")
    }
    pub(crate) fn allow_break(&self, before: char, after: char) -> bool {
        if self.word_break == WordBreak::KeepAll
            && before.is_alphanumeric()
            && after.is_alphanumeric()
        {
            return false;
        }
        if self.word_break == WordBreak::KeepHangul
            && ('가'..='힣').contains(&before)
            && ('가'..='힣').contains(&after)
        {
            return false;
        }
        if self.typography.get("line-break") == Some("strict")
            && "ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶー".contains(after)
        {
            return false;
        }
        true
    }
    pub(crate) fn skips_contents(&self) -> bool {
        self.content_visibility == ContentVisibility::Hidden
    }

    pub(crate) fn scrolls_content(&self) -> bool {
        self.overflow_x.scrollable() || self.overflow_y.scrollable()
    }

    // Only the root's gutter is propagated to the viewport. In particular,
    // an HTML body can supply viewport overflow without supplying its gutter.
    pub(crate) fn stable_scrollbar_gutter(&self, viewport: bool) -> [f64; 2] {
        if self.display == Display::None || (!viewport && !self.overflow_y.scrollable()) {
            return [0.; 2];
        }
        let both = match self.typography.get("scrollbar-gutter") {
            Some("stable both-edges") => true,
            Some("stable") => false,
            _ => return [0.; 2],
        };
        let width = self.scrollbar_width.thickness();
        if both {
            [width; 2]
        } else if self.right_to_left && !viewport {
            [width, 0.]
        } else {
            [0., width]
        }
    }

    pub(crate) fn clips_overflow(&self) -> bool {
        self.contains_paint()
            || self.overflow_x != Overflow::Visible
            || self.overflow_y != Overflow::Visible
    }

    pub(crate) fn has_transform(&self) -> bool {
        self.translate.is_some()
            || self.rotate.is_some()
            || self.scale.is_some()
            || self.offset_path.is_some()
            || !self.transform.is_empty()
    }

    /// Distance of the viewer from the plane of this box.
    pub(crate) fn perspective(&self) -> Option<f64> {
        self.typography
            .get("perspective")?
            .strip_suffix("px")?
            .parse()
            .ok()
    }

    pub(crate) fn preserves_3d(&self) -> bool {
        // Grouping properties flatten the children, CSS Transforms 2.
        self.typography.get("transform-style") == Some("preserve-3d")
            && !self.clips_overflow()
            && self.opacity >= 1.0
            && self.filters.is_empty()
            && self.clip_path.is_none()
            && self.mask_image.source.is_none()
            && self.mask_image.gradient.is_none()
    }

    pub(crate) fn hides_back(&self) -> bool {
        self.typography.get("backface-visibility") == Some("hidden")
    }

    /// Whether `will-change` names a property that creates a stacking context.
    pub(crate) fn announces_stacking(&self) -> bool {
        self.typography.get("will-change").is_some_and(|names| {
            names.split(", ").any(|name| {
                matches!(
                    name,
                    "opacity"
                        | "transform"
                        | "translate"
                        | "rotate"
                        | "scale"
                        | "filter"
                        | "backdrop-filter"
                        | "perspective"
                        | "clip-path"
                        | "mask"
                        | "mask-image"
                        | "isolation"
                        | "mix-blend-mode"
                )
            })
        })
    }

    pub(crate) fn individual_transforms(&self) -> impl Iterator<Item = TransformOp> {
        [
            self.translate.map(|[x, y]| TransformOp::Translate(x, y)),
            self.rotate.map(TransformOp::Rotate),
            self.scale.map(|[x, y]| TransformOp::Scale(x, y)),
        ]
        .into_iter()
        .flatten()
        .chain(self.offset_path.iter().flat_map(|path| {
            path.transform(
                self.offset_distance,
                self.offset_rotate,
                self.transform_origin,
            )
        }))
    }

    pub(crate) fn anonymous(parent: &Self) -> Self {
        Self {
            font: parent.font.clone(),
            font_size_basis: parent.font_size_basis,
            list_style_type: parent.list_style_type,
            list_style_position: parent.list_style_position,
            color: parent.color,
            svg_fill: parent.svg_fill,
            svg_stroke: parent.svg_stroke,
            precise_color: parent.precise_color.clone(),
            color_scheme: parent.color_scheme,
            text_gradient: parent.text_gradient.clone(),
            text_shadows: parent.text_shadows.clone(),
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_align_last: parent.text_align_last,
            text_indent: parent.text_indent,
            tab_size: parent.tab_size,
            text_transform: parent.text_transform,
            user_select: parent.user_select,
            cursor: parent.cursor,
            white_space: parent.white_space,
            overflow_wrap: parent.overflow_wrap,
            word_break: parent.word_break,
            writing_mode: parent.writing_mode,
            right_to_left: parent.right_to_left,
            underline: parent.underline,
            line_through: parent.line_through,
            decoration: parent.decoration,
            visible: parent.visible,
            pointer_events: parent.pointer_events,
            border_spacing: parent.border_spacing,
            border_collapse: parent.border_collapse,
            caption_side: parent.caption_side,
            custom: Rc::clone(&parent.custom),
            typography: parent.typography.inherited(),
            zoom: Zoom {
                own: 1.0,
                ..parent.zoom
            },
            ..Self::default()
        }
    }

    fn apply(
        &mut self,
        name: &str,
        input: &[Component],
        parent: &Self,
        initial: &Self,
        units: Units,
    ) -> bool {
        let scheme_values;
        let input = if contains_function(input, "light-dark") {
            scheme_values = match resolve_light_dark(input, self.color_scheme.is_dark()) {
                Some(value) => value,
                None => return false,
            };
            scheme_values.as_slice()
        } else {
            input
        };
        let system_values;
        let input = if (name.ends_with("color")
            || name.starts_with("border")
            || matches!(name, "background" | "outline" | "box-shadow"))
            && input
                .iter()
                .any(|component| ident(component).and_then(system_color).is_some())
        {
            system_values = input
                .iter()
                .map(|value| {
                    let Some((light, dark)) = ident(value).and_then(system_color) else {
                        return value.clone();
                    };
                    Component::Token(Token::Hash {
                        value: if self.color_scheme.is_dark() {
                            dark
                        } else {
                            light
                        }
                        .into(),
                        id: false,
                    })
                })
                .collect::<Vec<_>>();
            system_values.as_slice()
        } else {
            input
        };
        let values = non_space(input);
        let first = match values.as_slice() {
            [value] => Some(*value),
            _ => None,
        };
        let word = first.and_then(ident).map(str::to_ascii_lowercase);
        let vertical = self.writing_mode != WritingMode::HorizontalTb;
        let name =
            match (name, vertical) {
                ("contain-intrinsic-inline-size", false)
                | ("contain-intrinsic-block-size", true) => "contain-intrinsic-width",
                ("contain-intrinsic-block-size", false)
                | ("contain-intrinsic-inline-size", true) => "contain-intrinsic-height",
                ("overflow-block", true) | ("overflow-inline", false) => "overflow-x",
                ("overflow-block", false) | ("overflow-inline", true) => "overflow-y",
                ("inline-size", false) | ("block-size", true) => "width",
                ("block-size", false) | ("inline-size", true) => "height",
                ("min-inline-size", false) | ("min-block-size", true) => "min-width",
                ("min-block-size", false) | ("min-inline-size", true) => "min-height",
                ("max-inline-size", false) | ("max-block-size", true) => "max-width",
                ("max-block-size", false) | ("max-inline-size", true) => "max-height",
                _ => name,
            };
        let wide = |inherited| match word.as_deref() {
            Some("inherit") => Some(parent),
            Some("initial") => Some(initial),
            Some("unset") => Some(if inherited { parent } else { initial }),
            _ => None,
        };
        macro_rules! field {
            ($($field:ident).+, $inherited:expr, $parsed:expr) => {{
                if let Some(style) = wide($inherited) {
                    self.$($field).+ = style.$($field).+.clone();
                    return true;
                } else if let Some(value) = $parsed {
                    self.$($field).+ = value;
                    return true;
                }
            }};
        }
        macro_rules! parsed {
            ($($field:ident).+, $type:ident) => { field!($($field).+, false, first.and_then($type::parse)) };
        }
        match name {
            "all" => {
                let value = match word.as_deref() {
                    Some("inherit") => parent.clone(),
                    Some("initial") => initial.clone(),
                    Some("unset") => Self::anonymous(parent),
                    _ => return false,
                };
                let custom = Rc::clone(&self.custom);
                let rtl = self.right_to_left;
                let bidi = self.unicode_bidi;
                *self = value;
                self.custom = custom;
                self.right_to_left = rtl;
                self.unicode_bidi = bidi;
                return true;
            }
            "display" => {
                if let Some(style) = wide(false) {
                    self.display = style.display;
                    self.legacy_box = style.legacy_box;
                    return true;
                }
                if let Some(display) = Display::parse_list(&values) {
                    self.display = display;
                    self.legacy_box = false;
                    return true;
                }
                if matches!(word.as_deref(), Some("-webkit-box" | "-webkit-inline-box")) {
                    self.display = if word.as_deref() == Some("-webkit-inline-box") {
                        Display::InlineBlock
                    } else {
                        Display::Block
                    };
                    self.legacy_box = true;
                    return true;
                }
            }
            "text-overflow" => {
                let (kind, marker) = if let Some(s) = wide(false) {
                    (s.text_overflow, s.typography.get(name).map(str::to_owned))
                } else if let Some(v @ Component::Token(Token::String(_))) = first {
                    (TextOverflow::Ellipsis, Some(math_serialization::raw(v)))
                } else if let Some(k) = first.and_then(TextOverflow::parse) {
                    (k, None)
                } else {
                    return false;
                };
                self.text_overflow = kind;
                self.typography.store(name, marker);
                return true;
            }
            "line-clamp" => field!(line_clamp, false, first.and_then(clamp_lines)),
            "-webkit-line-clamp" => field!(legacy_line_clamp, false, first.and_then(clamp_lines)),
            "-webkit-box-orient" => field!(
                legacy_box_vertical,
                false,
                match word.as_deref() {
                    Some("vertical") => Some(true),
                    Some("horizontal") => Some(false),
                    _ => None,
                }
            ),
            "color-scheme" => field!(color_scheme, true, ColorScheme::parse(&values)),
            "contain" => field!(contain, false, contain::Containment::parse(&values)),
            "contain-intrinsic-size" => field!(
                contain_intrinsic,
                false,
                contain::IntrinsicSize::pair(&values, units)
            ),
            "contain-intrinsic-width" | "contain-intrinsic-height" => {
                let axis = usize::from(name.ends_with("height"));
                let Some(value) = wide(false)
                    .map(|s| s.contain_intrinsic[axis])
                    .or_else(|| contain::IntrinsicSize::parse(&values, units))
                else {
                    return false;
                };
                self.contain_intrinsic[axis] = value;
                return true;
            }
            "container-name" => field!(container_names, false, container_names(&values)),
            "container-type" => parsed!(container_type, ContainerType),
            "container" => {
                if let Some(style) = wide(false) {
                    self.container_names = style.container_names.clone();
                    self.container_type = style.container_type;
                    return true;
                }
                let mut groups =
                    values.split(|value| matches!(value, Component::Token(Token::Delim('/'))));
                let Some(names) = groups.next().and_then(container_names) else {
                    return false;
                };
                let kind = match groups.next() {
                    None => ContainerType::Normal,
                    Some([kind]) if groups.next().is_none() => {
                        let Some(kind) = ContainerType::parse(kind) else {
                            return false;
                        };
                        kind
                    }
                    _ => return false,
                };
                self.container_names = names;
                self.container_type = kind;
                return true;
            }

            "list-style-type" => {
                if let Some(source) = wide(true) {
                    self.list_style_type = source.list_style_type;
                    self.typography
                        .store(name, source.typography.get(name).map(str::to_owned));
                } else if let Some(v) = first
                    && let Some(text) = markers::kind(v)
                {
                    let kind = ListStyleType::parse(v);
                    self.list_style_type = kind.unwrap_or(ListStyleType::Decimal);
                    self.typography.store(name, kind.is_none().then_some(text));
                } else {
                    return false;
                }
                return true;
            }
            "list-style-position" => field!(
                list_style_position,
                true,
                first.and_then(ListStylePosition::parse)
            ),
            "font" => {
                if let Some(style) = wide(true) {
                    self.typography.reset_font(&style.typography);
                    self.set_font(style.font.clone());
                    self.font_size_basis = style.font_size_basis;
                    self.line_height = style.line_height;
                    return true;
                }
                return self.apply_font(input, parent, initial, units, true);
            }
            "font-family" | "font-style" | "font-weight" | "font-width" | "font-stretch"
            | "font-size-adjust" => {
                return font::apply(self, parent, name, input, units, wide(true)).is_some();
            }
            "font-variant" => {
                let Some(parts) = font::expand(name, input) else {
                    return false;
                };
                for (&key, part) in font::VARIANT.iter().zip(parts) {
                    if !self
                        .typography
                        .set(key, &part, units, wide(true).map(|p| &p.typography))
                    {
                        return false;
                    }
                }
                return true;
            }
            "font-size" => {
                if let Some(source) = wide(true) {
                    self.font.size = source.font.size;
                    self.font_size_basis = source.font_size_basis;
                    return true;
                }
                if let Some((size, basis)) =
                    first.and_then(|v| font_size(v, units, parent.font_size_basis))
                {
                    self.font.size = size;
                    self.font_size_basis = basis;
                    return true;
                }
            }
            "fill" | "stroke" => {
                if let Some(target) = first.and_then(svg::reference) {
                    self.typography.store(name, Some(target));
                    return true;
                }
                let server = wide(true).and_then(|s| s.typography.get(name));
                self.typography.store(name, server.map(str::to_owned));
                let paint = match word.as_deref() {
                    Some("none") => Some(Some(Color::TRANSPARENT)),
                    _ => first.and_then(|v| color(v, self.color)).map(Some),
                };
                if name == "fill" {
                    field!(svg_fill, true, paint);
                } else {
                    field!(svg_stroke, true, paint);
                }
            }
            "color" | "background-color" => {
                let foreground = name == "color";
                let (paint, precise) = if let Some(source) = wide(foreground) {
                    if foreground {
                        (source.color, source.precise_color.clone())
                    } else {
                        (source.background, source.precise_background.clone())
                    }
                } else {
                    let base = if foreground { parent } else { &*self };
                    let Some(resolved) = first.and_then(|v| {
                        color_space::resolve(v, base.color, base.precise_color.as_deref(), units)
                    }) else {
                        return false;
                    };
                    resolved
                };
                if foreground {
                    self.color = paint;
                    self.precise_color = precise;
                } else {
                    self.background = paint;
                    self.precise_background = precise;
                }
                return true;
            }
            "background"
            | "background-image"
            | "background-position"
            | "background-size"
            | "background-origin"
            | "background-attachment"
            | "background-repeat"
            | "background-clip"
            | "-webkit-background-clip" => {
                return self
                    .apply_background(name, input, wide(false), units)
                    .is_some();
            }
            "opacity" => field!(opacity, false, first.and_then(opacity)),
            "isolation" => field!(
                isolate,
                false,
                match word.as_deref() {
                    Some("isolate") => Some(true),
                    Some("auto") => Some(false),
                    _ => None,
                }
            ),
            "transition" => field!(transition, false, transition::Transitions::shorthand(input)),
            "transition-property" => field!(
                transition.properties,
                false,
                transition::list(input, transition::property)
                    .filter(|names| names.len() == 1 || !names.iter().any(|name| name == "none"))
            ),
            "transition-duration" => field!(
                transition.durations,
                false,
                transition::list(input, |v| animation::seconds(v).filter(|v| *v >= 0.0))
            ),
            "transition-delay" => field!(
                transition.delays,
                false,
                transition::list(input, animation::seconds)
            ),
            "transition-timing-function" => field!(
                transition.timings,
                false,
                transition::list(input, animation::Timing::parse)
            ),
            "transition-behavior" => field!(
                transition.discrete,
                false,
                transition::list(input, transition::behavior)
            ),
            name if name.starts_with("animation-")
                && !matches!(name, "animation-composition" | "animation-timeline")
                && input
                    .iter()
                    .any(|value| matches!(value, Component::Token(Token::Comma))) =>
            {
                // One value for each animation, repeated if there are fewer.
                let mut parts = Vec::new();
                for part in input.split(|v| matches!(v, Component::Token(Token::Comma))) {
                    let mut style = Self::default();
                    if part
                        .iter()
                        .any(|v| matches!(v, Component::Token(Token::Comma)))
                        || !style.apply(name, part, parent, initial, units)
                    {
                        return false;
                    }
                    parts.push(style.animation);
                }
                let mut all = vec![self.animation.clone()];
                all.extend(
                    self.more_animations
                        .iter()
                        .flat_map(|list| list.iter().cloned()),
                );
                if name == "animation-name" {
                    let first = all[0].clone();
                    all.resize(parts.len(), first);
                }
                for (index, animation) in all.iter_mut().enumerate() {
                    let part = &parts[index % parts.len()];
                    match name {
                        "animation-name" => animation.name.clone_from(&part.name),
                        "animation-duration" => animation.duration = part.duration,
                        "animation-delay" => animation.delay = part.delay,
                        "animation-iteration-count" => animation.iterations = part.iterations,
                        "animation-fill-mode" => animation.fill = part.fill,
                        "animation-timing-function" => animation.timing = part.timing.clone(),
                        "animation-direction" => animation.direction = part.direction,
                        "animation-play-state" => animation.paused = part.paused,
                        _ => return false,
                    }
                }
                self.animation = all.remove(0);
                self.more_animations = (!all.is_empty()).then(|| Rc::new(all));
                return true;
            }
            "animation-name" => field!(
                animation.name,
                false,
                first.and_then(animation::animation_name)
            ),
            "animation-fill-mode" => field!(
                animation.fill,
                false,
                first.and_then(animation::Fill::parse)
            ),
            "animation-duration" => field!(
                animation.duration,
                false,
                first
                    .and_then(animation::seconds)
                    .filter(|time| *time >= 0.0)
            ),
            "animation-delay" => field!(animation.delay, false, first.and_then(animation::seconds)),
            "animation-iteration-count" => field!(
                animation.iterations,
                false,
                first.and_then(animation::iterations)
            ),
            "animation-timing-function" => field!(
                animation.timing,
                false,
                first.and_then(animation::Timing::parse)
            ),
            "animation-direction" => field!(
                animation.direction,
                false,
                first.and_then(animation::Direction::parse)
            ),
            "animation-play-state" => field!(
                animation.paused,
                false,
                first.and_then(animation::play_state)
            ),
            "animation" => {
                let value = match wide(false) {
                    Some(style) => Some((style.animation.clone(), style.more_animations.clone())),
                    None => animation::Animation::list(&values),
                };
                if let Some((first, others)) = value {
                    self.animation = first;
                    self.more_animations = others;
                    return true;
                }
            }
            "content" => field!(
                content,
                false,
                match word.as_deref() {
                    Some("none" | "normal") => Some(None),
                    _ => generated_text(&values).map(Some),
                }
            ),
            "object-fit" => parsed!(object_fit, ObjectFit),
            "object-position" => {
                if let Some(style) = wide(false) {
                    self.object_position = style.object_position;
                    return true;
                }
                let Some(position) = transform_origin(&non_space(input), units) else {
                    return false;
                };
                self.object_position = position;
                return true;
            }
            "text-transform" => field!(text_transform, true, first.and_then(TextTransform::parse)),
            "tab-size" => field!(tab_size, true, first.and_then(|v| TabSize::parse(v, units))),
            "text-indent" => field!(text_indent, true, TextIndent::parse(&values, units)),
            "letter-spacing" => field!(
                font.letter_spacing,
                true,
                first.and_then(|v| text::spacing(v, units))
            ),
            "word-spacing" => field!(
                font.word_spacing,
                true,
                first.and_then(|v| text::spacing(v, units))
            ),
            "offset-path" => field!(
                offset_path,
                false,
                first
                    .filter(|_| values.len() == 1)
                    .and_then(motion_path::OffsetPath::parse)
            ),
            "offset-distance" => field!(
                offset_distance,
                false,
                first
                    .filter(|_| values.len() == 1)
                    .and_then(|v| length(v, units))
            ),
            "offset-rotate" => field!(
                offset_rotate,
                false,
                motion_path::OffsetRotate::parse(&values)
            ),
            "shape-outside" => field!(
                float_shape,
                false,
                shapes::FloatShape::parse(&values, units)
            ),
            "shape-margin" => field!(
                shape_margin,
                false,
                first
                    .filter(|_| values.len() == 1)
                    .and_then(|v| length(v, units))
                    .filter(|v| v.pixels >= 0.0 && v.percent >= 0.0)
            ),
            "zoom" => {
                // Lengths depend on it, so that it was applied before them.
                return wide(false).is_some() || zoom_factor(input).is_some();
            }
            "translate" => field!(
                translate,
                false,
                if word.as_deref() == Some("none") {
                    Some(None)
                } else {
                    values::translate(&values, units).map(Some)
                }
            ),
            "rotate" => field!(
                rotate,
                false,
                if word.as_deref() == Some("none") {
                    Some(None)
                } else {
                    values::rotate(&values).map(Some)
                }
            ),
            "scale" => field!(
                scale,
                false,
                if word.as_deref() == Some("none") {
                    Some(None)
                } else {
                    values::scale(&values).map(Some)
                }
            ),
            "transform" | "-webkit-transform" => {
                if let Some(style) = wide(false) {
                    self.transform = style.transform.clone();
                    return true;
                }
                if word.as_deref() == Some("none") {
                    self.transform.clear();
                    return true;
                }
                let Some(ops) = transform_ops(&non_space(input), units) else {
                    return false;
                };
                self.transform = ops;
                return true;
            }
            "transform-origin" | "-webkit-transform-origin" => {
                if let Some(style) = wide(false) {
                    self.transform_origin = style.transform_origin;
                    self.transform_origin_z = style.transform_origin_z;
                    return true;
                }
                // A third value moves the origin along the z axis.
                let mut plane = values.as_slice();
                let origin_pair;
                let mut depth = 0.0;
                if let [x, y, z] = plane {
                    let Some(z) = length(z, units).filter(|z| z.percent == 0.0) else {
                        return false;
                    };
                    depth = z.pixels;
                    origin_pair = [*x, *y];
                    plane = &origin_pair;
                }
                let Some(origin) = transform_origin(plane, units) else {
                    return false;
                };
                self.transform_origin_z = depth;
                self.transform_origin = origin;
                self.typography.store(svg::ORIGIN, Some("set".into()));
                return true;
            }
            "box-shadow" => {
                if let Some(style) = wide(false) {
                    self.box_shadows.clone_from(&style.box_shadows);
                    return true;
                }
                if word.as_deref() == Some("none") {
                    self.box_shadows.clear();
                    return true;
                }
                let values = non_space(input);
                let Some(shadows) = values
                    .split(|value| matches!(value, Component::Token(Token::Comma)))
                    .map(|layer| box_shadow_value(layer, self.color, units))
                    .collect::<Option<Vec<_>>>()
                else {
                    return false;
                };
                self.box_shadows = shadows;
                return true;
            }
            "aspect-ratio" => {
                if let Some(style) = wide(false) {
                    self.aspect_ratio = style.aspect_ratio;
                    return true;
                }
                let Some(ratio) = AspectRatio::parse(input, units) else {
                    return false;
                };
                self.aspect_ratio = ratio;
                return true;
            }
            "border-radius" => {
                if let Some(style) = wide(false) {
                    self.radius = style.radius;
                    return true;
                }
                let Some(value) = radius(&non_space(input), units) else {
                    return false;
                };
                self.radius = value;
                return true;
            }
            "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius" => {
                let corner = match name {
                    "border-top-left-radius" => 0,
                    "border-top-right-radius" => 1,
                    "border-bottom-right-radius" => 2,
                    _ => 3,
                };
                if let Some(style) = wide(false) {
                    self.radius[corner] = style.radius[corner];
                    return true;
                }
                let Some(value) = corner_radius(&non_space(input), units) else {
                    return false;
                };
                self.radius[corner] = value;
                return true;
            }
            "mask" | "-webkit-mask" => field!(mask_image, false, paint_image::mask(&values, self.color, units)),
            "mask-image" | "-webkit-mask-image" => {
                let source = if let Some(style) = wide(false) {
                    Some((
                        style.mask_image.source.clone(),
                        style.mask_image.gradient.clone(),
                    ))
                } else if values.len() == 1 {
                    first.and_then(|v| paint_image::mask_source(v, self.color, units))
                } else {
                    None
                };
                if let Some((source, gradient)) = source {
                    self.mask_image.source = source;
                    self.mask_image.gradient = gradient;
                    return true;
                }
            }
            "mask-size" | "-webkit-mask-size" => field!(
                mask_image.size,
                false,
                paint_image::dimensions(&values, units)
            ),
            "mask-position" | "-webkit-mask-position" => field!(
                mask_image.position,
                false,
                paint_image::position(&values, units)
            ),
            "mask-repeat" | "-webkit-mask-repeat" => {
                field!(mask_image.repeat, false, paint_image::repeat(&values))
            }
            "white-space" => field!(white_space, true, WhiteSpace::shorthand(&values)),
            "text-wrap" => {
                if let Some(source) = wide(true) {
                    self.white_space = self.white_space.with_wrap(source.white_space.nowrap());
                    return self.typography.set(
                        "text-wrap-style",
                        input,
                        units,
                        Some(&source.typography),
                    );
                }
                if let Some((nowrap, style)) = typography::parse_wrap(&values) {
                    self.white_space = self.white_space.with_wrap(nowrap);
                    let value = Component::Token(Token::Ident(style));
                    return self
                        .typography
                        .set("text-wrap-style", &[value], units, None);
                }
            }
            "text-wrap-mode" => {
                let nowrap = wide(true)
                    .map(|s| s.white_space.nowrap())
                    .or_else(|| first.and_then(text::nowrap));
                if let Some(nowrap) = nowrap {
                    self.white_space = self.white_space.with_wrap(nowrap);
                    return true;
                }
            }
            "white-space-collapse" => {
                let collapse = wide(true)
                    .map(|s| s.white_space)
                    .or_else(|| first.and_then(text::collapse));
                if let Some(collapse) = collapse {
                    self.white_space = collapse.with_wrap(self.white_space.nowrap());
                    return true;
                }
            }
            "overflow-wrap" | "word-wrap" => {
                field!(overflow_wrap, true, first.and_then(OverflowWrap::parse))
            }
            "word-break" => field!(word_break, true, first.and_then(WordBreak::parse)),
            "writing-mode" => field!(writing_mode, true, first.and_then(WritingMode::parse)),
            "unicode-bidi" => parsed!(unicode_bidi, UnicodeBidi),
            "direction" => field!(
                right_to_left,
                true,
                match word.as_deref() {
                    Some("rtl") => Some(true),
                    Some("ltr") => Some(false),
                    _ => None,
                }
            ),
            "text-align-last" => {
                if let Some(style) = wide(true) {
                    self.text_align_last = style.text_align_last;
                    return true;
                }
                if let Some(value) = first
                    .filter(|_| values.len() == 1)
                    .and_then(TextAlignLast::parse)
                {
                    self.text_align_last = if value == TextAlignLast::MatchParent {
                        parent.inherited_last_alignment()
                    } else {
                        value
                    };
                    return true;
                }
            }
            "text-align" | "text-align-all" => {
                let align = wide(true)
                    .map(|s| s.text_align)
                    .or_else(|| match word.as_deref() {
                        Some("match-parent") => {
                            Some(parent.physical_text_alignment(parent.right_to_left))
                        }
                        Some("justify-all") if name == "text-align" => Some(TextAlign::Justify),
                        Some("-moz-center") => Some(TextAlign::WebkitCenter),
                        Some("-moz-left") => Some(TextAlign::WebkitLeft),
                        Some("-moz-right") => Some(TextAlign::WebkitRight),
                        _ => first.and_then(TextAlign::parse),
                    });
                if let Some(align) = align {
                    self.text_align = align;
                    if name == "text-align" {
                        self.text_align_last = match word.as_deref() {
                            Some("justify-all") => TextAlignLast::Justify,
                            Some("match-parent") => parent.inherited_last_alignment(),
                            _ => wide(true).map_or(TextAlignLast::Auto, |s| s.text_align_last),
                        };
                    }
                    return true;
                }
            }
            "user-select" | "-webkit-user-select" => {
                field!(user_select, true, first.and_then(UserSelect::parse))
            }
            "cursor" => field!(
                cursor,
                true,
                first.filter(|_| values.len() == 1).and_then(Cursor::parse)
            ),
            "line-height" => field!(
                line_height,
                true,
                first.and_then(|value| {
                    if word.as_deref() == Some("normal") {
                        Some(LineHeight::Normal)
                    } else if let Some(n) = flex::factor(value, units) {
                        Some(LineHeight::Factor(n))
                    } else {
                        let px = length(value, units)?.resolve(units.font);
                        (px >= 0. || matches!(value, Component::Function { .. }))
                            .then_some(LineHeight::Pixels(px.max(0.)))
                    }
                })
            ),
            "vertical-align" | "list-style" | "text-decoration" | "text-emphasis" | "outline"
            | "column-rule" | "columns" | "border-image" => {
                let Some(parts) = decorations::expand(name, input) else {
                    return false;
                };
                let mut next = self.clone();
                for (key, part) in decorations::longhands(name).iter().zip(parts) {
                    if !next.apply(key, &part, parent, initial, units) {
                        return false;
                    }
                }
                *self = next;
                return true;
            }
            "text-decoration-line" => {
                if !self
                    .typography
                    .set(name, input, units, wide(false).map(|s| &s.typography))
                {
                    return false;
                }
                let lines = self.typography.get(name).unwrap_or("none");
                self.underline = lines.split_whitespace().any(|v| v == "underline");
                self.line_through = lines.split_whitespace().any(|v| v == "line-through");
                return true;
            }
            "size" | "min-size" | "max-size" | "overscroll-behavior" => {
                let (x, y) = match values.as_slice() {
                    [v] => (*v, *v),
                    [x, y] => (*x, *y),
                    _ => return false,
                };
                let (horizontal, vertical) = match name {
                    "overscroll-behavior" => ("overscroll-behavior-x", "overscroll-behavior-y"),
                    "min-size" => ("min-width", "min-height"),
                    "max-size" => ("max-width", "max-height"),
                    _ => ("width", "height"),
                };
                let mut next = self.clone();
                if next.apply(horizontal, std::slice::from_ref(x), parent, initial, units)
                    && next.apply(vertical, std::slice::from_ref(y), parent, initial, units)
                {
                    *self = next;
                    return true;
                }
            }
            "box-sizing" => parsed!(box_sizing, BoxSizing),
            "width" => field!(
                width,
                false,
                first.and_then(|value| intrinsic_size(value, units)
                    .or_else(|| non_negative_size(value, units)))
            ),
            "height" => field!(
                height,
                false,
                first.and_then(|value| intrinsic_size(value, units)
                    .or_else(|| non_negative_size(value, units)))
            ),
            "min-width" => field!(
                min_width,
                false,
                first.and_then(|value| intrinsic_size(value, units)
                    .or_else(|| non_negative_size(value, units)))
            ),
            "min-height" => field!(
                min_height,
                false,
                first.and_then(|value| intrinsic_size(value, units)
                    .or_else(|| non_negative_size(value, units)))
            ),
            "max-width" => field!(
                max_width,
                false,
                first.and_then(|value| maximum(value, units))
            ),
            "max-height" => field!(
                max_height,
                false,
                first.and_then(|value| maximum(value, units))
            ),
            "content-visibility" => parsed!(content_visibility, ContentVisibility),
            name if name.starts_with("scroll-margin") || name.starts_with("scroll-padding") => {
                let padding = name.starts_with("scroll-padding");
                let suffix = name
                    .strip_prefix(if padding {
                        "scroll-padding"
                    } else {
                        "scroll-margin"
                    })
                    .unwrap();
                let parse = |value: &Component| {
                    if padding {
                        non_negative_size(value, units)
                    } else {
                        length(value, units)
                            .filter(|v| v.percent == 0.0)
                            .map(Size::Length)
                    }
                };
                let wide = wide(false).map(|s| {
                    if padding {
                        s.scroll_padding
                    } else {
                        s.scroll_margin
                    }
                });
                let target = if padding {
                    &mut self.scroll_padding
                } else {
                    &mut self.scroll_margin
                };
                if suffix.is_empty() {
                    if let Some(edges) = wide.or_else(|| sides(&values, parse)) {
                        *target = edges;
                        return true;
                    }
                } else if let Some(edge) = suffix.strip_prefix('-') {
                    let logical = logical_edges(
                        self.writing_mode,
                        edge.starts_with("inline"),
                        self.right_to_left,
                    );
                    let index = match edge {
                        "block-start" | "inline-start" => Some(logical[0]),
                        "block-end" | "inline-end" => Some(logical[1]),
                        "block" | "inline" => {
                            let [a, b] = logical;
                            if let Some(edges) = wide {
                                target[a] = edges[a];
                                target[b] = edges[b];
                                return true;
                            }
                            if matches!(values.len(), 1..=2)
                                && let Some(first) = parse(values[0])
                                && let Some(last) = parse(values[values.len() - 1])
                            {
                                target[a] = first;
                                target[b] = last;
                                return true;
                            }
                            None
                        }
                        _ => side(edge),
                    };
                    if let Some(i) = index
                        && let Some(value) = wide.map(|v| v[i]).or_else(|| first.and_then(parse))
                    {
                        target[i] = value;
                        return true;
                    }
                }
            }
            "margin" => field!(margin, false, sides(&values, |value| size(value, units))),
            // Logical longhands. Google, GitHub and most modern design
            // systems use `margin-inline-start` to reserve space for icons.
            "margin-inline-start"
            | "margin-inline-end"
            | "margin-block-start"
            | "margin-block-end"
            | "padding-inline-start"
            | "padding-inline-end"
            | "padding-block-start"
            | "padding-block-end" => {
                let indices = logical_edges(
                    self.writing_mode,
                    name.contains("-inline-"),
                    self.right_to_left,
                );
                let edge = indices[usize::from(name.ends_with("-end"))];
                let padding = name.starts_with("padding");
                if padding {
                    if let Some(value) = wide(false)
                        .map(|style| style.padding[edge])
                        .or_else(|| first.and_then(|value| padding_size(value, units)))
                    {
                        self.padding[edge] = value;
                        return true;
                    }
                } else if let Some(value) = wide(false)
                    .map(|style| style.margin[edge])
                    .or_else(|| first.and_then(|value| size(value, units)))
                {
                    self.margin[edge] = value;
                    return true;
                }
            }
            "margin-inline" | "margin-block" | "padding-inline" | "padding-block" => {
                let indices = logical_edges(
                    self.writing_mode,
                    name.ends_with("-inline"),
                    self.right_to_left,
                );
                let padding = name.starts_with("padding");
                if let Some(style) = wide(false) {
                    for i in indices {
                        if padding {
                            self.padding[i] = style.padding[i];
                        } else {
                            self.margin[i] = style.margin[i];
                        }
                    }
                    return true;
                }
                let [start, end] = match values.as_slice() {
                    [start] => [*start, *start],
                    [start, end] => [*start, *end],
                    _ => return false,
                };
                if padding {
                    if let (Some(start), Some(end)) =
                        (padding_size(start, units), padding_size(end, units))
                    {
                        self.padding[indices[0]] = start;
                        self.padding[indices[1]] = end;
                        return true;
                    }
                } else if let (Some(start), Some(end)) = (size(start, units), size(end, units)) {
                    self.margin[indices[0]] = start;
                    self.margin[indices[1]] = end;
                    return true;
                }
            }
            "padding" => field!(
                padding,
                false,
                sides(&values, |value| padding_size(value, units))
            ),
            // Logical borders: `border-inline-start`, the `border-inline`
            // shorthand, and their `-width`/`-style`/`-color` longhands.
            name if name.starts_with("border-inline") || name.starts_with("border-block") => {
                let inline = name.starts_with("border-inline");
                let rest = &name["border-".len() + if inline { 6 } else { 5 }..];
                let mut parts = rest.trim_start_matches('-').split('-');
                let mut which = parts.next().unwrap_or("");
                let mut property = parts.next().unwrap_or("");
                if matches!(which, "width" | "style" | "color") {
                    property = which;
                    which = "";
                }
                let indices = logical_edges(self.writing_mode, inline, self.right_to_left);
                let targets: Vec<usize> = match which {
                    "start" => vec![indices[0]],
                    "end" => vec![indices[1]],
                    "" => indices.to_vec(),
                    _ => return false,
                };
                if targets.len() == 1 && !property.is_empty() && values.len() != 1 {
                    return false;
                }
                let wide_border = wide(false).map(|style| style.border);
                match property {
                    "" => {
                        if let Some(style) = wide_border {
                            for index in &targets {
                                self.border[*index] = style[*index];
                            }
                            return true;
                        }
                        if let Some(border) = border_shorthand(&values, units, self.color) {
                            for index in &targets {
                                self.border[*index] = border;
                            }
                            return true;
                        }
                    }
                    "width" => {
                        if let Some(style) = wide_border {
                            for index in &targets {
                                self.border[*index].width = style[*index].width;
                            }
                            return true;
                        }
                        let widths = match values.as_slice() {
                            [value] => border_width(value, units).map(|width| vec![width, width]),
                            [start, end] => border_width(start, units)
                                .zip(border_width(end, units))
                                .map(|(start, end)| vec![start, end]),
                            _ => None,
                        };
                        if let Some(widths) = widths {
                            for (index, width) in targets.iter().zip(&widths) {
                                self.border[*index].width = *width;
                            }
                            return true;
                        }
                    }
                    "style" => {
                        if let Some(style) = wide_border {
                            for index in &targets {
                                self.border[*index].style = style[*index].style;
                            }
                            return true;
                        }
                        let styles = match values.as_slice() {
                            [value] => BorderStyle::parse(value).map(|style| vec![style, style]),
                            [start, end] => BorderStyle::parse(start)
                                .zip(BorderStyle::parse(end))
                                .map(|(start, end)| vec![start, end]),
                            _ => None,
                        };
                        if let Some(styles) = styles {
                            for (index, style) in targets.iter().zip(&styles) {
                                self.border[*index].style = *style;
                            }
                            return true;
                        }
                    }
                    "color" => {
                        if let Some(style) = wide_border {
                            for index in &targets {
                                self.border[*index].color = style[*index].color;
                            }
                            return true;
                        }
                        let colors = match values.as_slice() {
                            [value] => {
                                border_color(value, self.color).map(|color| vec![color, color])
                            }
                            [start, end] => border_color(start, self.color)
                                .zip(border_color(end, self.color))
                                .map(|(start, end)| vec![start, end]),
                            _ => None,
                        };
                        if let Some(colors) = colors {
                            for (index, color) in targets.iter().zip(&colors) {
                                self.border[*index].color = *color;
                            }
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            "inset" => field!(inset, false, sides(&values, |value| size(value, units))),
            "inset-inline" | "inset-block" => {
                let [start, end] = logical_edges(
                    self.writing_mode,
                    name.ends_with("-inline"),
                    self.right_to_left,
                );
                if let Some(style) = wide(false) {
                    self.inset[start] = style.inset[start];
                    self.inset[end] = style.inset[end];
                    return true;
                }
                let offsets = match values.as_slice() {
                    [value] => size(value, units).map(|offset| (offset, offset)),
                    [start, end] => size(start, units).zip(size(end, units)),
                    _ => None,
                };
                if let Some((first, last)) = offsets {
                    self.inset[start] = first;
                    self.inset[end] = last;
                    return true;
                }
            }
            "inset-inline-start" | "inset-inline-end" | "inset-block-start" | "inset-block-end" => {
                let indices = logical_edges(
                    self.writing_mode,
                    name.starts_with("inset-inline"),
                    self.right_to_left,
                );
                let edge = indices[usize::from(name.ends_with("-end"))];
                if let Some(offset) = wide(false)
                    .map(|style| style.inset[edge])
                    .or_else(|| first.and_then(|value| size(value, units)))
                {
                    self.inset[edge] = offset;
                    return true;
                }
            }
            "border-collapse" => field!(
                border_collapse,
                true,
                match word.as_deref() {
                    Some("collapse") => Some(true),
                    Some("separate") => Some(false),
                    _ => None,
                }
            ),
            "border-spacing" => field!(
                border_spacing,
                true,
                match values.as_slice() {
                    _ if values
                        .iter()
                        .any(|v| matches!(v, Component::Token(Token::Percentage(_)))) =>
                        None,
                    [gap] => non_negative_length(gap, units)
                        .filter(|v| v.percent == 0.)
                        .map(|gap| [gap; 2]),
                    [horizontal, vertical] => non_negative_length(horizontal, units)
                        .zip(non_negative_length(vertical, units))
                        .filter(|(x, y)| x.percent == 0. && y.percent == 0.)
                        .map(|(x, y)| [x, y]),
                    _ => None,
                }
            ),
            "position" => parsed!(position, Position),
            "float" | "clear" => {
                let logical = match word.as_deref() {
                    Some("inline-start") => Some(self.right_to_left),
                    Some("inline-end") => Some(!self.right_to_left),
                    _ => None,
                };
                if name == "float" {
                    field!(
                        float,
                        false,
                        logical
                            .map(|right| if right { Float::Right } else { Float::Left })
                            .or_else(|| first.and_then(Float::parse))
                    );
                } else {
                    field!(
                        clear,
                        false,
                        logical
                            .map(|right| if right { Clear::Right } else { Clear::Left })
                            .or_else(|| first.and_then(Clear::parse))
                    );
                }
            }
            "z-index" => field!(
                z_index,
                false,
                if word.as_deref() == Some("auto") {
                    Some(None)
                } else {
                    first
                        .and_then(number)
                        .filter(|value| value.fract() == 0.0)
                        .map(|value| Some(value as i32))
                }
            ),
            "overflow-x" => parsed!(overflow_x, Overflow),
            "overflow-y" => parsed!(overflow_y, Overflow),
            "overflow-clip-margin" => field!(
                overflow_clip_margin,
                false,
                overflow_clip_margin(&values, units)
            ),
            "overflow" => {
                let axes = if let Some(style) = wide(false) {
                    Some((style.overflow_x, style.overflow_y))
                } else {
                    match values.as_slice() {
                        [x] => Overflow::parse(x).map(|value| (value, value)),
                        [x, y] => Overflow::parse(x).zip(Overflow::parse(y)),
                        _ => None,
                    }
                };
                if let Some((x, y)) = axes {
                    self.overflow_x = x;
                    self.overflow_y = y;
                    return true;
                }
            }
            "filter" | "-webkit-filter" => {
                field!(filters, false, filter::parse(&values, self.color, units))
            }
            "backdrop-filter" | "-webkit-backdrop-filter" => field!(
                backdrop_filters,
                false,
                filter::parse(&values, self.color, units)
            ),
            "text-shadow" => field!(
                text_shadows,
                true,
                InkShadow::list(input, self.color, units)
            ),
            "perspective-origin" => field!(
                perspective_origin,
                false,
                paint_image::position(&values, units)
            ),
            "scrollbar-width" => field!(
                scrollbar_width,
                false,
                match word.as_deref() {
                    Some("auto") => Some(ScrollbarWidth::Auto),
                    Some("thin") => Some(ScrollbarWidth::Thin),
                    Some("none") => Some(ScrollbarWidth::None),
                    _ => None,
                }
            ),
            "alignment-baseline" | "baseline-shift" => {
                if !self
                    .typography
                    .set(name, input, units, wide(false).map(|s| &s.typography))
                {
                    return false;
                }
                let align = self
                    .typography
                    .get("alignment-baseline")
                    .unwrap_or("baseline");
                let shift = self.typography.get("baseline-shift").unwrap_or("0px");
                self.vertical_align = match shift {
                    "0px" | "0%" => match align {
                        "central" | "-webkit-baseline-middle" => VerticalAlign::BaselineMiddle,
                        "middle" => VerticalAlign::Middle,
                        "text-top" => VerticalAlign::TextTop,
                        "text-bottom" => VerticalAlign::TextBottom,
                        _ => VerticalAlign::Baseline,
                    },
                    "center" => VerticalAlign::BaselineMiddle,
                    _ => super::syntax::group(shift)
                        .first()
                        .and_then(|v| VerticalAlign::parse(v, units))
                        .unwrap_or(VerticalAlign::Baseline),
                };
                return true;
            }
            "caption-side" => field!(caption_side, true, first.and_then(CaptionSide::parse)),
            "clip" => field!(
                clip_rect,
                false,
                first.and_then(|value| clip_rect(value, units))
            ),
            "clip-path" => field!(
                clip_path,
                false,
                first.and_then(|value| shapes::parse(value, units))
            ),
            "visibility" => field!(
                visible,
                true,
                match word.as_deref() {
                    Some("visible") => Some(true),
                    Some("hidden" | "collapse") => Some(false),
                    _ => None,
                }
            ),
            "pointer-events" => field!(
                pointer_events,
                true,
                match word.as_deref() {
                    Some("auto") => Some(true),
                    Some("none") => Some(false),
                    _ => None,
                }
            ),
            "flex-direction" => parsed!(flex_direction, FlexDirection),
            "flex-wrap" => parsed!(flex_wrap, FlexWrap),
            "flex-flow" => {
                if let Some(style) = wide(false) {
                    self.flex_direction = style.flex_direction;
                    self.flex_wrap = style.flex_wrap;
                    return true;
                } else if let Some((direction, wrap)) = flex_flow(&values) {
                    self.flex_direction = direction;
                    self.flex_wrap = wrap;
                    return true;
                }
            }
            "flex-grow" => field!(
                flex_grow,
                false,
                first.and_then(|value| flex::factor(value, units))
            ),
            "flex-shrink" => field!(
                flex_shrink,
                false,
                first.and_then(|value| flex::factor(value, units))
            ),
            "flex-basis" => field!(
                flex_basis,
                false,
                first.and_then(|value| flex::basis(value, units))
            ),
            "flex" => {
                if let Some(style) = wide(false) {
                    (self.flex_grow, self.flex_shrink, self.flex_basis) =
                        (style.flex_grow, style.flex_shrink, style.flex_basis);
                    return true;
                } else if let Some((grow, shrink, basis)) = flex::computed(&values, units) {
                    (self.flex_grow, self.flex_shrink, self.flex_basis) = (grow, shrink, basis);
                    return true;
                }
            }
            "order" => field!(
                order,
                false,
                first
                    .and_then(number)
                    .filter(|number| number.fract() == 0.0)
                    .map(|number| number as i32)
            ),
            "justify-content" | "justify-items" | "justify-self" | "align-content"
            | "align-items" | "align-self" | "place-content" | "place-items" | "place-self" => {
                return self.apply_alignment(name, &values, wide(false), parent);
            }
            "grid-template-columns" | "grid-template-rows" => {
                let row = name == "grid-template-rows";
                let (tracks, subgrid, names, repeat) = if let Some(style) = wide(false) {
                    if row {
                        (
                            style.grid_rows.clone(),
                            style.subgrid_rows,
                            style.grid_row_lines.clone(),
                            style.grid_row_repeat.clone(),
                        )
                    } else {
                        (
                            style.grid_columns.clone(),
                            style.subgrid_columns,
                            style.grid_column_lines.clone(),
                            style.grid_column_repeat.clone(),
                        )
                    }
                } else if let [value] = values.as_slice()
                    && ident(value).is_some_and(|word| word.eq_ignore_ascii_case("subgrid"))
                {
                    (Vec::new(), true, Vec::new(), None)
                } else if let Some((tracks, repeat)) = grid::track_list(&values, units) {
                    let names = if tracks.is_empty() {
                        Vec::new()
                    } else {
                        grid::line_names(&values)
                    };
                    (tracks, false, names, repeat)
                } else {
                    return false;
                };
                let text = match wide(false) {
                    Some(s) => s.typography.get(name).map(str::to_owned),
                    None => Some(grid::tracks_css(input, Some(units))),
                };
                self.typography.store(name, text);
                if row {
                    (
                        self.grid_rows,
                        self.subgrid_rows,
                        self.grid_row_lines,
                        self.grid_row_repeat,
                    ) = (tracks, subgrid, names, repeat);
                } else {
                    (
                        self.grid_columns,
                        self.subgrid_columns,
                        self.grid_column_lines,
                        self.grid_column_repeat,
                    ) = (tracks, subgrid, names, repeat);
                }
                return true;
            }
            "grid-template-areas" => field!(grid_areas, false, grid::areas(&values)),
            "grid-template" | "grid" => {
                let Some(parts) = grid::template::expand(name, input) else {
                    return false;
                };
                let mut next = self.clone();
                for (key, part) in crate::css::cssom::group(name).iter().zip(parts) {
                    if !next.apply(key, &part, parent, initial, units) {
                        return false;
                    }
                }
                *self = next;
                return true;
            }
            "grid-auto-columns" | "grid-auto-rows" => {
                let row = name == "grid-auto-rows";
                let (tracks, text) = if let Some(s) = wide(false) {
                    (
                        if row {
                            s.auto_rows.clone()
                        } else {
                            s.auto_columns.clone()
                        },
                        s.typography.get(name).map(str::to_owned),
                    )
                } else if let Some(tracks) = grid::auto_tracks(&values, units) {
                    (tracks, Some(grid::tracks_css(input, Some(units))))
                } else {
                    return false;
                };
                if row {
                    self.auto_rows = tracks
                } else {
                    self.auto_columns = tracks
                }
                self.typography.store(name, text);
                return true;
            }
            "grid-column" => field!(grid_column, false, grid::placement(&values, units)),
            "grid-row" => field!(grid_row, false, grid::placement(&values, units)),
            "grid-area" => {
                if let Some(style) = wide(false) {
                    self.grid_row.clone_from(&style.grid_row);
                    self.grid_column.clone_from(&style.grid_column);
                    return true;
                }
                if let Some((row, column)) = grid::area(&values, units) {
                    (self.grid_row, self.grid_column) = (row, column);
                    return true;
                }
            }
            "grid-column-start" => {
                field!(grid_column.start, false, grid::resolve_line(&values, units))
            }
            "grid-column-end" => field!(grid_column.end, false, grid::resolve_line(&values, units)),
            "grid-row-start" => field!(grid_row.start, false, grid::resolve_line(&values, units)),
            "grid-row-end" => field!(grid_row.end, false, grid::resolve_line(&values, units)),
            "grid-auto-flow" => field!(grid_auto_flow, false, grid::auto_flow(&values)),

            "row-gap" | "grid-row-gap" => {
                if let Some(style) = wide(false) {
                    self.row_gap = style.row_gap;
                    self.row_gap_normal = style.row_gap_normal;
                    return true;
                }
                if let Some(value) = first.and_then(|value| gap(value, units)) {
                    self.row_gap = value;
                    self.row_gap_normal = word.as_deref() == Some("normal");
                    return true;
                }
            }
            "column-gap" | "grid-column-gap" => {
                if let Some(style) = wide(false) {
                    self.column_gap = style.column_gap;
                    self.column_gap_normal = style.column_gap_normal;
                    return true;
                }
                if let Some(value) = first.and_then(|value| gap(value, units)) {
                    self.column_gap = value;
                    self.column_gap_normal = word.as_deref() == Some("normal");
                    return true;
                }
            }
            "gap" | "grid-gap" => {
                if let Some(style) = wide(false) {
                    (self.row_gap, self.column_gap) = (style.row_gap, style.column_gap);
                    self.row_gap_normal = style.row_gap_normal;
                    self.column_gap_normal = style.column_gap_normal;
                    return true;
                } else if let [row] | [row, _] = values.as_slice()
                    && let Some(row) = gap(row, units)
                    && let Some(column) = values.get(1).map_or(Some(row), |value| gap(value, units))
                {
                    (self.row_gap, self.column_gap) = (row, column);
                    self.row_gap_normal = word.as_deref() == Some("normal");
                    self.column_gap_normal = values
                        .get(1)
                        .or_else(|| values.first())
                        .and_then(|value| ident(value))
                        .is_some_and(|value| value.eq_ignore_ascii_case("normal"));
                    return true;
                }
            }
            "column-count" => field!(
                column_count,
                false,
                first.and_then(|value| {
                    if word.as_deref() == Some("auto") {
                        Some(None)
                    } else {
                        column_count(value).map(Some)
                    }
                })
            ),
            "column-width" => field!(
                column_width,
                false,
                first.and_then(|value| {
                    if word.as_deref() == Some("auto") {
                        Some(None)
                    } else {
                        column_width(value, units).map(Some)
                    }
                })
            ),
            "break-after" => {
                if !self
                    .typography
                    .set(name, input, units, wide(false).map(|s| &s.typography))
                {
                    return false;
                }
                self.keep_with_next_column =
                    matches!(self.typography.get(name), Some("avoid" | "avoid-column"));
                return true;
            }
            "border" => {
                if let Some(style) = wide(false) {
                    self.border = style.border;
                    for key in borders::IMAGE {
                        self.typography
                            .store(key, style.typography.get(key).map(str::to_owned))
                    }
                } else if let Some(border) = border_shorthand(&values, units, self.color) {
                    self.border = [border; 4];
                    for key in borders::IMAGE {
                        self.typography.store(key, None)
                    }
                } else {
                    return false;
                }
                return true;
            }
            "border-width" | "border-color" | "border-style" => {
                if let Some(style) = wide(false) {
                    for (border, source) in self.border.iter_mut().zip(style.border) {
                        match name {
                            "border-width" => border.width = source.width,
                            "border-color" => border.color = source.color,
                            _ => border.style = source.style,
                        }
                    }
                    return true;
                } else {
                    match name {
                        "border-width" => {
                            if let Some(width) = sides(&values, |value| border_width(value, units))
                            {
                                for (border, width) in self.border.iter_mut().zip(width) {
                                    border.width = width;
                                }
                                return true;
                            }
                        }
                        "border-color" => {
                            if let Some(colors) =
                                sides(&values, |value| border_color(value, self.color))
                            {
                                for (border, color) in self.border.iter_mut().zip(colors) {
                                    border.color = color;
                                }
                                return true;
                            }
                        }
                        _ => {
                            if let Some(styles) = sides(&values, BorderStyle::parse) {
                                for (border, style) in self.border.iter_mut().zip(styles) {
                                    border.style = style;
                                }
                                return true;
                            }
                        }
                    }
                }
            }
            other => {
                if let Some(inherited) = typography::inherited(other) {
                    return self.typography.set(
                        other,
                        input,
                        units,
                        wide(inherited).map(|s| &s.typography),
                    );
                }
                if crate::diagnostics::enabled()
                    && !STYLE_NAMES.contains(&other)
                    && !other.starts_with("--")
                {
                    let kind = match first {
                        Some(Component::Function { .. }) => "function",
                        Some(Component::Token(
                            Token::Number(_) | Token::Percentage(_) | Token::Dimension(..),
                        )) => "number",
                        Some(Component::Token(Token::Ident(_))) => "keyword",
                        Some(Component::Token(Token::String(_))) => "string",
                        _ => "list",
                    };
                    crate::diagnostics::record("css-property", &format!("{other}:{kind}"));
                }
                if let Some(index) = side(other) {
                    if let Some(style) = wide(false) {
                        self.inset[index] = style.inset[index];
                        return true;
                    } else if let Some(value) = first.and_then(|value| size(value, units)) {
                        self.inset[index] = value;
                        return true;
                    }
                } else if let Some((prefix, suffix)) = other.split_once('-') {
                    let (direction, suffix) = suffix.split_once('-').unwrap_or((suffix, ""));
                    if let Some(index) = side(direction) {
                        match (prefix, suffix) {
                            ("margin", "") => {
                                if let Some(value) = wide(false)
                                    .map(|style| style.margin[index])
                                    .or_else(|| first.and_then(|value| size(value, units)))
                                {
                                    self.margin[index] = value;
                                    return true;
                                }
                            }
                            ("padding", "") => {
                                if let Some(value) = wide(false)
                                    .map(|style| style.padding[index])
                                    .or_else(|| first.and_then(|value| padding_size(value, units)))
                                {
                                    self.padding[index] = value;
                                    return true;
                                }
                            }
                            ("border", "") => {
                                if let Some(value) = wide(false)
                                    .map(|style| style.border[index])
                                    .or_else(|| border_shorthand(&values, units, self.color))
                                {
                                    self.border[index] = value;
                                    return true;
                                }
                            }
                            ("border", "width") => {
                                if let Some(value) = wide(false)
                                    .map(|style| style.border[index].width)
                                    .or_else(|| first.and_then(|value| border_width(value, units)))
                                {
                                    self.border[index].width = value;
                                    return true;
                                }
                            }
                            ("border", "style") => {
                                if let Some(value) = wide(false)
                                    .map(|style| style.border[index].style)
                                    .or_else(|| first.and_then(BorderStyle::parse))
                                {
                                    self.border[index].style = value;
                                    return true;
                                }
                            }
                            ("border", "color") => {
                                if let Some(value) =
                                    wide(false).map(|style| style.border[index].color).or_else(
                                        || first.and_then(|value| border_color(value, self.color)),
                                    )
                                {
                                    self.border[index].color = value;
                                    return true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        false
    }

    fn apply_font(
        &mut self,
        input: &[Component],
        parent: &Self,
        initial: &Self,
        units: Units,
        set_size: bool,
    ) -> bool {
        let values = non_space(input);
        let word = match values.as_slice() {
            [value] => ident(*value).map(str::to_ascii_lowercase),
            _ => None,
        };
        if let Some(style) = match word.as_deref() {
            Some("inherit" | "unset") => Some(parent),
            Some("initial") => Some(initial),
            _ => None,
        } {
            self.typography.reset_font(&style.typography);
            let size = self.font.size;
            self.set_font(style.font.clone());
            if set_size {
                self.font_size_basis = style.font_size_basis;
            } else {
                self.font.size = size;
            }
            self.line_height = style.line_height;
            return true;
        }
        let Some(parts) = font::expand("font", input) else {
            return false;
        };
        // Reject the entire shorthand if any of the longhands is invalid.
        // Line-height lengths use the element's size after the font-size pass.
        let mut next = self.clone();
        for (&key, part) in font::LONGHANDS.iter().zip(parts) {
            let mut units = units;
            if key == "line-height" {
                units.font = next.font.size;
            }
            if !next.apply(key, &part, parent, initial, units) {
                return false;
            }
            if key == "font-size" && !set_size {
                next.font.size = self.font.size;
                next.font_size_basis = self.font_size_basis;
            }
        }
        *self = next;
        true
    }
}

pub(crate) fn canvas_text_font(
    value: &str,
    parent: &Font,
    root: f64,
    viewport: Viewport,
) -> Option<Font> {
    let components = super::syntax::group(value);
    let units = Units {
        zoom: 1.0,
        length_percentage: true,
        font: parent.size,
        root,
        container: None,
        viewport,
    };
    let initial = ComputedStyle::default();
    let mut inherited = initial.clone();
    inherited.font = parent.clone();
    let mut result = initial.clone();
    result
        .apply_font(&components, &inherited, &initial, units, true)
        .then_some(result.font)
}

pub(crate) fn canvas_font_needs_source(value: &str) -> bool {
    super::Tokenizer::new(value).any(|token| match token {
        Token::Percentage(_) => true,
        Token::Dimension(_, unit) => ["em", "rem", "ex", "ch", "lh", "rlh", "cap", "ic"]
            .iter()
            .any(|name| unit.eq_ignore_ascii_case(name)),
        Token::Ident(word) => ["bolder", "lighter", "smaller", "larger"]
            .iter()
            .any(|name| word.eq_ignore_ascii_case(name)),
        _ => false,
    })
}

pub(crate) fn canvas_letter_spacing(
    value: &str,
    font_size: f64,
    viewport: Viewport,
) -> Option<f64> {
    let components = super::syntax::group(value);
    let values = non_space(&components);
    let [value] = values.as_slice() else {
        return None;
    };
    let units = Units {
        zoom: 1.0,
        length_percentage: true,
        font: font_size,
        root: 16.0,
        container: None,
        viewport,
    };
    let length = length(value, units)?;
    (length.percent == 0.0).then(|| length.resolve(0.0))
}

pub(super) fn specified_color(value: &Component) -> Option<String> {
    color_space::specified(value)
}

fn validation_units() -> Units {
    Units {
        zoom: 1.0,
        length_percentage: true,
        font: 16.0,
        root: 16.0,
        container: None,
        viewport: Viewport {
            width: 800.0,
            height: 600.0,
        },
    }
}

pub(super) fn supports_declaration(name: &str, value: &[Component]) -> bool {
    let initial = ComputedStyle::default();
    let mut test = initial.clone();
    let units = validation_units();
    if matches!(non_space(value).as_slice(), [word] if ident(word).is_some_and(|word| {
        word.eq_ignore_ascii_case("revert-layer") || word.eq_ignore_ascii_case("revert")
    })) {
        let initial_value = [Component::Token(Token::Ident("initial".into()))];
        return (name.starts_with("--") && name.len() > 2)
            || test.apply(name, &initial_value, &initial, &initial, units);
    }
    let Some(has_variables) = declaration_variables(value) else {
        return false;
    };
    if name.starts_with("--") {
        return name.len() > 2;
    }
    if has_variables {
        let initial_value = [Component::Token(Token::Ident("initial".into()))];
        return test.apply(name, &initial_value, &initial, &initial, units);
    }
    let resolved;
    let value = if contains_function(value, "env") {
        resolved = match substitute(
            value,
            &CustomProperties::default(),
            &mut HashSet::default(),
            &mut 8192,
            0,
        ) {
            Some(value) => value,
            None => return false,
        };
        resolved.as_slice()
    } else {
        value
    };
    if has_sibling_function(value) {
        let mut checked = value.to_vec();
        resolve_sibling_functions(&mut checked, 1, 1);
        return test.apply(name, &checked, &initial, &initial, units);
    }
    test.apply(name, value, &initial, &initial, units)
}

fn has_sibling_function(values: &[Component]) -> bool {
    values.iter().any(|v| match v {
        Component::Function { name, arguments } => {
            name.eq_ignore_ascii_case("sibling-index")
                || name.eq_ignore_ascii_case("sibling-count")
                || has_sibling_function(arguments)
        }
        Component::Block { values, .. } => has_sibling_function(values),
        _ => false,
    })
}

fn resolve_sibling_functions(values: &mut [Component], index: usize, count: usize) {
    for v in values {
        match v {
            Component::Function { name, arguments }
                if (name.eq_ignore_ascii_case("sibling-index")
                    || name.eq_ignore_ascii_case("sibling-count"))
                    && non_space(arguments).is_empty() =>
            {
                let n = if name.eq_ignore_ascii_case("sibling-index") {
                    index
                } else {
                    count
                };
                *v = Component::Token(Token::Number(crate::css::Number {
                    value: n as f64,
                    spelling: n.to_string(),
                    integer: true,
                }));
            }
            Component::Function { arguments, .. }
            | Component::Block {
                values: arguments, ..
            } => resolve_sibling_functions(arguments, index, count),
            _ => {}
        }
    }
}

fn declaration_variables(values: &[Component]) -> Option<bool> {
    let mut variables = false;
    for value in values {
        match value {
            Component::Token(Token::BadString | Token::BadUrl | Token::Close(_)) => return None,
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("var") => {
                let mut parts =
                    arguments.splitn(2, |item| matches!(item, Component::Token(Token::Comma)));
                let key = parts.next().unwrap();
                let key = non_space(key);
                if !matches!(key.as_slice(), [key] if ident(key).is_some_and(|name| name.starts_with("--") && name.len() > 2))
                {
                    return None;
                }
                if let Some(fallback) = parts.next() {
                    declaration_variables(fallback)?;
                }
                variables = true;
            }
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("attr") => {
                if !attributes::valid(arguments) {
                    return None;
                }
                variables = true;
            }
            Component::Function { arguments, .. }
            | Component::Block {
                values: arguments, ..
            } => {
                variables |= declaration_variables(arguments)?;
            }
            _ => {}
        }
    }
    Some(variables)
}

fn side(name: &str) -> Option<usize> {
    ["top", "right", "bottom", "left"]
        .iter()
        .position(|side| *side == name)
}

fn logical_edges(mode: WritingMode, inline: bool, rtl: bool) -> [usize; 2] {
    match (mode, inline, rtl) {
        (WritingMode::HorizontalTb, true, false) => [3, 1],
        (WritingMode::HorizontalTb, true, true) => [1, 3],
        (WritingMode::HorizontalTb, false, _) => [0, 2],
        (_, true, false) => [0, 2],
        (_, true, true) => [2, 0],
        (WritingMode::VerticalRl, false, _) => [1, 3],
        (WritingMode::VerticalLr, false, _) => [3, 1],
    }
}

fn sides<T: Copy>(
    values: &[&Component],
    parse: impl Fn(&Component) -> Option<T>,
) -> Option<[T; 4]> {
    let parts = values
        .iter()
        .map(|value| parse(value))
        .collect::<Option<Vec<_>>>()?;
    Some(match parts.as_slice() {
        [all] => [*all; 4],
        [vertical, horizontal] => [*vertical, *horizontal, *vertical, *horizontal],
        [top, horizontal, bottom] => [*top, *horizontal, *bottom, *horizontal],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => return None,
    })
}

fn non_negative_length(value: &Component, units: Units) -> Option<Length> {
    let measure = length(value, units)?;
    // A mixed calculation may be non-negative after its percentage is resolved.
    (measure.pixels >= 0.0 && measure.percent >= 0.0 || matches!(value, Component::Function { .. }))
        .then_some(if measure.percent == 0.0 {
            Length::px(measure.pixels.max(0.0))
        } else {
            measure
        })
}

fn padding_size(value: &Component, units: Units) -> Option<Size> {
    values::length_size(value, units, true).or_else(|| deferred_size(value, units))
}

fn non_negative_size(value: &Component, units: Units) -> Option<Size> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
        Some(Size::Auto)
    } else {
        padding_size(value, units)
    }
}

fn intrinsic_size(value: &Component, units: Units) -> Option<Size> {
    if let Component::Function { name, arguments } = value
        && (name.eq_ignore_ascii_case("fit-content") || name.eq_ignore_ascii_case("stretch"))
    {
        let args = non_space(arguments);
        let [arg] = args.as_slice() else { return None };
        let limit = non_negative_length(arg, units)?;
        return Some(if name.eq_ignore_ascii_case("stretch") {
            Size::StretchLimit(limit)
        } else {
            Size::FitContentLimit(limit)
        });
    }
    match ident(value)?.to_ascii_lowercase().as_str() {
        "min-content" => Some(Size::MinContent),
        "max-content" => Some(Size::MaxContent),
        "fit-content" | "-webkit-fit-content" => Some(Size::FitContent),
        "stretch" | "-webkit-fill-available" | "-moz-available" => Some(Size::Stretch),
        _ => None,
    }
}

fn maximum(value: &Component, units: Units) -> Option<Size> {
    if let Some(intrinsic) = intrinsic_size(value, units) {
        Some(intrinsic)
    } else if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
        Some(Size::Auto)
    } else {
        padding_size(value, units)
    }
}

impl TextTransform {
    pub(crate) fn transform(self, text: &str) -> String {
        match self {
            Self::None => text.to_owned(),
            Self::Uppercase => text.to_uppercase(),
            Self::Lowercase => text.to_lowercase(),
            Self::Capitalize => {
                let mut result = String::with_capacity(text.len());
                let mut start = true;
                for ch in text.chars() {
                    if start && ch.is_alphabetic() {
                        result.extend(ch.to_uppercase());
                        start = false;
                    } else {
                        result.push(ch);
                        if ch.is_whitespace() {
                            start = true;
                        }
                    }
                }
                result
            }
        }
    }
}

// Common UA defaults for proportional and fixed pitch generic families.
// An explicit pixel/rem size is independent of the choice of generic.
// Retain that distinction through inheritance and em/percentage scaling.
#[derive(Clone, Copy, Debug)]
enum FontSizeBasis {
    Keyword(usize),
    Relative,
    Absolute,
}

const FONT_SIZES: [[f64; 8]; 2] = [
    [10., 10., 13., 16., 18., 24., 32., 48.],
    [10., 10., 12., 13., 16., 20., 26., 39.],
];

impl ComputedStyle {
    fn monospace_default(&self) -> bool {
        self.font.family.eq_ignore_ascii_case("monospace")
            && self.typography.get("font-family").is_none()
    }

    fn adjust_generic_font_size(&mut self, parent: &Self) {
        let fixed = self.monospace_default() as usize;
        match self.font_size_basis {
            FontSizeBasis::Absolute => {}
            FontSizeBasis::Keyword(index) => {
                self.font.size = FONT_SIZES[fixed][index] * self.zoom.total;
            }
            FontSizeBasis::Relative => {
                let inherited = parent.monospace_default() as usize;
                if fixed != inherited {
                    self.font.size = (self.font.size * FONT_SIZES[fixed][3]
                        / FONT_SIZES[inherited][3])
                        .min(4096.);
                }
            }
        }
    }
}

fn font_size(
    value: &Component,
    units: Units,
    parent: FontSizeBasis,
) -> Option<(f64, FontSizeBasis)> {
    let relative = match parent {
        FontSizeBasis::Absolute => FontSizeBasis::Absolute,
        _ => FontSizeBasis::Relative,
    };
    let (result, basis) = if let Some(word) = ident(value) {
        match word.to_ascii_lowercase().as_str() {
            "smaller" => (units.font / 1.2, relative),
            "larger" => (units.font * 1.2, relative),
            keyword => {
                let index = [
                    "xx-small",
                    "x-small",
                    "small",
                    "medium",
                    "large",
                    "x-large",
                    "xx-large",
                    "xxx-large",
                ]
                .iter()
                .position(|&name| keyword == name)?;
                (FONT_SIZES[0][index], FontSizeBasis::Keyword(index))
            }
        }
    } else {
        let basis = match value {
            Component::Token(Token::Percentage(_)) => relative,
            Component::Token(Token::Dimension(_, unit)) if unit.eq_ignore_ascii_case("em") => {
                relative
            }
            _ => FontSizeBasis::Absolute,
        };
        (
            non_negative_length(value, units)?.resolve(units.font),
            basis,
        )
    };
    Some((result.clamp(0.0, 4096.0), basis))
}

fn border_width(value: &Component, units: Units) -> Option<Length> {
    if let Some(word) = ident(value) {
        return match word.to_ascii_lowercase().as_str() {
            "thin" => Some(Length::px(1.0)),
            "medium" => Some(Length::px(3.0)),
            "thick" => Some(Length::px(5.0)),
            _ => None,
        };
    }
    if matches!(
        values::numeric(value, units),
        Some(values::Numeric::Percentage(_))
    ) {
        return None;
    }
    non_negative_length(value, units).filter(|length| length.percent == 0.0)
}

fn border_color(value: &Component, current: Color) -> Option<Option<Color>> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("currentcolor")) {
        Some(None)
    } else {
        color(value, current).map(Some)
    }
}

fn border_shorthand(values: &[&Component], units: Units, current: Color) -> Option<Border> {
    if values.is_empty() {
        return None;
    }
    let mut width = None;
    let mut style = None;
    let mut color = None;
    for value in values {
        if width.is_none()
            && let Some(parsed) = border_width(value, units)
        {
            width = Some(parsed);
        } else if style.is_none()
            && let Some(parsed) = BorderStyle::parse(value)
        {
            style = Some(parsed);
        } else if color.is_none()
            && let Some(parsed) = border_color(value, current)
        {
            color = Some(parsed);
        } else {
            return None;
        }
    }
    Some(Border {
        width: width.unwrap_or_else(|| Border::default().width),
        style: style.unwrap_or(BorderStyle::None),
        color: color.flatten(),
    })
}

fn column_count(value: &Component) -> Option<usize> {
    if matches!(value,Component::Token(Token::Number(n)) if !n.integer) {
        return None;
    }
    number(value)
        .filter(|value| *value >= 1.0 && value.fract() == 0.0)
        .map(|value| value as usize)
}

fn column_width(value: &Component, units: Units) -> Option<Length> {
    if matches!(value, Component::Token(Token::Percentage(_))) {
        return None;
    }
    non_negative_length(value, units).filter(|length| length.percent == 0.0)
}

fn columns(values: &[&Component], units: Units) -> Option<(Option<usize>, Option<Length>)> {
    if !(1..=2).contains(&values.len()) {
        return None;
    }
    let mut count = None;
    let mut width = None;
    for value in values {
        if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
            continue;
        }
        if count.is_none()
            && let Some(value) = column_count(value)
        {
            count = Some(value);
        } else if width.is_none()
            && let Some(value) = column_width(value, units)
        {
            width = Some(value);
        } else {
            return None;
        }
    }
    Some((count, width))
}

fn gap(value: &Component, units: Units) -> Option<Length> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("normal")) {
        Some(Length::ZERO)
    } else {
        non_negative_length(value, units)
    }
}

fn flex_flow(values: &[&Component]) -> Option<(FlexDirection, FlexWrap)> {
    if values.is_empty() {
        return None;
    }
    let mut direction = None;
    let mut wrap = None;
    for value in values {
        if direction.is_none()
            && let Some(parsed) = FlexDirection::parse(value)
        {
            direction = Some(parsed);
        } else if wrap.is_none()
            && let Some(parsed) = FlexWrap::parse(value)
        {
            wrap = Some(parsed);
        } else {
            return None;
        }
    }
    Some((
        direction.unwrap_or(FlexDirection::Row),
        wrap.unwrap_or(FlexWrap::NoWrap),
    ))
}

impl Cascade {
    /// Computes the custom-property map for a node. Siblings that declare the
    /// same values over the same parent style share one materialised map.
    fn custom_properties(
        &self,
        node: NodeId,
        entries: &[Entry<'_>],
        parent: &ComputedStyle,
        document: &Document,
        units: Units,
        current: Color,
        dark: bool,
    ) -> Rc<CustomProperties> {
        let registered =
            !self.registrations.is_empty() || !document.registered_properties.is_empty();
        let registration = |name: &str| {
            document
                .registered_properties
                .get(name)
                .or_else(|| self.registrations.get(name))
        };
        if !registered
            && !entries
                .iter()
                .any(|entry| entry.declaration.name.starts_with("--"))
        {
            return Rc::clone(&parent.custom);
        }
        let mut history = HashMap::<&str, Vec<(usize, Option<&[Component]>)>>::default();
        let mut raw: Vec<(String, Option<Vec<Component>>)> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let declaration = &entry.declaration;
            let name = declaration.name.as_str();
            if !name.starts_with("--") {
                continue;
            }
            let reg = registration(name);
            let initial = reg.and_then(|reg| reg.initial.as_deref());
            let inherited = parent.custom.get(name).map(Vec::as_slice).or(initial);
            let fallback = if reg.is_some_and(|r| !r.inherits) {
                initial
            } else {
                inherited
            };
            let previous = history.entry(name).or_default();
            let value = if let Some(Rollback {
                before,
                without_inline,
            }) = entry.rollback(entries, &declaration.value)
            {
                let end = previous.partition_point(|(index, _)| *index < before);
                previous[..end]
                    .iter()
                    .rev()
                    .find(|(index, _)| !without_inline || !entries[*index].inline)
                    .map_or(fallback, |(_, value)| *value)
            } else {
                match non_space(&declaration.value).as_slice() {
                    [value]
                        if ident(value)
                            .is_some_and(|value| value.eq_ignore_ascii_case("initial")) =>
                    {
                        initial
                    }
                    [value] if ident(value).is_some_and(|v| v.eq_ignore_ascii_case("inherit")) => {
                        inherited
                    }
                    [value] if ident(value).is_some_and(|v| v.eq_ignore_ascii_case("unset")) => {
                        fallback
                    }
                    _ => Some(declaration.value.as_slice()),
                }
            };
            previous.push((index, value));
            let owned = value.map(<[Component]>::to_vec);
            let owned = match owned {
                Some(value) if attributes::used_in(&value) => {
                    self.unshared.set(true);
                    attributes::substitute(&value, document.node(node), units, 0)
                }
                owned => owned,
            };
            match raw.iter_mut().find(|(existing, _)| existing == name) {
                Some(slot) => slot.1 = owned,
                None => raw.push((name.to_owned(), owned)),
            }
        }
        if registered {
            let mut values = CustomProperties::inherit(&parent.custom);
            for (key, value) in raw {
                values.local.insert(key, value.map(Rc::new));
            }
            let mut defaults = HashMap::default();
            for reg in document.registered_properties.values().chain(
                self.registrations
                    .values()
                    .filter(|r| !document.registered_properties.contains_key(&r.name)),
            ) {
                let inherited = reg
                    .inherits
                    .then(|| parent.custom.lookup(&reg.name).cloned())
                    .flatten();
                let default = inherited.or_else(|| {
                    reg.initial
                        .as_ref()
                        .and_then(|v| reg.computed(v, units, current, dark))
                        .map(Rc::new)
                });
                values
                    .local
                    .entry(reg.name.clone())
                    .or_insert_with(|| default.clone());
                defaults.insert(reg.name.as_str(), default);
            }
            // Finish dependencies before serializing their consumers. A typed
            // declaration that fails validation must already have its fallback
            // when a second property references it through var().
            let mut pending = values.local.keys().cloned().collect::<HashSet<_>>();
            let mut active = Vec::new();
            for name in pending.iter().cloned().collect::<Vec<_>>() {
                registration::resolve_one(
                    &name,
                    &mut values,
                    &mut pending,
                    &mut active,
                    &registration,
                    &defaults,
                    units,
                    current,
                    dark,
                );
            }
            return Rc::new(values);
        }
        if raw.is_empty() {
            return Rc::clone(&parent.custom);
        }
        let mut key = String::new();
        for (name, value) in &raw {
            key.push_str(name);
            key.push('\u{0}');
            match value {
                Some(value) => key.push_str(&super::serialize_components(value)),
                None => key.push('\u{1}'),
            }
            key.push('\u{2}');
        }
        let cache_key = (Rc::as_ptr(&parent.custom) as usize, key);
        if let Some([cached, _]) = self.custom_cache.borrow().get(&cache_key) {
            return Rc::clone(cached);
        }
        let mut values = CustomProperties::inherit(&parent.custom);
        let mut unresolved = Vec::new();
        for (name, value) in raw {
            if value.as_deref().is_some_and(contains_var) {
                unresolved.push(name.clone());
            }
            values.local.insert(name, value.map(Rc::new));
        }
        // Resolve siblings against the same snapshot, including cyclic references.
        let mut computed = Vec::with_capacity(unresolved.len());
        for name in unresolved {
            let mut stack = HashSet::from_iter([name.clone()]);
            let mut remaining = 8192;
            let value = values
                .get(&name)
                .and_then(|raw| substitute(raw, &values, &mut stack, &mut remaining, 0));
            computed.push((name, value.map(Rc::new)));
        }
        values.local.extend(computed);
        let values = Rc::new(values);
        let mut cache = self.custom_cache.borrow_mut();
        if cache.len() < 1024 {
            cache.insert(cache_key, [Rc::clone(&values), Rc::clone(&parent.custom)]);
        }
        values
    }
}

fn substitute(
    input: &[Component],
    values: &CustomProperties,
    stack: &mut HashSet<String>,
    remaining: &mut usize,
    depth: usize,
) -> Option<Vec<Component>> {
    if depth > 32 {
        return None;
    }
    let mut result = Vec::new();
    for item in input {
        *remaining = remaining.checked_sub(1)?;
        match item {
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("var") => {
                let comma = arguments
                    .iter()
                    .position(|value| matches!(value, Component::Token(Token::Comma)));
                let name = non_space(&arguments[..comma.unwrap_or(arguments.len())]);
                let [name] = name.as_slice() else { return None };
                let name = ident(name).filter(|name| name.starts_with("--"))?;
                if stack.contains(name) {
                    return None;
                }
                let value = if let Some(value) = values.get(name) {
                    stack.insert(name.to_owned());
                    let value = substitute(value, values, stack, remaining, depth + 1);
                    stack.remove(name);
                    value
                } else {
                    None
                };
                result.extend(match value {
                    Some(value) => value,
                    None => substitute(
                        &arguments[comma? + 1..],
                        values,
                        stack,
                        remaining,
                        depth + 1,
                    )?,
                });
            }
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("env") => {
                let mut parts =
                    arguments.splitn(2, |item| matches!(item, Component::Token(Token::Comma)));
                let key = non_space(parts.next()?);
                let [key] = key.as_slice() else { return None };
                let key = ident(key)?;
                if matches!(
                    key,
                    "safe-area-inset-top"
                        | "safe-area-inset-right"
                        | "safe-area-inset-bottom"
                        | "safe-area-inset-left"
                ) {
                    result.extend(super::syntax::group("0px"));
                } else {
                    result.extend(substitute(
                        parts.next()?,
                        values,
                        stack,
                        remaining,
                        depth + 1,
                    )?);
                }
            }
            Component::Function { name, arguments } => result.push(Component::Function {
                name: name.clone(),
                arguments: substitute(arguments, values, stack, remaining, depth + 1)?,
            }),
            Component::Block {
                open,
                values: content,
            } => result.push(Component::Block {
                open: *open,
                values: substitute(content, values, stack, remaining, depth + 1)?,
            }),
            item => result.push(item.clone()),
        }
    }
    Some(result)
}

pub(in crate::css) use serialized::serialize_components;

fn overflow_clip_margin(values: &[&Component], units: Units) -> Option<(BackgroundBox, f64)> {
    if !(1..=2).contains(&values.len()) {
        return None;
    }
    let mut origin = None;
    let mut offset = None;
    for value in values {
        if let Some(edge) = BackgroundBox::parse(value) {
            if edge == BackgroundBox::Text || origin.replace(edge).is_some() {
                return None;
            }
        } else {
            let distance = length(
                value,
                Units {
                    length_percentage: false,
                    ..units
                },
            )?;
            if distance.percent != 0. || offset.replace(distance.pixels).is_some() {
                return None;
            }
        }
    }
    Some((
        origin.unwrap_or(BackgroundBox::Padding),
        offset.unwrap_or(0.),
    ))
}

fn clip_rect(value: &Component, units: Units) -> Option<Option<[Option<Length>; 4]>> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
        return Some(None);
    }
    let Component::Function { name, arguments } = value else {
        return None;
    };
    if !name.eq_ignore_ascii_case("rect") {
        return None;
    }
    let arguments = non_space(arguments);
    let sides = match arguments.as_slice() {
        [a, b, c, d] => [a, b, c, d],
        [
            a,
            Component::Token(Token::Comma),
            b,
            Component::Token(Token::Comma),
            c,
            Component::Token(Token::Comma),
            d,
        ] => [a, b, c, d],
        _ => return None,
    };
    let mut offsets = [None; 4];
    for (offset, value) in offsets.iter_mut().zip(sides) {
        if !ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
            *offset = Some(length(value, units).filter(|length| length.percent == 0.0)?);
        }
    }
    Some(Some(offsets))
}

/// Whether a declaration value references custom properties at all.
fn contains_var(value: &[Component]) -> bool {
    value.iter().any(|component| match component {
        Component::Function { name, arguments } => {
            name.eq_ignore_ascii_case("var")
                || name.eq_ignore_ascii_case("env")
                || contains_var(arguments)
        }
        _ => false,
    })
}

/// Identifies the inputs that determine a node's computed style. Attribute
/// driven styling always shows up either as a matched rule (selectors) or as an
/// inline/presentational entry, so the matched rules plus those entries fully
/// describe the result — unique `id`/`data-*` attributes must not defeat it.
fn style_signature(
    document: &Document,
    node: NodeId,
    entries: &[Entry<'_>],
    host: u64,
    pseudo: Option<super::PseudoElement>,
) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    // Hash structured CSS directly. Formatting inline tokens for each
    // lookup allocated a temporary string per component. Give the two
    // hash streams distinct prefixes, including for an empty rule set.
    let mut low = std::collections::hash_map::DefaultHasher::new();
    let mut high = std::collections::hash_map::DefaultHasher::new();
    high.write_u64(1);
    (host, pseudo).hash(&mut low);
    (host, pseudo).hash(&mut high);
    for entry in entries {
        let header = (entry.rule, entry.inline, entry.declaration.important);
        header.hash(&mut low);
        header.hash(&mut high);
        if entry.rule.is_none() {
            let input = (&entry.declaration.name, &entry.declaration.value);
            input.hash(&mut low);
            input.hash(&mut high);
        }
    }
    // `lang` is read directly while finishing the style, so it must take part in
    // the key or a sibling with a different language would reuse this style.
    if let Some(language) = document
        .node(node)
        .attribute("lang")
        .or_else(|| document.node(node).attribute("xml:lang"))
    {
        language.hash(&mut low);
        language.hash(&mut high);
    }
    (low.finish(), high.finish())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorScheme {
    Normal,
    Light,
    Dark,
    Both,
    OnlyLight,
    OnlyDark,
}

impl ColorScheme {
    fn parse(values: &[&Component]) -> Option<Self> {
        let names = values
            .iter()
            .map(|v| ident(v).map(str::to_ascii_lowercase))
            .collect::<Option<Vec<_>>>()?;
        let mut light = false;
        let mut dark = false;
        let mut only = false;
        for name in &names {
            match name.as_str() {
                "normal" if names.len() == 1 => return Some(Self::Normal),
                "light" if !light => light = true,
                "dark" if !dark => dark = true,
                "only" if !only => only = true,
                _ => return None,
            }
        }
        match (light, dark, only) {
            (true, true, _) => Some(Self::Both),
            (true, false, false) => Some(Self::Light),
            (false, true, false) => Some(Self::Dark),
            (true, false, true) => Some(Self::OnlyLight),
            (false, true, true) => Some(Self::OnlyDark),
            _ => None,
        }
    }
    pub(crate) fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::OnlyDark)
            || self == Self::Both && super::media::prefers_dark()
    }
    fn as_css(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Both => "light dark",
            Self::OnlyLight => "only light",
            Self::OnlyDark => "only dark",
        }
    }
}

pub(super) fn system_color(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "canvas" | "field" => ("ffffff", "121212"),
        "canvastext" | "fieldtext" | "buttontext" => ("000000", "ffffff"),
        "buttonface" => ("efefef", "343434"),
        "buttonborder" => ("767676", "858585"),
        "accentcolor" | "highlight" | "selecteditem" => ("0067c0", "99c8ff"),
        "accentcolortext" | "highlighttext" | "selecteditemtext" => ("ffffff", "000000"),
        "activetext" => ("ff0000", "ff9e9e"),
        "linktext" => ("0000ee", "9e9eff"),
        "visitedtext" => ("551a8b", "d0adf0"),
        "graytext" => ("6d6d6d", "a0a0a0"),
        "mark" => ("ffff00", "ffff00"),
        "marktext" => ("000000", "000000"),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollbarWidth {
    Auto,
    Thin,
    None,
}

impl ScrollbarWidth {
    pub(crate) fn thickness(self) -> f64 {
        // Android scrolls with overlay indicators, including in desktop site mode.
        if cfg!(target_os = "android") {
            return 0.;
        }
        match self {
            Self::Auto => 15.,
            Self::Thin => 10.,
            Self::None => 0.,
        }
    }

    pub(super) fn as_css(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Thin => "thin",
            Self::None => "none",
        }
    }
}

// CSS Content 3: strings after the slash are a text alternative. They
// must not produce line boxes or contribute to scrollable overflow.
fn generated_text(values: &[&Component]) -> Option<String> {
    let mut parts = values.split(|v| matches!(v, Component::Token(Token::Delim('/'))));
    let visible = parts.next()?;
    if visible.is_empty() {
        return None;
    }
    if let Some(alt) = parts.next()
        && (alt.is_empty()
            || parts.next().is_some()
            || !alt
                .iter()
                .all(|v| matches!(v, Component::Token(Token::String(_)))))
    {
        return None;
    }
    visible
        .iter()
        .map(|v| match v {
            Component::Token(Token::String(text)) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn clamp_lines(value: &Component) -> Option<Option<usize>> {
    match value {
        Component::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("none") => Some(None),
        Component::Token(Token::Number(value))
            if value.integer
                && value.value.is_finite()
                && value.value >= 1.0
                && value.value <= 1_000_000.0 =>
        {
            Some(Some(value.value as usize))
        }
        _ => None,
    }
}

pub(super) fn contains_function(input: &[Component], function: &str) -> bool {
    input.iter().any(|value| match value {
        Component::Function { name, arguments } => {
            name.eq_ignore_ascii_case(function) || contains_function(arguments, function)
        }
        Component::Block { values, .. } => contains_function(values, function),
        _ => false,
    })
}

fn resolve_light_dark(input: &[Component], dark: bool) -> Option<Vec<Component>> {
    fn resolve(input: &[Component], dark: bool, depth: usize) -> Option<Vec<Component>> {
        if depth > 32 {
            return None;
        }
        let mut output = Vec::with_capacity(input.len());
        for value in input {
            output.push(match value {
                Component::Function { name, arguments }
                    if name.eq_ignore_ascii_case("light-dark") =>
                {
                    let arguments = resolve(arguments, dark, depth + 1)?;
                    let values = non_space(&arguments);
                    let [light, Component::Token(Token::Comma), shade] = values.as_slice() else {
                        return None;
                    };
                    color(light, Color::BLACK)?;
                    color(shade, Color::BLACK)?;
                    (if dark { *shade } else { *light }).clone()
                }
                Component::Function { name, arguments } => Component::Function {
                    name: name.clone(),
                    arguments: resolve(arguments, dark, depth + 1)?,
                },
                Component::Block { open, values } => Component::Block {
                    open: *open,
                    values: resolve(values, dark, depth + 1)?,
                },
                value => value.clone(),
            });
        }
        Some(output)
    }
    resolve(input, dark, 0)
}
