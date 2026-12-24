//! The viewport scrolls over the layout, without changing the containing
//! block used for percentages, media queries or position: fixed.
use super::{
    ComputedStyle, Display, Document, FragmentKind, LayoutPage, NodeId, Overflow, Viewport, forms,
};
use crate::hash::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(crate) struct ViewportScroll {
    pub(crate) width: f64,
    pub(crate) gutters: [f64; 2],
    pub(crate) user: [bool; 2],
    pub(crate) position: [f64; 2],
    pub(super) fixed: bool,
    pub(super) sticky: bool,
}

impl ViewportScroll {
    pub(crate) fn new(width: f64) -> Self {
        Self {
            width,
            gutters: [0.; 2],
            user: [true; 2],
            position: [0.; 2],
            fixed: false,
            sticky: false,
        }
    }
}

// CSS Overflow 3 §3.1.4. Only the element propagating its overflow to
// the viewport loses its own scrollport. A body inside html {overflow:
// hidden}, for example, can be an independent, scrollable application.
pub(super) fn overflow_source(
    document: &Document,
    styles: &HashMap<NodeId, Rc<ComputedStyle>>,
) -> Option<NodeId> {
    let root = document.document_element(Document::ROOT)?;
    let style = styles.get(&root)?;
    if style.display == Display::None {
        return None;
    }
    if forms::is_html(document.node(root), "html")
        && style.overflow_x == Overflow::Visible
        && style.overflow_y == Overflow::Visible
        && !style.has_containment()
        && let Some(&body) = document.dom_children(root).iter().find(|&&node| {
            forms::is_html(document.node(node), "body")
                && styles
                    .get(&node)
                    .is_some_and(|s| s.display != Display::None)
        })
        && !styles[&body].has_containment()
    {
        return Some(body);
    }
    Some(root)
}

// A fixed box moves with everything in it, including nested fixed boxes.
fn shift_fixed(fragments: &mut [super::Fragment], [x, y]: [f64; 2], changed: &mut bool) {
    let fixed = |fragment: &super::Fragment| matches!(&fragment.kind, FragmentKind::Box(paint) if paint.viewport_fixed);
    fn shift(
        fragments: &mut [super::Fragment],
        steps: &super::shared::Trace,
        [x, y]: [f64; 2],
        changed: &mut bool,
    ) {
        let Some(steps) = steps else { return };
        for (fragment, step) in fragments.iter_mut().zip(steps) {
            if step.wanted {
                fragment.rect = fragment.rect.offset(x, y);
                *changed = true;
            } else if step.inside.is_some() {
                shift(&mut fragment.children, &step.inside, [x, y], changed);
            }
        }
    }
    let steps = super::shared::trace(fragments, &fixed);
    shift(fragments, &steps, [x, y], changed);
}

impl LayoutPage {
    pub(crate) fn content_width(&self) -> f64 {
        let [left, right] = self.viewport_scroll.gutters;
        (self.viewport_scroll.width + left + right).max(self.container.width)
    }

    pub(crate) fn clamp_scroll(&self, size: Viewport, position: [f64; 2]) -> [f64; 2] {
        let maximum = [
            self.content_width() - size.width,
            self.container.height - size.height,
        ];
        [0, 1].map(|axis| position[axis].clamp(0., maximum[axis].max(0.)))
    }

    pub(crate) fn has_viewport_positions(&self) -> bool {
        self.viewport_scroll.fixed || self.viewport_scroll.sticky
    }

    // Keep painting, hit testing and intersection observers on one scene.
    // Use absolute offsets so scroll notifications and freshly laid out
    // frames can take the same path without applying a translation twice.
    pub(crate) fn position_viewport(&mut self, viewport: Viewport, position: [f64; 2]) -> bool {
        let prior = std::mem::replace(&mut self.viewport_scroll.position, position);
        let mut changed = false;
        if self.viewport_scroll.fixed && position != prior {
            let [dx, dy] = [0, 1].map(|i| position[i] - prior[i]);
            shift_fixed(&mut self.fragments, [dx, dy], &mut changed);
        }
        if self.viewport_scroll.sticky {
            let [left, right] = self.viewport_scroll.gutters;
            let port = Viewport {
                width: (viewport.width - left - right).max(0.),
                ..viewport
            };
            changed |= self.update_sticky(port, [position[0] + left, position[1]]);
        }
        changed
    }
}

// Walk in the scrollport's coordinate system. A transformed box may lie
// entirely above or to the left of that system and contribute to neither
// axis. Compose transforms before projecting each fragment to avoid counting
// the corners of intermediate bounding rectangles (e.g. opposite rotations).
pub(super) fn overflow(
    fragments: &[super::Fragment],
    origin: [f64; 2],
    positioned: bool,
) -> [f64; 2] {
    use super::{Affine, Fragment, Rect, box_matrix};
    struct Bounds {
        origin: [f64; 2],
        end: [f64; 2],
        positioned: bool,
    }
    impl Bounds {
        fn visit(
            &mut self,
            fragments: &[Fragment],
            x: f64,
            y: f64,
            matrix: Option<Affine>,
            clip: Option<Rect>,
        ) {
            for fragment in fragments {
                let rect = fragment.rect.offset(x, y);
                let mut matrix = matrix;
                let mut clip = clip;
                let mut descend = !fragment.children.is_empty();
                if let FragmentKind::Box(paint) = &fragment.kind {
                    if paint.viewport_fixed || !self.positioned && paint.positioned_parent.is_some()
                    {
                        continue;
                    }
                    if !paint.transform.is_empty() {
                        matrix = Some(
                            matrix
                                .unwrap_or(Affine::IDENTITY)
                                .multiply(box_matrix(rect, paint)),
                        );
                    }
                    if let Some(crop) = paint.clip_rect {
                        if crop.width <= 0. || crop.height <= 0. {
                            continue;
                        }
                        let crop = crop.offset(rect.x, rect.y);
                        let crop = matrix.map_or(crop, |m| m.bounds(crop));
                        clip = match clip {
                            Some(previous) => {
                                let Some(area) = previous.intersection(crop) else {
                                    continue;
                                };
                                Some(area)
                            }
                            None => Some(crop),
                        };
                    }
                    if paint.clip
                        && paint.overflow_visible == [false; 2]
                        && paint.clip_inset.iter().all(|&inset| inset >= 0.)
                    {
                        descend = false;
                    }
                }
                let bounds = matrix.map_or(rect, |m| m.bounds(rect));
                if let Some(visible) = clip.map_or(Some(bounds), |c| c.intersection(bounds))
                    && visible.right() >= self.origin[0]
                    && visible.bottom() >= self.origin[1]
                {
                    self.end[0] = self.end[0].max(visible.right());
                    self.end[1] = self.end[1].max(visible.bottom());
                }
                if descend {
                    if let FragmentKind::Box(paint) = &fragment.kind
                        && paint.clip
                    {
                        let port = paint.overflow_clip(rect);
                        let port = matrix.map_or(port, |m| m.bounds(port));
                        clip = match clip {
                            Some(previous) => {
                                let Some(area) = previous.intersection(port) else {
                                    continue;
                                };
                                Some(area)
                            }
                            None => Some(port),
                        };
                    }
                    self.visit(&fragment.children, rect.x, rect.y, matrix, clip);
                }
            }
        }
    }
    let mut bounds = Bounds {
        origin,
        end: origin,
        positioned,
    };
    bounds.visit(fragments, 0., 0., None, None);
    bounds.end
}

// A clip between an out-of-flow box and its containing block neither
// clips nor scrolls that box. Keep the static location when transferring
// it across the skipped ancestors, before sorting the stacking contexts.
pub(super) fn reparent_positioned(
    fragments: &mut Vec<super::Fragment>,
    styles: &HashMap<NodeId, Rc<ComputedStyle>>,
) {
    use super::Fragment;
    fn visit(
        fragments: &mut Vec<Fragment>,
        x: f64,
        y: f64,
        owner: NodeId,
        styles: &HashMap<NodeId, Rc<ComputedStyle>>,
        steps: &super::shared::Trace,
        pending: &mut HashMap<NodeId, Vec<Fragment>>,
    ) -> bool {
        let mut changed = false;
        let steps = steps.iter().flatten().map(|step| &step.inside);
        for (fragment, steps) in fragments.iter_mut().zip(steps) {
            if fragment.children.is_empty() {
                continue;
            }
            let rect = fragment.rect.offset(x, y);
            let node = fragment.source().unwrap_or(owner);
            if (steps.is_some() || pending.contains_key(&node))
                && visit(
                    &mut fragment.children,
                    rect.x,
                    rect.y,
                    node,
                    styles,
                    steps,
                    pending,
                )
            {
                changed = true;
                if let FragmentKind::Box(paint) = &mut fragment.kind
                    && paint.scroll_container
                    && let Some(style) = styles.get(&node)
                {
                    let port = paint.scrollport(super::Rect {
                        x: 0.,
                        y: 0.,
                        ..fragment.rect
                    });
                    let [right, bottom] = overflow(&fragment.children, [port.x, port.y], true);
                    let extent = [
                        right + paint.padding[1] - port.right(),
                        bottom + paint.padding[2] - port.bottom(),
                    ];
                    let axes = [style.overflow_x, style.overflow_y];
                    paint.scroll_max = [0, 1].map(|axis| {
                        if axes[axis].scrollable() {
                            extent[axis].max(0.)
                        } else {
                            0.
                        }
                    });
                }
            }
        }
        for mut fragment in fragments.extract_if(.., |f| {
            matches!(&f.kind, FragmentKind::Box(paint) if paint.positioned_parent.is_some_and(|target| target != owner))
        }) {
            if let FragmentKind::Box(paint) = &fragment.kind {
                fragment.rect = fragment.rect.offset(x, y);
                pending.entry(paint.positioned_parent.unwrap()).or_default().push(fragment);
                changed = true;
            }
        }
        if let Some(items) = pending.remove(&owner) {
            fragments.extend(items.into_iter().map(|mut item| {
                item.rect = item.rect.offset(-x, -y);
                item
            }));
            changed = true;
        }
        changed
    }
    let mut pending = HashMap::default();
    let steps = super::shared::trace(
        fragments,
        &|fragment| matches!(&fragment.kind, FragmentKind::Box(paint) if paint.positioned_parent.is_some()),
    );
    visit(
        fragments,
        0.,
        0.,
        Document::ROOT,
        styles,
        &steps,
        &mut pending,
    );
    // An inline containing block can have no fragment of its own.
    fragments.extend(pending.into_values().flatten());
}
