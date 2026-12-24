//! Finds the animated paint that can reach the visible part of a page.

use super::{
    geometry::{Affine, BoxPaint, Fragment, FragmentKind, LayoutPage, Rect, box_matrix},
    space::{Mat4, box_bounds, placed},
};
use crate::{hash::HashMap, resources::RasterImage};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// Visible content that changes without a new layout.
#[derive(Default)]
pub(crate) struct Motion<'a> {
    /// A paint-only CSS animation follows every display refresh.
    continuous: bool,
    images: Vec<Arc<RasterImage>>,
    /// Set to find the area that differs between two paint times.
    times: Option<[Instant; 2]>,
    area: Option<Rect>,
    extents: Option<&'a Extents>,
}

impl Motion<'_> {
    pub(crate) fn next_frame(&self, painted: Instant, period: Duration) -> Option<Instant> {
        self.images
            .iter()
            .filter_map(|image| image.next_frame_after(painted))
            .chain(self.continuous.then(|| painted + period))
            .min()
    }

    // Records a visible area and whether there was one.
    fn cover(&mut self, area: Rect, matrix: Affine, clip: Rect) -> bool {
        let visible = matrix.bounds(area).intersection(clip);
        self.area = join(self.area, visible);
        visible.is_some()
    }

    fn image(&mut self, image: &Arc<RasterImage>) {
        if image.animation.is_some() && !self.images.iter().any(|old| Arc::ptr_eq(old, image)) {
            self.images.push(Arc::clone(image));
        }
    }

    // Follows the painter's transforms and clips. `matrix` maps page
    // coordinates to the visible area that `clip` describes.
    fn visit(&mut self, fragments: &[Fragment], x: f64, y: f64, matrix: Affine, clip: Rect) {
        for fragment in fragments {
            if self.continuous && self.times.is_none() {
                return;
            }
            if let Some(area) = self.extents.and_then(|extents| extents.area(fragment))
                && area.is_none_or(|area| matrix.bounds(area).intersection(clip).is_none())
            {
                continue;
            }
            let rect = fragment.rect.offset(x, y);
            let style = match &fragment.kind {
                FragmentKind::Text(_) => continue,
                FragmentKind::Image(paint) => {
                    if paint.visible
                        && paint.image.animation.is_some()
                        && self.cover(rect, matrix, clip)
                    {
                        self.image(&paint.image);
                    }
                    continue;
                }
                FragmentKind::TiledBackground(image) => {
                    if image.animation.is_some() && self.cover(rect, matrix, clip) {
                        self.image(image);
                    }
                    continue;
                }
                FragmentKind::Box(style) => style,
            };
            // A projection, a blur or a backdrop spreads any change inside.
            if placed(rect, style, None).is_some() || spreads(style) {
                let (mut continuous, mut images) = (false, Vec::new());
                moving(fragment, &mut continuous, &mut images);
                if (continuous || !images.is_empty())
                    && reach(fragment, x, y, self.times, None, &mut None)
                        .is_some_and(|area| self.cover(area, matrix, clip))
                {
                    self.continuous |= continuous;
                    images.into_iter().for_each(|image| self.image(image));
                }
                continue;
            }
            if style.animation.is_some() {
                self.continuous |= reach(fragment, x, y, self.times, None, &mut None)
                    .is_some_and(|area| self.cover(area, matrix, clip));
                continue;
            }
            if style.opacity == 0.0 {
                continue;
            }
            let mut matrix = matrix;
            if !style.transform.is_empty() {
                matrix = matrix.multiply(box_matrix(rect, style));
            }
            let mut clip = clip;
            if let Some(inner) = style.clip_rect {
                let Some(inner) = matrix
                    .bounds(inner.offset(rect.x, rect.y))
                    .intersection(clip)
                else {
                    continue;
                };
                clip = inner;
            }
            if css_images(style).any(|image| image.animation.is_some())
                && self.cover(rect, matrix, clip)
            {
                css_images(style).for_each(|image| self.image(image));
            }
            if style.clip {
                let Some(inner) = matrix.bounds(style.overflow_clip(rect)).intersection(clip)
                else {
                    continue;
                };
                clip = inner;
            }
            self.visit(&fragment.children, rect.x, rect.y, matrix, clip);
        }
    }
}

impl LayoutPage {
    /// Whether anything on the page, visible or not, changes between layouts.
    pub(crate) fn has_motion(&self) -> bool {
        self.fragments().any(|(_, fragment)| match &fragment.kind {
            FragmentKind::Box(style) => {
                style.animation.is_some()
                    || css_images(style).any(|image| image.animation.is_some())
            }
            FragmentKind::Image(paint) => paint.image.animation.is_some(),
            FragmentKind::TiledBackground(image) => image.animation.is_some(),
            FragmentKind::Text(_) => false,
        })
    }

    /// Whether a box shows a filtered copy of what is behind it.
    pub(crate) fn has_backdrop(&self, extents: Option<&Extents>) -> bool {
        match extents {
            Some(extents) => extents.backdrop,
            None => self.fragments().any(|(_, fragment)| {
                matches!(&fragment.kind, FragmentKind::Box(style) if !style.backdrop.is_empty())
            }),
        }
    }

    /// Changing content that intersects `viewport`, in page coordinates.
    pub(crate) fn visible_motion(&self, viewport: Rect) -> Motion<'static> {
        let mut motion = Motion::default();
        motion.visit(&self.fragments, 0.0, 0.0, Affine::IDENTITY, viewport);
        motion
    }

    /// The part of `viewport` that this layout paints differently at `times`.
    pub(crate) fn motion_area(
        &self,
        viewport: Rect,
        times: [Instant; 2],
        extents: Option<&Extents>,
    ) -> Option<Rect> {
        let mut motion = Motion {
            times: Some(times),
            extents,
            ..Motion::default()
        };
        motion.visit(&self.fragments, 0.0, 0.0, Affine::IDENTITY, viewport);
        motion.area
    }
}

/// Painted areas of the larger subtrees of one layout, in the coordinates of
/// their parents. Lets the painter skip the parts of a page it cannot show.
#[derive(Default)]
pub(crate) struct Extents {
    // The layout must stay unchanged while these addresses are in use.
    areas: HashMap<usize, Option<Rect>>,
    visited: usize,
    /// Some box shows a filtered copy of what is behind it.
    pub(crate) backdrop: bool,
}

impl Extents {
    const WORTHWHILE: usize = 16;

    pub(crate) fn new(layout: &LayoutPage) -> Self {
        let mut known = Some(Self::default());
        for fragment in &layout.fragments {
            reach(fragment, 0.0, 0.0, None, None, &mut known);
        }
        known.unwrap_or_default()
    }

    /// `None` if this subtree was not measured, `Some(None)` if it is blank.
    pub(crate) fn area(&self, fragment: &Fragment) -> Option<Option<Rect>> {
        self.areas
            .get(&(std::ptr::from_ref(fragment) as usize))
            .copied()
    }
}

fn css_images(style: &BoxPaint) -> impl Iterator<Item = &Arc<RasterImage>> {
    style
        .background_layers
        .iter()
        .chain(style.mask_image.as_deref())
        .filter_map(|layer| layer.bitmap.as_ref())
}

fn join(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}

/// Filters that change pixels outside of those they read.
fn spreads(style: &BoxPaint) -> bool {
    !style.backdrop.is_empty() || style.filters.iter().any(|filter| filter.reach() > 0.0)
}

fn moving<'a>(
    fragment: &'a Fragment,
    continuous: &mut bool,
    images: &mut Vec<&'a Arc<RasterImage>>,
) {
    let animated = |image: &&Arc<RasterImage>| image.animation.is_some();
    match &fragment.kind {
        FragmentKind::Box(style) => {
            *continuous |= style.animation.is_some();
            images.extend(css_images(style).filter(animated));
        }
        FragmentKind::Image(paint) => images.extend(Some(&paint.image).filter(animated)),
        FragmentKind::TiledBackground(image) => images.extend(Some(image).filter(animated)),
        FragmentKind::Text(_) => {}
    }
    for child in &fragment.children {
        moving(child, continuous, images);
    }
}

/// The area that a fragment and its contents paint, or `None` if they paint
/// nothing. An animated box covers its positions at `times`, or by default
/// every position it can move through. `outer` is the matrix of a container
/// that keeps the depth of its children.
fn reach(
    fragment: &Fragment,
    x: f64,
    y: f64,
    times: Option<[Instant; 2]>,
    outer: Option<Mat4>,
    known: &mut Option<Extents>,
) -> Option<Rect> {
    let before = known.as_ref().map(|known| known.visited);
    let area = reach_inside(fragment, x, y, times, outer, known);
    if let Some((known, before)) = known.as_mut().zip(before) {
        known.visited += 1;
        if known.visited - before >= Extents::WORTHWHILE {
            known
                .areas
                .insert(std::ptr::from_ref(fragment) as usize, area);
        }
    }
    area
}

/// What a box paints in its own plane, before its filters. The children of a
/// box that keeps their depth are not in its plane.
pub(crate) fn plane_area(
    fragment: &Fragment,
    style: &BoxPaint,
    rect: Rect,
    time: Option<Instant>,
) -> Option<Rect> {
    contents(fragment, style, rect, time.map(|time| [time; 2]), &mut None)
}

/// The plane area with the ink that the filters of the box add.
pub(crate) fn filtered_area(style: &BoxPaint, rect: Rect, area: Option<Rect>) -> Option<Rect> {
    let mut area = area;
    if !style.backdrop.is_empty() {
        area = join(area, Some(rect));
    }
    let margin = style.filters.iter().map(|filter| filter.reach()).sum();
    let area = grow(area?, margin);
    match style.clip_rect {
        Some(clip) => area.intersection(clip.offset(rect.x, rect.y)),
        None => Some(area),
    }
}

fn contents(
    fragment: &Fragment,
    style: &BoxPaint,
    rect: Rect,
    times: Option<[Instant; 2]>,
    known: &mut Option<Extents>,
) -> Option<Rect> {
    let bordered = (0..4).any(|i| style.border_width[i] > 0.0 && style.border_color[i].3 != 0);
    let filled = style.background.3 != 0
        || style.gradient.is_some()
        || !style.background_layers.is_empty()
        || style.horizontal_scrollbar > 0.0
        || bordered;
    let mut area = (filled && rect.width > 0.0 && rect.height > 0.0).then_some(rect);
    if let Some(outline) = &style.outline {
        area = join(
            area,
            Some(grow(rect, (outline.width + outline.offset).max(0.0))),
        );
    }
    let outer = |shadow: &&crate::css::BoxShadow| !shadow.inset && shadow.color.3 != 0;
    for shadow in style.shadows.iter().filter(outer) {
        let extent = shadow.spread + shadow.blur;
        area = join(
            area,
            Some(grow(
                rect.offset(
                    shadow.offset[0].resolve(rect.width),
                    shadow.offset[1].resolve(rect.height),
                ),
                extent,
            )),
        );
    }
    let mut inside = fragment
        .children
        .iter()
        .filter(|child| !style.preserve_3d || !matches!(child.kind, FragmentKind::Box(_)))
        .fold(None, |area, child| {
            join(area, reach(child, rect.x, rect.y, times, None, known))
        });
    if style.clip {
        inside = inside.and_then(|area| area.intersection(style.overflow_clip(rect)));
    }
    join(area, inside)
}

fn reach_inside(
    fragment: &Fragment,
    x: f64,
    y: f64,
    times: Option<[Instant; 2]>,
    outer: Option<Mat4>,
    known: &mut Option<Extents>,
) -> Option<Rect> {
    let rect = fragment.rect.offset(x, y);
    let FragmentKind::Box(style) = &fragment.kind else {
        let margin = match &fragment.kind {
            FragmentKind::Image(paint) if !paint.visible => return None,
            FragmentKind::Text(text) => {
                // The painter also allows for ink outside the line box.
                text.font.size * 2.0
                    + text.decoration.offset.unwrap_or_default().abs()
                    + text.shadows.iter().flat_map(|list| list.iter()).fold(
                        0.0,
                        |most: f64, shadow| {
                            let [dx, dy] = shadow.offset.map(f64::abs);
                            most.max(dx.max(dy) + shadow.blur * 1.5 + 2.0)
                        },
                    )
            }
            _ => 0.0,
        };
        return (rect.width > 0.0 && rect.height > 0.0).then_some(grow(rect, margin));
    };
    if style.opacity == 0.0 && style.animation.is_none() {
        return None;
    }
    if let Some(known) = known {
        known.backdrop |= !style.backdrop.is_empty();
    }
    let area = filtered_area(style, rect, contents(fragment, style, rect, times, known));
    let pose = |pose: &BoxPaint, known: &mut Option<Extents>| {
        let Some(space) = placed(rect, pose, outer) else {
            return area.map(|area| {
                if pose.transform.is_empty() {
                    area
                } else {
                    box_bounds(rect, pose, area)
                }
            });
        };
        let mut covered = area.map(|area| space.flatten().bounds(area));
        if pose.preserve_3d {
            for child in &fragment.children {
                if matches!(child.kind, FragmentKind::Box(_)) {
                    covered = join(
                        covered,
                        reach(child, rect.x, rect.y, times, Some(space), known),
                    );
                }
            }
        }
        covered
    };
    if let Some(times) = times
        && style.animation.is_some()
    {
        return times.into_iter().fold(None, |covered, time| {
            join(covered, pose(&style.sampled(time)?, known))
        });
    }
    let frames = style
        .animation
        .as_ref()
        .map(|animation| animation.transforms())
        .unwrap_or_default();
    if frames.is_empty() {
        return pose(style, known);
    }
    if known.is_some() {
        // Culling must never hide a box, however far it travels. Boxes inside
        // it follow their container, unless they are on planes of their own.
        let area = pose(style, known)?;
        return Some(grow(area, 1e9));
    }
    let mut posed = BoxPaint::clone(style);
    let covered = frames.into_iter().fold(None, |covered, transform| {
        posed.transform = transform;
        join(covered, pose(&posed, known))
    })?;
    // Rotation leaves the bounds of its end points, and timing functions can
    // overshoot them. A generous margin only costs frames near the edge.
    let margin = covered.width.max(covered.height);
    Some(grow(covered, margin))
}

fn grow(rect: Rect, margin: f64) -> Rect {
    Rect {
        x: rect.x - margin,
        y: rect.y - margin,
        width: rect.width + margin * 2.0,
        height: rect.height + margin * 2.0,
    }
}
