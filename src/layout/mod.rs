pub(crate) mod borders;
mod columns;
mod controls;
mod flex;
mod floats;
mod geometry;
pub(crate) use grid::UsedGridAxis;

mod grid;
mod inline;
mod lists;
#[cfg(any(test, target_os = "android"))]
pub(crate) mod mobile;
mod motion;
mod ratio;
mod reuse;
mod ruby;
mod scroll;
pub(crate) mod search;
pub(crate) mod space;
mod shared;
use ratio::Ratio;
pub(crate) use scroll::ViewportScroll;
pub(crate) mod svg;
pub(crate) mod svg_shapes;
mod svg_text;
mod table;
mod verify;

use crate::hash::{HashMap, HashSet};
use std::{rc::Rc, sync::Arc};

use crate::{
    css::{
        BoxSizing, Cascade, Color, ComputedStyle, Display, FlexDirection, FlexWrap,
        Float, ListStylePosition, Overflow, Position, PseudoElement, PseudoStyles, Size, StyleRecord, Viewport, WhiteSpace,
        WritingMode,
    },
    html::{
        Document, NodeId, NodeKind,
        forms::{self, FormState, Input},
    },
    resources::Resources,
};

pub(crate) use geometry::{
    Affine, CssImagePaint, TextAlignment, box_matrix, fit_rect, transform_matrix,
};
pub use geometry::{
    BoxPaint, Fragment, FragmentKind, ImagePaint, LayoutPage, Rect, TextMeasurer, TextMetrics,
    TextPaint,
};
pub(crate) use motion::{Extents, Motion, filtered_area, plane_area};
pub(crate) use reuse::{Boxes, GENERATED};
pub(crate) use shared::edit_where;
pub use shared::{Fragments, SharedPaint};
pub(crate) use svg::Images as SvgImages;
pub(crate) use svg_text::Outliner as SvgOutliner;

const MAX_LAYOUT_DEPTH: usize = 256;
const LAYOUT_EPSILON: f64 = 1e-5;

fn with_layout_stack<T>(layout: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "android")]
    if crate::android::on_thread_stack() {
        return layout();
    }
    // Geometry reads can start layout on a stack already in use by JavaScript.
    // Computing styles alone takes over 256 KiB in an unoptimized build.
    stacker::maybe_grow(512 * 1024, 2 * 1024 * 1024, layout)
}

#[derive(Clone, Copy)]
pub(crate) struct Space {
    pub(crate) width: f64,
    pub(crate) height: Option<f64>,
    // Only for resolving a percentage height through auto-height blocks
    // in quirks mode. Insets and other percentages still use 'height'.
    quirks_height: Option<f64>,
}

impl Space {
    fn new(width: f64, height: Option<f64>) -> Self {
        Self {
            width,
            height,
            quirks_height: None,
        }
    }

    fn for_sizing(self, style: &ComputedStyle) -> Self {
        if self.height.is_none()
            && self.quirks_height.is_some()
            && !matches!(style.position, Position::Absolute | Position::Fixed)
            && !matches!(
                style.display,
                Display::TableRow
                    | Display::TableRowGroup
                    | Display::TableRowGroupHeader
                    | Display::TableRowGroupFooter
                    | Display::TableCell
                    | Display::TableCaption
            )
            && (style.height == Size::ZeroPercent
                || matches!(style.height, Size::Length(length) if length.pixels == 0.0 && length.percent != 0.0))
        {
            Self {
                height: self.quirks_height,
                ..self
            }
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Override {
    width: Option<f64>,
    height: Option<f64>,
    shrink_width: bool,
}

#[derive(Clone, Copy)]
struct Edges {
    margin: [Option<f64>; 4],
    border: [f64; 4],
    padding: [f64; 4],
}

impl Edges {
    // A stretch size targets the margin box, independent of box-sizing.
    // Convert it once to the preferred size consumed by the usual box model.
    fn resolve_stretch(
        self,
        size: Size,
        base: Option<f64>,
        horizontal: bool,
        sizing: BoxSizing,
    ) -> Size {
        let extent = match size {
            Size::Stretch => base,
            Size::StretchLimit(length) => Size::Length(length).definite(base),
            _ => return size,
        };
        let Some(extent) = extent else {
            return Size::Auto;
        };
        let low = usize::from(horizontal);
        let margins = self.margin(low) + self.margin(low + 2);
        let frame = if sizing == BoxSizing::Content {
            self.frame(low) + self.frame(low + 2)
        } else {
            0.0
        };
        Size::Length(crate::css::Length::px((extent - margins - frame).max(0.0)))
    }

    fn resolve_sizes(self, mut style: Rc<ComputedStyle>, space: Space) -> Rc<ComputedStyle> {
        let sizes = [
            style.width,
            style.min_width,
            style.max_width,
            style.height,
            style.min_height,
            style.max_height,
        ];
        if sizes
            .iter()
            .any(|size| matches!(size, Size::Stretch | Size::StretchLimit(_)))
        {
            let target = Rc::make_mut(&mut style);
            let width =
                |size| self.resolve_stretch(size, Some(space.width), true, target.box_sizing);
            let height = |size| self.resolve_stretch(size, space.height, false, target.box_sizing);
            target.width = width(sizes[0]);
            target.min_width = width(sizes[1]);
            target.max_width = width(sizes[2]);
            target.height = height(sizes[3]);
            target.min_height = height(sizes[4]);
            target.max_height = height(sizes[5]);
        }
        style
    }

    fn margin(self, side: usize) -> f64 {
        self.margin[side].unwrap_or(0.0)
    }

    fn frame(self, side: usize) -> f64 {
        self.border[side] + self.padding[side]
    }

    fn horizontal(self) -> f64 {
        self.frame(1) + self.frame(3)
    }

    fn vertical(self) -> f64 {
        self.frame(0) + self.frame(2)
    }
}

struct Content {
    fragments: Vec<Fragment>,
    height: f64,
}

#[derive(Clone)]
struct ElementBox {
    fragment: Fragment,
    /// Bottom margins of the last children that collapse with this box's own.
    trailing: CollapsedMargins,
    natural_height: f64,
    edges: Edges,
}

struct FloatContext<'a> {
    exclusions: &'a mut floats::Exclusions,
    paint: Option<&'a mut Vec<Fragment>>,
    parent: &'a ComputedStyle,
    /// Whether the block's top and bottom margins adjoin those of its first
    /// and last in-flow children (CSS 2.1 section 8.3.1).
    adjoin: [bool; 2],
    /// Margins left over below the last child, for the caller to collapse.
    trailing: Option<&'a mut CollapsedMargins>,
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, Default)]
struct Intrinsic {
    min: f64,
    max: f64,
    content_min: f64,
    content_max: f64,
    leading_space: bool,
    trailing_space: bool,
}

impl Intrinsic {
    fn new(min: f64, max: f64) -> Self {
        Self {
            min,
            max,
            content_min: min,
            content_max: max,
            leading_space: false,
            trailing_space: false,
        }
    }
}

struct Engine<'a, M> {
    document: &'a Document,
    resources: &'a Resources,
    forms: &'a FormState,
    viewport: Viewport,
    viewport_overflow: Option<NodeId>,
    auto_scrollbars: HashSet<NodeId>,
    escapes_clip: bool,
    styles: HashMap<NodeId, Rc<ComputedStyle>>,
    placeholders: HashMap<NodeId, Rc<ComputedStyle>>,
    marker_styles: HashMap<NodeId, Rc<ComputedStyle>>,
    intrinsic: HashMap<NodeId, Intrinsic>,
    flex_heights: HashMap<flex::HeightRequest, f64>,
    measuring_height: Option<NodeId>,
    subgrids: HashMap<NodeId, grid::InheritedGrid>,
    collapsed_tables: HashMap<NodeId, table::collapse::Collapsed>,
    grid_tracks: HashMap<NodeId, Rc<[crate::layout::UsedGridAxis; 2]>>,
    viewport_positions: HashMap<NodeId, [Option<f64>; 2]>,
    nested_positions: HashMap<NodeId, (NodeId, usize)>,
    list_numbers: HashMap<NodeId, i64>,
    percent_heights: HashMap<NodeId, bool>,
    measure: &'a mut M,
    budget: usize,
    /// Some part was left out for lack of budget or for its depth.
    truncated: bool,
    /// The deepest level since the innermost watched element.
    deepest: usize,
    effects: Vec<reuse::Effect>,
    owners: HashMap<NodeId, NodeId>,
    boxes: Boxes,
}

fn positioned_start(
    extent: Option<f64>,
    size: f64,
    [start, end]: [Option<f64>; 2],
    [margin_start, margin_end]: [Option<f64>; 2],
    static_start: f64,
    inline_axis: bool,
    end_wins: bool,
) -> f64 {
    let from_end = extent
        .zip(end)
        .map(|(extent, end)| extent - end - size - margin_end.unwrap_or(0.0));
    let start_margin = margin_start.unwrap_or(0.0);
    if let (Some(start), Some(from_end)) = (start, from_end) {
        let remaining = from_end - start - start_margin;
        return match (margin_start, margin_end) {
            (None, None) if inline_axis && remaining < 0.0 => {
                if end_wins {
                    from_end
                } else {
                    start
                }
            }
            (None, None) => start + remaining / 2.0,
            (None, Some(_)) => from_end,
            (Some(_), None) => start + start_margin,
            (Some(_), Some(_)) if end_wins => from_end,
            _ => start + start_margin,
        };
    }
    start
        .map(|start| start + start_margin)
        .or(from_end)
        .unwrap_or(static_start + start_margin)
}

pub fn layout(
    document: &Document,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
) -> LayoutPage {
    layout_with_resources(document, &Resources::default(), viewport, measure)
}

pub fn layout_with_resources(
    document: &Document,
    resources: &Resources,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
) -> LayoutPage {
    layout_with_forms(
        document,
        resources,
        &FormState::default(),
        viewport,
        measure,
    )
}

pub(crate) fn layout_with_forms(
    document: &Document,
    resources: &Resources,
    forms: &FormState,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
) -> LayoutPage {
    layout_document(document, resources, forms, viewport, measure, false, false)
}

pub(crate) fn layout_document(
    document: &Document,
    resources: &Resources,
    forms: &FormState,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
    script_failed: bool,
    transparent_canvas: bool,
) -> LayoutPage {
    layout_document_at(
        document,
        resources,
        forms,
        viewport,
        measure,
        script_failed,
        transparent_canvas,
        &mut crate::css::LayoutCascade::default(),
        None,
        None,
    )
    .0
}

pub(crate) fn layout_document_at(
    document: &Document,
    resources: &Resources,
    forms: &FormState,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
    script_failed: bool,
    transparent_canvas: bool,
    sheets: &mut crate::css::LayoutCascade,
    animation_time: Option<f64>,
    transitions: Option<std::rc::Rc<std::cell::RefCell<crate::css::TransitionState>>>,
) -> (LayoutPage, bool) {
    let viewport = Viewport {
        width: finite_viewport(viewport.width),
        height: finite_viewport(viewport.height),
    };
    let cascade = sheets.prepare(document, viewport, resources);
    cascade.animation_time = animation_time;
    cascade.transitions = transitions;
    if let Some(state) = &cascade.transitions {
        state.borrow_mut().begin_frame();
    }
    let layout = layout_with_cascade(
        document,
        resources,
        forms,
        viewport,
        measure,
        cascade,
        script_failed,
        transparent_canvas,
    );
    if let Some(state) = &cascade.transitions {
        state.borrow_mut().end_frame();
    }
    cascade.finish_paint();
    (layout, cascade.pending_animation.get())
}

thread_local! {
    /// Milliseconds spent on styles, boxes and finishing, then boxes laid out.
    static PHASES: std::cell::Cell<[f64; 5]> = const { std::cell::Cell::new([0.; 5]) };
}

fn add_phase(index: usize, amount: f64) {
    PHASES.with(|value| {
        let mut phases = value.get();
        phases[index] += amount;
        value.set(phases);
    });
}

pub(crate) fn layout_with_cascade(
    document: &Document,
    resources: &Resources,
    forms: &FormState,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
    cascade: &mut Cascade,
    script_failed: bool,
    transparent_canvas: bool,
) -> LayoutPage {
    let started = std::time::Instant::now();
    crate::css::ORDERED_NANOS.with(|value| value.set(0.0));
    crate::css::ORDERED_CALLS.with(|value| value.set(0));
    crate::css::MATCH_NANOS.with(|value| value.set(0.0));
    crate::css::CANDIDATES.with(|value| value.set(0));
    crate::css::SELECTORS.with(|value| value.set(0));
    #[cfg(not(target_os = "android"))]
    crate::raster::begin_measure_profile();
    crate::raster::MEASURE_NANOS.with(|value| value.set(0.0));
    crate::raster::MEASURE_CALLS.with(|value| value.set(0));
    PHASES.with(|value| value.set([0.; 5]));
    let mut result = None;
    let mut passes = 0;
    let shadow = crate::css::ShadowStyles::new(document, viewport, resources, cascade);
    cascade.index_ancestors(document);
    // Each pass evaluates query rules against the prior pass's content boxes.
    for _ in 0..=if cascade.has_container_queries { 8 } else { 0 } {
        passes += 1;
        cascade.pending_animation.set(false);
        // Container sizes come from the previous pass, so styles that use
        // `cq*` units must be recomputed instead of served from the cache.
        if cascade.has_container_queries {
            cascade.clear_style_cache();
        }
        let (page, boxes) = with_layout_stack(|| {
            layout_pass(
                document,
                shadow.as_ref(),
                resources,
                forms,
                viewport,
                measure,
                cascade,
                script_failed,
                transparent_canvas,
            )
        });
        result = Some(page);
        if cascade.containers == boxes {
            break;
        }
        cascade.containers = boxes;
    }
    let page = result.unwrap();
    if verify::enabled() {
        let containers = std::mem::take(&mut cascade.containers);
        let pending = cascade.pending_animation.get();
        let kept = cascade.set_aside_styles();
        let boxes = cascade.boxes.take();
        cascade.boxes.replace(boxes.without_reuse());
        let shadow = crate::css::ShadowStyles::new(document, viewport, resources, cascade);
        cascade.containers.clone_from(&containers);
        cascade.pending_animation.set(false);
        let (fresh, _) = with_layout_stack(|| {
            layout_pass(
                document,
                shadow.as_ref(),
                resources,
                forms,
                viewport,
                measure,
                cascade,
                script_failed,
                transparent_canvas,
            )
        });
        drop(shadow);
        cascade.restore_styles(kept);
        cascade.boxes.replace(boxes);
        cascade.containers = containers;
        if let Some(difference) = verify::difference(&page, &fresh) {
            panic!("KAZE_LAYOUT_VERIFY: {difference}");
        }
        assert_eq!(
            pending,
            cascade.pending_animation.get(),
            "KAZE_LAYOUT_VERIFY: animation"
        );
    }
    cascade.clear_ancestors();
    #[cfg(not(target_os = "android"))]
    crate::raster::end_measure_profile();
    if std::env::var_os("KAZE_TRACE").is_some() || std::env::var_os("KAZE_LAYOUT_PROFILE").is_some()
    {
        eprintln!(
            "KAZE_LAYOUT_TIME {:.1}ms nodes={} passes={} containers={} styled={} style_ms={:.1} match_ms={:.1} cand={} sels={} measures={} measure_ms={:.1} phases={:.1?} boxes={:?}",
            started.elapsed().as_secs_f64() * 1000.0,
            document.node_count(),
            passes,
            cascade.has_container_queries,
            crate::css::ORDERED_CALLS.with(|value| value.get()),
            crate::css::ORDERED_NANOS.with(|value| value.get()),
            crate::css::MATCH_NANOS.with(|value| value.get()),
            crate::css::CANDIDATES.with(|value| value.get()),
            crate::css::SELECTORS.with(|value| value.get()),
            crate::raster::MEASURE_CALLS.with(|value| value.get()),
            crate::raster::MEASURE_NANOS.with(|value| value.get()),
            PHASES.with(|value| value.get()),
            // Reused, laid out and remembered.
            cascade.boxes.borrow_mut().take_counts()
        );
    }
    page
}

#[inline(never)]
fn layout_pass(
    document: &Document,
    shadow: Option<&crate::css::ShadowStyles>,
    resources: &Resources,
    forms: &FormState,
    viewport: Viewport,
    measure: &mut impl TextMeasurer,
    cascade: &Cascade,
    script_failed: bool,
    transparent_canvas: bool,
) -> (LayoutPage, HashMap<NodeId, crate::css::QueryContainer>) {
    let started = std::time::Instant::now();
    let mut boxes = cascade.boxes.take();
    let (generated_document, mut styles, generated_owners, placeholders, marker_styles) =
        layout_styles(document, shadow, cascade, forms, viewport, &mut boxes.ids);
    let document = shadow.map_or(document, |tree| &tree.document);
    if script_failed {
        reveal_document_heading(document, &mut styles);
    }
    // Media queries see the outer viewport. Percentages and positioned
    // boxes use the initial containing block inside any reserved gutters.
    let gutters = document
        .document_element(Document::ROOT)
        .and_then(|root| styles.get(&root))
        .map_or([0.; 2], |style| style.stable_scrollbar_gutter(true));
    let layout_width = (viewport.width - gutters[0] - gutters[1]).max(0.);
    let mut engine = Engine {
        document: generated_document.as_ref().unwrap_or(document),
        resources,
        forms,
        viewport: Viewport {
            width: layout_width,
            ..viewport
        },
        viewport_overflow: scroll::overflow_source(document, &styles),
        auto_scrollbars: HashSet::default(),
        escapes_clip: false,
        styles,
        placeholders,
        marker_styles,
        intrinsic: HashMap::default(),
        flex_heights: HashMap::default(),
        measuring_height: None,
        subgrids: HashMap::default(),
        collapsed_tables: HashMap::default(),
        grid_tracks: HashMap::default(),
        viewport_positions: HashMap::default(),
        nested_positions: HashMap::default(),
        list_numbers: HashMap::default(),
        percent_heights: HashMap::default(),
        measure,
        budget: 100_000,
        truncated: false,
        deepest: 0,
        effects: Vec::new(),
        owners: generated_owners,
        boxes,
    };
    add_phase(0, started.elapsed().as_secs_f64() * 1000.);
    let started = std::time::Instant::now();
    engine.prepare_reuse(viewport);
    add_phase(4, started.elapsed().as_secs_f64() * 1000.);
    let started = std::time::Instant::now();
    engine.prepare_collapsed_tables();
    let base = engine.style(Document::ROOT);
    let mut contents = engine.flow(
        Document::ROOT,
        Space::new(layout_width, Some(viewport.height)),
        &base,
        0,
        None,
        [0.0; 4],
    );
    engine.settle(&mut contents.fragments);
    add_phase(1, started.elapsed().as_secs_f64() * 1000.);
    add_phase(3, (100_000 - engine.budget) as f64);
    let started = std::time::Instant::now();
    let mut page = LayoutPage {
        viewport_scroll: ViewportScroll::new(layout_width),
        container: Rect {
            x: 0.0,
            y: 0.0,
            width: viewport.width,
            height: viewport.height.max(contents.height),
        },
        background: canvas_background(document, &engine.styles).unwrap_or(if transparent_canvas {
            Color::TRANSPARENT
        } else {
            Color::WHITE
        }),
        fragments: contents.fragments,
        grid_tracks: HashMap::default(),
    };
    engine.resolve_nested_positions(&mut page.fragments);
    page.grid_tracks = std::mem::take(&mut engine.grid_tracks)
        .into_iter()
        .map(|(id, tracks)| (id, Rc::unwrap_or_clone(tracks)))
        .collect();
    let intrinsic = std::mem::take(&mut engine.intrinsic);
    engine.boxes.finish_pass(engine.truncated, intrinsic);
    cascade.boxes.replace(std::mem::take(&mut engine.boxes));
    geometry::apply_viewport_positions(&mut page.fragments, &engine.viewport_positions);
    if engine.escapes_clip {
        scroll::reparent_positioned(&mut page.fragments, &engine.styles);
    }
    geometry::order_positioned_layers(&mut page.fragments);
    if let Some(source) = engine.viewport_overflow {
        let style = engine.style(source);
        page.viewport_scroll.user = [style.overflow_x, style.overflow_y]
            .map(|overflow| !matches!(overflow, Overflow::Clip | Overflow::Hidden));
    }
    page.viewport_scroll.gutters = gutters;
    let [right, bottom] = scroll::overflow(&page.fragments, [0.; 2], true);
    page.viewport_scroll.width = right.max(layout_width);
    page.container.height = bottom.max(page.container.height);
    if gutters[0] != 0. {
        for fragment in &mut page.fragments {
            fragment.rect.x += gutters[0];
        }
    }
    let mut fixed = false;
    let mut sticky = false;
    for (_, fragment) in page.fragments() {
        if let FragmentKind::Box(paint) = &fragment.kind {
            fixed |= paint.viewport_fixed;
            sticky |= paint.sticky.is_some();
        }
    }
    page.viewport_scroll.fixed = fixed;
    page.viewport_scroll.sticky = sticky;
    if let Some((_, image)) = document
        .walk(Document::ROOT)
        .find_map(|(node, _)| resources.backgrounds.get_key_value(&node))
    {
        page.fragments.insert(
            0,
            Fragment {
                node: None,
                generated: None,
                pointer_events: false,
                cursor: crate::css::Cursor::Auto,
                rect: page.container,
                kind: FragmentKind::TiledBackground(Arc::clone(image)),
                children: Fragments::new(),
            },
        );
    }
    let mut query_containers = HashMap::default();
    if cascade.has_container_queries {
        for (rect, fragment) in page.fragments() {
            if let Some(id) = fragment.node
                && let FragmentKind::Box(paint) = &fragment.kind
                && !paint.generated
                && let Some(style) = engine.styles.get(&id)
                && style.container_type != crate::css::ContainerType::Normal
            {
                query_containers.entry(id).or_insert_with(|| {
                    let client = paint.scrollport(rect);
                    let [pad_top, pad_right, pad_bottom, pad_left] = paint.padding;
                    crate::css::QueryContainer {
                        size: Viewport {
                            width: (client.width - pad_left - pad_right).max(0.0),
                            height: (client.height - pad_top - pad_bottom).max(0.0),
                        },
                        kind: style.container_type,
                        vertical: style.writing_mode != WritingMode::HorizontalTb,
                    }
                });
            }
        }
    }
    add_phase(2, started.elapsed().as_secs_f64() * 1000.);
    (page, query_containers)
}

fn reveal_document_heading(document: &Document, styles: &mut HashMap<NodeId, Rc<ComputedStyle>>) {
    // Some pages ship their main title in HTML, then reveal it during client
    // startup. An uncaught script error can leave that title permanently hidden.
    let is_main = |id| {
        let node = document.node(id);
        node.name() == Some("main") || node.attribute("role") == Some("main")
    };
    let Some((heading, _)) = document.walk(Document::ROOT).find(|(id, node)| {
        node.name() == Some("h1")
            && styles
                .get(id)
                .is_some_and(|style| style.visible && style.display != Display::None)
            && std::iter::successors(node.parent, |&parent| document.dom_parent(parent))
                .any(is_main)
    }) else {
        return;
    };
    let mut reveal = Vec::new();
    for id in std::iter::successors(Some(heading), |&id| document.dom_parent(id)) {
        let node = document.node(id);
        let Some(style) = styles.get(&id) else {
            return;
        };
        if style.display == Display::None
            || !style.visible
            || style.clip_path.is_some()
            || matches!(style.position, Position::Absolute | Position::Fixed)
            || matches!(node.name(), Some("dialog" | "details" | "template"))
            || ["hidden", "inert", "popover"]
                .iter()
                .any(|name| node.attribute(name).is_some())
            || node
                .attribute("aria-hidden")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"))
            || matches!(
                node.attribute("role"),
                Some("dialog" | "alertdialog" | "tabpanel" | "menu")
            )
        {
            return;
        }
        if style.opacity == 0.0 {
            let inline = node.attribute("style").unwrap_or_default();
            let opacity = crate::css::parse_inline_declarations(inline)
                .into_iter()
                .rfind(|declaration| declaration.name == "opacity");
            let authored_start = opacity.is_some_and(|declaration| {
                !declaration.important && matches!(
                    declaration.value.as_slice(),
                    [crate::css::Component::Token(crate::css::Token::Number(number) | crate::css::Token::Percentage(number))]
                        if number.value == 0.0
                )
            });
            if !authored_start {
                return;
            }
            reveal.push(id);
        }
    }
    for id in reveal {
        Rc::make_mut(styles.get_mut(&id).unwrap()).opacity = 1.0;
    }
}

type LayoutStyles = (
    Option<Document>,
    HashMap<NodeId, Rc<ComputedStyle>>,
    HashMap<NodeId, NodeId>,
    HashMap<NodeId, Rc<ComputedStyle>>,
    HashMap<NodeId, Rc<ComputedStyle>>,
);

// Replaced elements cannot supply internal table boxes. Keep them as atomic
// inline content for anonymous table box fixup.
fn replaced_table_part(node: &crate::html::Node, computed: Rc<ComputedStyle>) -> Rc<ComputedStyle> {
    if matches!(
        computed.display,
        Display::TableRow
            | Display::TableRowGroup
            | Display::TableRowGroupHeader
            | Display::TableRowGroupFooter
            | Display::TableColumn
            | Display::TableColumnGroup
            | Display::TableCell
            | Display::TableCaption
    ) && matches!(
        node.name(),
        Some(
            "img"
                | "input"
                | "iframe"
                | "video"
                | "audio"
                | "canvas"
                | "embed"
                | "select"
                | "textarea"
        )
    ) {
        let mut style = (*computed).clone();
        style.display = Display::InlineBlock;
        Rc::new(style)
    } else {
        computed
    }
}

fn in_top_layer(node: &crate::html::Node, id: NodeId, forms: &FormState) -> bool {
    node.platform
        .as_ref()
        .is_some_and(|state| state.popover || state.fullscreen)
        || node.attribute("open").is_some() && forms.modal_dialogs.iter().any(|entry| entry.0 == id)
}

fn pseudo_styles(
    cascade: &Cascade,
    document: &Document,
    id: NodeId,
    computed: &Rc<ComputedStyle>,
    root_size: f64,
    viewport: Viewport,
    forms: &FormState,
) -> Option<Box<PseudoStyles>> {
    let node = document.node(id);
    let style = |pseudo| {
        cascade.computed_pseudo(document, id, computed, root_size, viewport, forms, pseudo)
    };
    let mut found = PseudoStyles::default();
    if cascade.has_placeholder_rules
        && node.attribute("placeholder").is_some()
        && matches!(
            forms::input(node),
            Some(Input::Text | Input::Password | Input::Textarea)
        )
        && let Some(style) = style(PseudoElement::Placeholder)
    {
        let mut style = (*style).clone();
        style.color.3 = (f64::from(style.color.3) * style.opacity).round() as u8;
        found.placeholder = Some(Rc::new(style));
    }
    if cascade.has_file_button_rules && forms::input(node) == Some(Input::File) {
        found.placeholder = style(PseudoElement::FileSelectorButton);
    }
    if computed.display != Display::None && in_top_layer(node, id, forms) {
        found.backdrop =
            style(PseudoElement::Backdrop).filter(|style| style.display != Display::None);
    }
    if cascade.has_marker_rules && computed.display == Display::ListItem {
        found.marker = style(PseudoElement::Marker);
    }
    if cascade.has_generated_rules
        && computed.display != Display::None
        && !matches!(
            node.name(),
            None | Some(
                "img"
                    | "input"
                    | "textarea"
                    | "select"
                    | "br"
                    | "wbr"
                    | "hr"
                    | "iframe"
                    | "object"
            )
        )
    {
        found.before = style(PseudoElement::Before);
        found.after = style(PseudoElement::After);
    }
    (found.placeholder.is_some()
        || found.marker.is_some()
        || found.backdrop.is_some()
        || found.before.is_some()
        || found.after.is_some())
    .then(|| Box::new(found))
}

fn layout_styles(
    document: &Document,
    shadow: Option<&crate::css::ShadowStyles>,
    outer: &Cascade,
    forms: &FormState,
    viewport: Viewport,
    ids: &mut reuse::GeneratedIds,
) -> LayoutStyles {
    let default = Rc::clone(&outer.initial);
    let mut styles = HashMap::default();
    let mut root_size = default.font.size;
    let mut layout_document = None;
    let mut generated_owners = HashMap::default();
    let mut placeholders = HashMap::default();
    let mut marker_styles = HashMap::default();
    let flat = shadow.map_or(document, |tree| &tree.document);
    let mut kept = outer.take_kept();
    styles.reserve(kept.styled + kept.styled / 8);
    styles.insert(Document::ROOT, Rc::clone(&default));
    let keeping = outer.keeps_styles(shadow.is_some());
    let mut earlier = std::mem::take(&mut kept.records);
    let earlier_root = kept.root_size;
    let mut records = Vec::new();
    let mut changes = keeping.then(|| {
        records.resize_with(document.shared_nodes().len(), || None);
        kept.update(outer, document, forms)
    });
    if let Some(changes) = &mut changes {
        changes.visit(Document::ROOT);
    }
    for (id, node) in flat.walk(Document::ROOT).skip(1) {
        let changed = changes.as_mut().is_none_or(|changes| changes.visit(id));
        let cascade = shadow.and_then(|tree| tree.scope(id)).unwrap_or(outer);
        let Some(parent) = node.parent.and_then(|id| styles.get(&id)) else {
            continue;
        };
        if parent.display == Display::None {
            continue;
        }
        if node.name().is_none() {
            let style = Rc::clone(parent);
            styles.insert(id, style);
            continue;
        }
        let parent = Rc::clone(parent);
        let is_root = node.parent == Some(Document::ROOT) && node.name() == Some("html");
        let record = earlier
            .get_mut(id.index())
            .and_then(Option::take)
            .filter(|record| {
                !changed
                    && Rc::ptr_eq(&record.parent, &parent)
                    && (is_root || root_size == earlier_root)
            });
        cascade.positional.set(false);
        let (target, sampled) =
            if let Some(host) = shadow.and_then(|tree| tree.host(document, id, outer)) {
                let style = cascade.computed_for_host(
                    host,
                    document,
                    id,
                    &parent,
                    root_size,
                    viewport,
                    Some(forms),
                );
                (Rc::clone(&style), style)
            } else {
                let target = record.as_ref().map_or_else(
                    || {
                        cascade.computed_target(
                            document,
                            id,
                            &parent,
                            root_size,
                            viewport,
                            Some(forms),
                        )
                    },
                    |record| Rc::clone(&record.target),
                );
                let sampled = cascade.sample_transitions(id, Rc::clone(&target));
                cascade.record_query_style(document, id, &sampled, &parent, root_size, viewport);
                (target, sampled)
            };
        let settled = Rc::ptr_eq(&target, &sampled);
        let reused = record.filter(|_| settled).and_then(|record| {
            let StyleRecord {
                settled, pseudos, ..
            } = record;
            settled.map(|computed| (computed, pseudos))
        });
        let (computed, pseudos) = if let Some((computed, pseudos)) = reused {
            if is_root {
                root_size = computed.font.size;
            }
            (computed, pseudos)
        } else {
            let computed = replaced_table_part(node, sampled);
            if is_root {
                root_size = computed.font.size;
            }
            let pseudos =
                pseudo_styles(cascade, document, id, &computed, root_size, viewport, forms);
            (computed, pseudos)
        };
        if let Some(pseudos) = pseudos.as_deref() {
            if let Some(style) = &pseudos.placeholder {
                placeholders.insert(id, Rc::clone(style));
            }
            if let Some(style) = &pseudos.marker {
                marker_styles.insert(id, Rc::clone(style));
            }
            if let Some(style) = &pseudos.backdrop {
                let doc = layout_document.get_or_insert_with(|| flat.clone());
                let mut style = (**style).clone();
                // Directly below its element, wherever that was stacked.
                style.z_index = computed.z_index;
                let backdrop = ids.id(id, reuse::Role::Backdrop);
                doc.insert_generated_sibling(id, backdrop);
                styles.insert(backdrop, Rc::new(style));
                generated_owners.insert(backdrop, id);
            }
            let room = generated_owners.len() < 20_000;
            for (style, before) in [(&pseudos.before, true), (&pseudos.after, false)] {
                if let Some(style) = style.as_ref().filter(|_| room) {
                    let doc = layout_document.get_or_insert_with(|| flat.clone());
                    let (generated, text) = doc.insert_generated_content(
                        id,
                        before,
                        style.content.clone().unwrap_or_default(),
                        if before {
                            [reuse::Role::Before, reuse::Role::BeforeText]
                        } else {
                            [reuse::Role::After, reuse::Role::AfterText]
                        }
                        .map(|role| ids.id(id, role)),
                    );
                    if let Some(text) = text {
                        styles.insert(text, Rc::clone(style));
                        generated_owners.insert(text, id);
                    }
                    styles.insert(generated, Rc::clone(style));
                    generated_owners.insert(generated, id);
                }
            }
        }
        if changes.is_some()
            && !cascade.positional.get()
            && !cascade.volatile(&target)
            && pseudos.as_deref().is_none_or(|pseudos| {
                [
                    &pseudos.placeholder,
                    &pseudos.marker,
                    &pseudos.backdrop,
                    &pseudos.before,
                    &pseudos.after,
                ]
                .into_iter()
                .flatten()
                .all(|style| !cascade.volatile(style))
            })
        {
            records[id.index()] = Some(StyleRecord {
                parent,
                target,
                settled: settled.then(|| Rc::clone(&computed)),
                pseudos,
            });
        }
        styles.insert(id, computed);
    }
    drop(changes);
    if keeping {
        kept.records = records;
        kept.root_size = root_size;
        kept.styled = styles.len();
        outer.keep(kept);
    }
    table::anonymous::repair(
        flat,
        &mut layout_document,
        &mut styles,
        &mut generated_owners,
        ids,
    );
    (
        layout_document,
        styles,
        generated_owners,
        placeholders,
        marker_styles,
    )
}

fn finite_viewport(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(1.0, 16384.0)
    } else {
        1.0
    }
}

fn canvas_background(
    document: &Document,
    styles: &HashMap<NodeId, Rc<ComputedStyle>>,
) -> Option<Color> {
    let html = document
        .node(Document::ROOT)
        .children
        .iter()
        .copied()
        .find(|&child| document.node(child).name() == Some("html"));
    if let Some(html) = html {
        let color = styles
            .get(&html)
            .map_or(Color::TRANSPARENT, |style| style.background);
        if color != Color::TRANSPARENT {
            return Some(color);
        }
        let body = document
            .node(html)
            .children
            .iter()
            .find(|&&child| document.node(child).name() == Some("body"));
        if let Some(color) = body
            .and_then(|body| styles.get(body))
            .map(|style| style.background)
            && color != Color::TRANSPARENT
        {
            return Some(color);
        }
    }
    html.and_then(|id| styles.get(&id))
        .filter(|style| style.color_scheme.is_dark())
        .map(|_| Color(18, 18, 18, 255))
}

impl<M: TextMeasurer> Engine<'_, M> {
    fn style(&self, node: NodeId) -> Rc<ComputedStyle> {
        Rc::clone(&self.styles[&node])
    }

    fn step(&mut self, depth: usize) -> bool {
        if depth >= MAX_LAYOUT_DEPTH || self.budget == 0 {
            self.truncated = true;
            return false;
        }
        self.deepest = self.deepest.max(depth);
        self.budget -= 1;
        true
    }

    fn edges(style: &ComputedStyle, width: f64) -> Edges {
        Edges {
            margin: style.margin.map(|size| size.resolve(width)),
            border: style.border.map(|border| {
                if border.style.visible() {
                    border.width.resolve(width).max(0.0)
                } else {
                    0.0
                }
            }),
            padding: style
                .padding
                .map(|size| size.resolve(width).unwrap_or_default().max(0.0)),
        }
    }

    fn svg_intrinsic_size(
        &self,
        node: &crate::html::Node,
        style: &ComputedStyle,
    ) -> svg::IntrinsicSize {
        let root = self
            .document
            .document_element(Document::ROOT)
            .and_then(|id| self.styles.get(&id))
            .map_or(16.0, |style| style.font.size);
        svg::intrinsic_size(node, style.font.size, root, self.viewport)
    }

    fn intrinsic(&mut self, id: NodeId, depth: usize) -> Intrinsic {
        with_layout_stack(|| self.compute_intrinsic(id, depth))
    }

    #[inline(never)]
    fn compute_intrinsic(&mut self, id: NodeId, depth: usize) -> Intrinsic {
        if let Some(value) = self.intrinsic.get(&id).copied() {
            return value;
        }
        if !self.step(depth) {
            return Intrinsic::default();
        }
        let Some(style) = self.styles.get(&id).cloned() else {
            return Intrinsic::default();
        };
        if style.display == Display::None {
            return Intrinsic::default();
        }
        let node = self.document.node(id);
        let text_input = matches!(forms::input(node), Some(Input::Text | Input::Password));
        let mut result = match &node.kind {
            NodeKind::Text(text) => {
                self.intrinsic_text(self.document.display_text(id, text), &style)
            }
            NodeKind::Element { .. } if svg::is_root(node) => {
                let natural = self.svg_intrinsic_size(node, &style);
                let (width, _) = natural.resolve(None);
                self.intrinsic_replaced(width, natural.ratio, &style)
            }
            NodeKind::Element { .. } if forms::is_html(node, "iframe") => {
                self.intrinsic_replaced(300.0, None, &style)
            }
            NodeKind::Element { .. } if forms::is_html(node, "canvas") => {
                let width = f64::from(crate::html::canvas::dimension(node, true));
                let height = f64::from(crate::html::canvas::dimension(node, false));
                self.intrinsic_replaced(width, raster_dimensions((width, height)).1, &style)
            }
            NodeKind::Element { name, .. }
                if name == "img" || forms::is_image_submitter(self.document.node(id)) =>
            {
                if let Some((image_width, image_height)) = self
                    .image_dimensions(id)
                    .or_else(|| style.contained_size(0).map(|w| (w, 0.0)))
                {
                    self.intrinsic_replaced(
                        image_width,
                        raster_dimensions((image_width, image_height)).1,
                        &style,
                    )
                } else {
                    let alt = self.document.node(id).attribute("alt").unwrap_or("");
                    self.intrinsic_text(alt, &style)
                }
            }
            NodeKind::Element { .. } if controls::is_control(node) && !forms::is_html(node, "button") => {
                let width = self.control_width(id, &style).unwrap_or(0.0);
                Intrinsic::new(width, width)
            }
            NodeKind::Element { .. }
                if matches!(style.display, Display::Flex | Display::InlineFlex)
                    && style.writing_mode == WritingMode::HorizontalTb
                    && matches!(
                        style.flex_direction,
                        FlexDirection::Row | FlexDirection::RowReverse
                    ) =>
            {
                self.flex_intrinsic_width(id, &style, depth + 1)
            }
            NodeKind::Element { .. }
                if matches!(style.display, Display::Grid | Display::InlineGrid) =>
            {
                self.grid_intrinsic_width(id, &style, depth + 1)
            }
            NodeKind::Element { .. } if style.display == Display::Ruby => {
                self.ruby_intrinsic(id, depth + 1)
            }
            NodeKind::Element { .. }
                if matches!(style.display, Display::Table | Display::InlineTable) =>
            {
                self.table_intrinsic(id, &style, depth)
            }
            NodeKind::Element { .. } => {
                let mut widest = 0.0_f64;
                let mut longest = 0.0_f64;
                let mut row = 0.0_f64;
                let mut leading_space = false;
                let mut trailing_space = false;
                for child in self.children(id) {
                    let child_style = self.style(child);
                    let element = self.document.node(child).name().is_some();
                    if child_style.display != Display::None
                        && forms::is_html(self.document.node(child), "br")
                    {
                        widest = widest.max(row);
                        row = 0.0;
                        trailing_space = false;
                        continue;
                    }
                    if element
                        && matches!(child_style.position, Position::Absolute | Position::Fixed)
                    {
                        continue;
                    }
                    let block = element
                        && block_level(child_style.display)
                        && child_style.float == Float::None;
                    if child_style.float != Float::None
                        && child_style.clear != crate::css::Clear::None
                    {
                        widest = widest.max(row);
                        row = 0.0;
                        trailing_space = false;
                    }
                    let mut value = self.intrinsic(child, depth + 1);
                    if element {
                        let edges = Self::edges(&child_style, 0.0);
                        let extra = edges.horizontal() + edges.margin(1) + edges.margin(3);
                        value.min += extra;
                        value.max += extra;
                    }
                    longest = longest.max(value.min);
                    if block {
                        widest = widest.max(row).max(value.max);
                        row = 0.0;
                        trailing_space = false;
                    } else {
                        if row == 0.0 && widest == 0.0 {
                            leading_space |= value.leading_space;
                        }
                        if row > 0.0 && value.max > 0.0 && (trailing_space || value.leading_space) {
                            row += self.measure.measure(&child_style.font, " ").advance;
                        }
                        row += value.max;
                        trailing_space = value.trailing_space || value.max == 0.0 && trailing_space;
                    }
                }
                let maximum = widest.max(row);
                let minimum = if style.display == Display::Inline
                    && style.white_space == WhiteSpace::NoWrap
                {
                    maximum
                } else {
                    longest
                };
                let mut size = Intrinsic::new(minimum, maximum);
                if matches!(style.display, Display::Inline | Display::Contents) {
                    size.leading_space = leading_space;
                    size.trailing_space = trailing_space;
                }
                size
            }
            _ => Intrinsic::default(),
        };
        if self.document.node(id).name().is_some() {
            let edges = Self::edges(&style, 0.0);
            let frame = edges.horizontal();
            let replaced = matches!(node.name(), Some("img" | "canvas" | "iframe" | "video"))
                || svg::is_root(node);
            if !replaced
                && style.display != Display::Inline
                && let Some(width) = style.contained_size(0)
            {
                result = Intrinsic::new(width, width);
            }
            if !replaced && let Some(ratio) = Ratio::new(&style, None, edges) {
                let height = box_dimension(style.height, None, edges.vertical(), style.box_sizing);
                let automatic_minimum =
                    if style.min_width == Size::Auto && !style.overflow_x.scrollable() {
                        result.content_min
                    } else {
                        0.0
                    };
                let transfer = |width| {
                    (ratio.auto_width(&style, edges, None, height, width + frame) - frame)
                        .max(automatic_minimum)
                };
                result.min = transfer(result.min);
                result.max = transfer(result.max);
            }
            match style.width {
                Size::MaxContent => result.min = result.max,
                Size::MinContent => result.max = result.min,
                _ => {}
            }
            if let Some(width) = box_dimension(style.width, None, frame, style.box_sizing) {
                result.min = width - frame;
                result.max = width - frame;
            }
            if (replaced || text_input)
                && let Some(width) = box_dimension(style.width, Some(0.0), frame, style.box_sizing)
            {
                result.min = width - frame;
            }
            let clamp = |value, basis| {
                constrain(
                    value + frame,
                    style.min_width,
                    style.max_width,
                    basis,
                    frame,
                    style.box_sizing,
                ) - frame
            };
            // Percentages on a replaced box resolve against zero for its
            // min-content contribution and stay indefinite for max-content.
            result.min = clamp(result.min, replaced.then_some(0.0));
            result.max = clamp(result.max, None);
            if replaced || text_input {
                result.content_min = result.min;
            }
        }
        self.intrinsic.insert(id, result);
        result
    }

    fn intrinsic_replaced(
        &self,
        width: f64,
        natural: Option<f64>,
        style: &ComputedStyle,
    ) -> Intrinsic {
        let edges = Self::edges(style, 0.0);
        let width = style.contained_size(0).unwrap_or(width);
        let natural = natural
            .filter(|_| style.contained_size(0).is_none() && style.contained_size(1).is_none());
        let width = if let Some(ratio) = Ratio::new(style, natural, edges) {
            let height = box_dimension(style.height, None, edges.vertical(), style.box_sizing);
            let frame = edges.horizontal();
            (ratio.auto_width(style, edges, None, height, width + frame) - frame).max(0.0)
        } else {
            width
        };
        Intrinsic::new(width, width)
    }

    fn intrinsic_text(&mut self, text: &str, style: &ComputedStyle) -> Intrinsic {
        let mut result = Intrinsic::default();
        let emergency = inline::overflow_wrap(style) == crate::css::OverflowWrap::Anywhere;
        let nowrap = style.white_space.nowrap();
        let text = style.text_transform.transform(text);
        let collapse = |input: &str| {
            input
                .split(inline::css_space)
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let text = if matches!(style.white_space, WhiteSpace::Normal | WhiteSpace::NoWrap) {
            result.leading_space = text.starts_with(inline::css_space);
            result.trailing_space = text.ends_with(inline::css_space);
            collapse(&text)
        } else {
            text
        };
        for line in text.lines() {
            let collapsed;
            let line = if style.white_space.preserves_breaks_only() {
                collapsed = collapse(line);
                &collapsed
            } else {
                line
            };
            let width = if style.white_space.preserves_spaces() && line.contains('\t') {
                let space = self.measure.measure(&style.font, " ").advance;
                let ch = self.measure.measure(&style.font, "0").advance;
                let mut runs = line.split('\t');
                let first = self
                    .measure
                    .measure(&style.font, runs.next().unwrap())
                    .advance;
                runs.fold(first, |width, run| {
                    width
                        + style.tab_size.advance(width, space, ch)
                        + self.measure.measure(&style.font, run).advance
                })
            } else {
                self.measure.measure(&style.font, line).advance
            };
            result.max = result.max.max(width);
            if nowrap {
                continue;
            }
            let line_breaks = emergency.then(|| crate::raster::grapheme_ends(line));
            let ends = line_breaks
                .iter()
                .flatten()
                .copied()
                .chain(inline::line_breaks(line, style).take_while(|_| !emergency));
            let mut previous = 0;
            for end in ends {
                let part = &line[previous..end];
                if style.white_space == WhiteSpace::BreakSpaces {
                    for unit in part.split_inclusive(' ') {
                        result.min = result
                            .min
                            .max(self.measure.measure(&style.font, unit).advance);
                    }
                } else {
                    result.min = result.min.max(
                        self.measure
                            .measure(&style.font, part.trim_end_matches(inline::css_space))
                            .advance,
                    );
                }
                previous = end;
            }
        }
        if nowrap {
            result.min = result.max;
        }
        result.content_min = result.min;
        result.content_max = result.max;
        result
    }

    fn flex_intrinsic_width(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        depth: usize,
    ) -> Intrinsic {
        let mut minimum = 0.0_f64;
        let mut maximum = 0.0_f64;
        let mut count = 0usize;
        for child in self.children(id) {
            let child_style = self.style(child);
            let edges = match &self.document.node(child).kind {
                NodeKind::Element { .. }
                    if !matches!(child_style.position, Position::Absolute | Position::Fixed) =>
                {
                    let edges = Self::edges(&child_style, 0.0);
                    edges.horizontal() + edges.margin(1) + edges.margin(3)
                }
                NodeKind::Text(text) if !text.chars().all(inline::css_space) => 0.0,
                _ => continue,
            };
            let item = self.intrinsic(child, depth);
            if style.flex_wrap == FlexWrap::NoWrap {
                minimum += item.min + edges;
            } else {
                minimum = minimum.max(item.min + edges);
            }
            maximum += item.max + edges;
            count += 1;
        }
        let gap = style.column_gap.resolve(0.0).max(0.0) * count.saturating_sub(1) as f64;
        if style.flex_wrap == FlexWrap::NoWrap {
            minimum += gap;
        }
        Intrinsic::new(minimum, maximum + gap)
    }

    fn geometry_width(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
        space: Space,
        force: Override,
        edges: Edges,
        depth: usize,
    ) -> f64 {
        let frame = edges.horizontal();
        let available = (space.width - edges.margin(3) - edges.margin(1)).max(0.0);
        let specified = box_dimension(style.width, Some(space.width), frame, style.box_sizing);
        let shrink = force.shrink_width
            || controls::is_control(self.document.node(node))
            || self.is_rendered_legend(node)
            || style.display == Display::Table
            || matches!(style.display, Display::Grid | Display::InlineGrid)
                && style.writing_mode != WritingMode::HorizontalTb
                && self.document.node(node).parent.is_some_and(|parent| {
                    self.style(parent).writing_mode == WritingMode::HorizontalTb
                })
            || matches!(
                style.display,
                Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::InlineTable
            );
        let mut width = force
            .width
            .or(specified)
            .unwrap_or_else(|| match style.width {
                Size::MinContent => self.intrinsic(node, depth + 1).min + frame,
                Size::MaxContent => self.intrinsic(node, depth + 1).max + frame,
                Size::FitContentLimit(limit) => {
                    let content = self.intrinsic(node, depth + 1);
                    let cap =
                        (limit.resolve(space.width) - edges.margin(1) - edges.margin(3)).max(frame);
                    (content.max + frame).min(cap).max(content.min + frame)
                }
                Size::FitContent | Size::Auto | Size::Length(_)
                    if shrink || style.width == Size::FitContent =>
                {
                    let content = self.intrinsic(node, depth + 1);
                    (content.max + frame)
                        .min(available)
                        .max(content.min + frame)
                }
                _ => available,
            });
        if force.width.is_none()
            && style.width == Size::Auto
            && let Some(ratio) = Ratio::new(style, None, edges)
        {
            let height = force.height.or_else(|| {
                box_dimension(
                    style.height,
                    space.height,
                    edges.vertical(),
                    style.box_sizing,
                )
            });
            width = ratio.auto_width(style, edges, space.height, height, width);
            if height.is_some() && style.min_width == Size::Auto && !style.overflow_x.scrollable() {
                width = width.max(self.intrinsic(node, depth + 1).content_min + frame);
            }
        }
        if force.width.is_none() {
            width = constrain(
                width,
                style.min_width,
                style.max_width,
                Some(space.width),
                frame,
                style.box_sizing,
            );
        }
        if matches!(style.display, Display::Table | Display::InlineTable) {
            width = width.max(self.intrinsic(node, depth + 1).content_min + frame);
        }
        width.max(frame)
    }

    fn element(
        &mut self,
        id: NodeId,
        space: Space,
        force: Override,
        depth: usize,
    ) -> Option<ElementBox> {
        self.element_with_floats(id, space, force, depth, None)
    }

    // Static wrappers give a positioned descendant its static location, but
    // explicit insets and percentages refer to the ancestor's padding box.
    // Auto heights and the wrapper offsets are both known after normal flow.
    fn resolve_nested_positions(&mut self, fragments: &mut [Fragment]) {
        if self.nested_positions.is_empty() {
            return;
        }
        let steps = shared::trace(fragments, &|fragment| self.is_nested(fragment));
        let mut boxes = HashMap::default();
        self.resolve_nested(fragments, &steps, [0.; 2], None, &mut boxes);
    }

    fn is_nested(&self, fragment: &Fragment) -> bool {
        matches!(&fragment.kind, FragmentKind::Box(_))
            && fragment
                .source()
                .is_some_and(|id| self.nested_positions.contains_key(&id))
    }

    // `boxes` holds the padding boxes around these fragments.
    fn resolve_nested(
        &mut self,
        fragments: &mut [Fragment],
        steps: &shared::Trace,
        [x, y]: [f64; 2],
        parent: Option<NodeId>,
        boxes: &mut HashMap<NodeId, Rect>,
    ) {
        let Some(steps) = steps else { return };
        for (fragment, step) in fragments.iter_mut().zip(steps) {
            let node = fragment.source();
            let mut replaced = None;
            // The mark inside a checkbox belongs to the same node as its box.
            if step.wanted
                && let Some(id) = node.filter(|_| node != parent)
                && let Some(&(ancestor, depth)) = self.nested_positions.get(&id)
                && let Some(&area) = boxes.get(&ancestor)
            {
                let space = Space::new(area.width, Some(area.height));
                if let Some(mut resolved) = self.positioned_fragment(id, space, [0.; 2], depth) {
                    let [top, right, bottom, left] = self.style(id).inset;
                    resolved.rect = resolved.rect.offset(area.x - x, area.y - y);
                    if left == Size::Auto && right == Size::Auto {
                        resolved.rect.x = fragment.rect.x;
                    }
                    if top == Size::Auto && bottom == Size::Auto {
                        resolved.rect.y = fragment.rect.y;
                    }
                    *fragment = resolved;
                    replaced = Some(shared::trace(&fragment.children, &|fragment| {
                        self.is_nested(fragment)
                    }));
                }
            }
            let inside = replaced.as_ref().unwrap_or(&step.inside);
            // Positioned contents follow the boxes of an inline element
            // instead of being nested in them. The first one is their origin.
            if let (Some(id), FragmentKind::Box(paint)) = (node, &fragment.kind)
                && paint.inline_box
            {
                let [top, right, bottom, left] = paint.border_width;
                let rect = fragment.rect.offset(x, y);
                boxes.entry(id).or_insert(Rect {
                    x: rect.x + left,
                    y: rect.y + top,
                    width: (rect.width - left - right).max(0.),
                    height: (rect.height - top - bottom).max(0.),
                });
            }
            if inside.is_none() {
                continue;
            }
            let rect = fragment.rect.offset(x, y);
            if let (Some(id), FragmentKind::Box(paint)) = (node, &fragment.kind) {
                let [top, right, bottom, left] = paint.border_width;
                boxes.insert(
                    id,
                    Rect {
                        x: rect.x + left,
                        y: rect.y + top,
                        width: (rect.width - left - right).max(0.),
                        height: (rect.height - top - bottom).max(0.),
                    },
                );
            }
            self.resolve_nested(
                &mut fragment.children,
                inside,
                [rect.x, rect.y],
                node,
                boxes,
            );
        }
    }

    fn positioned_fragment(
        &mut self,
        id: NodeId,
        mut space: Space,
        [static_x, static_y]: [f64; 2],
        depth: usize,
    ) -> Option<Fragment> {
        let style = self.style(id);
        let containing = forms::ancestors(self.document, id).find(|&ancestor| {
            let style_at_ancestor = self.style(ancestor);
            style_at_ancestor.establishes_containing_block()
                || (style.position != Position::Fixed
                    && style_at_ancestor.position != Position::Static)
        });
        if let Some(ancestor) = containing
            && (self.document.node(id).parent != Some(ancestor)
                || self.style(ancestor).display == Display::Inline)
            && style.inset.iter().any(|&side| side != Size::Auto)
        {
            self.apply(reuse::Effect::Nested(id, (ancestor, depth)));
        }
        let viewport_contained = containing.is_none();
        if viewport_contained {
            space = Space::new(self.viewport.width, Some(self.viewport.height));
        }
        let containing_style = self.style(
            containing
                .or_else(|| self.document.document_element(Document::ROOT))
                .unwrap_or(Document::ROOT),
        );
        let horizontal = containing_style.writing_mode == WritingMode::HorizontalTb;
        let edges = Self::edges(&style, space.width);
        let [top, right, bottom, left] = style.inset;
        let (left, right) = (left.resolve(space.width), right.resolve(space.width));
        let (top, bottom) = (top.definite(space.height), bottom.definite(space.height));
        let node = self.document.node(id);
        let replaced = matches!(node.name(), Some("img" | "canvas" | "video" | "iframe"))
            || svg::is_root(node);
        let width = if style.width == Size::Auto && !replaced {
            left.zip(right).map(|(left, right)| {
                constrain(
                    space.width - left - right - edges.margin(3) - edges.margin(1),
                    style.min_width,
                    style.max_width,
                    Some(space.width),
                    edges.horizontal(),
                    style.box_sizing,
                )
            })
        } else {
            None
        };
        let height = if style.height == Size::Auto && !replaced {
            top.zip(bottom)
                .zip(space.height)
                .map(|((top, bottom), height)| {
                    constrain(
                        height - top - bottom - edges.margin(0) - edges.margin(2),
                        style.min_height,
                        style.max_height,
                        space.height,
                        edges.vertical(),
                        style.box_sizing,
                    )
                })
        } else {
            None
        };
        let mut child = self.element(
            id,
            space,
            Override {
                width,
                height,
                shrink_width: true,
            },
            depth + 1,
        )?;
        let rect = child.fragment.rect;
        let horizontal_end_wins = if horizontal {
            containing_style.right_to_left
        } else {
            containing_style.writing_mode == WritingMode::VerticalRl
        };
        let x = positioned_start(
            Some(space.width),
            rect.width,
            [left, right],
            [edges.margin[3], edges.margin[1]],
            static_x,
            horizontal,
            horizontal_end_wins,
        );
        let y = positioned_start(
            space.height,
            rect.height,
            [top, bottom],
            [edges.margin[0], edges.margin[2]],
            static_y,
            !horizontal,
            !horizontal && containing_style.right_to_left,
        );
        child.fragment.rect = rect.offset(x, y);
        if viewport_contained {
            let position = [
                (left.is_some() || right.is_some()).then_some(child.fragment.rect.x),
                (top.is_some() || bottom.is_some()).then_some(child.fragment.rect.y),
            ];
            if position.iter().any(Option::is_some) {
                self.apply(reuse::Effect::Viewport(id, position));
            }
        }
        if let FragmentKind::Box(paint) = &mut child.fragment.kind {
            paint.viewport_fixed = viewport_contained && style.position == Position::Fixed;
            let escapes = forms::ancestors(self.document, id)
                .take_while(|&ancestor| Some(ancestor) != containing)
                .any(|ancestor| {
                    let style = self.style(ancestor);
                    style.clips_overflow() && self.viewport_overflow != Some(ancestor)
                        || style.position == Position::Sticky
                });
            if escapes {
                paint.positioned_parent = Some(containing.unwrap_or(Document::ROOT));
                self.apply(reuse::Effect::Escapes);
            }
        }
        Some(child.fragment)
    }

    fn element_with_floats(
        &mut self,
        id: NodeId,
        space: Space,
        force: Override,
        depth: usize,
        shared: Option<FloatContext<'_>>,
    ) -> Option<ElementBox> {
        let mut shared = shared;
        let attempt = match self.recall(id, space, force, depth, &mut shared) {
            Ok(kept) => return Some(kept),
            Err(attempt) => attempt,
        };
        let watched = shared
            .as_mut()
            .map(|context| (context.exclusions.absolute(context.y), context));
        let (top, context) = watched.unzip();
        let (result, context) = match context {
            Some(context) => {
                let part = FloatContext {
                    exclusions: &mut *context.exclusions,
                    paint: context.paint.as_deref_mut(),
                    parent: context.parent,
                    adjoin: context.adjoin,
                    trailing: None,
                    x: context.x,
                    y: context.y,
                };
                let result = self.lay_out_element(id, space, force, depth, Some(part));
                (result, Some(context))
            }
            None => (
                self.lay_out_element(id, space, force, depth, None),
                None,
            ),
        };
        if let Some(attempt) = attempt {
            let exclusions = context.map(|context| &mut *context.exclusions).zip(top);
            self.remember(id, depth, attempt, exclusions, result.as_ref());
        }
        result
    }

    fn lay_out_element(
        &mut self,
        id: NodeId,
        space: Space,
        force: Override,
        depth: usize,
        shared: Option<FloatContext<'_>>,
    ) -> Option<ElementBox> {
        with_layout_stack(|| {
            let independent = shared.is_none();
            let first = self.layout_element(id, space, force, depth, shared)?;
            // Classic scrollbars consume space. Once auto overflow has been
            // established, reflow at the new width. Remember the choice for
            // this pass so nested scrollports do not cause exponential work.
            if !cfg!(target_os = "android")
                && independent
                && self.measuring_height.is_none()
                && let FragmentKind::Box(paint) = &first.fragment.kind
                && paint.scroll_max[1] > 0.5
                && paint.gutters == [0.; 2]
                && self.styles[&id].overflow_y == Overflow::Auto
                && self.styles[&id].scrollbar_width.thickness() > 0.
                && !self.auto_scrollbars.contains(&id)
            {
                self.apply(reuse::Effect::Scrollbar(id));
                return self
                    .layout_element(id, space, force, depth, None)
                    .or(Some(first));
            }
            Some(first)
        })
    }

    #[inline(never)]
    fn layout_element(
        &mut self,
        id: NodeId,
        space: Space,
        force: Override,
        depth: usize,
        shared: Option<FloatContext<'_>>,
    ) -> Option<ElementBox> {
        if !self.step(depth) {
            return None;
        }
        let style = self.style(id);
        if style.display == Display::None {
            return None;
        }
        let edges = Self::edges(&style, space.width);
        let node = self.document.node(id);
        let relative_height = space.height;
        let space = space.for_sizing(&style);
        let mut style = edges.resolve_sizes(style, space);
        if self.measuring_height == Some(id)
            && force.height.is_none()
            && matches!(
                style.flex_basis,
                Size::Content
                    | Size::MinContent
                    | Size::MaxContent
                    | Size::FitContent
                    | Size::FitContentLimit(_)
            )
            && style.height != Size::Auto
        {
            Rc::make_mut(&mut style).height = Size::Auto;
        }
        let iframe = forms::is_html(node, "iframe");
        let canvas = forms::is_html(node, "canvas");
        let inline_svg = svg::is_root(node);
        let video = forms::is_html(node, "video");
        let audio = forms::is_html(node, "audio");
        let controls = (video || audio) && node.attribute("controls").is_some();
        let mut image = if canvas || video {
            self.document
                .canvas_images
                .get(&id)
                .or_else(|| self.resources.images.get(&id))
                .cloned()
        } else {
            self.resources.images.get(&id).cloned()
        };
        let image_dimensions = if inline_svg {
            let natural = self.svg_intrinsic_size(node, &style);
            let insets = if matches!(style.position, Position::Absolute | Position::Fixed) {
                style.inset[1].resolve(space.width).unwrap_or(0.0)
                    + style.inset[3].resolve(space.width).unwrap_or(0.0)
            } else {
                0.0
            };
            let available_width =
                (space.width - insets - edges.horizontal() - edges.margin(3) - edges.margin(1))
                    .max(0.0);
            Some((natural.resolve(Some(available_width)), natural.ratio))
        } else if audio {
            Some(raster_dimensions((320.0, 46.0)))
        } else if video {
            image
                .as_ref()
                .map(|image| raster_dimensions((f64::from(image.width), f64::from(image.height))))
                .or_else(|| Some(raster_dimensions((300.0, 150.0))))
        } else if node.name() == Some("img") || forms::is_image_submitter(node) {
            self.image_dimensions(id)
                .map(|(w, h)| (w * style.zoom.total, h * style.zoom.total))
                .or_else(|| style.contained_size(0).map(|w| (w, 0.0)))
                .map(raster_dimensions)
        } else if canvas {
            Some(raster_dimensions((
                f64::from(crate::html::canvas::dimension(node, true)),
                f64::from(crate::html::canvas::dimension(node, false)),
            )))
        } else {
            None
        };
        let orthogonal_auto_width =
            force.width.is_none()
                && style.width == Size::Auto
                && style.writing_mode != WritingMode::HorizontalTb
                && matches!(style.display, Display::Flex | Display::InlineFlex)
                && self.document.node(id).parent.is_some_and(|parent| {
                    self.style(parent).writing_mode == WritingMode::HorizontalTb
                });
        let (width, height) = if iframe {
            self.replaced_size((300.0, 150.0), None, &style, space, force, edges)
        } else if let Some((natural, ratio)) = image_dimensions {
            self.replaced_size(natural, ratio, &style, space, force, edges)
        } else {
            let mut height = force.height.or_else(|| {
                box_dimension(
                    style.height,
                    space.height,
                    edges.vertical(),
                    style.box_sizing,
                )
            });
            let width = if orthogonal_auto_width {
                let frame = edges.horizontal();
                let fit = Space::new(
                    (space.width - frame - edges.margin(3) - edges.margin(1)).max(0.0),
                    height.map(|height| (height - edges.vertical()).max(0.0)),
                );
                let fallback_height = space.height.unwrap_or(self.viewport.height);
                let (used, inline) = self.orthogonal_flex_size(
                    id,
                    fit,
                    (fallback_height - edges.vertical()).max(0.0),
                    &style,
                    depth + 1,
                );
                if height.is_none() {
                    height = inline.map(|height| {
                        constrain(
                            height + edges.vertical(),
                            style.min_height,
                            style.max_height,
                            space.height,
                            edges.vertical(),
                            style.box_sizing,
                        )
                    });
                }
                constrain(
                    used + frame,
                    style.min_width,
                    style.max_width,
                    Some(space.width),
                    frame,
                    style.box_sizing,
                )
            } else {
                self.geometry_width(id, &style, space, force, edges, depth)
            };
            (width, height)
        };
        let ratio_height = height.is_none() && style.aspect_ratio.preferred(None).is_some();
        let height = height.or_else(|| {
            let ratio = Ratio::new(&style, None, edges)?;
            Some(constrain(
                ratio.height(width),
                style.min_height,
                style.max_height,
                space.height,
                edges.vertical(),
                style.box_sizing,
            ))
        });
        let (quirks_height, fill_height) =
            if self.document.quirks_mode && style.height == Size::Auto && height.is_none() {
                self.quirks_heights(id, &style, space, edges)
            } else {
                (None, None)
            };
        let viewport_scroll = self.viewport_overflow == Some(id);
        let scrollbox = !viewport_scroll && node.name() != Some("textarea");
        let mut gutters = if scrollbox && node.parent != Some(Document::ROOT) {
            style.stable_scrollbar_gutter(false)
        } else {
            [0.; 2]
        };
        let bar_left = style.right_to_left;
        let classic = !cfg!(target_os = "android")
            && scrollbox
            && node.parent != Some(Document::ROOT)
            && style.scrollbar_width.thickness() > 0.;
        if classic && (style.overflow_y == Overflow::Scroll || self.auto_scrollbars.contains(&id)) {
            gutters[usize::from(!bar_left)] = style.scrollbar_width.thickness();
        }
        let contents = Space {
            quirks_height,
            width: (width - edges.horizontal() - gutters[0] - gutters[1]).max(0.0),
            height: height
                .map(|height| (height - edges.vertical()).max(0.0))
                .or_else(|| style.contained_size(1)),
        };
        let fixed_probe = self.measuring_height == Some(id)
            && height.is_some()
            && style.display != Display::TableCell;
        let mut regions = None;
        if inline_svg && style.visible && !fixed_probe {
            let mut cache = self
                .resources
                .svg
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            image = cache.render(
                self.document,
                id,
                contents,
                &self.styles,
                self.resources,
                self.measure,
            );
            regions = image.is_some().then(|| {
                cache.regions(self.document, id, contents, &self.styles, self.measure)
            });
            drop(cache);
            self.boxes.record_artwork(id, contents, image.as_ref());
        }
        if controls && image.is_none() {
            let mut blank = crate::resources::RasterImage::transparent(1, 1).unwrap();
            blank.width = if audio { 320 } else { 300 };
            blank.height = if audio { 46 } else { 150 };
            image = Some(Arc::new(blank));
        }
        let replaced_content = image.is_some() || iframe;
        let mut trailing = CollapsedMargins::default();
        let mut output = if fixed_probe {
            // The border-box height is already definite. The final layout
            // pass will produce the children and paint data at their used size.
            Content {
                fragments: Vec::new(),
                height: 0.0,
            }
        } else if let Some(image) = image {
            let height = contents.height.unwrap_or(0.0);
            Content {
                height,
                fragments: vec![Fragment {
                    node: Some(id),
                    generated: None,
                    pointer_events: !style.inert() && style.pointer_events && style.visible,
                    cursor: style.cursor,
                    rect: Rect {
                        width: contents.width,
                        height,
                        ..Rect::default()
                    },
                    kind: FragmentKind::Image(ImagePaint {
                        caption: self.document.media_caption(id),
                        track_label: self.document.track_label(id),
                        media: controls.then(|| self.document.media_state(id)),
                        image: Arc::clone(&image),
                        fit: if inline_svg {
                            crate::css::ObjectFit::Fill
                        } else {
                            style.object_fit
                        },
                        position: style.object_position,
                        visible: style.visible,
                        selectable: !style.inert()
                            && style.user_select != crate::css::UserSelect::None,
                        regions: regions.flatten(),
                    }),
                    children: Fragments::new(),
                }],
            }
        } else if inline_svg || iframe || canvas {
            Content {
                height: contents.height.unwrap_or(0.0),
                fragments: Vec::new(),
            }
        } else if node.name() == Some("img") || forms::is_image_submitter(node) {
            // Sized images can produce a box long before lazy loading begins.
            // Their alternative text wraps inside that box like ordinary text.
            let mut line = inline::Inline::new(contents.width, Rc::clone(&style));
            if let Some(alt) = node.attribute("alt") {
                line.text(id, alt, Rc::clone(&style), self.measure);
            }
            line.take(self.measure)
        } else if image_dimensions.is_some() {
            Content {
                height: 0.,
                fragments: Vec::new(),
            }
        } else if let Some(content) = self.native_contents(id, &style, contents) {
            content
        } else if forms::input(node) == Some(Input::File) {
            self.file_contents(id, &style, contents)
        } else if let Some(kind) = forms::input(node) {
            self.control_contents(id, kind, &style, contents)
        } else if forms::is_html(self.document.node(id), "select")
            && !forms::is_dropdown(self.document.node(id))
        {
            let options = forms::select_options(self.document, id);
            let selected = self.forms.selection(self.document, id, &options);
            let label = options
                .iter()
                .take(64)
                .map(|option| {
                    format!(
                        "{} {}",
                        if selected.contains(option) {
                            "✓"
                        } else {
                            "  "
                        },
                        forms::option_label(self.document, *option)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.control_text(id, &label, &style, contents)
        } else if forms::is_dropdown(self.document.node(id)) {
            let options = forms::select_options(self.document, id);
            let label = self
                .forms
                .selection(self.document, id, &options)
                .first()
                .map_or_else(String::new, |&option| {
                    forms::option_label(self.document, option)
                });
            let label = label.chars().take(2048).collect::<String>();
            self.dropdown_contents(id, &label, &style, contents)
        } else if matches!(style.display, Display::Flex | Display::InlineFlex) {
            // The limits of the box include a permanent horizontal scrollbar.
            let bar = if scrollbox && style.overflow_x == Overflow::Scroll {
                style.scrollbar_width.thickness()
            } else {
                0.0
            };
            let to_content = |size| {
                box_dimension(size, space.height, edges.vertical(), style.box_sizing)
                    .map(|length| (length - edges.vertical() - bar).max(0.0))
            };
            let min = to_content(style.min_height).unwrap_or(0.0);
            let max = to_content(style.max_height)
                .unwrap_or(f64::INFINITY)
                .max(min);
            self.flex(
                id,
                contents,
                &style,
                (min, max),
                !orthogonal_auto_width,
                depth + 1,
            )
        } else if matches!(style.display, Display::Grid | Display::InlineGrid) {
            let layout = self.grid(id, contents, &style, false, depth + 1);
            if contents.height.is_none() {
                let constrained = constrain(
                    layout.height + edges.vertical(),
                    style.min_height,
                    style.max_height,
                    space.height,
                    edges.vertical(),
                    style.box_sizing,
                ) - edges.vertical();
                if (layout.height - constrained).abs() > LAYOUT_EPSILON {
                    self.grid(
                        id,
                        Space {
                            height: Some(constrained),
                            ..contents
                        },
                        &style,
                        true,
                        depth + 1,
                    )
                } else {
                    layout
                }
            } else {
                layout
            }
        } else if matches!(style.display, Display::Table | Display::InlineTable) {
            self.table(id, contents, &style, depth + 1)
        } else if let Some(columns) = columns::Geometry::new(&style, contents.width) {
            self.columns(id, contents, &style, columns, depth + 1)
        } else {
            let float_context = shared.map(|mut context| {
                context.x += block_left(edges, width, space.width, context.parent) + edges.frame(3);
                context.y += edges.frame(0);
                context.trailing = Some(&mut trailing);
                let adjoin = self.margins_adjoin(id, &style);
                context.adjoin = [
                    adjoin && edges.frame(0) == 0.0,
                    adjoin
                        && edges.frame(2) == 0.0
                        && style.height == Size::Auto
                        && height.is_none()
                        && zero_minimum(style.min_height),
                ];
                context
            });
            self.flow(
                id,
                contents,
                &style,
                depth + 1,
                float_context,
                edges.padding,
            )
        };
        if height.is_none()
            && let Some(size) = style.contained_size(1)
        {
            output.height = size;
        }
        if controls::is_control(node)
            && let Some(minimum) = self.control_height(id, &style)
        {
            output.height = if controls::fixed_height(node) {
                minimum
            } else {
                output.height.max(minimum)
            };
        }
        for child in &mut output.fragments {
            child.rect = child
                .rect
                .offset(edges.frame(3) + gutters[0], edges.frame(0));
        }
        let legend = self.place_legend(id, edges, &mut output);
        let port = scrollbox && style.scrolls_content();
        let [right, bottom] = if port {
            scroll::overflow(
                &output.fragments,
                [edges.border[3] + gutters[0], edges.border[0]],
                false,
            )
        } else {
            [0.; 2]
        };
        let horizontal_scroll_max = if scrollbox && style.overflow_x.scrollable() {
            (right + edges.padding[1] + edges.border[1] + gutters[1] - width).max(0.)
        } else {
            0.
        };
        let scrollbar = if scrollbox
            && (style.overflow_x == Overflow::Scroll
                || (style.overflow_x == Overflow::Auto && horizontal_scroll_max > 0.5))
        {
            style.scrollbar_width.thickness()
        } else {
            0.0
        };
        let natural_height = output.height + edges.vertical() + scrollbar;
        let height = if let Some(height) = force.height {
            height
        } else {
            let height = height.unwrap_or(natural_height);
            constrain(
                if style.display == Display::TableCell
                    || (ratio_height
                        && style.min_height == Size::Auto
                        && !style.overflow_y.scrollable())
                {
                    height.max(natural_height)
                } else {
                    height
                },
                style.min_height,
                style.max_height,
                space.height,
                edges.vertical(),
                style.box_sizing,
            )
        }
        .max(edges.vertical())
        .max(fill_height.unwrap_or(0.0));
        if controls::centers_contents(node, &style) {
            let shift = (height - edges.vertical() - output.height) / 2.0;
            if shift.abs() > LAYOUT_EPSILON {
                for child in &mut output.fragments {
                    child.rect.y += shift;
                }
            }
        }
        if style.list_style_position == ListStylePosition::Outside
            && let Some(text) = self.marker_text(id, &style)
        {
            let marker_style = self
                .marker_styles
                .get(&id)
                .cloned()
                .unwrap_or(style.clone());
            let marker = self.list_marker(id, &marker_style, edges, text);
            output.fragments.insert(0, marker);
        }
        let background = if !style.visible
            || style.background_clip_text
            || self.is_canvas_background(id, &style)
        {
            Color::TRANSPARENT
        } else {
            style.background
        };
        let text_color = if style.visible {
            style.color
        } else {
            Color::TRANSPARENT
        };
        let mut borders = style.border;
        if !style.visible {
            for border in &mut borders {
                border.color = Some(Color::TRANSPARENT);
            }
        }
        let mut paint = BoxPaint::new(
            background,
            borders,
            edges.border,
            text_color,
            (style.clips_overflow() && (!viewport_scroll || style.contains_paint()))
                || iframe
                || matches!(
                    forms::input(self.document.node(id)),
                    Some(Input::Text | Input::Textarea | Input::Password)
                )
                || style.line_clamp.is_some()
                || (style.legacy_box
                    && style.legacy_box_vertical
                    && style.legacy_line_clamp.is_some()),
        );
        paint.padding = edges.padding;
        paint.gutters = gutters;
        paint.legend = legend;
        paint.native_border = style.native_appearance()
            && style.border.iter().all(|border| {
                matches!(
                    border.style,
                    crate::css::BorderStyle::Inset | crate::css::BorderStyle::Outset
                )
            });
        if paint.clip
            && !style.contains_paint()
            && !viewport_scroll
            && matches!(
                (style.overflow_x, style.overflow_y),
                (Overflow::Clip, Overflow::Visible) | (Overflow::Visible, Overflow::Clip)
            )
        {
            paint.overflow_visible =
                [style.overflow_x, style.overflow_y].map(|value| value == Overflow::Visible);
        }
        paint.table_wrapper = matches!(style.display, Display::Table | Display::InlineTable);
        paint.text_alignment = self.text_alignment(id, &style);
        paint.vertical_writing = style.writing_mode != WritingMode::HorizontalTb;
        if matches!(style.position, Position::Absolute | Position::Fixed)
            && let Some([top, right, bottom, left]) = style.clip_rect
        {
            let x = left.map_or(0.0, |length| length.pixels);
            let y = top.map_or(0.0, |length| length.pixels);
            paint.clip_rect = Some(Rect {
                x,
                y,
                width: (right.map_or(width, |length| length.pixels) - x).max(0.0),
                height: (bottom.map_or(height, |length| length.pixels) - y).max(0.0),
            });
        }
        if let Some(path) = &style.clip_path {
            let shape = path.resolve(width, height);
            let bounds = shape
                .bounds()
                .map_or_else(Rect::default, |[x, y, right, bottom]| Rect {
                    x,
                    y,
                    width: right - x,
                    height: bottom - y,
                });
            if !path.is_rectangle() {
                paint.clip_shape = Some(Arc::new(shape));
            }
            let path = bounds;
            paint.clip_rect = Some(
                paint
                    .clip_rect
                    .map_or(path, |clip| clip.intersection(path).unwrap_or_default()),
            );
        }
        paint.opacity = style.opacity;
        paint.animation.clone_from(&style.paint_animation);
        paint.filters.clone_from(&style.filters);
        paint.backdrop.clone_from(&style.backdrop_filters);
        paint.dark_scrollbar = style.color_scheme.is_dark();
        let depth = style.perspective();
        paint.isolate = style.isolate
            || style.contains_layout()
            || style.announces_stacking()
            || depth.is_some()
            || style.preserves_3d();
        paint.radius = style.radius;
        if paint.clip && (style.clips_overflow() || style.contains_paint()) {
            use crate::css::BackgroundBox;
            let (origin, offset) = style.overflow_clip_margin;
            // CSS Overflow §3.2. A scroll container can only shrink its
            // clipping area. The scrollport and its ranges are unchanged.
            paint.clip_inset = std::array::from_fn(|side| {
                let inset = match origin {
                    BackgroundBox::Border if port => 0.,
                    BackgroundBox::Border => -edges.border[side] - offset,
                    BackgroundBox::Content => edges.padding[side] - offset,
                    _ => -offset,
                };
                if port { inset.max(0.) } else { inset }
            });
        }
        if replaced_content && (iframe || !paint.clip && paint.has_rounded_corners()) {
            paint.clip = true;
            paint.clip_inset = edges.padding;
            paint.overflow_visible = [false; 2];
        }
        paint.background_clip = style.background_color_clip();
        if style.visible {
            paint.gradient = style
                .background_image
                .clone()
                .filter(|_| !style.background_clip_text);
            paint.background_layers = inline::boxes::background_layers(
                &style,
                Some((self.viewport.width, self.viewport.height)),
            );
        }
        if style.mask_image.source.is_some() || style.mask_image.gradient.is_some() {
            paint.mask_image = Some(Box::new(CssImagePaint {
                style: style.mask_image.clone(),
                gradient: style.mask_image.gradient.as_deref().cloned(),
                origin: crate::css::BackgroundBox::Border,
                clip: crate::css::BackgroundBox::Border,
                fixed: None,
                bitmap: None,
            }));
        }
        paint.shadows.clone_from(&style.box_shadows);
        paint.outline = style.outline();
        paint.transform = style
            .individual_transforms()
            .chain(style.transform.iter().copied())
            .collect();
        paint.transform_origin = style.transform_origin;
        paint.transform_origin_z = style.transform_origin_z;
        paint.preserve_3d = style.preserves_3d();
        paint.hides_back = style.hides_back();
        if style.position != Position::Static
            || self.document.node(id).parent.is_some_and(|parent| {
                matches!(
                    self.style(parent).display,
                    Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
                )
            })
        {
            paint.stack_level = style.z_index;
        }
        if matches!(style.position, Position::Fixed | Position::Sticky)
            && paint.stack_level.is_none()
        {
            paint.stack_level = Some(0);
        }
        if style.position == Position::Sticky {
            let ancestors = crate::html::forms::ancestors(self.document, id).collect::<Vec<_>>();
            let containing = ancestors.iter().copied().find(|ancestor| {
                !matches!(
                    self.style(*ancestor).display,
                    Display::Inline | Display::Contents
                )
            });
            let scroller = ancestors.iter().copied().find(|ancestor| {
                self.style(*ancestor).scrolls_content() && Some(*ancestor) != self.viewport_overflow
            });
            paint.sticky = Some(Box::new(geometry::StickyPosition {
                node: id,
                ancestors,
                containing,
                scroller,
                inset: style.inset,
                applied: [0.0; 2],
                top_range: None,
            }));
        }
        // The viewport owns document scrolling. CSSOM measures root overflow
        // from descendant geometry, independently of element scroll offsets.
        paint.scroll_max[0] = horizontal_scroll_max;
        paint.scroll_hidden =
            [style.overflow_x, style.overflow_y].map(|overflow| overflow == Overflow::Hidden);
        if style.visible {
            paint.horizontal_scrollbar = scrollbar;
        }
        paint.scroll_container = port;
        if port {
            if style.overflow_x == Overflow::Clip {
                paint.clipped_extent[0] = right;
            }
            if style.overflow_y == Overflow::Clip {
                paint.clipped_extent[1] = bottom;
            }
        }
        if scrollbox && style.overflow_y.scrollable() {
            let viewport_height = (height - scrollbar).max(edges.vertical());
            // End padding follows the in-flow content, including its final
            // margin. A descendant spilling into that padding (negative
            // margins, transforms, absolute positioning) must not inflate it.
            if !forms::is_html(node, "input") {
                // A transform can move the last in-flow box out of reach.
                // Its original height must not recreate the discarded overflow.
                let mut flow_end = output.height + edges.vertical();
                if output.fragments.iter().any(|child| {
                    matches!(&child.kind, FragmentKind::Box(paint) if !paint.transform.is_empty())
                }) {
                    flow_end = flow_end.min(bottom + edges.padding[2] + edges.border[2]);
                }
                let end = flow_end.max(bottom + edges.border[2]);
                paint.scroll_max[1] = (end - viewport_height).max(0.);
            }
            if classic
                && style.visible
                && (style.overflow_y == Overflow::Scroll
                    || style.overflow_y == Overflow::Auto && paint.scroll_max[1] > 0.5)
                && gutters[usize::from(!bar_left)] > 0.
            {
                paint.vertical_scrollbar_left = Some(bar_left);
            }
        }
        // Perspective belongs to this box but moves its children.
        if let Some(depth) = depth {
            let [x, y] = style.perspective_origin;
            let (x, y) = (x.resolve(width), y.resolve(height));
            for child in &mut output.fragments {
                if let FragmentKind::Box(paint) = &mut child.kind {
                    paint.perspective = Some([depth, x - child.rect.x, y - child.rect.y]);
                }
            }
        }
        self.settle(&mut output.fragments);
        let mut fragment = Fragment {
            node: Some(id),
            generated: None,
            pointer_events: !style.inert() && style.pointer_events && style.visible,
            cursor: style.cursor,
            rect: Rect {
                width,
                height,
                ..Rect::default()
            },
            kind: FragmentKind::Box(paint),
            children: output.fragments.into(),
        };
        self.settle(std::slice::from_mut(&mut fragment));
        if style.position == Position::Relative {
            let x = style.inset[3]
                .resolve(space.width)
                .or_else(|| style.inset[1].resolve(space.width).map(|offset| -offset))
                .unwrap_or(0.0);
            let y = style.inset[0]
                .definite(relative_height)
                .or_else(|| {
                    style.inset[2]
                        .definite(relative_height)
                        .map(|offset| -offset)
                })
                .unwrap_or(0.0);
            fragment.rect = fragment.rect.offset(x, y);
        }
        Some(ElementBox {
            fragment,
            trailing,
            edges,
            natural_height,
        })
    }

    /// Carry an ancestor height past auto-height blocks without giving
    /// the blocks themselves a definite height. Only html and body deduct
    /// their own margins, padding and borders from this fallback.
    fn quirks_heights(
        &self,
        id: NodeId,
        style: &ComputedStyle,
        space: Space,
        edges: Edges,
    ) -> (Option<f64>, Option<f64>) {
        let node = self.document.node(id);
        let html = node.parent == Some(Document::ROOT) && forms::is_html(node, "html");
        let body = forms::is_html(node, "body")
            && node.parent.is_some_and(|p| {
                self.document.node(p).parent == Some(Document::ROOT)
                    && forms::is_html(self.document.node(p), "html")
            });
        let positioned = matches!(style.position, Position::Absolute | Position::Fixed);
        let available = space.height.or(space.quirks_height);
        let fill = (html
            || body && !positioned && style.float == Float::None && block_level(style.display))
            && style.writing_mode == WritingMode::HorizontalTb;
        let minimum = if fill {
            available.map(|height| (height - edges.margin(0) - edges.margin(2)).max(0.0))
        } else {
            None
        };
        let pass = !positioned
            && matches!(
                style.display,
                Display::Block
                    | Display::FlowRoot
                    | Display::InlineBlock
                    | Display::ListItem
                    | Display::Table
                    | Display::InlineTable
            );
        let basis = if !pass {
            None
        } else if let Some(height) = minimum {
            Some((height - edges.vertical()).max(0.0))
        } else {
            available
        };
        (basis, minimum)
    }

    fn control_contents(
        &mut self,
        id: NodeId,
        kind: Input,
        style: &ComputedStyle,
        space: Space,
    ) -> Content {
        let node = self.document.node(id);
        let value = self.forms.value(self.document, id);
        if let Some(label) = self.date_label(id, &value) {
            return self.control_text(id, &label, style, space);
        }
        if value.is_empty() && matches!(kind, Input::Text | Input::Password | Input::Textarea) {
            let placeholder = node.attribute("placeholder").unwrap_or("");
            let placeholder_style = self.placeholders.get(&id).cloned();
            return self.control_text(
                id,
                placeholder,
                placeholder_style.as_deref().unwrap_or(style),
                space,
            );
        }
        let text = match kind {
            Input::Checkbox | Input::Radio | Input::Hidden | Input::File => String::new(),
            Input::Password if !value.is_empty() => "•".repeat(value.chars().take(2048).count()),
            Input::Submit | Input::Other => controls::button_label(node).unwrap_or("").to_owned(),
            _ if value.is_empty() => node.attribute("placeholder").unwrap_or("").to_owned(),
            _ => value.chars().take(2048).collect(),
        };
        self.control_text(id, &text, style, space)
    }

    fn text_alignment(&self, id: NodeId, style: &ComputedStyle) -> TextAlignment {
        self.forms
            .text_alignments
            .get(&id)
            .copied()
            .unwrap_or_else(
                || match style.physical_text_alignment(style.right_to_left) {
                    crate::css::TextAlign::Center => TextAlignment::Center,
                    crate::css::TextAlign::Right => TextAlignment::Right,
                    _ => TextAlignment::Left,
                },
            )
    }

    fn control_text(
        &mut self,
        id: NodeId,
        text: &str,
        style: &ComputedStyle,
        space: Space,
    ) -> Content {
        let mut y = 0.0;
        let mut fragments = Vec::new();
        let active = self.forms.focus == Some(id)
            && matches!(
                forms::input(self.document.node(id)),
                Some(Input::Text | Input::Password | Input::Textarea)
            );
        let (anchor, caret) = if active {
            let len = self.forms.value(self.document, id).chars().count();
            self.forms
                .caret
                .filter(|(node, _, _)| *node == id)
                .map_or((len, len), |(_, a, c)| (a.min(len), c.min(len)))
        } else {
            (0, 0)
        };
        let mut offset = 0;
        for line in text.split('\n').take(30) {
            let start = offset;
            let length = line.chars().count();
            offset += length + 1;
            let line = style.text_transform.transform(line);
            let metrics = self
                .measure
                .measure(&style.font, if line.is_empty() { "M" } else { &line });
            let (baseline, height) = inline::line_metrics(style, metrics);
            if style.visible
                && (active || !line.is_empty())
                && space.height.is_none_or(|height| y < height)
            {
                let remaining = space.width - if line.is_empty() { 0. } else { metrics.advance };
                let mut x = match self.text_alignment(id, style) {
                    TextAlignment::Center => remaining / 2.0,
                    TextAlignment::Right => remaining,
                    TextAlignment::Left => 0.0,
                };
                if active {
                    let mut distance = |n: usize| {
                        let prefix: String = line
                            .chars()
                            .take(n.saturating_sub(start).min(length))
                            .collect();
                        if prefix.is_empty() {
                            0.
                        } else {
                            self.measure.measure(&style.font, &prefix).advance
                        }
                    };
                    let pos = distance(caret);
                    if remaining < 0. {
                        x = (space.width - pos - 2.).min(0.)
                    }
                    let (left, width, color) = if anchor == caret {
                        (pos, 1.5, style.color)
                    } else {
                        let other = distance(anchor);
                        (
                            pos.min(other),
                            (other - pos).abs(),
                            Color(65, 135, 245, 100),
                        )
                    };
                    if (anchor != caret && width > 0.) || (start..offset).contains(&caret) {
                        fragments.push(Fragment {
                            node: Some(id),
                            generated: None,
                            pointer_events: false,
                            cursor: style.cursor,
                            rect: Rect {
                                x: x + left,
                                y,
                                width,
                                height,
                            },
                            kind: FragmentKind::Box(BoxPaint::new(
                                color,
                                style.border,
                                [0.; 4],
                                style.color,
                                false,
                            )),
                            children: Fragments::new(),
                        });
                    }
                }
                if line.is_empty() {
                    y += height;
                    continue;
                }
                fragments.push(Fragment {
                    node: Some(id),
                    generated: None,
                    pointer_events: style.pointer_events,
                    cursor: style.cursor,
                    rect: Rect {
                        x,
                        y,
                        width: metrics.advance,
                        height,
                    },
                    kind: FragmentKind::Text(TextPaint {
                        shadows: style.text_shadows.clone(),
                        background: Color::TRANSPARENT,
                        text: line.clone(),
                        rtl: if style.unicode_bidi == crate::css::UnicodeBidi::Plaintext {
                            unicode_bidi::get_base_direction(line.as_str())
                                == unicode_bidi::Direction::Rtl
                        } else {
                            style.right_to_left
                        },
                        override_direction: false,
                        font: style.font.clone(),
                        color: style.color,
                        gradient: None,
                        baseline,
                        font_bounds: [metrics.ascent, metrics.descent],
                        underline: false,
                        line_through: false,
                        decoration: Default::default(),
                        searchable: false,
                        selectable: false,
                        search_space_before: false,
                    }),
                    children: Fragments::new(),
                });
            }
            y += height;
        }
        Content {
            height: y,
            fragments,
        }
    }

    fn image_dimensions(&self, id: NodeId) -> Option<(f64, f64)> {
        if let Some(size) = self.resources.natural_size(id) {
            return Some(size);
        }
        let selected = crate::browser::picture_sources(self.document, id, self.viewport).next();
        let dimension = |name| {
            let attr = selected
                .and_then(|n| n.attribute(name))
                .or_else(|| self.document.node(id).attribute(name))?;
            let size = crate::html::numbers::dimension(attr)?;
            (!size.percent && size.value > 0.).then(|| size.value.min(100_000.))
        };
        dimension("width").zip(dimension("height"))
    }

    fn replaced_size(
        &self,
        (natural_width, natural_height): (f64, f64),
        natural_ratio: Option<f64>,
        style: &ComputedStyle,
        space: Space,
        force: Override,
        edges: Edges,
    ) -> (f64, Option<f64>) {
        let contained_width = style.contained_size(0);
        let contained_height = style.contained_size(1);
        let natural_width = contained_width.unwrap_or(natural_width);
        let natural_height = contained_height.unwrap_or(natural_height);
        let natural_ratio =
            natural_ratio.filter(|_| contained_width.is_none() && contained_height.is_none());
        let ratio = Ratio::new(style, natural_ratio, edges);
        let frame_x = edges.horizontal();
        let frame_y = edges.vertical();
        let explicit_width = force
            .width
            .or_else(|| box_dimension(style.width, Some(space.width), frame_x, style.box_sizing));
        let explicit_height = force
            .height
            .or_else(|| box_dimension(style.height, space.height, frame_y, style.box_sizing));
        let initial_width = explicit_width.unwrap_or_else(|| {
            let fallback = natural_width + frame_x;
            ratio.map_or(fallback, |ratio| {
                ratio.auto_width(style, edges, space.height, explicit_height, fallback)
            })
        });
        let width = if force.width.is_some() {
            initial_width.max(frame_x)
        } else {
            constrain(
                initial_width,
                style.min_width,
                style.max_width,
                Some(space.width),
                frame_x,
                style.box_sizing,
            )
        };
        let initial_height = explicit_height
            .unwrap_or_else(|| ratio.map_or(natural_height + frame_y, |ratio| ratio.height(width)));
        let height = if force.height.is_some() {
            initial_height.max(frame_y)
        } else {
            constrain(
                initial_height,
                style.min_height,
                style.max_height,
                space.height,
                frame_y,
                style.box_sizing,
            )
        };
        (width, Some(height))
    }

    fn is_canvas_background(&self, id: NodeId, style: &ComputedStyle) -> bool {
        let node = self.document.node(id);
        if node.parent == Some(Document::ROOT) && node.name() == Some("html") {
            return true;
        }
        node.name() == Some("body")
            && node.parent.is_some_and(|parent| {
                let html = self.document.node(parent);
                html.parent == Some(Document::ROOT)
                    && html.name() == Some("html")
                    && self.styles[&parent].background == Color::TRANSPARENT
            })
            && style.background != Color::TRANSPARENT
    }

    fn list_marker(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        edges: Edges,
        text: String,
    ) -> Fragment {
        let metrics = self.measure.measure(&style.font, &text);
        let (baseline, height) = inline::line_metrics(style, metrics);
        Fragment {
            node: Some(id),
            generated: None,
            pointer_events: style.pointer_events,
            cursor: style.cursor,
            rect: Rect {
                x: edges.frame(3) - metrics.advance - style.font.size * 0.35,
                y: edges.frame(0),
                width: metrics.advance,
                height,
            },
            kind: FragmentKind::Text(TextPaint {
                shadows: style.text_shadows.clone(),
                background: Color::TRANSPARENT,
                text,
                rtl: style.right_to_left,
                override_direction: false,
                font: style.font.clone(),
                color: style.color,
                gradient: None,
                baseline,
                font_bounds: [metrics.ascent, metrics.descent],
                underline: false,
                line_through: false,
                decoration: Default::default(),
                searchable: false,
                selectable: false,
                search_space_before: false,
            }),
            children: Fragments::new(),
        }
    }

    fn children(&self, id: NodeId) -> Vec<NodeId> {
        if self.styles.get(&id).is_some_and(|s| s.skips_contents()) {
            return Vec::new();
        }
        let node = self.document.node(id);
        if forms::is_html(node, "details") && node.attribute("open").is_none() {
            return node
                .children
                .iter()
                .copied()
                .find(|&child| forms::is_html(self.document.node(child), "summary"))
                .filter(|child| {
                    self.styles
                        .get(child)
                        .is_some_and(|style| style.display != Display::None)
                })
                .into_iter()
                .collect();
        }
        let mut pending = self
            .document
            .node(id)
            .children
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>();
        let mut children = Vec::new();
        while let Some(child) = pending.pop() {
            if let Some(style) = self.styles.get(&child) {
                match style.display {
                    Display::None => {}
                    Display::Contents if self.document.node(child).name().is_some() => {
                        pending.extend(self.document.node(child).children.iter().rev().copied())
                    }
                    _ => children.push(child),
                }
            }
        }
        children
    }

    /// Whether this element or a block-level descendant asks for a percentage
    /// height. Stretched flex and grid items become the containing block for
    /// those percentages, so they must be laid out again with the definite
    /// cross size once the line or track size is known.
    fn percent_height_subtree(&mut self, id: NodeId) -> bool {
        if let Some(&known) = self.percent_heights.get(&id) {
            return known;
        }
        let mut result = false;
        for child in self.children(id) {
            let style = self.style(child);
            if style.display == Display::None {
                continue;
            }
            let percent_height = match style.height {
                Size::Length(length) => length.percent != 0.0,
                Size::ZeroPercent => true,
                _ => false,
            };
            if percent_height {
                result = true;
                break;
            }
            if block_level(style.display)
                && matches!(style.position, Position::Static)
                && self.percent_height_subtree(child)
            {
                result = true;
                break;
            }
        }
        self.percent_heights.insert(id, result);
        result
    }

    fn flow(
        &mut self,
        id: NodeId,
        space: Space,
        parent: &Rc<ComputedStyle>,
        depth: usize,
        shared: Option<FloatContext<'_>>,
        padding: [f64; 4],
    ) -> Content {
        let mut children = Vec::new();
        for child in self.children(id) {
            self.split_inline_at_blocks(child, depth, &mut children);
        }
        let positioned_padding =
            if parent.position != Position::Static || parent.establishes_containing_block() {
                padding
            } else {
                [0.0; 4]
            };
        self.flow_children(
            id,
            children,
            space,
            parent,
            depth,
            shared,
            positioned_padding,
        )
    }

    fn inline_can_split(&mut self, node: NodeId) -> bool {
        let style = self.style(node);
        self.document.node(node).name().is_some()
            && style.display == Display::Inline
            && matches!(style.position, Position::Static)
            && style.float == Float::None
    }

    fn inline_contains_block(&mut self, node: NodeId, depth: usize) -> bool {
        depth < MAX_LAYOUT_DEPTH
            && self.children(node).iter().any(|&child| {
                let style = self.style(child);
                if matches!(style.position, Position::Absolute | Position::Fixed) {
                    return false;
                }
                style.float != Float::None
                    || block_level(style.display) && self.document.node(child).name().is_some()
                    || self.inline_can_split(child) && self.inline_contains_block(child, depth + 1)
            })
    }

    fn split_inline_at_blocks(&mut self, node: NodeId, depth: usize, output: &mut Vec<NodeId>) {
        // Block children split their inline ancestors into runs. Floats also
        // belong to the surrounding block formatting context.
        if self.inline_can_split(node) && self.inline_contains_block(node, depth) {
            for child in self.children(node) {
                self.split_inline_at_blocks(child, depth + 1, output);
            }
        } else {
            output.push(node);
        }
    }

    /// Whether a block shares its formatting context with its children, so
    /// that nothing but its own border and padding separates their margins.
    fn margins_adjoin(&self, id: NodeId, style: &ComputedStyle) -> bool {
        let node = self.document.node(id);
        matches!(style.display, Display::Block | Display::ListItem)
            && style.float == Float::None
            && !matches!(style.position, Position::Absolute | Position::Fixed)
            && (!style.scrolls_content() || self.viewport_overflow == Some(id))
            && !style.contains_layout()
            && style.column_count.is_none()
            && style.column_width.is_none()
            && node.parent != Some(Document::ROOT)
            && !matches!(
                node.name(),
                Some(
                    "img"
                        | "input"
                        | "iframe"
                        | "video"
                        | "audio"
                        | "canvas"
                        | "embed"
                        | "object"
                        | "select"
                        | "textarea"
                        | "button"
                        | "fieldset"
                        | "svg"
                )
            )
    }

    /// Collect the margins that collapse at the top of a block, before its
    /// contents are laid out. Returns true when the whole block is empty and
    /// its own top and bottom margins collapse through it.
    fn leading_margin(
        &mut self,
        id: NodeId,
        width: f64,
        depth: usize,
        margins: &mut CollapsedMargins,
    ) -> bool {
        let style = self.style(id);
        let edges = Self::edges(&style, width);
        margins.add(edges.margin(0));
        if depth >= MAX_LAYOUT_DEPTH
            || !self.margins_adjoin(id, &style)
            || edges.frame(0) != 0.0
            || style.list_style_position == ListStylePosition::Inside
                && self.marker_text(id, &style).is_some()
        {
            return false;
        }
        let inner = box_dimension(
            style.width,
            Some(width),
            edges.horizontal(),
            style.box_sizing,
        )
        .unwrap_or(width - edges.margin(1) - edges.margin(3))
            - edges.horizontal();
        let mut children = Vec::new();
        for child in self.children(id) {
            self.split_inline_at_blocks(child, depth, &mut children);
        }
        for child in children {
            let child_style = self.style(child);
            let block = self.document.node(child).name().is_some()
                && block_level(child_style.display)
                && child_style.float == Float::None
                && !matches!(child_style.position, Position::Absolute | Position::Fixed);
            let vertical = (child_style.writing_mode == WritingMode::HorizontalTb)
                != (style.writing_mode == WritingMode::HorizontalTb);
            if block {
                if vertical {
                    margins.add(Self::edges(&child_style, inner).margin(0));
                    return false;
                }
                if !self.leading_margin(child, inner.max(0.0), depth + 1, margins) {
                    return false;
                }
            } else if !self.lineless(child, &style, depth) {
                return false;
            }
        }
        let through = style.display == Display::Block
            && style.clear == crate::css::Clear::None
            && edges.frame(2) == 0.0
            && zero_minimum(style.min_height)
            && style.aspect_ratio.preferred(None).is_none()
            && match style.height {
                Size::Auto => true,
                Size::Length(length) => length.pixels == 0.0 && length.percent == 0.0,
                _ => false,
            };
        if through {
            margins.add(edges.margin(2));
        }
        through
    }

    /// Whether inline-level or out-of-flow content produces no line box.
    fn lineless(&self, id: NodeId, parent: &ComputedStyle, depth: usize) -> bool {
        let node = self.document.node(id);
        match &node.kind {
            NodeKind::Text(text) => {
                text.is_empty()
                    || !parent.white_space.preserves_spaces() && text.chars().all(inline::css_space)
            }
            NodeKind::Element { .. } => {
                let style = self.style(id);
                if style.display == Display::None
                    || style.float != Float::None
                    || matches!(style.position, Position::Absolute | Position::Fixed)
                {
                    return true;
                }
                let edges = Self::edges(&style, 0.0);
                depth < MAX_LAYOUT_DEPTH
                    && style.display == Display::Inline
                    && matches!(
                        node.name(),
                        Some("a" | "span" | "b" | "i" | "em" | "strong" | "ins" | "del" | "font")
                    )
                    && edges.horizontal() == 0.0
                    && edges.margin(1) == 0.0
                    && edges.margin(3) == 0.0
                    && self
                        .children(id)
                        .into_iter()
                        .all(|child| self.lineless(child, &style, depth + 1))
            }
            _ => true,
        }
    }

    fn flow_children(
        &mut self,
        id: NodeId,
        children: Vec<NodeId>,
        space: Space,
        parent: &Rc<ComputedStyle>,
        depth: usize,
        mut shared: Option<FloatContext<'_>>,
        positioned_padding: [f64; 4],
    ) -> Content {
        let mut line = inline::Inline::new(space.width, Rc::clone(parent));
        line.omit_strut = self.document.quirks_mode || self.document.limited_quirks_mode;
        let mut origin = [0.0; 2];
        if let Some(context) = shared.as_mut() {
            line.exclusions = std::mem::take(context.exclusions);
            origin = line.exclusions.origin();
            line.exclusions.translate_origin(context.x, context.y);
        }
        if parent.list_style_position == ListStylePosition::Inside
            && let Some(text) = self.marker_text(id, parent)
        {
            let marker_style = self.marker_styles.get(&id).unwrap_or(parent);
            line.marker(id, &text, marker_style, self.measure);
        }
        let mut fragments = Vec::new();
        let mut floated = Vec::new();
        let mut y = 0.0;
        let mut margins = CollapsedMargins::default();
        // Margins above the first content have already moved this block, so
        // they occupy no space inside it.
        let adjoin = shared.as_ref().map_or([false; 2], |context| context.adjoin);
        let mut leading = adjoin[0];
        let source_order = children;
        let mut children = source_order.iter().copied().peekable();
        while let Some(id) = children.next() {
            if !self.step(depth) {
                break;
            }
            let style = self.style(id);
            let node = self.document.node(id);
            line.set_origin(y + margins.offset(leading));
            match &node.kind {
                NodeKind::Text(text) => line.text(
                    id,
                    self.document.display_text(id, text),
                    self.style(node.parent.unwrap_or(Document::ROOT)),
                    self.measure,
                ),
                NodeKind::Element { .. }
                    if matches!(style.position, Position::Absolute | Position::Fixed) =>
                {
                    line.position(id, &style);
                }
                NodeKind::Element { .. } if style.float != Float::None => {
                    if let Some(mut child) = self.element(
                        id,
                        space,
                        Override {
                            shrink_width: true,
                            ..Override::default()
                        },
                        depth + 1,
                    ) {
                        let margin_box = Rect {
                            width: (child.fragment.rect.width
                                + child.edges.margin(1)
                                + child.edges.margin(3))
                            .max(0.0),
                            height: (child.fragment.rect.height
                                + child.edges.margin(0)
                                + child.edges.margin(2))
                            .max(0.0),
                            ..Rect::default()
                        };
                        let placed = line.place_float(margin_box, &style, self.measure);
                        child.fragment.rect = child.fragment.rect.offset(
                            placed.x + child.edges.margin(3),
                            placed.y + child.edges.margin(0),
                        );
                        floated.push(child.fragment);
                    }
                }
                NodeKind::Element { .. } if style.display == Display::TableCell => {
                    let inline = line.take(self.measure);
                    let top = y + margins.offset(leading);
                    push_content(&mut fragments, inline, top, &mut y);
                    margins = CollapsedMargins::default();
                    leading = false;
                    let mut cells = vec![id];
                    while let Some(&sibling) = children.peek() {
                        match &self.document.node(sibling).kind {
                            NodeKind::Text(text) if text.chars().all(inline::css_space) => {
                                children.next();
                            }
                            NodeKind::Element { .. }
                                if self.style(sibling).display == Display::TableCell =>
                            {
                                cells.push(sibling);
                                children.next();
                            }
                            _ => break,
                        }
                    }
                    let row = self.anonymous_table_row(cells, space, parent, depth + 1);
                    push_content(&mut fragments, row, y, &mut y);
                }
                NodeKind::Element { .. } if block_level(style.display) => {
                    let inline = line.take(self.measure);
                    let offset = margins.offset(leading);
                    if inline.height > 0.0 {
                        push_content(&mut fragments, inline, y + offset, &mut y);
                        margins = CollapsedMargins::default();
                        leading = false;
                    } else {
                        append_fragments(&mut fragments, inline.fragments, y + offset);
                    }
                    let through = self.leading_margin(id, space.width, depth + 1, &mut margins);
                    let top = y + margins.offset(leading);
                    let mut top = line.exclusions.clearance(top, style.clear);
                    let share_floats = matches!(style.display, Display::Block | Display::ListItem)
                        && (!style.scrolls_content() || self.viewport_overflow == Some(id))
                        && style.column_count.is_none()
                        && style.column_width.is_none()
                        && (style.writing_mode == WritingMode::HorizontalTb)
                            == (parent.writing_mode == WritingMode::HorizontalTb);
                    // A table wrapper, like a flow root, must avoid adjacent
                    // floats as a whole. If its minimum width cannot fit, retry
                    // below the float instead of painting cells behind it.
                    let (left, available, child) =
                        if matches!(style.display, Display::FlowRoot | Display::Table)
                            || style.contains_layout()
                        {
                            loop {
                                let (left, right) = line.exclusions.bounds(top, 0.0, space.width);
                                let available = (right - left).max(0.0);
                                let child = self.element(
                                    id,
                                    Space {
                                        width: available,
                                        ..space
                                    },
                                    Override::default(),
                                    depth + 1,
                                );
                                if child.as_ref().is_some_and(|child| {
                                    child.fragment.rect.width
                                        + child.edges.margin(1)
                                        + child.edges.margin(3)
                                        > available
                                }) && let Some(next) = line.exclusions.next_bottom(top)
                                {
                                    top = next;
                                } else {
                                    break (left, available, child);
                                }
                            }
                        } else {
                            let shared = share_floats.then_some(FloatContext {
                                exclusions: &mut line.exclusions,
                                parent,
                                paint: (style.position == Position::Static
                                    && !style.clips_overflow()
                                    && style.opacity == 1.0
                                    && !style.establishes_containing_block())
                                .then_some(&mut floated),
                                adjoin: [false; 2],
                                trailing: None,
                                x: 0.0,
                                y: top,
                            });
                            let child = self.element_with_floats(
                                id,
                                space,
                                Override::default(),
                                depth + 1,
                                shared,
                            );
                            (0.0, space.width, child)
                        };
                    if let Some(mut child) = child {
                        let x = left
                            + block_left(child.edges, child.fragment.rect.width, available, parent);
                        child.fragment.rect = child.fragment.rect.offset(x, top);
                        if !through || child.fragment.rect.height != 0.0 {
                            y = top + child.fragment.rect.height;
                            margins = CollapsedMargins::default();
                            leading = false;
                        }
                        margins.add(child.edges.margin(2));
                        margins.merge(&child.trailing);
                        fragments.push(child.fragment);
                    }
                }
                NodeKind::Element { .. } => self.inline_children(id, &mut line, space, depth + 1),
                _ => {}
            }
        }
        let inline = line.take(self.measure);
        // When determining the automatic minimum for a preferred ratio,
        // the final child's collapsible bottom margin is outside the
        // min-content height. It must not inflate the transferred size.
        let omit_trailing_margin = inline.height == 0.0
            && parent.aspect_ratio.preferred(None).is_some()
            && parent.height == Size::Auto
            && parent.display == Display::Block
            && !parent.scrolls_content()
            && Self::edges(parent, space.width).frame(2) == 0.0;
        let offset = margins.offset(leading);
        if inline.height > 0.0 {
            push_content(&mut fragments, inline, y + offset, &mut y);
            margins = CollapsedMargins::default();
        } else {
            append_fragments(&mut fragments, inline.fragments, y + offset);
            if !omit_trailing_margin && !adjoin[1] {
                y += offset;
            }
        }
        if let Some(context) = shared {
            if adjoin[1] && let Some(trailing) = context.trailing {
                *trailing = margins;
            }
            line.exclusions.restore_origin(origin);
            *context.exclusions = line.exclusions;
            if let Some(paint) = context.paint {
                paint.extend(floated.drain(..).map(|mut fragment| {
                    fragment.rect = fragment.rect.offset(context.x, context.y);
                    fragment
                }));
            }
        } else {
            y = line.exclusions.clearance(y, crate::css::Clear::Both);
        }
        // Block boxes span the float's area even when their text wraps around it.
        fragments.extend(floated);
        let mut positioned: Vec<_> = line
            .positioned
            .into_iter()
            .filter_map(|pos| {
                let id = pos.node;
                let style = self.style(id);
                let initial = forms::ancestors(self.document, id).all(|ancestor| {
                    let ancestor = self.style(ancestor);
                    !ancestor.establishes_containing_block()
                        && (style.position == Position::Fixed
                            || ancestor.position == Position::Static)
                });
                let containing_height = if initial {
                    Some(self.viewport.height)
                } else if parent.position != Position::Static
                    || parent.establishes_containing_block()
                {
                    space.height.or_else(|| {
                        let edges = Self::edges(parent, space.width);
                        let minimum = box_dimension(
                            parent.min_height,
                            None,
                            edges.vertical(),
                            parent.box_sizing,
                        )
                        .map_or(0.0, |height| height - edges.vertical());
                        Some(y.max(minimum).max(0.0))
                    })
                } else {
                    space.height
                };
                // Flow coordinates start at the content edge. A positioned box's
                // absolute-position containing block starts at the padding edge.
                let [top, right, bottom, left] = if initial {
                    [0.0; 4]
                } else {
                    positioned_padding
                };
                let containing = Space::new(
                    space.width + left + right,
                    containing_height.map(|height| height + top + bottom),
                );
                let mut child =
                    self.positioned_fragment(id, containing, [pos.x + left, pos.y + top], depth)?;
                if pos.from_right {
                    let edges = Self::edges(&style, containing.width);
                    child.rect.x -= child.rect.width + edges.margin(1) + edges.margin(3);
                }
                child.rect = child.rect.offset(-left, -top);
                Some((style.z_index.unwrap_or(0), child))
            })
            .collect();
        // Out-of-flow boxes are measured after normal flow. Merge positioned
        // siblings back in tree order before sorting by stacking level, so a
        // fixed backdrop cannot cover a later relatively positioned panel.
        if !positioned.is_empty()
            && fragments.iter().any(|fragment| {
                fragment.source().is_some_and(|node| {
                    self.styles.get(&node).is_some_and(|s| {
                        matches!(s.position, Position::Relative | Position::Sticky)
                    })
                })
            })
        {
            let order: HashMap<_, _> = source_order
                .iter()
                .copied()
                .enumerate()
                .map(|(index, node)| (node, index))
                .collect();
            let mut normal = Vec::with_capacity(fragments.len());
            for fragment in fragments {
                if let Some(node) = fragment.source()
                    && let Some(style) = self.styles.get(&node)
                    && matches!(style.position, Position::Relative | Position::Sticky)
                    && matches!(&fragment.kind, FragmentKind::Box(paint) if !paint.inline_box)
                {
                    positioned.push((style.z_index.unwrap_or(0), fragment));
                } else {
                    normal.push(fragment);
                }
            }
            fragments = normal;
            positioned.sort_by_key(|(_, fragment)| {
                fragment
                    .source()
                    .and_then(|node| order.get(&node).copied())
                    .unwrap_or(usize::MAX)
            });
        }
        positioned.sort_by_key(|(z, _)| *z);
        let boundary = positioned.partition_point(|(z, _)| *z < 0);
        let positive = positioned.split_off(boundary);
        if !positioned.is_empty() {
            let mut lower = positioned
                .into_iter()
                .map(|(_, fragment)| fragment)
                .collect::<Vec<_>>();
            lower.append(&mut fragments);
            fragments = lower;
        }
        fragments.extend(positive.into_iter().map(|(_, fragment)| fragment));
        Content {
            fragments,
            height: y.max(0.0),
        }
    }

    fn inline_children(
        &mut self,
        id: NodeId,
        line: &mut inline::Inline,
        space: Space,
        depth: usize,
    ) {
        with_layout_stack(|| self.layout_inline_children(id, line, space, depth));
    }

    #[inline(never)]
    fn layout_inline_children(
        &mut self,
        id: NodeId,
        line: &mut inline::Inline,
        space: Space,
        depth: usize,
    ) {
        if !self.step(depth) {
            return;
        }
        let style = self.style(id);
        if matches!(style.position, Position::Absolute | Position::Fixed) {
            line.position(id, &style);
            return;
        }
        let node = self.document.node(id);
        let name = node.name().unwrap_or("");
        if name == "br" {
            line.line_break(self.measure);
        } else if name == "wbr" {
            line.soft_break();
        } else if style.display == Display::Ruby {
            self.ruby_inline(id, line, space, depth + 1);
        } else if name == "img"
            && self.image_dimensions(id).is_none()
            && ((style.width == Size::Auto && style.height == Size::Auto)
                || ((style.width == Size::Auto || style.height == Size::Auto)
                    && style.aspect_ratio.preferred(None).is_none()))
        {
            // A CSS-sized placeholder must keep its box before src is set,
            // including for scripts that wait for an intersection to load it.
            let alt = self.document.node(id).attribute("alt").unwrap_or("");
            line.text(id, alt, style, self.measure);
        } else if matches!(name, "img" | "canvas")
            || forms::is_html(node, "iframe")
            || svg::is_root(node)
            || matches!(
                style.display,
                Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::InlineTable
            )
            || block_level(style.display)
        {
            if let Some(child) = self.element(
                id,
                space,
                Override {
                    shrink_width: true,
                    ..Override::default()
                },
                depth + 1,
            ) {
                let table_only = style.display == Display::InlineBlock
                    && matches!(child.fragment.children.as_slice(), [only] if only.source().is_some_and(|node| self.style(node).display == Display::Table));
                let own = self.control_baseline(id, &style, &child);
                line.atomic(child, style.vertical_align, table_only, own, self.measure);
            }
        } else {
            let children = self.children(id);
            let edges = Self::edges(&style, space.width);
            let sized = (0..4).any(|side| edges.frame(side) != 0.)
                || edges.margin(1) != 0.
                || edges.margin(3) != 0.;
            if children.is_empty()
                && !sized
                && (node.attribute("id").is_some()
                    || name == "a" && node.attribute("name").is_some())
            {
                line.anchor(id);
            }
            let previous = line.enter_bidi(&style);
            // Text alone defines the area of most elements. Others get a box
            // for their decoration, and to be measured around atomic contents.
            let boxed = !children.is_empty() || sized;
            let boxed = boxed
                && (inline::boxes::decorated(&style, &edges)
                    || children.iter().any(|&child| {
                        let node = self.document.node(child);
                        node.name().is_some()
                            && (matches!(node.name(), Some("img" | "canvas" | "iframe" | "svg"))
                                || !matches!(
                                    self.style(child).display,
                                    Display::Inline | Display::Contents | Display::None
                                ))
                    }));
            if style.white_space == WhiteSpace::NoWrap
                && line.allows_wrapping()
                && !children.is_empty()
            {
                let width = self.intrinsic(id, depth + 1).max;
                line.keep_together(
                    width + edges.horizontal() + edges.margin(1) + edges.margin(3),
                    self.measure,
                );
            }
            if boxed {
                line.open(id, &style, &edges, space.width);
            }
            // The end edges stay on the line of the last word.
            let end = if style.right_to_left { 3 } else { 1 };
            let tail = std::mem::take(&mut line.tail) + edges.margin(end) + edges.frame(end);
            let last = if tail > 0. {
                children.iter().rev().copied().find(|&child| {
                    match &self.document.node(child).kind {
                        NodeKind::Text(text) => !text.chars().all(inline::css_space),
                        _ => !matches!(
                            self.style(child).position,
                            Position::Absolute | Position::Fixed
                        ),
                    }
                })
            } else {
                None
            };
            for child in children {
                match &self.document.node(child).kind {
                    NodeKind::Text(text) if Some(child) == last => line.text_before_padding(
                        child,
                        self.document.display_text(child, text),
                        Rc::clone(&style),
                        tail,
                        self.measure,
                    ),
                    NodeKind::Text(text) => line.text(
                        child,
                        self.document.display_text(child, text),
                        Rc::clone(&style),
                        self.measure,
                    ),
                    NodeKind::Element { .. } => {
                        line.tail = if Some(child) == last { tail } else { 0. };
                        self.inline_children(child, line, space, depth + 1);
                        line.tail = 0.;
                    }
                    _ => {}
                }
            }
            if boxed {
                line.close(self.measure);
            }
            line.leave_bidi(previous);
        }
    }
}

fn push_content(fragments: &mut Vec<Fragment>, content: Content, top: f64, y: &mut f64) {
    append_fragments(fragments, content.fragments, top);
    *y = top + content.height;
}

fn append_fragments(fragments: &mut Vec<Fragment>, children: Vec<Fragment>, top: f64) {
    fragments.extend(children.into_iter().map(|mut fragment| {
        fragment.rect.y += top;
        fragment
    }));
}

#[derive(Default, Clone, Copy)]
struct CollapsedMargins {
    positive: f64,
    negative: f64,
}

impl CollapsedMargins {
    fn add(&mut self, margin: f64) {
        self.positive = self.positive.max(margin);
        self.negative = self.negative.min(margin);
    }

    fn size(&self) -> f64 {
        self.positive + self.negative
    }

    fn offset(&self, escaped: bool) -> f64 {
        if escaped { 0.0 } else { self.size() }
    }

    fn merge(&mut self, other: &Self) {
        self.add(other.positive);
        self.add(other.negative);
    }
}

fn zero_minimum(size: Size) -> bool {
    match size {
        Size::Auto => true,
        Size::Length(length) => length.pixels == 0.0 && length.percent == 0.0,
        _ => false,
    }
}

fn block_left(edges: Edges, width: f64, available: f64, parent: &ComputedStyle) -> f64 {
    use crate::css::TextAlign;
    let left = edges.margin(3);
    let extra = available - width - left - edges.margin(1);
    if extra > 0. {
        // Automatic margins take priority over legacy descendant alignment
        // (<center>, <div align> and table cell alignment).
        match (edges.margin[3], edges.margin[1]) {
            (None, None) => return extra / 2.,
            (None, _) => return extra,
            (_, None) => return left,
            _ => {}
        }
        match parent.text_align {
            TextAlign::WebkitLeft => return left,
            TextAlign::WebkitCenter => return left + extra / 2.,
            TextAlign::WebkitRight => return left + extra,
            _ => {}
        }
    }
    if parent.right_to_left {
        left + extra
    } else {
        left
    }
}

fn block_level(display: Display) -> bool {
    matches!(
        display,
        Display::Block
            | Display::FlowRoot
            | Display::Flex
            | Display::Grid
            | Display::ListItem
            | Display::Table
            | Display::TableRow
            | Display::TableRowGroup
            | Display::TableRowGroupHeader
            | Display::TableRowGroupFooter
    )
}

fn raster_dimensions((width, height): (f64, f64)) -> ((f64, f64), Option<f64>) {
    (
        (width, height),
        (width > 0.0 && height > 0.0).then(|| width / height),
    )
}

fn box_dimension(size: Size, base: Option<f64>, frame: f64, box_sizing: BoxSizing) -> Option<f64> {
    size.definite(base).map(|value| {
        if box_sizing == BoxSizing::Content {
            value.max(0.0) + frame
        } else {
            value.max(frame)
        }
    })
}

fn constrain(
    value: f64,
    min: Size,
    max: Size,
    space: Option<f64>,
    frame: f64,
    sizing: BoxSizing,
) -> f64 {
    value
        .min(box_dimension(max, space, frame, sizing).unwrap_or(f64::INFINITY))
        .max(box_dimension(min, space, frame, sizing).unwrap_or(frame))
}
