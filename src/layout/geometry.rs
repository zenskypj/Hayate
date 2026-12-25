use crate::hash::HashMap;
use std::sync::Arc;

use crate::{
    css::{
        Border, BorderStyle, BoxShadow, Color, Font, Length, LinearGradient, ObjectFit, PaintImage,
        PaintSize, TransformOp,
    },
    html::NodeId,
};

use super::shared::{Fragments, SharedPaint, Step, Trace, edit, edit_where, trace};

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn right(self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(self) -> f64 {
        self.y + self.height
    }
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub(crate) fn offset(mut self, x: f64, y: f64) -> Self {
        self.x += x;
        self.y += y;
        self
    }

    pub(crate) fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right >= x && bottom >= y).then_some(Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    pub(crate) fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TextMetrics {
    pub advance: f64,
    pub ascent: f64,
    pub descent: f64,
}

pub trait TextMeasurer {
    fn measure(&mut self, font: &Font, text: &str) -> TextMetrics;

    /// Changes whenever the same text can measure differently.
    fn revision(&self) -> u64 {
        0
    }

    /// SVG path data of the glyphs, with the start of the baseline at the
    /// origin. None when this measurer has no real fonts.
    fn outline(&mut self, _font: &Font, _text: &str) -> Option<std::rc::Rc<str>> {
        None
    }
}

#[derive(Clone, Debug)]
pub struct Fragment {
    /// The element or text of the document this belongs to.
    pub node: Option<NodeId>,
    /// The generated node behind it, such as `::before` content.
    pub(crate) generated: Option<NodeId>,
    pub(crate) pointer_events: bool,
    pub(crate) cursor: crate::css::Cursor,
    pub rect: Rect,
    pub kind: FragmentKind,
    pub children: Fragments,
}

impl Fragment {
    /// The node in the layout tree, for looking up its style.
    pub(crate) fn source(&self) -> Option<NodeId> {
        self.generated.or(self.node)
    }
}

#[derive(Clone, Debug)]
pub enum FragmentKind {
    // Text runs and images share the fragment vector with boxes. Keep the
    // larger box paint state out of those entries.
    Box(SharedPaint),
    Text(TextPaint),
    Image(ImagePaint),
    TiledBackground(Arc<crate::resources::RasterImage>),
}

#[derive(Clone, Debug)]
pub struct ImagePaint {
    pub(crate) caption: Option<Arc<str>>,
    pub(crate) track_label: Option<Arc<str>>,
    pub(crate) media: Option<crate::html::MediaState>,
    pub image: Arc<crate::resources::RasterImage>,
    pub fit: ObjectFit,
    pub position: [crate::css::Length; 2],
    pub visible: bool,
    pub(crate) selectable: bool,
    /// The elements of inline artwork that can be hit.
    pub(crate) regions: Option<Arc<Vec<super::svg_shapes::Region>>>,
}

#[derive(Clone, Debug)]
pub(crate) struct CssImagePaint {
    pub style: PaintImage,
    pub gradient: Option<LinearGradient>,
    pub origin: crate::css::BackgroundBox,
    pub clip: crate::css::BackgroundBox,
    pub fixed: Option<(f64, f64)>,
    pub bitmap: Option<Arc<crate::resources::RasterImage>>,
}

impl CssImagePaint {
    pub(crate) fn destination(&self, area: Rect, natural: (f64, f64)) -> Rect {
        let (mut width, mut height) = match self.style.size {
            PaintSize::Contain => {
                let fit = fit_rect(area, natural, ObjectFit::Contain);
                (fit.width, fit.height)
            }
            PaintSize::Cover => {
                let fit = fit_rect(area, natural, ObjectFit::Cover);
                (fit.width, fit.height)
            }
            PaintSize::Dimensions([x, y]) => {
                let (width, height) = (x.resolve(area.width), y.resolve(area.height));
                let width = width.unwrap_or_else(|| {
                    height.map_or(natural.0, |height| height * natural.0 / natural.1)
                });
                let height = height.unwrap_or_else(|| width * natural.1 / natural.0);
                (width, height)
            }
        };
        use crate::css::Repeat;
        let [rx, ry] = self.style.repeat;
        if rx == Repeat::Round && width > 0.0 {
            let old = width;
            width = area.width / (area.width / width).round().max(1.0);
            if ry != Repeat::Round
                && matches!(
                    self.style.size,
                    PaintSize::Dimensions([_, crate::css::Size::Auto])
                )
            {
                height *= width / old;
            }
        }
        if ry == Repeat::Round && height > 0.0 {
            let old = height;
            height = area.height / (area.height / height).round().max(1.0);
            if rx != Repeat::Round
                && matches!(
                    self.style.size,
                    PaintSize::Dimensions([crate::css::Size::Auto, _])
                )
            {
                width *= height / old;
            }
        }
        Rect {
            x: area.x + self.style.position[0].resolve(area.width - width),
            y: area.y + self.style.position[1].resolve(area.height - height),
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub(crate) enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BoxPaint {
    pub background: Color,
    pub gradient: Option<LinearGradient>,
    pub shadows: Vec<BoxShadow>,
    #[serde(default)]
    pub(crate) outline: Option<crate::css::Outline>,
    #[serde(skip)]
    pub(crate) animation: Option<Arc<crate::css::PaintAnimation>>,
    pub transform: Vec<TransformOp>,
    pub transform_origin: [Length; 2],
    #[serde(default)]
    pub(crate) transform_origin_z: f64,
    /// Distance and vanishing point set by the parent box, relative to this box.
    #[serde(default)]
    pub(crate) perspective: Option<[f64; 3]>,
    #[serde(default)]
    pub(crate) preserve_3d: bool,
    #[serde(default)]
    pub(crate) hides_back: bool,
    pub opacity: f64,
    pub radius: [[Length; 2]; 4],
    pub border_width: [f64; 4],
    pub border_style: [BorderStyle; 4],
    pub(crate) padding: [f64; 4],
    #[serde(skip)]
    pub(crate) table_wrapper: bool,
    pub(crate) vertical_writing: bool,
    pub(crate) text_alignment: TextAlignment,
    pub border_color: [Color; 4],
    /// A form control's own border: one pixel along the outer edge,
    /// whatever width the border takes up in layout.
    #[serde(default)]
    pub(crate) native_border: bool,
    /// The rendered legend of a fieldset, relative to this box. The top
    /// border runs through its middle and is interrupted behind it.
    #[serde(default)]
    pub(crate) legend: Option<Rect>,
    pub clip: bool,
    #[serde(default)]
    pub(super) clip_inset: [f64; 4],
    #[serde(default)]
    pub(super) overflow_visible: [bool; 2],
    #[serde(default)]
    pub(crate) gutters: [f64; 2],
    pub(crate) clip_rect: Option<Rect>,
    /// A finer clip within `clip_rect`, relative to the border box.
    #[serde(default)]
    pub(crate) clip_shape: Option<Arc<crate::css::ClipShape>>,
    #[serde(skip)]
    pub(crate) scroll_container: bool,
    // A clipped axis still exposes its content size to CSSOM, even
    // though it has no scroll range. Relative to the border-box origin.
    #[serde(skip)]
    pub(crate) clipped_extent: [f64; 2],
    pub(crate) scroll_max: [f64; 2],
    #[serde(default)]
    pub(crate) scroll_hidden: [bool; 2],
    pub(crate) horizontal_scrollbar: f64,
    #[serde(default)]
    pub(crate) vertical_scrollbar_left: Option<bool>,
    pub(crate) dark_scrollbar: bool,
    pub(crate) filters: Vec<crate::css::ColorFilter>,
    #[serde(default)]
    pub(crate) backdrop: Vec<crate::css::ColorFilter>,
    pub(crate) viewport_fixed: bool,
    #[serde(skip)]
    pub(crate) positioned_parent: Option<NodeId>,
    #[serde(skip)]
    pub(crate) generated: bool,
    /// The part of an inline element on one line, painted behind its contents.
    #[serde(skip)]
    pub(crate) inline_box: bool,
    #[serde(skip)]
    pub(crate) scroll_offset: [f64; 2],
    #[serde(skip)]
    pub(super) sticky: Option<Box<StickyPosition>>,
    #[serde(skip)]
    pub(crate) stack_level: Option<i32>,
    #[serde(skip)]
    pub(crate) isolate: bool,
    #[serde(skip)]
    pub(crate) background_layers: Vec<CssImagePaint>,
    #[serde(default)]
    pub(crate) background_clip: crate::css::BackgroundBox,
    #[serde(skip)]
    pub(crate) mask_image: Option<Box<CssImagePaint>>,
}

#[derive(Clone, Debug)]
pub(super) struct StickyPosition {
    pub node: NodeId,
    pub ancestors: Vec<NodeId>,
    pub containing: Option<NodeId>,
    pub scroller: Option<NodeId>,
    pub inset: [crate::css::Size; 4],
    pub applied: [f64; 2],
    // Scroll threshold and containing-block limits for a viewport-sticky top edge.
    pub top_range: Option<[f64; 3]>,
}

impl BoxPaint {
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn sticky_top_range(&self) -> Option<[f64; 4]> {
        let sticky = self.sticky.as_ref()?;
        let [start, min, max] = sticky.top_range?;
        Some([start, min, max, sticky.applied[1]])
    }

    pub(crate) fn sticky_offset(&self) -> Option<[f64; 2]> {
        self.sticky.as_ref().map(|s| s.applied)
    }

    pub(crate) fn embed_in_frame(&mut self) {
        // The child document has its own viewport and node arena.
        self.viewport_fixed = false;
        self.sticky = None;
    }

    pub(crate) fn sampled(&self, time: std::time::Instant) -> Option<Self> {
        let animation = self.animation.as_ref()?;
        let mut sampled = self.clone();
        animation.sample(time, &mut sampled.opacity, &mut sampled.transform);
        Some(sampled)
    }

    pub(crate) fn new(
        background: Color,
        borders: [Border; 4],
        widths: [f64; 4],
        ink: Color,
        clip: bool,
    ) -> SharedPaint {
        SharedPaint::from(Self {
            background,
            gradient: None,
            shadows: Vec::new(),
            outline: None,
            animation: None,
            transform: Vec::new(),
            transform_origin: [Length::percent(0.5), Length::percent(0.5)],
            transform_origin_z: 0.0,
            perspective: None,
            preserve_3d: false,
            hides_back: false,
            opacity: 1.0,
            radius: [[Length::ZERO; 2]; 4],
            border_width: widths,
            border_style: borders.map(|border| border.style),
            padding: [0.0; 4],
            table_wrapper: false,
            vertical_writing: false,
            text_alignment: TextAlignment::Left,
            border_color: borders.map(|border| border.color.unwrap_or(ink)),
            native_border: false,
            legend: None,
            clip,
            clip_inset: [0.; 4],
            overflow_visible: [false; 2],
            gutters: [0.; 2],
            clip_rect: None,
            clip_shape: None,
            scroll_container: false,
            clipped_extent: [0.; 2],
            scroll_max: [0.0; 2],
            scroll_hidden: [false; 2],
            horizontal_scrollbar: 0.0,
            vertical_scrollbar_left: None,
            dark_scrollbar: false,
            filters: Vec::new(),
            backdrop: Vec::new(),
            viewport_fixed: false,
            positioned_parent: None,
            generated: false,
            inline_box: false,
            scroll_offset: [0.0; 2],
            sticky: None,
            stack_level: None,
            isolate: false,
            background_layers: Vec::new(),
            background_clip: crate::css::BackgroundBox::Border,
            mask_image: None,
        })
    }

    pub(crate) fn user_scroll_max(&self) -> [f64; 2] {
        [0, 1].map(|axis| {
            if self.scroll_hidden[axis] {
                0.
            } else {
                self.scroll_max[axis]
            }
        })
    }

    pub(crate) fn scrollport(&self, rect: Rect) -> Rect {
        let [top, right, bottom, left] = self.border_width;
        let [start, end] = self.gutters;
        Rect {
            x: rect.x + left + start,
            y: rect.y + top,
            width: (rect.width - left - right - start - end).max(0.),
            height: (rect.height - top - bottom - self.horizontal_scrollbar).max(0.),
        }
    }

    pub(crate) fn overflow_clip(&self, rect: Rect) -> Rect {
        let mut clip = self.scrollport(rect);
        let [top, right, bottom, left] = self.clip_inset;
        clip.x += left;
        clip.y += top;
        clip.width = (clip.width - left - right).max(0.);
        clip.height = (clip.height - top - bottom).max(0.);
        // Keep the unclipped axis finite for Cairo and Android Canvas.
        const LIMIT: f64 = 1_000_000.;
        if self.overflow_visible[0] {
            clip.x = -LIMIT;
            clip.width = 2. * LIMIT;
        }
        if self.overflow_visible[1] {
            clip.y = -LIMIT;
            clip.height = 2. * LIMIT;
        }
        clip
    }

    pub(crate) fn horizontal_bar(&self, rect: Rect) -> Option<(Rect, Rect)> {
        let [top, _, bottom, _] = self.border_width;
        let height = self
            .horizontal_scrollbar
            .min((rect.height - top - bottom).max(0.0));
        let port = self.scrollport(rect);
        let width = port.width;
        if height <= 0.0 || width <= 0.0 {
            return None;
        }
        let track = Rect {
            x: port.x,
            y: rect.bottom() - bottom - height,
            width,
            height,
        };
        let maximum = self.scroll_max[0];
        let thumb_width = (width * width / (width + maximum)).max(18.0).min(width);
        let fraction = if maximum > 0.0 {
            (self.scroll_offset[0] / maximum).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb = Rect {
            x: track.x + fraction * (width - thumb_width),
            width: thumb_width,
            ..track
        };
        Some((track, thumb))
    }
}

pub(crate) struct ScrollbarHit {
    pub(crate) node: NodeId,
    pub(crate) track: Rect,
    pub(crate) thumb: Rect,
    pub(crate) x: f64,
}

enum Hit<'a> {
    Content(NodeId, [f64; 2], &'a Fragment),
    Scrollbar(ScrollbarHit),
}

// Backgrounds, text and hit-testing use parent-relative fragments. Rebase
// viewport insets once the origins of the containing flow boxes are known.
pub(super) fn apply_viewport_positions(
    fragments: &mut [Fragment],
    positions: &HashMap<NodeId, [Option<f64>; 2]>,
) {
    if positions.is_empty() {
        return;
    }
    let position = |fragment: &Fragment| {
        fragment
            .source()
            .filter(|_| matches!(fragment.kind, FragmentKind::Box(_)))
            .and_then(|node| positions.get(&node))
    };
    edit_where(
        fragments,
        |fragment| position(fragment).is_some(),
        |fragment, [x, y]| {
            let Some(&[left, top]) = position(fragment) else {
                return;
            };
            if let Some(left) = left {
                fragment.rect.x = left - x;
            }
            if let Some(top) = top {
                fragment.rect.y = top - y;
            }
        },
    );
}

// A positioned descendant with an explicit z-index participates in
// its nearest stacking context, even when intermediate flow boxes are painted
// before a sibling. Keep paint and hit testing in the same order.
pub(super) fn order_positioned_layers(fragments: &mut Vec<Fragment>) {
    let layers = trace(fragments, &|fragment| {
        matches!(&fragment.kind, FragmentKind::Box(paint)
            if paint.stack_level.is_some_and(|level| level != 0 || paint.sticky.is_some()))
    });
    order_layers(fragments, layers);
}

fn order_layers(fragments: &mut Vec<Fragment>, steps: Trace) {
    // Contexts without such descendants are in order already.
    let Some(steps) = steps else { return };
    let mut layers = Vec::new();
    collect_positioned_layers(fragments, steps, &mut layers, 0.0, 0.0);
    append_positioned_layers(fragments, layers);
}

fn collect_positioned_layers(
    fragments: &mut Vec<Fragment>,
    steps: Vec<Step>,
    layers: &mut Vec<(i32, Fragment)>,
    x: f64,
    y: f64,
) {
    let mut normal = Vec::with_capacity(fragments.len());
    for (mut fragment, step) in fragments.drain(..).zip(steps) {
        let FragmentKind::Box(paint) = &fragment.kind else {
            normal.push(fragment);
            continue;
        };
        let level = paint.stack_level;
        if let Some(inside) = step.inside {
            if level.is_some()
                || paint.isolate
                || paint.opacity < 1.0
                || !paint.transform.is_empty()
                || paint.mask_image.is_some()
                || paint.clip
                || paint.clip_rect.is_some()
                || !paint.filters.is_empty()
                || !paint.backdrop.is_empty()
            {
                order_layers(&mut fragment.children, Some(inside));
            } else {
                collect_positioned_layers(
                    &mut fragment.children,
                    inside,
                    layers,
                    x + fragment.rect.x,
                    y + fragment.rect.y,
                );
            }
        }
        if step.wanted {
            fragment.rect = fragment.rect.offset(x, y);
            layers.push((level.unwrap_or(0), fragment));
        } else {
            normal.push(fragment);
        }
    }
    *fragments = normal;
}

fn append_positioned_layers(fragments: &mut Vec<Fragment>, mut layers: Vec<(i32, Fragment)>) {
    layers.sort_by_key(|(level, _)| *level);
    let boundary = layers.partition_point(|(level, _)| *level < 0);
    if boundary != 0 {
        let positive = layers.split_off(boundary);
        let mut ordered = layers
            .into_iter()
            .map(|(_, fragment)| fragment)
            .collect::<Vec<_>>();
        ordered.append(fragments);
        *fragments = ordered;
        layers = positive;
    }
    fragments.extend(layers.into_iter().map(|(_, fragment)| fragment));
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TextPaint {
    #[serde(default)]
    pub(crate) rtl: bool,
    #[serde(default)]
    pub(crate) override_direction: bool,
    pub text: String,
    pub font: Font,
    pub color: Color,
    pub(crate) gradient: Option<Arc<LinearGradient>>,
    #[serde(default)]
    pub(crate) shadows: Option<Arc<Vec<crate::css::InkShadow>>>,
    pub(crate) background: Color,
    pub baseline: f64,
    #[serde(skip)]
    pub(crate) font_bounds: [f64; 2],
    pub underline: bool,
    pub line_through: bool,
    #[serde(default)]
    pub(crate) decoration: crate::css::Decoration,
    pub(crate) searchable: bool,
    pub(crate) selectable: bool,
    pub(crate) search_space_before: bool,
}

#[derive(Clone, Debug)]
pub struct LayoutPage {
    pub(crate) viewport_scroll: super::ViewportScroll,
    pub container: Rect,
    pub background: Color,
    pub fragments: Vec<Fragment>,
    pub(crate) grid_tracks: crate::hash::HashMap<NodeId, [crate::layout::UsedGridAxis; 2]>,
}

pub(crate) struct IntersectionBox {
    pub rect: Rect,
    pub clip: Option<Rect>,
    pub scrollable: bool,
    pub opaque: bool,
}

impl LayoutPage {
    /// Apply sticky placement to the shared fragment tree, so rendering,
    /// selection and pointer coordinates all see exactly the same offsets.
    pub(super) fn update_sticky(
        &mut self,
        viewport: crate::css::Viewport,
        scroll: [f64; 2],
    ) -> bool {
        let mut previous = HashMap::default();
        let mut needed = crate::hash::HashSet::default();
        let is_sticky = |fragment: &Fragment| matches!(&fragment.kind, FragmentKind::Box(paint) if paint.sticky.is_some());
        edit_where(&mut self.fragments, is_sticky, |fragment, _| {
            if let FragmentKind::Box(paint) = &mut fragment.kind
                && let Some(sticky) = &mut paint.sticky
            {
                fragment.rect.x -= sticky.applied[0];
                fragment.rect.y -= sticky.applied[1];
                previous.insert(sticky.node, sticky.applied);
                needed.extend(sticky.containing);
                needed.extend(sticky.scroller);
                sticky.applied = [0.0; 2];
            }
        });
        // Only retain geometry referenced by sticky boxes. A long document
        // often has thousands of boxes and a single sticky header.
        let mut boxes = HashMap::default();
        let mut sticky = Vec::new();
        for (rect, fragment) in self.fragments() {
            if let FragmentKind::Box(paint) = &fragment.kind {
                if let Some(node) = fragment.node
                    && !paint.generated
                    && needed.contains(&node)
                {
                    boxes.insert(node, (rect, paint.border_width));
                }
                if let Some(position) = &paint.sticky {
                    sticky.push((rect, position.clone()));
                }
            }
        }
        let mut ranges = HashMap::default();
        sticky.sort_by_key(|(_, position)| position.ancestors.len());
        let mut offsets: HashMap<NodeId, [f64; 2]> = HashMap::default();
        // Use DOM ancestry even when z-index moved a fragment to a different
        // paint layer. Ancestor sticky movement is accounted for only once.
        for (rect, position) in &sticky {
            let offset_to = |ancestor: Option<NodeId>| {
                let mut result = [0.0; 2];
                let mut include = ancestor.is_none();
                for parent in &position.ancestors {
                    if Some(*parent) == ancestor {
                        include = true;
                    }
                    if include && let Some(offset) = offsets.get(parent) {
                        result[0] += offset[0];
                        result[1] += offset[1];
                    }
                }
                result
            };
            let inherited = offset_to(None);
            let normal = rect.offset(inherited[0], inherited[1]);
            let scrollport = position
                .scroller
                .and_then(|id| {
                    boxes.get(&id).map(|(rect, borders)| {
                        let delta = offset_to(Some(id));
                        Rect {
                            x: rect.x + borders[3] + delta[0],
                            y: rect.y + borders[0] + delta[1],
                            width: (rect.width - borders[1] - borders[3]).max(0.0),
                            height: (rect.height - borders[0] - borders[2]).max(0.0),
                        }
                    })
                })
                .unwrap_or(Rect {
                    x: scroll[0],
                    y: scroll[1],
                    width: viewport.width,
                    height: viewport.height,
                });
            let containing = position
                .containing
                .and_then(|id| {
                    boxes.get(&id).map(|(rect, borders)| {
                        let delta = offset_to(Some(id));
                        Rect {
                            x: rect.x + borders[3] + delta[0],
                            y: rect.y + borders[0] + delta[1],
                            width: (rect.width - borders[1] - borders[3]).max(0.0),
                            height: (rect.height - borders[0] - borders[2]).max(0.0),
                        }
                    })
                })
                .unwrap_or(self.container);
            let axis = |normal: f64,
                        size: f64,
                        port_start: f64,
                        port_size: f64,
                        bound_start: f64,
                        bound_size: f64,
                        start: crate::css::Size,
                        end: crate::css::Size| {
                let start = start.resolve(port_size);
                let end = end.resolve(port_size);
                if start.is_none() && end.is_none() {
                    return 0.0;
                }
                let mut target = normal;
                if let Some(end) = end {
                    target = target.min(port_start + port_size - end - size);
                }
                // When the sticky box is bigger than the view rectangle,
                // reduce the end inset; the start edge takes precedence.
                if let Some(start) = start {
                    target = target.max(port_start + start);
                }
                target = target
                    .max(bound_start)
                    .min((bound_start + bound_size - size).max(bound_start));
                target - normal
            };
            if position.scroller.is_none()
                && !position
                    .ancestors
                    .iter()
                    .any(|id| previous.contains_key(id))
                && let Some(top) = position.inset[0].resolve(scrollport.height)
                && position.inset[1..]
                    .iter()
                    .all(|v| *v == crate::css::Size::Auto)
            {
                let min = containing.y - normal.y;
                let max = (containing.bottom() - normal.bottom()).max(min);
                let start = normal.y - top;
                let min = 0f64.clamp(min, max);
                ranges.insert(position.node, [start, min, max]);
                offsets.insert(position.node, [0., (scroll[1] - start).clamp(min, max)]);
                continue;
            }
            offsets.insert(
                position.node,
                [
                    axis(
                        normal.x,
                        normal.width,
                        scrollport.x,
                        scrollport.width,
                        containing.x,
                        containing.width,
                        position.inset[3],
                        position.inset[1],
                    ),
                    axis(
                        normal.y,
                        normal.height,
                        scrollport.y,
                        scrollport.height,
                        containing.y,
                        containing.height,
                        position.inset[0],
                        position.inset[2],
                    ),
                ],
            );
        }
        let changed = offsets
            .iter()
            .any(|(node, offset)| previous.get(node) != Some(offset));
        edit_where(&mut self.fragments, is_sticky, |fragment, _| {
            if let FragmentKind::Box(paint) = &mut fragment.kind
                && let Some(sticky) = &mut paint.sticky
                && let Some(offset) = offsets.get(&sticky.node)
            {
                fragment.rect = fragment.rect.offset(offset[0], offset[1]);
                sticky.applied = *offset;
                sticky.top_range = ranges.get(&sticky.node).copied();
            }
        });
        changed
    }

    pub(crate) fn intersection_boxes(
        &self,
        document: &crate::html::Document,
    ) -> crate::hash::HashMap<NodeId, IntersectionBox> {
        let mut boxes = crate::hash::HashMap::<NodeId, IntersectionBox>::default();
        let mut inline = crate::hash::HashMap::<NodeId, IntersectionBox>::default();
        let mut pending = self
            .fragments
            .iter()
            .rev()
            .map(|fragment| (0.0, 0.0, Affine::IDENTITY, true, fragment))
            .collect::<Vec<_>>();
        while let Some((x, y, inherited, inherited_opaque, fragment)) = pending.pop() {
            let rect = fragment.rect.offset(x, y);
            let mut matrix = inherited;
            let mut opaque = inherited_opaque;
            if let FragmentKind::Box(paint) = &fragment.kind {
                if !paint.transform.is_empty() {
                    matrix = inherited.multiply(box_matrix(rect, paint));
                }
                opaque &= paint.opacity >= 1.0 && paint.transform.is_empty();
                if let Some(node) = fragment.node.filter(|_| !paint.generated) {
                    let clip = paint.clip.then(|| paint.overflow_clip(rect));
                    let clip = match (
                        clip,
                        paint.clip_rect.map(|clip| clip.offset(rect.x, rect.y)),
                    ) {
                        (Some(first), Some(second)) => {
                            Some(first.intersection(second).unwrap_or_default())
                        }
                        (first, second) => first.or(second),
                    };
                    let rect = matrix.bounds(rect);
                    boxes
                        .entry(node)
                        .and_modify(|entry| {
                            entry.rect = entry.rect.union(rect);
                        })
                        .or_insert(IntersectionBox {
                            rect,
                            clip: clip.map(|clip| matrix.bounds(clip)),
                            scrollable: paint.scroll_max != [0.0; 2],
                            opaque,
                        });
                }
            } else if matches!(
                &fragment.kind,
                FragmentKind::Text(_) | FragmentKind::Image(_)
            ) && let Some(node) = fragment.node
            {
                let mut candidate = Some(node);
                let rect = matrix.bounds(rect);
                while let Some(node) = candidate.filter(|node| !boxes.contains_key(node)) {
                    if document.node(node).name().is_some() {
                        inline
                            .entry(node)
                            .and_modify(|entry| {
                                entry.rect = entry.rect.union(rect);
                            })
                            .or_insert(IntersectionBox {
                                rect,
                                clip: None,
                                scrollable: false,
                                opaque,
                            });
                    }
                    candidate = document.dom_parent(node);
                }
            }
            pending.extend(
                fragment
                    .children
                    .iter()
                    .rev()
                    .map(|child| (rect.x, rect.y, matrix, opaque, child)),
            );
        }
        for (node, geometry) in inline {
            boxes.entry(node).or_insert(geometry);
        }
        boxes
    }

    pub(crate) fn resolve_paint_images(
        &mut self,
        mut resolve: impl FnMut(&str, bool) -> Option<Arc<crate::resources::RasterImage>>,
    ) {
        // Look first and write later, so boxes whose images are in place
        // stay shared. Images start loading in document order.
        let resolve = std::cell::RefCell::new(&mut resolve);
        let found = std::cell::RefCell::new(std::collections::VecDeque::new());
        let wanted = |fragment: &Fragment| {
            let FragmentKind::Box(paint) = &fragment.kind else {
                return false;
            };
            if paint.opacity <= 0.0 {
                return false;
            }
            let mut changed = false;
            let mut find = |layer: &CssImagePaint, mask| {
                let bitmap = match &layer.style.source {
                    Some(source) => (resolve.borrow_mut())(source, mask),
                    None => layer.bitmap.clone(),
                };
                changed |=
                    bitmap.as_ref().map(Arc::as_ptr) != layer.bitmap.as_ref().map(Arc::as_ptr);
                bitmap
            };
            let layers = paint
                .background_layers
                .iter()
                .map(|layer| find(layer, false))
                .collect::<Vec<_>>();
            let mask = paint
                .mask_image
                .as_ref()
                .and_then(|layer| find(layer, true));
            if changed {
                found.borrow_mut().push_back((layers, mask));
            }
            changed
        };
        let places = trace(&self.fragments, &wanted);
        edit(&mut self.fragments, &places, [0.; 2], &mut |fragment, _| {
            if let FragmentKind::Box(paint) = &mut fragment.kind
                && let Some((layers, mask)) = found.borrow_mut().pop_front()
            {
                for (layer, bitmap) in paint.background_layers.iter_mut().zip(layers) {
                    layer.bitmap = bitmap;
                }
                if let Some(layer) = &mut paint.mask_image {
                    layer.bitmap = mask;
                }
            }
        });
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn replace_video_frame(
        &mut self,
        node: NodeId,
        doc: &crate::html::Document,
    ) -> bool {
        let shows = |fragment: &Fragment| {
            fragment.node == Some(node) && matches!(fragment.kind, FragmentKind::Image(_))
        };
        let image = doc.canvas_images.get(&node);
        if let Some(image) = image
            && self.fragments().any(|(_, fragment)| {
                shows(fragment)
                    && matches!(&fragment.kind, FragmentKind::Image(paint)
                        if paint.image.width != image.width || paint.image.height != image.height)
            })
        {
            return false;
        }
        let mut replaced = false;
        edit_where(&mut self.fragments, shows, |fragment, _| {
            let FragmentKind::Image(paint) = &mut fragment.kind else {
                return;
            };
            if let Some(image) = image {
                paint.image = Arc::clone(image);
            }
            paint.caption = doc.media_caption(node);
            paint.track_label = doc.track_label(node);
            if paint.media.is_some() {
                paint.media = Some(doc.media_state(node));
            }
            replaced = true;
        });
        replaced
    }

    pub fn fragments(&self) -> impl Iterator<Item = (Rect, &Fragment)> {
        self.fragments_skipping(|_| false)
    }

    /// Skip entire subtrees, including descendants with their own positioning.
    pub(super) fn fragments_skipping(
        &self,
        skip: impl Fn(&Fragment) -> bool,
    ) -> impl Iterator<Item = (Rect, &Fragment)> {
        let mut pending = self
            .fragments
            .iter()
            .rev()
            .map(|fragment| (0.0, 0.0, fragment))
            .collect::<Vec<_>>();
        std::iter::from_fn(move || {
            let (x, y, fragment) = loop {
                let next = pending.pop()?;
                if !skip(next.2) {
                    break next;
                }
            };
            let rect = fragment.rect.offset(x, y);
            pending.extend(
                fragment
                    .children
                    .iter()
                    .rev()
                    .map(|child| (rect.x, rect.y, child)),
            );
            Some((rect, fragment))
        })
    }

    pub fn box_rect(&self, node: NodeId) -> Option<Rect> {
        self.box_data(node).map(|(rect, _)| rect)
    }

    pub(crate) fn box_data(&self, node: NodeId) -> Option<(Rect, &BoxPaint)> {
        self.fragments().find_map(|(rect, fragment)| {
            if fragment.node == Some(node)
                && let FragmentKind::Box(paint) = &fragment.kind
                && !paint.generated
            {
                Some((rect, paint.as_ref()))
            } else {
                None
            }
        })
    }

    pub fn node_at(&self, x: f64, y: f64) -> Option<NodeId> {
        self.node_hit_at(x, y).map(|(node, _)| node)
    }

    pub(crate) fn nodes_at(&self, x: f64, y: f64) -> Vec<NodeId> {
        let mut nodes = Vec::new();
        hit_in(&self.fragments, x, y, None, Some(&mut nodes));
        nodes
    }

    pub(crate) fn node_hit_at(&self, x: f64, y: f64) -> Option<(NodeId, [f64; 2])> {
        self.content_hit_at(x, y).map(|(id, point, _)| (id, point))
    }

    pub(crate) fn content_at(&self, x: f64, y: f64) -> Option<(NodeId, &Fragment)> {
        self.content_hit_at(x, y)
            .map(|(id, _, fragment)| (id, fragment))
    }

    /// Coordinates relative to the hit fragment, with ancestor transforms undone.
    pub(crate) fn content_hit_at(&self, x: f64, y: f64) -> Option<(NodeId, [f64; 2], &Fragment)> {
        match hit(&self.fragments, x, y)? {
            Hit::Content(id, point, fragment) => Some((id, point, fragment)),
            Hit::Scrollbar(_) => None,
        }
    }

    pub(crate) fn scrollbar_at(&self, x: f64, y: f64) -> Option<ScrollbarHit> {
        match hit(&self.fragments, x, y)? {
            Hit::Scrollbar(hit) => Some(hit),
            Hit::Content(..) => None,
        }
    }

    pub(crate) fn scroll_regions(&self) -> impl Iterator<Item = (NodeId, [f64; 2])> + '_ {
        self.scroll_limits(true)
    }

    /// Where boxes with their own scrolling appear on the page, after
    /// transforms, and the axes a user can scroll.
    pub(crate) fn scroll_areas(&self) -> Vec<(Rect, [bool; 2])> {
        let mut areas = Vec::new();
        let mut pending = self
            .fragments
            .iter()
            .rev()
            .map(|fragment| (0.0, 0.0, Affine::IDENTITY, fragment))
            .collect::<Vec<_>>();
        while let Some((x, y, mut matrix, fragment)) = pending.pop() {
            let rect = fragment.rect.offset(x, y);
            if let FragmentKind::Box(paint) = &fragment.kind {
                if !paint.transform.is_empty() {
                    matrix = matrix.multiply(box_matrix(rect, paint));
                }
                let axes = paint.user_scroll_max().map(|maximum| maximum > 0.0);
                if axes != [false; 2] {
                    areas.push((matrix.bounds(rect), axes));
                }
            }
            pending.extend(
                fragment
                    .children
                    .iter()
                    .rev()
                    .map(|child| (rect.x, rect.y, matrix, child)),
            );
        }
        areas
    }

    pub(crate) fn scroll_limits(
        &self,
        user: bool,
    ) -> impl Iterator<Item = (NodeId, [f64; 2])> + '_ {
        self.fragments().filter_map(move |(_, fragment)| {
            let FragmentKind::Box(paint) = &fragment.kind else {
                return None;
            };
            let maximum = if user {
                paint.user_scroll_max()
            } else {
                paint.scroll_max
            };
            fragment
                .node
                .filter(|_| maximum != [0.0; 2])
                .map(|node| (node, maximum))
        })
    }

    pub(crate) fn offset_scroll_contents(
        &mut self,
        offset_for: impl Fn(NodeId) -> Option<[f64; 2]>,
    ) {
        let offset = |fragment: &Fragment| {
            let FragmentKind::Box(paint) = &fragment.kind else {
                return None;
            };
            fragment
                .node
                .and_then(&offset_for)
                .filter(|offset| paint.scroll_max != [0.0; 2] && *offset != [0.0; 2])
        };
        edit_where(
            &mut self.fragments,
            |fragment| offset(fragment).is_some(),
            |fragment, _| {
                let Some(offset) = offset(fragment) else {
                    return;
                };
                if let FragmentKind::Box(paint) = &mut fragment.kind {
                    paint.scroll_offset[0] += offset[0];
                    paint.scroll_offset[1] += offset[1];
                }
                for child in &mut fragment.children {
                    child.rect.x -= offset[0];
                    child.rect.y -= offset[1];
                }
            },
        );
    }
}

fn hit(fragments: &[Fragment], x: f64, y: f64) -> Option<Hit<'_>> {
    hit_in(fragments, x, y, None, None)
}

// The public hit test and CSSOM View share transforms, clips, stacking and
// pointer-events. With an output list, visit underlying boxes in paint order.
fn hit_in<'a>(
    fragments: &'a [Fragment],
    x: f64,
    y: f64,
    space: Option<super::space::Mat4>,
    mut nodes: Option<&mut Vec<NodeId>>,
) -> Option<Hit<'a>> {
    // With `space`, a matrix from here to the plane of the page, the point is
    // on that plane, and the boxes stand at different depths.
    let order = space.map(|space| {
        super::space::depth_order(Rect::default(), fragments, [0.0; 2], space)
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
    });
    let count = order.as_ref().map_or(fragments.len(), Vec::len);
    for index in (0..count).rev() {
        let fragment = &fragments[order.as_ref().map_or(index, |order| order[index])];
        let mut inner = None;
        let (local_x, local_y, inside) = match &fragment.kind {
            FragmentKind::Box(paint)
                if !paint.transform.is_empty()
                    || paint.animation.is_some()
                    || space.is_some()
                    || paint.preserve_3d
                    || paint.hides_back =>
            {
                let sampled = paint
                    .animation
                    .as_ref()
                    .and_then(|_| paint.sampled(std::time::Instant::now()));
                let pose = sampled.as_ref().unwrap_or(paint);
                let point = if let Some(map) = super::space::placed(fragment.rect, pose, space) {
                    inner = pose.preserve_3d.then_some(map);
                    let turned = pose.hides_back && map.shows_back();
                    if turned && inner.is_none() {
                        continue;
                    }
                    {
                        let map = map.flatten();
                        map.inverse()
                            .and_then(|back| back.apply_any(x, y))
                            .filter(|&(x, y)| !turned && map.apply(x, y).is_some())
                    }
                } else {
                    box_matrix(fragment.rect, pose)
                        .inverse()
                        .map(|inverse| inverse.apply(x, y))
                };
                let (px, py) = match point {
                    Some(point) => point,
                    // The children of a hidden plane can still be visible.
                    None if inner.is_some() => (f64::NAN, f64::NAN),
                    None => continue,
                };
                let local_x = px - fragment.rect.x;
                let local_y = py - fragment.rect.y;
                let inside = local_x >= 0.0
                    && local_y >= 0.0
                    && local_x < fragment.rect.width
                    && local_y < fragment.rect.height;
                (local_x, local_y, inside)
            }
            _ => (
                x - fragment.rect.x,
                y - fragment.rect.y,
                fragment.rect.contains(x, y),
            ),
        };
        if matches!(&fragment.kind, FragmentKind::Box(paint)
            if paint.clip_rect.is_some_and(|clip| !clip.contains(local_x, local_y))
                || paint.clip_shape.as_ref().is_some_and(|clip| !clip.contains(local_x, local_y)))
        {
            continue;
        }
        let local = Rect {
            x: 0.,
            y: 0.,
            ..fragment.rect
        };
        let mut inside = inside;
        let mut clipped = false;
        if let FragmentKind::Box(paint) = &fragment.kind {
            let rounded = paint.has_rounded_corners();
            if rounded && inside {
                inside = super::borders::inside_corners(
                    local,
                    super::borders::corner_radii(local, paint.radius),
                    local_x,
                    local_y,
                );
            }
            if paint.clip {
                let clip = paint.overflow_clip(local);
                clipped = !clip.contains(local_x, local_y)
                    || rounded
                        && !super::borders::inside_corners(
                            clip,
                            paint.clip_radii(local, clip),
                            local_x,
                            local_y,
                        );
            }
        }
        if inside
            && fragment.pointer_events
            && let Some(node) = fragment.node
            && let FragmentKind::Box(paint) = &fragment.kind
            && paint.opacity > 0.0
            && let Some((track, thumb)) =
                paint.horizontal_bar(fragment.rect.offset(-fragment.rect.x, -fragment.rect.y))
            && track.contains(local_x, local_y)
        {
            if let Some(output) = nodes.as_deref_mut() {
                output.push(node);
                continue;
            }
            return Some(Hit::Scrollbar(ScrollbarHit {
                node,
                track,
                thumb,
                x: local_x,
            }));
        }
        if !clipped
            && let Some(node) = match inner {
                Some(space) => {
                    let local =
                        super::space::Mat4::translate(fragment.rect.x, fragment.rect.y, 0.0);
                    hit_in(
                        &fragment.children,
                        x,
                        y,
                        Some(space.multiply(local)),
                        nodes.as_deref_mut(),
                    )
                }
                None => hit_in(
                    &fragment.children,
                    local_x,
                    local_y,
                    None,
                    nodes.as_deref_mut(),
                ),
            }
        {
            return Some(node);
        }
        if inside
            && fragment.pointer_events
            && let Some(node) = fragment.node
        {
            let part = match &fragment.kind {
                FragmentKind::Image(ImagePaint {
                    regions: Some(regions),
                    ..
                }) => super::svg_shapes::hit(regions, local_x, local_y),
                _ => None,
            };
            if let Some(output) = nodes.as_deref_mut() {
                output.extend(part);
                output.push(node);
            } else {
                let node = part.unwrap_or(node);
                return Some(Hit::Content(node, [local_x, local_y], fragment));
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub(crate) const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub(crate) fn translate(x: f64, y: f64) -> Self {
        Self {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }

    pub(crate) fn scale(x: f64, y: f64) -> Self {
        Self {
            a: x,
            d: y,
            ..Self::IDENTITY
        }
    }

    pub(crate) fn rotate(radians: f64) -> Self {
        let (sine, cosine) = radians.sin_cos();
        Self {
            a: cosine,
            b: sine,
            c: -sine,
            d: cosine,
            e: 0.0,
            f: 0.0,
        }
    }

    pub(crate) fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    pub(crate) fn inverse(self) -> Option<Self> {
        let determinant = self.a * self.d - self.b * self.c;
        if determinant.abs() < 1e-9 {
            return None;
        }
        let a = self.d / determinant;
        let b = -self.b / determinant;
        let c = -self.c / determinant;
        let d = self.a / determinant;
        Some(Self {
            a,
            b,
            c,
            d,
            e: -(a * self.e + c * self.f),
            f: -(b * self.e + d * self.f),
        })
    }

    pub(crate) fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub(crate) fn bounds(self, rect: Rect) -> Rect {
        let corners = [
            self.apply(rect.x, rect.y),
            self.apply(rect.right(), rect.y),
            self.apply(rect.x, rect.bottom()),
            self.apply(rect.right(), rect.bottom()),
        ];
        let (mut left, mut top) = corners[0];
        let (mut right, mut bottom) = corners[0];
        for (x, y) in corners.into_iter().skip(1) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }
}

pub(crate) fn box_matrix(rect: Rect, paint: &BoxPaint) -> Affine {
    let origin_x = rect.x + paint.transform_origin[0].resolve(rect.width);
    let origin_y = rect.y + paint.transform_origin[1].resolve(rect.height);
    if super::space::has_depth(&paint.transform) {
        let map = super::space::box_space(rect, paint).flatten();
        return super::space::linearized(map, origin_x, origin_y);
    }
    Affine::translate(origin_x, origin_y)
        .multiply(transform_matrix(rect, &paint.transform))
        .multiply(Affine::translate(-origin_x, -origin_y))
}

/// Perspective is approximated around the transform origin.
pub(crate) fn transform_matrix(rect: Rect, ops: &[TransformOp]) -> Affine {
    if super::space::has_depth(ops) {
        return super::space::linearized(super::space::ops_matrix(rect, ops).flatten(), 0.0, 0.0);
    }
    let mut matrix = Affine::IDENTITY;
    for op in ops {
        matrix = matrix.multiply(match op {
            TransformOp::Translate(x, y) => {
                Affine::translate(x.resolve(rect.width), y.resolve(rect.height))
            }
            TransformOp::Scale(x, y) => Affine::scale(*x, *y),
            TransformOp::Rotate(degrees) => Affine::rotate(degrees.to_radians()),
            TransformOp::Matrix(values) => {
                let [a, b, c, d, e, f] = *values;
                Affine { a, b, c, d, e, f }
            }
            // `has_depth` covers the remaining operations.
            _ => Affine::IDENTITY,
        });
    }
    matrix
}

/// Destination rectangle for a replaced image under the given object-fit mode.
pub(crate) fn fit_rect(rect: Rect, natural: (f64, f64), fit: ObjectFit) -> Rect {
    let (width, height) = natural;
    if width <= 0.0 || height <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return rect;
    }
    let contain = (rect.width / width).min(rect.height / height);
    let scale = match fit {
        ObjectFit::Fill => return rect,
        ObjectFit::Contain => contain,
        ObjectFit::Cover => (rect.width / width).max(rect.height / height),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => contain.min(1.0),
    };
    let fitted_width = width * scale;
    let fitted_height = height * scale;
    Rect {
        x: rect.x + (rect.width - fitted_width) / 2.0,
        y: rect.y + (rect.height - fitted_height) / 2.0,
        width: fitted_width,
        height: fitted_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_overflow_scrolls_the_viewport_without_clipping_content() {
        for overflow in ["visible", "auto", "scroll"] {
            let document = crate::html::parse(&format!(
                "<style>html {{ height:100%; overflow-y:{overflow} }} body {{ margin:0 }}</style>
                 <div style='height:600px'></div><div id=end style='height:40px'></div>"
            ));
            let layout = crate::layout::layout(
                &document,
                crate::css::Viewport {
                    width: 200.0,
                    height: 100.0,
                },
                &mut crate::raster::RasterMeasurer::new().unwrap(),
            );
            assert_eq!(layout.container.height, 640.0, "{overflow}");
            assert_eq!(layout.node_at(5.0, 620.0), document.element_by_id("end"));
            assert_eq!(layout.scroll_regions().count(), 0, "{overflow}");
        }
    }

    #[test]
    fn horizontal_overflow_keeps_hit_testing_in_sync_with_scroll() {
        let document = crate::html::parse(
            r#"<style>body { margin: 0 }
              nav { width: 40px; display: flex; overflow-x: auto }
              a { display: block; width: 40px; height: 25px; flex-shrink: 0 }</style>
              <nav id=tabstrip><a id=first href=/first></a><a id=second href=/second></a></nav>"#,
        );
        let mut layout = crate::layout::layout(
            &document,
            crate::css::Viewport {
                width: 100.0,
                height: 100.0,
            },
            &mut crate::raster::RasterMeasurer::new().unwrap(),
        );
        let strip = document.element_by_id("tabstrip").unwrap();
        assert_eq!(
            layout.scroll_regions().collect::<Vec<_>>(),
            [(strip, [40.0, 0.0])]
        );
        assert_eq!(layout.box_rect(strip).unwrap().height, 40.0);
        let initial = layout.scrollbar_at(2.0, 30.0).unwrap();
        assert_eq!(
            (initial.node, initial.track.width, initial.thumb.x),
            (strip, 40.0, 0.0)
        );
        assert!(layout.node_at(2.0, 30.0).is_none());
        assert_eq!(layout.node_at(2.0, 2.0), document.element_by_id("first"));
        assert_ne!(layout.node_at(42.0, 2.0), document.element_by_id("second"));
        layout.offset_scroll_contents(|node| (node == strip).then_some([40.0, 0.0]));
        assert_eq!(layout.node_at(2.0, 2.0), document.element_by_id("second"));
        let scrolled = layout.scrollbar_at(38.0, 30.0).unwrap();
        assert_eq!(scrolled.thumb.right(), scrolled.track.right());
    }

    #[test]
    fn object_fit_centers_and_scales_replaced_content() {
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 50.0,
        };
        assert_eq!(fit_rect(rect, (100.0, 50.0), ObjectFit::Fill), rect);
        assert_eq!(
            fit_rect(rect, (100.0, 50.0), ObjectFit::Contain),
            Rect {
                x: 0.0,
                y: 12.5,
                width: 50.0,
                height: 25.0
            }
        );
        assert_eq!(
            fit_rect(rect, (100.0, 50.0), ObjectFit::Cover),
            Rect {
                x: -25.0,
                y: 0.0,
                width: 100.0,
                height: 50.0
            }
        );
        assert_eq!(
            fit_rect(rect, (10.0, 10.0), ObjectFit::ScaleDown),
            Rect {
                x: 20.0,
                y: 20.0,
                width: 10.0,
                height: 10.0
            }
        );
    }
}

#[cfg(test)]
mod sticky_tests {
    use super::*;
    use crate::{css::Viewport, html::parse, layout::layout};
    struct Metrics;
    impl TextMeasurer for Metrics {
        fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
            TextMetrics {
                advance: text.chars().count() as f64 * font.size / 2.0,
                ascent: font.size * 0.75,
                descent: font.size * 0.25,
            }
        }
    }

    #[test]
    fn generated_text_alternative_does_not_extend_document() {
        let document = parse(
            r#"<style>
            body { margin:0; height:800px; position:relative }
            body::after { position:absolute; bottom:0; width:16px; height:16px;
              font:16px/16px sans-serif; content:"X" " long fallback";
              content:"X" / " a long accessible label" }
            </style><body></body>"#,
        );
        let page = layout(
            &document,
            Viewport {
                width: 360.,
                height: 610.,
            },
            &mut Metrics,
        );
        assert_eq!(page.container.height, 800.);
        assert!(
            page.fragments()
                .any(|(_, f)| matches!(&f.kind, FragmentKind::Text(t) if t.text == "X"))
        );
    }

    #[test]
    fn sticky_uses_viewport_insets_and_stops_at_its_containing_block() {
        let document = parse(
            "<style>body{margin:0} #parent{height:300px;padding-top:30px} #sticky{position:sticky;top:10px;height:20px;width:50px} #tail{height:1000px}</style><div id=parent><div id=sticky></div></div><div id=tail></div>",
        );
        let viewport = Viewport {
            width: 200.0,
            height: 100.0,
        };
        let mut page = layout(&document, viewport, &mut Metrics);
        let sticky = document.element_by_id("sticky").unwrap();
        assert!(page.has_viewport_positions());
        assert_eq!(page.box_rect(sticky).unwrap().y, 30.0);
        assert!(page.position_viewport(viewport, [0., 80.0]));
        assert_eq!(page.box_rect(sticky).unwrap().y, 90.0);
        assert_eq!(
            page.box_data(sticky).unwrap().1.sticky_top_range(),
            Some([20., 0., 280., 60.])
        );
        assert_eq!(page.node_at(10.0, 95.0), Some(sticky));
        assert!(!page.position_viewport(viewport, [0., 80.0]));
        page.position_viewport(viewport, [0., 400.0]);
        assert_eq!(page.box_rect(sticky).unwrap().y, 310.0);
        page.position_viewport(viewport, [0., 0.0]);
        assert_eq!(page.box_rect(sticky).unwrap().y, 30.0);
    }

    #[test]
    fn sticky_tracks_nearest_scroll_container_and_preserves_hit_testing() {
        let document = parse(
            "<style>body{margin:0} #scroller{height:80px;overflow:auto} #parent{height:400px} #sticky{position:sticky;top:0;height:20px;width:50px}</style><div id=scroller><div id=parent><div id=sticky></div></div></div>",
        );
        let viewport = Viewport {
            width: 200.0,
            height: 100.0,
        };
        let mut page = layout(&document, viewport, &mut Metrics);
        let sticky = document.element_by_id("sticky").unwrap();
        let scroller = document.element_by_id("scroller").unwrap();
        page.offset_scroll_contents(|node| (node == scroller).then_some([0.0, 60.0]));
        page.position_viewport(viewport, [0., 0.0]);
        assert_eq!(page.box_rect(sticky).unwrap().y, 0.0);
        assert_eq!(page.node_at(10.0, 5.0), Some(sticky));
        page.position_viewport(viewport, [0., 50.0]);
        assert_eq!(
            page.box_rect(sticky).unwrap().y,
            0.0,
            "root scrolling must not move the inner sticky constraint"
        );
    }
}
