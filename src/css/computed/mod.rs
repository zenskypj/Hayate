mod animation;
pub(crate) use animation::PaintAnimation;
mod transition;
pub(crate) use transition::TransitionState;
mod filter;
mod grid;
pub(crate) use filter::ColorFilter;
mod paint_image;
mod rollback;
mod serialized;
pub(crate) use serialized::{STYLE_NAMES, css_px};
mod values;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use super::{
    Cascade, Component, Token, Viewport,
    cascade::{Entry, Rollback},
};
use crate::html::{Document, NodeId, forms::FormState};

pub use grid::{GridArea, GridAreas, GridAutoFlow, GridLine, GridPlacement, Track, TrackBreadth};
pub(crate) use grid::{GridRepeat, MAX_TRACKS};
pub(crate) use paint_image::{PaintImage, PaintSize};
pub use values::{BoxShadow, Color, Length, LinearGradient, ObjectFit, Size, TransformOp};
use values::{
    Units, aspect_ratio_value, box_shadow as box_shadow_value, color, corner_radius, deferred_size,
    ident, length, linear_gradient, non_space, number, opacity, radius, size, transform_ops,
    transform_origin,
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
    ($name:ident: $($word:literal => $variant:ident),+ $(,)?) => {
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
keywords!(BoxSizing: "content-box" => Content, "border-box" => Border);
keywords!(TextTransform: "none" => None, "uppercase" => Uppercase, "lowercase" => Lowercase, "capitalize" => Capitalize);
keywords!(WhiteSpace: "normal" => Normal, "nowrap" => NoWrap, "pre" => Pre, "pre-wrap" => PreWrap, "pre-line" => PreLine);
keywords!(TextOverflow: "clip" => Clip, "ellipsis" => Ellipsis);
keywords!(OverflowWrap: "normal" => Normal, "break-word" => BreakWord, "anywhere" => Anywhere);
keywords!(WordBreak: "normal" => Normal, "break-word" => BreakWord, "break-all" => BreakAll);
keywords!(UserSelect: "auto" => Auto, "none" => None, "text" => Text, "all" => All);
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
keywords!(TextAlign: "start" => Start, "end" => End, "left" => Left, "right" => Right, "center" => Center, "justify" => Justify);
keywords!(FlexDirection: "row" => Row, "row-reverse" => RowReverse, "column" => Column, "column-reverse" => ColumnReverse);
keywords!(FlexWrap: "nowrap" => NoWrap, "wrap" => Wrap, "wrap-reverse" => WrapReverse);
keywords!(Alignment: "stretch" => Stretch, "normal" => Normal, "auto" => Auto, "start" => Start, "end" => End,
    "flex-start" => FlexStart, "flex-end" => FlexEnd, "center" => Center, "space-between" => SpaceBetween,
    "space-around" => SpaceAround, "space-evenly" => SpaceEvenly, "baseline" => Baseline);
keywords!(Position: "static" => Static, "relative" => Relative, "absolute" => Absolute, "fixed" => Fixed, "sticky" => Sticky);
keywords!(Overflow: "visible" => Visible, "hidden" => Hidden, "clip" => Clip, "auto" => Auto, "scroll" => Scroll);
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
keywords!(VerticalAlign: "baseline" => Baseline, "top" => Top, "middle" => Middle, "bottom" => Bottom);
keywords!(CaptionSide: "top" => Top, "bottom" => Bottom);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Factor(f64),
    Pixels(f64),
}

fn repeat_image(value: Option<&str>) -> Option<bool> {
    match value? {
        "repeat" => Some(true),
        "no-repeat" => Some(false),
        _ => None,
    }
}

pub(super) fn canvas_color(text: &str) -> Option<Color> {
    let components = super::syntax::group(text);
    let values = non_space(&components);
    match values.as_slice() {
        [value] => color(value, Color::BLACK),
        _ => None,
    }
}

pub(super) fn media_length(value: &Component, viewport: Viewport) -> Option<f64> {
    let length = length(
        value,
        Units {
            font: 16.0,
            root: 16.0,
            container: None,
            viewport,
        },
    )?;
    (length.percent == 0.0).then_some(length.pixels)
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
    pub family: String,
    pub size: f64,
    pub weight: i32,
    pub italic: bool,
    pub(crate) language: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: Length,
    pub visible: bool,
    pub color: Option<Color>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ClipPath {
    Inset([Length; 4]),
    Rect([Option<Length>; 4]),
}

impl Default for Border {
    fn default() -> Self {
        Self {
            width: Length::px(3.0),
            visible: false,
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
        let mut visible = HashMap::new();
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
    pub color: Color,
    pub background: Color,
    pub background_image: Option<LinearGradient>,
    pub(crate) background_clip_text: bool,
    pub(crate) text_gradient: Option<Arc<LinearGradient>>,
    pub(crate) background_bitmap: PaintImage,
    pub(crate) mask_image: PaintImage,
    pub opacity: f64,
    pub(crate) filters: Vec<ColorFilter>,
    pub(crate) scrollbar_width: ScrollbarWidth,
    pub(crate) isolate: bool,
    animation: animation::Animation,
    pub(crate) paint_animation: Option<Arc<PaintAnimation>>,
    transition: transition::Transitions,
    pub radius: [[Length; 2]; 4],
    pub object_fit: ObjectFit,
    pub object_position: [Length; 2],
    pub transform: Vec<TransformOp>,
    pub transform_origin: [Length; 2],
    pub box_shadows: Vec<BoxShadow>,
    pub aspect_ratio: Option<f64>,
    pub text_transform: TextTransform,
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
    pub width: Size,
    pub height: Size,
    pub min_width: Size,
    pub min_height: Size,
    pub max_width: Size,
    pub max_height: Size,
    pub margin: [Size; 4],
    pub padding: [Size; 4],
    pub border: [Border; 4],
    pub box_sizing: BoxSizing,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_basis: Size,
    pub flex_grow: f64,
    pub flex_shrink: f64,
    pub order: i32,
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
    pub clip_rect: Option<[Option<Length>; 4]>,
    pub(crate) clip_path: Option<ClipPath>,
    pub visible: bool,
    pub(crate) content: Option<String>,
    pub(crate) pointer_events: bool,
    custom: Rc<CustomProperties>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Inline,
            container_names: Vec::new(),
            container_type: ContainerType::Normal,
            list_style_type: ListStyleType::Disc,
            list_style_position: ListStylePosition::Outside,
            font: Font {
                web_context: None,
                family: "serif".to_string(),
                size: 16.0,
                weight: 400,
                italic: false,
                language: None,
            },
            color: Color::BLACK,
            background: Color::TRANSPARENT,
            background_image: None,
            background_clip_text: false,
            text_gradient: None,
            background_bitmap: PaintImage::default(),
            mask_image: PaintImage::default(),
            opacity: 1.0,
            filters: Vec::new(),
            scrollbar_width: ScrollbarWidth::Auto,
            isolate: false,
            animation: animation::Animation::default(),
            paint_animation: None,
            transition: transition::Transitions::default(),
            radius: [[Length::ZERO; 2]; 4],
            object_fit: ObjectFit::Fill,
            object_position: [Length::percent(0.5), Length::percent(0.5)],
            transform: Vec::new(),
            transform_origin: [Length::percent(0.5), Length::percent(0.5)],
            box_shadows: Vec::new(),
            aspect_ratio: None,
            text_transform: TextTransform::None,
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
            width: Size::Auto,
            height: Size::Auto,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_width: Size::Auto,
            max_height: Size::Auto,
            margin: [Size::Length(Length::ZERO); 4],
            padding: [Size::Length(Length::ZERO); 4],
            border: [Border::default(); 4],
            box_sizing: BoxSizing::Content,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_basis: Size::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            order: 0,
            align_items: Alignment::Stretch,
            align_self: Alignment::Auto,
            align_content: Alignment::Stretch,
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
            justify_items: Alignment::Stretch,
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
            clip_rect: None,
            clip_path: None,
            visible: true,
            content: None,
            pointer_events: true,
            custom: Rc::default(),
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
        parent: &ComputedStyle,
        root_font: f64,
        viewport: Viewport,
        forms: Option<&FormState>,
    ) -> Rc<ComputedStyle> {
        let entries = self.with_host_rules(shadow, document, node, forms);
        let style =
            self.compute_entries(entries, document, node, parent, root_font, viewport, None);
        self.sample_transitions(node, Rc::new(style))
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
        let entries = self.ordered(document, node, forms);
        if !self.share_styles {
            return self.sample_transitions(
                node,
                Rc::new(
                    self.compute_entries(
                        entries, document, node, parent, root_font, viewport, None,
                    ),
                ),
            );
        }
        let (signature, signature_high) = style_signature(document, node, &entries);
        let key = (Rc::as_ptr(parent) as usize, signature, signature_high);
        if let Some(shared) = self.style_cache.borrow().get(&key) {
            return self.sample_transitions(node, Rc::clone(shared));
        }
        let computed = Rc::new(
            self.compute_entries(entries, document, node, parent, root_font, viewport, None),
        );
        let mut cache = self.style_cache.borrow_mut();
        if cache.len() < 8192 {
            cache.insert(key, Rc::clone(&computed));
        }
        drop(cache);
        self.sample_transitions(node, computed)
    }

    fn sample_transitions(&self, node: NodeId, style: Rc<ComputedStyle>) -> Rc<ComputedStyle> {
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
        if self.transitions.is_none() {
            return style;
        }
        (*self.sample_transitions(node, Rc::new(style))).clone()
    }

    pub(crate) fn computed_pseudo(
        &self,
        document: &Document,
        node: NodeId,
        parent: &ComputedStyle,
        root_font: f64,
        viewport: Viewport,
        forms: &FormState,
        pseudo: super::PseudoElement,
    ) -> Option<ComputedStyle> {
        let entries = self.ordered_for(document, node, Some(forms), Some(pseudo));
        let placeholder = pseudo == super::PseudoElement::Placeholder;
        let marker = pseudo == super::PseudoElement::Marker;
        if entries.is_empty()
            || !placeholder
                && !marker
                && !entries
                    .iter()
                    .any(|entry| entry.declaration.name == "content")
        {
            return None;
        }
        let result = self.compute_entries(
            entries,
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
        result.custom = self.custom_properties(&entries, parent);
        let initial = ComputedStyle::default();
        let resolved = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.declaration.name.starts_with("--"))
            .map(|(index, entry)| {
                let declaration = &entry.declaration.value;
                let mut value: std::borrow::Cow<'_, [Component]> = if contains_var(declaration) {
                    let mut remaining = 8192;
                    std::borrow::Cow::Owned(
                        substitute(
                            declaration,
                            &result.custom,
                            &mut HashSet::new(),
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
            .collect::<Vec<_>>();
        let is_root = pseudo.is_none() && document.node(node).parent == Some(Document::ROOT);
        let container = self.container_units(
            document,
            node,
            viewport,
            pseudo.is_some(),
            parent.writing_mode != WritingMode::HorizontalTb,
        );
        rollback::apply(
            &mut result,
            &resolved,
            parent,
            &initial,
            Units {
                font: parent.font.size,
                root: root_font,
                container,
                viewport,
            },
            rollback::Pass::ColorScheme,
        );
        rollback::apply(
            &mut result,
            &resolved,
            parent,
            &initial,
            Units {
                font: parent.font.size,
                root: if is_root { 16.0 } else { root_font },
                container,
                viewport,
            },
            rollback::Pass::FontAndColor,
        );
        let units = Units {
            font: result.font.size,
            root: if is_root { result.font.size } else { root_font },
            container,
            viewport,
        };
        rollback::apply(
            &mut result,
            &resolved,
            parent,
            &initial,
            units,
            rollback::Pass::Remainder,
        );
        if let Some(frames) = result
            .animation
            .name
            .as_ref()
            .and_then(|name| self.keyframes.get(name))
        {
            let (progress, active) = result.animation.sample(self.animation_time);
            // Only properties we can actually sample need another layout.
            let animated = active
                && result.display != Display::None
                && frames.iter().any(|(_, declaration)| {
                    animation::PROPERTIES.contains(&declaration.name.as_str())
                        && !entries.iter().any(|entry| {
                            entry.declaration.important
                                && entry.declaration.name == declaration.name
                        })
                });
            // An infinite decorative pulse can be sampled by the painter.
            // Leave geometry, event targets and finite completion to layout.
            let mut paint = (animated
                && progress.is_some()
                && result.animation.iterations.is_infinite()
                && result.animation.delay <= self.animation_time.unwrap_or_default()
                && matches!(
                    pseudo,
                    Some(super::PseudoElement::Before | super::PseudoElement::After)
                )
                && frames
                    .iter()
                    .all(|(_, d)| matches!(d.name.as_str(), "opacity" | "transform")))
            .then(|| {
                PaintAnimation::new(
                    result.animation.clone(),
                    self.animation_time.unwrap_or_default(),
                )
            });
            if animated && paint.is_none() {
                self.pending_animation.set(true);
            }
            if let Some(progress) = progress {
                let base = result.clone();
                for &name in animation::PROPERTIES {
                    if entries
                        .iter()
                        .any(|entry| entry.declaration.important && entry.declaration.name == name)
                    {
                        continue;
                    }
                    let mut before = None;
                    let mut after = None;
                    for (offset, declaration) in frames
                        .iter()
                        .filter(|(_, declaration)| declaration.name == name)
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
                                &mut HashSet::new(),
                                &mut remaining,
                                0,
                            ) {
                                style.apply(name, &value, parent, &initial, units);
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
                        base.animation
                            .timing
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
        if result.scrolls_content() {
            let compute = |axis| match axis {
                Overflow::Visible => Overflow::Auto,
                Overflow::Clip => Overflow::Hidden,
                value => value,
            };
            result.overflow_x = compute(result.overflow_x);
            result.overflow_y = compute(result.overflow_y);
        }
        result.font.web_context = self.web_font_context;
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
                .then(|| tag.to_ascii_lowercase())
            })
            .unwrap_or_else(|| parent.font.language.clone());
        result
    }
}

impl ComputedStyle {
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
            TextAlign::Start if rtl => TextAlign::Right,
            TextAlign::End if rtl => TextAlign::Left,
            TextAlign::Start => TextAlign::Left,
            TextAlign::End => TextAlign::Right,
            physical => physical,
        }
    }

    pub(crate) fn scrolls_content(&self) -> bool {
        [self.overflow_x, self.overflow_y]
            .iter()
            .any(|axis| !matches!(axis, Overflow::Visible | Overflow::Clip))
    }

    pub(crate) fn clips_overflow(&self) -> bool {
        self.overflow_x != Overflow::Visible || self.overflow_y != Overflow::Visible
    }

    pub(crate) fn anonymous(parent: &Self) -> Self {
        Self {
            font: parent.font.clone(),
            list_style_type: parent.list_style_type,
            list_style_position: parent.list_style_position,
            color: parent.color,
            color_scheme: parent.color_scheme,
            text_gradient: parent.text_gradient.clone(),
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_align_last: parent.text_align_last,
            user_select: parent.user_select,
            cursor: parent.cursor,
            white_space: parent.white_space,
            overflow_wrap: parent.overflow_wrap,
            word_break: parent.word_break,
            writing_mode: parent.writing_mode,
            right_to_left: parent.right_to_left,
            underline: parent.underline,
            visible: parent.visible,
            pointer_events: parent.pointer_events,
            border_spacing: parent.border_spacing,
            border_collapse: parent.border_collapse,
            caption_side: parent.caption_side,
            custom: Rc::clone(&parent.custom),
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
        let name = match (name, vertical) {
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
                if let Some(display) = first.and_then(Display::parse) {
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
            "text-overflow" => parsed!(text_overflow, TextOverflow),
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
                field!(list_style_type, true, first.and_then(ListStyleType::parse))
            }
            "list-style-position" => field!(
                list_style_position,
                true,
                first.and_then(ListStylePosition::parse)
            ),
            "list-style" => {
                if let Some(style) = wide(true) {
                    self.list_style_type = style.list_style_type;
                    self.list_style_position = style.list_style_position;
                    return true;
                }
                let mut kind = None;
                let mut position = None;
                let mut none = false;
                for value in &values {
                    match (ListStyleType::parse(value), ListStylePosition::parse(value)) {
                        (Some(ListStyleType::None), _) if !none => none = true,
                        (Some(value), _) if value != ListStyleType::None && kind.is_none() => {
                            kind = Some(value)
                        }
                        (_, Some(value)) if position.is_none() => position = Some(value),
                        _ => return false,
                    }
                }
                if !values.is_empty() {
                    self.list_style_type = kind.unwrap_or(if none {
                        ListStyleType::None
                    } else {
                        ListStyleType::Disc
                    });
                    self.list_style_position = position.unwrap_or(ListStylePosition::Outside);
                    return true;
                }
            }
            "font" => {
                if let Some(style) = wide(true) {
                    self.font = style.font.clone();
                    self.line_height = style.line_height;
                    return true;
                }
                return self.apply_font(input, parent, initial, units, true);
            }
            "font-family" => field!(font.family, true, family(input)),
            "font-size" => field!(
                font.size,
                true,
                first.and_then(|value| font_size(value, units))
            ),
            "font-weight" => field!(
                font.weight,
                true,
                first.and_then(|value| {
                    number(value)
                        .filter(|value| (1.0..=1000.0).contains(value))
                        .map(|value| value.round() as i32)
                        .or_else(|| match word.as_deref() {
                            Some("normal") => Some(400),
                            Some("bold") => Some(700),
                            Some("bolder") => Some(if parent.font.weight < 350 {
                                400
                            } else if parent.font.weight < 550 {
                                700
                            } else {
                                900
                            }),
                            Some("lighter") => Some(if parent.font.weight < 550 {
                                100
                            } else if parent.font.weight < 750 {
                                400
                            } else {
                                700
                            }),
                            _ => None,
                        })
                })
            ),
            "font-style" => field!(
                font.italic,
                true,
                match word.as_deref() {
                    Some("normal") => Some(false),
                    Some("italic" | "oblique") => Some(true),
                    _ => None,
                }
            ),
            "color" => field!(
                color,
                true,
                first.and_then(|value| color(value, parent.color))
            ),
            "background-color" => field!(
                background,
                false,
                first.and_then(|value| color(value, self.color))
            ),
            "background-clip" | "-webkit-background-clip" => field!(
                background_clip_text,
                false,
                match word.as_deref() {
                    Some("text") => Some(true),
                    Some("border-box" | "padding-box" | "content-box") => Some(false),
                    _ => None,
                }
            ),
            "background" => {
                if let Some(style) = wide(false) {
                    self.background = style.background;
                    self.background_image = style.background_image.clone();
                    self.background_bitmap = style.background_bitmap.clone();
                    return true;
                }
                if let Some(gradient) = first.and_then(|value| linear_gradient(value, self.color)) {
                    self.background = Color::TRANSPARENT;
                    self.background_image = Some(gradient);
                    self.background_bitmap = PaintImage::default();
                    return true;
                }
                if let Some(source) = first.and_then(paint_image::source) {
                    self.background = Color::TRANSPARENT;
                    self.background_image = None;
                    self.background_bitmap = PaintImage {
                        source,
                        ..PaintImage::default()
                    };
                    return true;
                }
                if let Some(value) = first
                    .and_then(|value| color(value, self.color))
                    .or_else(|| values.last().and_then(|value| color(value, self.color)))
                {
                    self.background = value;
                    self.background_image = None;
                    self.background_bitmap = PaintImage::default();
                    return true;
                }
                if let Some(position) = paint_image::position(&values, units) {
                    self.background = Color::TRANSPARENT;
                    self.background_image = None;
                    self.background_bitmap = PaintImage {
                        position,
                        ..PaintImage::default()
                    };
                    return true;
                }
                return false;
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
            "animation" => field!(animation, false, animation::Animation::shorthand(&values)),
            "content" => field!(
                content,
                false,
                match word.as_deref() {
                    Some("none" | "normal") => Some(None),
                    _ if !values.is_empty() => values
                        .iter()
                        .map(|value| match value {
                            Component::Token(Token::String(text)) => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<Option<String>>()
                        .map(Some),
                    _ => None,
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
            "text-transform" => parsed!(text_transform, TextTransform),
            "transform" => {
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
            "transform-origin" => {
                if let Some(style) = wide(false) {
                    self.transform_origin = style.transform_origin;
                    return true;
                }
                let Some(origin) = transform_origin(&non_space(input), units) else {
                    return false;
                };
                self.transform_origin = origin;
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
                if word.as_deref() == Some("auto") {
                    self.aspect_ratio = None;
                    return true;
                }
                let Some(ratio) = aspect_ratio_value(&non_space(input)) else {
                    return false;
                };
                self.aspect_ratio = Some(ratio);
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
            "background-image" => {
                if let Some(style) = wide(false) {
                    self.background_image = style.background_image.clone();
                    self.background_bitmap.source = style.background_bitmap.source.clone();
                    return true;
                }
                let Some(value) = first else {
                    return false;
                };
                if let Some(source) = paint_image::source(value) {
                    self.background_image = None;
                    self.background_bitmap.source = source;
                    return true;
                }
                let Some(gradient) = linear_gradient(value, self.color) else {
                    return false;
                };
                self.background_image = Some(gradient);
                self.background_bitmap.source = None;
                return true;
            }
            "background-size" => field!(
                background_bitmap.size,
                false,
                paint_image::dimensions(&values, units)
            ),
            "background-position" => field!(
                background_bitmap.position,
                false,
                paint_image::position(&values, units)
            ),
            "background-repeat" => field!(
                background_bitmap.repeat,
                false,
                repeat_image(word.as_deref())
            ),
            "mask-image" | "-webkit-mask-image" => field!(
                mask_image.source,
                false,
                first.and_then(paint_image::source)
            ),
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
                field!(mask_image.repeat, false, repeat_image(word.as_deref()))
            }
            "white-space" => field!(white_space, true, first.and_then(WhiteSpace::parse)),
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
            "text-align" => field!(text_align, true, first.and_then(TextAlign::parse)),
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
                    } else if let Some(number) = number(value).filter(|value| *value >= 0.0) {
                        Some(LineHeight::Factor(number))
                    } else {
                        length(value, units)
                            .map(|value| value.resolve(units.font))
                            .filter(|value| *value >= 0.0)
                            .map(LineHeight::Pixels)
                    }
                })
            ),
            "text-decoration" | "text-decoration-line" => {
                field!(
                    underline,
                    false,
                    if word.as_deref() == Some("none") {
                        Some(false)
                    } else if values.iter().any(|value| ident(value)
                        .is_some_and(|word| word.eq_ignore_ascii_case("underline")))
                    {
                        Some(true)
                    } else {
                        None
                    }
                )
            }
            "box-sizing" => parsed!(box_sizing, BoxSizing),
            "width" => field!(
                width,
                false,
                match word.as_deref() {
                    Some("min-content") => Some(Size::MinContent),
                    Some("max-content") => Some(Size::MaxContent),
                    Some("fit-content") => Some(Size::FitContent),
                    _ => first.and_then(|value| non_negative_size(value, units)),
                }
            ),
            "height" => field!(
                height,
                false,
                first.and_then(|value| non_negative_size(value, units))
            ),
            "min-width" => field!(
                min_width,
                false,
                first.and_then(|value| non_negative_size(value, units))
            ),
            "min-height" => field!(
                min_height,
                false,
                first.and_then(|value| non_negative_size(value, units))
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
                                self.border[*index].visible = style[*index].visible;
                            }
                            return true;
                        }
                        let styles = match values.as_slice() {
                            [value] => border_visible(value).map(|style| vec![style, style]),
                            [start, end] => border_visible(start)
                                .zip(border_visible(end))
                                .map(|(start, end)| vec![start, end]),
                            _ => None,
                        };
                        if let Some(styles) = styles {
                            for (index, visible) in targets.iter().zip(&styles) {
                                self.border[*index].visible = *visible;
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
                    [gap] => non_negative_length(gap, units).map(|gap| [gap; 2]),
                    [horizontal, vertical] => non_negative_length(horizontal, units)
                        .zip(non_negative_length(vertical, units))
                        .map(|(x, y)| [x, y]),
                    _ => None,
                }
            ),
            "position" => parsed!(position, Position),
            "float" => parsed!(float, Float),
            "clear" => parsed!(clear, Clear),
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
            "filter" => field!(filters, false, filter::parse(&values)),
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
            "vertical-align" => field!(vertical_align, false, first.and_then(VerticalAlign::parse)),
            "caption-side" => field!(caption_side, true, first.and_then(CaptionSide::parse)),
            "clip" => field!(
                clip_rect,
                false,
                first.and_then(|value| clip_rect(value, units))
            ),
            "clip-path" => field!(
                clip_path,
                false,
                first.and_then(|value| clip_path(value, units))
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
            "flex-grow" => field!(flex_grow, false, first.and_then(non_negative_number)),
            "flex-shrink" => field!(flex_shrink, false, first.and_then(non_negative_number)),
            "flex-basis" => field!(
                flex_basis,
                false,
                first.and_then(|value| non_negative_size(value, units))
            ),
            "flex" => {
                if let Some(style) = wide(false) {
                    (self.flex_grow, self.flex_shrink, self.flex_basis) =
                        (style.flex_grow, style.flex_shrink, style.flex_basis);
                    return true;
                } else if let Some((grow, shrink, basis)) = flex(&values, units) {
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
            "justify-content" => parsed!(justify_content, Alignment),
            "justify-items" => parsed!(justify_items, Alignment),
            "justify-self" => parsed!(justify_self, Alignment),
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
            "grid-template" => {
                if let Some(style) = wide(false) {
                    self.subgrid_rows = style.subgrid_rows;
                    self.subgrid_columns = style.subgrid_columns;
                    self.grid_rows.clone_from(&style.grid_rows);
                    self.grid_columns.clone_from(&style.grid_columns);
                    self.grid_row_lines.clone_from(&style.grid_row_lines);
                    self.grid_column_lines.clone_from(&style.grid_column_lines);
                    self.grid_row_repeat.clone_from(&style.grid_row_repeat);
                    self.grid_column_repeat
                        .clone_from(&style.grid_column_repeat);
                    self.grid_areas.clone_from(&style.grid_areas);
                    return true;
                }
                if let [rows, columns] = values
                    .split(|value| matches!(value, Component::Token(Token::Delim('/'))))
                    .collect::<Vec<_>>()
                    .as_slice()
                    && let Some((row_tracks, row_repeat)) = grid::track_list(rows, units)
                    && let Some((column_tracks, column_repeat)) = grid::track_list(columns, units)
                {
                    self.subgrid_rows = false;
                    self.subgrid_columns = false;
                    (self.grid_rows, self.grid_columns, self.grid_areas) =
                        (row_tracks, column_tracks, GridAreas::default());
                    self.grid_row_lines = grid::line_names(rows);
                    self.grid_column_lines = grid::line_names(columns);
                    self.grid_row_repeat = row_repeat;
                    self.grid_column_repeat = column_repeat;
                    return true;
                }
                if let Some((rows, columns, areas)) = grid::template(&values, units) {
                    self.subgrid_rows = false;
                    self.subgrid_columns = false;
                    self.grid_row_lines.clear();
                    self.grid_column_lines.clear();
                    self.grid_row_repeat = None;
                    self.grid_column_repeat = None;
                    (self.grid_rows, self.grid_columns, self.grid_areas) = (rows, columns, areas);
                    return true;
                }
            }
            "grid-auto-columns" => field!(auto_columns, false, grid::tracks(&values, units)),
            "grid-auto-rows" => field!(auto_rows, false, grid::tracks(&values, units)),
            "grid-column" => field!(grid_column, false, grid::placement(&values)),
            "grid-row" => field!(grid_row, false, grid::placement(&values)),
            "grid-area" => {
                if let Some(style) = wide(false) {
                    self.grid_row.clone_from(&style.grid_row);
                    self.grid_column.clone_from(&style.grid_column);
                    return true;
                }
                if let Some((row, column)) = grid::area(&values) {
                    (self.grid_row, self.grid_column) = (row, column);
                    return true;
                }
            }
            "grid-column-start" => field!(grid_column.start, false, grid::line(&values)),
            "grid-column-end" => field!(grid_column.end, false, grid::line(&values)),
            "grid-row-start" => field!(grid_row.start, false, grid::line(&values)),
            "grid-row-end" => field!(grid_row.end, false, grid::line(&values)),
            "grid-auto-flow" => field!(grid_auto_flow, false, grid::auto_flow(&values)),

            "align-items" => parsed!(align_items, Alignment),
            "align-self" => parsed!(align_self, Alignment),
            "align-content" => parsed!(align_content, Alignment),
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
            "place-content" | "place-items" | "place-self" => {
                let (align_input, justify_input) = match values.as_slice() {
                    [value] => (*value, *value),
                    [first, second] => (*first, *second),
                    _ => return false,
                };
                if let Some(style) = wide(false) {
                    let (align, justify) = match name {
                        "place-content" => (&style.align_content, &style.justify_content),
                        "place-items" => (&style.align_items, &style.justify_items),
                        _ => (&style.align_self, &style.justify_self),
                    };
                    match name {
                        "place-content" => {
                            self.align_content = align.clone();
                            self.justify_content = justify.clone();
                        }
                        "place-items" => {
                            self.align_items = align.clone();
                            self.justify_items = justify.clone();
                        }
                        _ => {
                            self.align_self = align.clone();
                            self.justify_self = justify.clone();
                        }
                    }
                    return true;
                }
                let (Some(align), Some(justify)) = (
                    Alignment::parse(align_input),
                    Alignment::parse(justify_input),
                ) else {
                    return false;
                };
                match name {
                    "place-content" => {
                        self.align_content = align;
                        self.justify_content = justify;
                    }
                    "place-items" => {
                        self.align_items = align;
                        self.justify_items = justify;
                    }
                    _ => {
                        self.align_self = align;
                        self.justify_self = justify;
                    }
                }
                return true;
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
            "columns" => {
                if let Some(style) = wide(false) {
                    (self.column_count, self.column_width) =
                        (style.column_count, style.column_width);
                    return true;
                }
                if let Some((count, width)) = columns(&values, units) {
                    (self.column_count, self.column_width) = (count, width);
                    return true;
                }
            }
            "break-after" => field!(
                keep_with_next_column,
                false,
                word.as_deref().and_then(|value| match value {
                    "avoid" | "avoid-column" => Some(true),
                    "auto" | "always" | "page" | "column" | "avoid-page" | "left" | "right"
                    | "recto" | "verso" => Some(false),
                    _ => None,
                })
            ),
            "border" => field!(
                border,
                false,
                border_shorthand(&values, units, self.color).map(|border| [border; 4])
            ),
            "border-width" | "border-color" | "border-style" => {
                if let Some(style) = wide(false) {
                    for (border, source) in self.border.iter_mut().zip(style.border) {
                        match name {
                            "border-width" => border.width = source.width,
                            "border-color" => border.color = source.color,
                            _ => border.visible = source.visible,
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
                            if let Some(visible) = sides(&values, border_visible) {
                                for (border, visible) in self.border.iter_mut().zip(visible) {
                                    border.visible = visible;
                                }
                                return true;
                            }
                        }
                    }
                }
            }
            other => {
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
                                    .map(|style| style.border[index].visible)
                                    .or_else(|| first.and_then(border_visible))
                                {
                                    self.border[index].visible = value;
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
            self.font = style.font.clone();
            self.line_height = style.line_height;
            return true;
        }
        let Some((mut font, line_height)) = font_shorthand(&values, parent.font.weight, units)
        else {
            return false;
        };
        if set_size {
            self.font.size = font.size;
        } else {
            font.size = self.font.size;
        }
        let size = font.size;
        self.font = font;
        self.line_height = match line_height {
            FontLineHeight::Normal => LineHeight::Normal,
            FontLineHeight::Factor(factor) => LineHeight::Factor(factor),
            FontLineHeight::Length(length) => LineHeight::Pixels(length.resolve(size)),
        };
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
        font: parent.size,
        root,
        container: None,
        viewport,
    };
    font_shorthand(&non_space(&components), parent.weight, units).map(|(font, _)| font)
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
        font: font_size,
        root: 16.0,
        container: None,
        viewport,
    };
    let length = length(value, units)?;
    (length.percent == 0.0).then(|| length.resolve(0.0))
}

enum FontLineHeight {
    Normal,
    Factor(f64),
    Length(Length),
}

fn font_shorthand(
    values: &[&Component],
    parent_weight: i32,
    units: Units,
) -> Option<(Font, FontLineHeight)> {
    let mut font = Font {
        web_context: None,
        family: String::from("serif"),
        size: 16.0,
        weight: 400,
        italic: false,
        language: None,
    };
    let mut index = 0;
    let mut styled = false;
    let mut weighted = false;
    let mut variant = false;
    let mut stretch = false;
    while let Some(value) = values.get(index).copied() {
        let mut consumed = false;
        if let Some(word) = ident(value) {
            let word = word.to_ascii_lowercase();
            consumed = match word.as_str() {
                "italic" | "oblique" if !styled => {
                    font.italic = true;
                    styled = true;
                    true
                }
                "bold" if !weighted => {
                    font.weight = 700;
                    weighted = true;
                    true
                }
                "bolder" if !weighted => {
                    font.weight = if parent_weight < 350 {
                        400
                    } else if parent_weight < 550 {
                        700
                    } else {
                        900
                    };
                    weighted = true;
                    true
                }
                "lighter" if !weighted => {
                    font.weight = if parent_weight < 550 {
                        100
                    } else if parent_weight < 750 {
                        400
                    } else {
                        700
                    };
                    weighted = true;
                    true
                }
                "small-caps" if !variant => {
                    variant = true;
                    true
                }
                "normal" if !styled => {
                    styled = true;
                    true
                }
                "normal" if !weighted => {
                    weighted = true;
                    true
                }
                "normal" if !variant => {
                    variant = true;
                    true
                }
                "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
                | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded"
                    if !stretch =>
                {
                    stretch = true;
                    true
                }
                _ => false,
            };
        }
        if !consumed
            && !weighted
            && let Some(value) = number(value).filter(|value| (1.0..=1000.0).contains(value))
        {
            font.weight = value.round() as i32;
            weighted = true;
            consumed = true;
        }
        if !consumed {
            break;
        }
        index += 1;
    }
    let size = font_size(values.get(index).copied()?, units)?;
    index += 1;
    let mut line_height = FontLineHeight::Normal;
    if let Some(Component::Token(Token::Delim('/'))) = values.get(index).copied() {
        index += 1;
        let value = values.get(index).copied()?;
        line_height = if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("normal")) {
            FontLineHeight::Normal
        } else if let Some(factor) = number(value).filter(|value| *value >= 0.0) {
            FontLineHeight::Factor(factor)
        } else {
            let length = length(value, units)?;
            if length.resolve(1.0) < 0.0 {
                return None;
            }
            FontLineHeight::Length(length)
        };
        index += 1;
    }
    let components: Vec<Component> = values
        .get(index..)?
        .iter()
        .map(|value| (*value).clone())
        .collect();
    font.family = family(&components)?;
    font.size = size;
    Some((font, line_height))
}

pub(super) fn supports_declaration(name: &str, value: &[Component]) -> bool {
    let initial = ComputedStyle::default();
    let mut test = initial.clone();
    let units = Units {
        font: 16.0,
        root: 16.0,
        container: None,
        viewport: Viewport {
            width: 800.0,
            height: 600.0,
        },
    };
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
    // These shorthands currently render only a subset of their layers or decorations.
    if matches!(
        name,
        "background" | "text-decoration" | "text-decoration-line"
    ) && non_space(value).len() != 1
    {
        return false;
    }
    let resolved;
    let value = if contains_function(value, "env") {
        resolved = match substitute(
            value,
            &CustomProperties::default(),
            &mut HashSet::new(),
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
    test.apply(name, value, &initial, &initial, units)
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

fn non_negative_number(value: &Component) -> Option<f64> {
    number(value).filter(|value| *value >= 0.0)
}

fn non_negative_length(value: &Component, units: Units) -> Option<Length> {
    let measure = length(value, units)?;
    // A mixed calculation may be non-negative after its percentage is resolved.
    (measure.pixels >= 0.0 && measure.percent >= 0.0 || matches!(value, Component::Function { .. }))
        .then_some(measure)
}

fn padding_size(value: &Component, units: Units) -> Option<Size> {
    non_negative_length(value, units)
        .map(Size::Length)
        .or_else(|| deferred_size(value, units))
}

fn non_negative_size(value: &Component, units: Units) -> Option<Size> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
        Some(Size::Auto)
    } else if matches!(value, Component::Token(Token::Percentage(number)) if number.value == 0.0) {
        Some(Size::ZeroPercent)
    } else {
        non_negative_length(value, units)
            .map(Size::Length)
            .or_else(|| deferred_size(value, units))
    }
}

fn maximum(value: &Component, units: Units) -> Option<Size> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
        Some(Size::Auto)
    } else if matches!(value, Component::Token(Token::Percentage(number)) if number.value == 0.0) {
        Some(Size::ZeroPercent)
    } else {
        non_negative_length(value, units)
            .map(Size::Length)
            .or_else(|| deferred_size(value, units))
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

fn family(values: &[Component]) -> Option<String> {
    let mut families = Vec::new();
    for value in values.split(|token| matches!(token, Component::Token(Token::Comma))) {
        let atoms = non_space(value);
        if atoms.is_empty() {
            return None;
        }
        if let [Component::Token(Token::String(family))] = atoms.as_slice() {
            families.push(family.replace(['\0', ','], " "));
        } else {
            families.push(
                atoms
                    .iter()
                    .map(|atom| ident(atom))
                    .collect::<Option<Vec<_>>>()?
                    .join(" "),
            );
        }
    }
    let result = families.join(", ");
    (result.len() <= 4096).then_some(result)
}

fn font_size(value: &Component, units: Units) -> Option<f64> {
    let result = if let Some(word) = ident(value) {
        match word.to_ascii_lowercase().as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" => 48.0,
            "smaller" => units.font / 1.2,
            "larger" => units.font * 1.2,
            _ => return None,
        }
    } else {
        non_negative_length(value, units)?.resolve(units.font)
    };
    Some(result.clamp(0.0, 4096.0))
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
    non_negative_length(value, units).filter(|length| length.percent == 0.0)
}

fn border_color(value: &Component, current: Color) -> Option<Option<Color>> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("currentcolor")) {
        Some(None)
    } else {
        color(value, current).map(Some)
    }
}

fn border_visible(value: &Component) -> Option<bool> {
    match ident(value)?.to_ascii_lowercase().as_str() {
        "none" | "hidden" => Some(false),
        "solid" | "dotted" | "dashed" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

fn border_shorthand(values: &[&Component], units: Units, current: Color) -> Option<Border> {
    if values.is_empty() {
        return None;
    }
    let mut width = None;
    let mut visible = None;
    let mut color = None;
    for value in values {
        if width.is_none()
            && let Some(parsed) = border_width(value, units)
        {
            width = Some(parsed);
        } else if visible.is_none()
            && let Some(parsed) = border_visible(value)
        {
            visible = Some(parsed);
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
        visible: visible.unwrap_or(false),
        color: color.flatten(),
    })
}

fn column_count(value: &Component) -> Option<usize> {
    number(value)
        .filter(|value| *value >= 1.0 && value.fract() == 0.0)
        .map(|value| value as usize)
}

fn column_width(value: &Component, units: Units) -> Option<Length> {
    length(value, units).filter(|length| length.percent == 0.0 && length.pixels > 0.0)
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

fn flex(values: &[&Component], units: Units) -> Option<(f64, f64, Size)> {
    if let [value] = values {
        match ident(value).map(str::to_ascii_lowercase).as_deref() {
            Some("none") => return Some((0.0, 0.0, Size::Auto)),
            Some("auto") => return Some((1.0, 1.0, Size::Auto)),
            _ => {}
        }
    }
    if values.is_empty() {
        return None;
    }
    let mut numbers = Vec::new();
    let mut basis = None;
    for value in values {
        if numbers.len() < 2
            && let Some(number) = non_negative_number(value)
        {
            numbers.push(number);
        } else if basis.is_none()
            && let Some(size) = non_negative_size(value, units)
        {
            basis = Some(size);
        } else {
            return None;
        }
    }
    Some((
        numbers.first().copied().unwrap_or(1.0),
        numbers.get(1).copied().unwrap_or(1.0),
        basis.unwrap_or(Size::ZeroPercent),
    ))
}

impl Cascade {
    /// Computes the custom-property map for a node. Siblings that declare the
    /// same values over the same parent style share one materialised map.
    fn custom_properties(
        &self,
        entries: &[Entry<'_>],
        parent: &ComputedStyle,
    ) -> Rc<CustomProperties> {
        if !entries
            .iter()
            .any(|entry| entry.declaration.name.starts_with("--"))
        {
            return Rc::clone(&parent.custom);
        }
        let mut history = HashMap::<&str, Vec<(usize, Option<&[Component]>)>>::new();
        let mut raw: Vec<(String, Option<Vec<Component>>)> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let declaration = &entry.declaration;
            let name = declaration.name.as_str();
            if !name.starts_with("--") {
                continue;
            }
            let inherited = parent.custom.get(name).map(Vec::as_slice);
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
                    .map_or(inherited, |(_, value)| *value)
            } else {
                match non_space(&declaration.value).as_slice() {
                    [value]
                        if ident(value)
                            .is_some_and(|value| value.eq_ignore_ascii_case("initial")) =>
                    {
                        None
                    }
                    [value]
                        if ident(value).is_some_and(|value| {
                            value.eq_ignore_ascii_case("inherit")
                                || value.eq_ignore_ascii_case("unset")
                        }) =>
                    {
                        inherited
                    }
                    _ => Some(declaration.value.as_slice()),
                }
            };
            previous.push((index, value));
            let owned = value.map(<[Component]>::to_vec);
            match raw.iter_mut().find(|(existing, _)| existing == name) {
                Some(slot) => slot.1 = owned,
                None => raw.push((name.to_owned(), owned)),
            }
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
        if let Some(cached) = self.custom_cache.borrow().get(&cache_key) {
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
            let mut stack = HashSet::from([name.clone()]);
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
            cache.insert(cache_key, Rc::clone(&values));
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

fn clip_path(value: &Component, units: Units) -> Option<Option<ClipPath>> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
        return Some(None);
    }
    let Component::Function { name, arguments } = value else {
        return None;
    };
    if name.eq_ignore_ascii_case("rect") {
        let values = non_space(arguments);
        let [top, right, bottom, left] = values.as_slice() else {
            return None;
        };
        let mut sides = [None; 4];
        for (side, value) in sides.iter_mut().zip([top, right, bottom, left]) {
            if !ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
                *side = Some(length(value, units)?);
            }
        }
        return Some(Some(ClipPath::Rect(sides)));
    }
    if !name.eq_ignore_ascii_case("inset") {
        return None;
    }
    let values = non_space(arguments)
        .into_iter()
        .map(|value| length(value, units))
        .collect::<Option<Vec<_>>>()?;
    Some(Some(ClipPath::Inset(match values.as_slice() {
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return None,
    })))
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
fn style_signature(document: &Document, node: NodeId, entries: &[Entry<'_>]) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    // Two independently seeded 64-bit halves keep the chance of serving a style
    // computed from different inputs negligible.
    let mut low = std::collections::hash_map::DefaultHasher::new();
    let mut high = std::collections::hash_map::DefaultHasher::new();
    for entry in entries {
        match entry.rule {
            Some(index) => {
                index.hash(&mut low);
                index.hash(&mut high);
            }
            None => {
                entry.declaration.name.hash(&mut low);
                entry.declaration.name.hash(&mut high);
                for component in entry.declaration.value.iter() {
                    let text = format!("{component:?}");
                    text.hash(&mut low);
                    text.hash(&mut high);
                }
            }
        }
        entry.inline.hash(&mut low);
        entry.inline.hash(&mut high);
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

fn system_color(name: &str) -> Option<(&'static str, &'static str)> {
    if !name
        .as_bytes()
        .first()
        .is_some_and(|byte| matches!(byte.to_ascii_lowercase(), b'c' | b'f' | b'b'))
    {
        return None;
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "canvas" | "field" => ("ffffff", "121212"),
        "canvastext" | "fieldtext" | "buttontext" => ("000000", "ffffff"),
        "buttonface" => ("efefef", "343434"),
        "buttonborder" => ("767676", "858585"),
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
    pub(super) fn as_css(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Thin => "thin",
            Self::None => "none",
        }
    }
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

fn contains_function(input: &[Component], function: &str) -> bool {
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
