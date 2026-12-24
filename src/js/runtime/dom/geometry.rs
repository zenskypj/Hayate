use crate::hash::{HashMap, HashSet};

use super::{Error, ErrorKind, NodeId, ObjectKind, Realm, RuntimeResult, Value};
use crate::{
    css::Viewport,
    layout::{FragmentKind, LayoutPage, Rect},
    raster::RasterMeasurer,
};

#[derive(Clone, Copy, Default)]
pub(in crate::js::runtime) struct BoxGeometry {
    pub border: Rect,
    pub content: Rect,
    /// Scrollable overflow size (`scrollWidth` / `scrollHeight`).
    pub overflow: [f64; 2],
    pub client: [f64; 2],
    pub client_origin: [f64; 2],
    pub scroll: [f64; 2],
    pub(super) scroll_container: bool,
    pub vertical: bool,
    pub layout_box: bool,
    pub(super) table_wrapper: bool,
    pub(super) viewport_fixed: bool,
    pub(super) positioned_parent: Option<NodeId>,
    pub(super) sticky: bool,
    pub(super) sticky_offset: [f64; 2],
    pub(super) transform: Option<crate::layout::Affine>,
}

impl BoxGeometry {
    pub(super) fn clamp_scroll(&self, position: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|axis| position[axis].clamp(0., (self.scroll[axis] - self.client[axis]).max(0.)))
    }
}

pub(super) struct Measurement {
    cascade: crate::css::LayoutCascade,
    pub(super) text: RasterMeasurer,
}

pub(super) struct Geometry {
    document_revision: u64,
    form_revision: u64,
    viewport: Viewport,
    pub(super) extent: [f64; 2],
    pub(super) scroll_width: f64,
    boxes: HashMap<NodeId, BoxGeometry>,
    grid_tracks: HashMap<NodeId, [crate::layout::UsedGridAxis; 2]>,
    /// Every box of the elements that lines or columns break into several.
    pub(super) pieces: HashMap<NodeId, Vec<Rect>>,
    /// Painted runs of each text node, kept once a script asks for them.
    pub(super) texts: Option<HashMap<NodeId, Vec<super::text_geometry::TextRun>>>,
    // Only retain the hit-test scene when a script actually requests it.
    hit_scene: Option<(u64, LayoutPage)>,
}

pub(in crate::js::runtime) struct FrameLayout {
    root: NodeId,
    pub(in crate::js::runtime) document: crate::html::Document,
    pub(in crate::js::runtime) sheets: crate::css::LayoutCascade,
    pub(in crate::js::runtime) viewport: Viewport,
    geometry: Geometry,
}

impl Realm {
    // Keep at most one frame snapshot per realm. Subdocuments can share a
    // large node arena and must never multiply it by the number of iframes.
    pub(in crate::js::runtime) fn ensure_frame_layout(
        &mut self,
        node: NodeId,
    ) -> RuntimeResult<bool> {
        let dom = self.dom.as_ref().unwrap();
        let Some(root) = dom
            .document
            .owner_document(node)
            .filter(|&root| root != crate::html::Document::ROOT)
        else {
            return Ok(false);
        };
        if dom.tree_root(node, true) != root {
            return Ok(false);
        }
        let Some(frame) = self.blank_document_frame(root) else {
            return Ok(false);
        };
        let viewport = self.blank_viewport(frame)?;
        let dom = self.dom.as_ref().unwrap();
        if dom.frame_layout.as_ref().is_some_and(|layout| {
            layout.root == root
                && layout.viewport == viewport
                && layout.geometry.document_revision == dom.document.revision
                && layout.geometry.form_revision == dom.forms.revision
        }) {
            return Ok(true);
        }
        self.charge(dom.document.node_count().max(1))?;
        let dom = self.dom.as_mut().unwrap();
        let document = dom.document.frame_tree(
            root,
            dom.document_modes.get(&root).copied().unwrap_or_default(),
        );
        let mut sheets = crate::css::LayoutCascade::default();
        if dom.style_text.is_none() {
            dom.style_text =
                Some(Box::new(RasterMeasurer::new().map_err(|error| {
                    Error::new(ErrorKind::Type, error.to_string())
                })?));
        }
        let (layout, _) = crate::layout::layout_document_at(
            &document,
            &dom.css_resources,
            &dom.forms,
            viewport,
            dom.style_text.as_deref_mut().unwrap(),
            false,
            true,
            &mut sheets,
            None,
            None,
        );
        let geometry = Self::layout_geometry(&document, dom.forms.revision, &layout, viewport);
        dom.frame_layout = Some(Box::new(FrameLayout {
            root,
            document,
            sheets,
            viewport,
            geometry,
        }));
        Ok(true)
    }

    pub(super) fn geometry_for(&self, node: NodeId) -> Option<&Geometry> {
        let dom = self.dom.as_ref()?;
        if let Some(frame) = &dom.frame_layout
            && dom.document.owner_document(node) == Some(frame.root)
        {
            return Some(&frame.geometry);
        }
        dom.geometry.as_ref()
    }

    pub(in crate::js::runtime) fn remember_layout_geometry(
        &mut self,
        layout: &LayoutPage,
        viewport: Viewport,
    ) {
        let dom = self.dom.as_mut().unwrap();
        dom.geometry = Some(Self::layout_geometry(
            &dom.document,
            dom.forms.revision,
            layout,
            viewport,
        ));
    }

    fn layout_geometry(
        document: &crate::html::Document,
        forms: u64,
        layout: &LayoutPage,
        viewport: Viewport,
    ) -> Geometry {
        let mut boxes = HashMap::<NodeId, BoxGeometry>::default();
        let mut inline = HashMap::<NodeId, Rect>::default();
        // Inline elements whose boxes the layout describes itself.
        let mut outlined = HashSet::<NodeId>::default();
        let mut clips = HashMap::<NodeId, Rect>::default();
        let mut pieces = HashMap::<NodeId, Vec<Rect>>::default();
        for (rect, fragment) in layout.fragments() {
            let Some(node) = fragment.node else {
                continue;
            };
            match &fragment.kind {
                FragmentKind::Box(paint) if paint.inline_box => {
                    // One rectangle per line. Outer elements without a box
                    // of their own cover those inside them.
                    if paint.generated {
                        continue;
                    }
                    let mut target = Some(node);
                    while let Some(node) = target {
                        let own = Some(node) == fragment.node;
                        if boxes.contains_key(&node) || document.node(node).name().is_none() {
                            break;
                        }
                        if !own && outlined.contains(&node) {
                            break;
                        }
                        if own {
                            outlined.insert(node);
                        }
                        inline
                            .entry(node)
                            .and_modify(|area| {
                                add_to_line(&mut pieces, node, *area, rect);
                                *area = union(*area, rect);
                            })
                            .or_insert(rect);
                        target = document.dom_parent(node);
                    }
                }
                FragmentKind::Box(paint)
                    if !paint.generated && (rect.width > 0.0 || rect.height > 0.0) =>
                {
                    let port = paint.scrollport(rect);
                    let [pad_top, pad_right, pad_bottom, pad_left] = paint.padding;
                    let client = [port.width, port.height];
                    let content = Rect {
                        x: pad_left,
                        y: pad_top,
                        width: (client[0] - pad_left - pad_right).max(0.0),
                        height: (client[1] - pad_top - pad_bottom).max(0.0),
                    };
                    boxes
                        .entry(node)
                        .and_modify(|entry| {
                            pieces
                                .entry(node)
                                .or_insert_with(|| vec![entry.border])
                                .push(rect);
                            entry.border = union(entry.border, rect);
                        })
                        .or_insert_with(|| {
                            if paint.clip {
                                clips.insert(node, paint.overflow_clip(rect));
                            }
                            BoxGeometry {
                                border: rect,
                                content,
                                overflow: [0, 1].map(|i| client[i].max(paint.clipped_extent[i])),
                                client,
                                client_origin: [port.x - rect.x, port.y - rect.y],
                                scroll: [
                                    client[0] + paint.scroll_max[0],
                                    client[1] + paint.scroll_max[1],
                                ],
                                scroll_container: paint.scroll_container,
                                vertical: paint.vertical_writing,
                                layout_box: true,
                                table_wrapper: paint.table_wrapper,
                                viewport_fixed: paint.viewport_fixed,
                                positioned_parent: paint.positioned_parent,
                                sticky: paint.sticky_offset().is_some(),
                                sticky_offset: [0.; 2],
                                transform: (!paint.transform.is_empty())
                                    .then(|| crate::layout::box_matrix(rect, paint)),
                            }
                        });
                }
                FragmentKind::Text(_) | FragmentKind::Image(_) => {
                    let rect = if let FragmentKind::Text(text) = &fragment.kind {
                        let [ascent, descent] = text.font_bounds;
                        Rect {
                            y: rect.y + text.baseline - ascent,
                            height: ascent + descent,
                            ..rect
                        }
                    } else {
                        rect
                    };
                    let mut parent = document.dom_parent(node);
                    while let Some(node) = parent {
                        if boxes.contains_key(&node)
                            || outlined.contains(&node)
                            || document.node(node).name().is_none()
                        {
                            break;
                        }
                        inline
                            .entry(node)
                            .and_modify(|area| {
                                add_to_line(&mut pieces, node, *area, rect);
                                *area = union(*area, rect);
                            })
                            .or_insert(rect);
                        parent = document.dom_parent(node);
                    }
                }
                _ => {}
            }
        }
        for (node, border) in inline {
            boxes.entry(node).or_insert(BoxGeometry {
                border,
                ..Default::default()
            });
        }
        // Scrollable overflow for every box: the deepest content that spills
        // out of the box, relative to its border box. `overflow: visible`
        // boxes still report it even though they do not scroll themselves.
        let mut extents: HashMap<NodeId, [f64; 2]> = HashMap::default();
        for (mut rect, fragment) in layout.fragments() {
            if matches!(&fragment.kind, FragmentKind::Box(paint) if paint.viewport_fixed) {
                continue;
            }
            if let FragmentKind::Box(paint) = &fragment.kind
                && !paint.transform.is_empty()
            {
                rect = crate::layout::box_matrix(rect, paint).bounds(rect);
            }
            let mut parent = fragment.node.and_then(|node| {
                // Generated content, control labels and image fallback text
                // belong inside their owner's clip even when sharing its ID.
                if matches!(&fragment.kind, FragmentKind::Box(paint) if paint.generated)
                    || matches!(
                        &fragment.kind,
                        FragmentKind::Image(_) | FragmentKind::Text(_)
                    ) && boxes.get(&node).is_some_and(|entry| entry.layout_box)
                {
                    Some(node)
                } else {
                    document.dom_parent(node)
                }
            });
            while let Some(node) = parent {
                let Some(entry) = boxes.get(&node) else {
                    parent = document.dom_parent(node);
                    continue;
                };
                // The layout pass already measured clipped and transformed
                // descendants of scroll containers in padding-box coordinates.
                if entry.scroll_container {
                    break;
                }
                let extent = extents.entry(node).or_default();
                extent[0] = extent[0].max(rect.right() - entry.border.x);
                extent[1] = extent[1].max(rect.bottom() - entry.border.y);
                if entry.viewport_fixed {
                    break;
                }
                if let Some(&clip) = clips.get(&node) {
                    let Some(visible) = rect.intersection(clip) else {
                        break;
                    };
                    rect = visible;
                }
                if let Some(transform) = entry.transform {
                    rect = transform.bounds(rect);
                }
                parent = document.dom_parent(node);
            }
        }
        for (node, extent) in extents {
            if let Some(entry) = boxes.get_mut(&node) {
                entry.overflow = [
                    entry.overflow[0].max(extent[0]),
                    entry.overflow[1].max(extent[1]),
                ];
            }
        }
        for entry in boxes.values_mut() {
            for axis in 0..2 {
                // Scrollable overflow is relative to the padding edge, and
                // includes end padding in an actual scrolling box.
                entry.overflow[axis] =
                    (entry.overflow[axis] - entry.client_origin[axis]).max(entry.scroll[axis]);
            }
        }
        Geometry {
            document_revision: document.revision,
            form_revision: forms,
            viewport,
            extent: [layout.content_width(), layout.container.height],
            scroll_width: layout.viewport_scroll.width,
            boxes,
            grid_tracks: layout.grid_tracks.clone(),
            pieces,
            texts: None,
            hit_scene: None,
        }
    }

    pub(super) fn layout_geometry_current(&self, viewport: Viewport) -> bool {
        let dom = self.dom.as_ref().unwrap();
        dom.geometry.as_ref().is_some_and(|geometry| {
            geometry.document_revision == dom.document.revision
                && geometry.form_revision == dom.forms.revision
                && geometry.viewport.width == viewport.width
                && geometry.viewport.height == viewport.height
        })
    }

    pub(in crate::js::runtime) fn cached_node_geometry(&self, node: NodeId) -> BoxGeometry {
        self.geometry_for(node)
            .and_then(|geometry| geometry.boxes.get(&node))
            .copied()
            .unwrap_or_default()
    }

    pub(in crate::js::runtime) fn node_geometry(
        &mut self,
        node: NodeId,
    ) -> RuntimeResult<BoxGeometry> {
        if self.ensure_frame_layout(node)? {
            return Ok(self.cached_node_geometry(node));
        }
        let dom = self.dom.as_ref().unwrap();
        let viewport = dom.viewport;
        if !self.layout_geometry_current(viewport) {
            // Detached subtrees have no layout boxes. Follow shadow hosts
            // before deciding whether a document layout can affect this read.
            if dom.tree_root(node, true) != crate::html::Document::ROOT {
                return Ok(BoxGeometry::default());
            }
            let layout = self.measure_geometry(viewport)?;
            self.remember_layout_geometry(&layout, viewport);
        }
        Ok(self.cached_node_geometry(node))
    }

    pub(super) fn measure_geometry(&mut self, viewport: Viewport) -> RuntimeResult<LayoutPage> {
        if self.trace_enabled {
            eprintln!(
                "KAZE_LAYOUT geometry revision={}",
                self.dom.as_ref().unwrap().document.revision
            );
        }
        self.charge(self.dom.as_ref().unwrap().document.node_count().max(1))?;
        let dom = self.dom.as_mut().unwrap();
        if dom.measurement.is_none() {
            dom.measurement = Some(Box::new(Measurement {
                cascade: Default::default(),
                text: RasterMeasurer::new()
                    .map_err(|error| Error::new(ErrorKind::Type, error.to_string()))?,
            }));
        }
        let measure = dom.measurement.as_mut().unwrap();
        let cascade = measure
            .cascade
            .prepare(&dom.document, viewport, &dom.css_resources);
        // Reading a position also settles the styles that later changes in
        // this task start their transitions from.
        let clock = dom
            .animation_start
            .map(|start| start.elapsed().as_secs_f64());
        cascade.animation_time = clock;
        cascade.transitions = clock.map(|_| std::rc::Rc::clone(&dom.css_transitions));
        if clock.is_some() {
            dom.css_transitions.borrow_mut().begin_frame();
        }
        let layout = crate::layout::layout_with_cascade(
            &dom.document,
            &dom.css_resources,
            &dom.forms,
            viewport,
            &mut measure.text,
            cascade,
            false,
            false,
        );
        if clock.is_some() {
            dom.css_transitions.borrow_mut().end_frame();
        }
        dom.geometry_moving = cascade
            .pending_animation
            .get()
            .then(std::time::Instant::now);
        if cascade.has_container_queries && dom.animation_start.is_none() {
            let key = (dom.document.revision, dom.forms.revision, viewport);
            *dom.query_containers.get_mut() = Some((key, cascade.containers.clone()));
        }
        Ok(layout)
    }

    pub(super) fn offset_parent(&mut self, node: NodeId) -> RuntimeResult<Option<NodeId>> {
        use crate::{css::Position, html::forms::is_html};
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        if is_html(entry, "html") || is_html(entry, "body") {
            return Ok(None);
        }
        let candidates = crate::html::forms::ancestors(&dom.document, node)
            .filter(|&ancestor| dom.document.node(ancestor).name().is_some())
            .collect::<Vec<_>>();
        let Some(style) = self.computed_css(Some((node, None)))? else {
            return Ok(None);
        };
        if matches!(style.position, Position::Fixed) {
            return Ok(None);
        }
        for parent in candidates {
            let entry = self.dom.as_ref().unwrap().document.node(parent);
            if is_html(entry, "body")
                || matches!(entry.name(), Some("td" | "th" | "table"))
                    && style.position == Position::Static
                || self
                    .computed_css(Some((parent, None)))?
                    .is_some_and(|style| {
                        style.position != Position::Static || style.establishes_containing_block()
                    })
            {
                return Ok(Some(parent));
            }
        }
        Ok(None)
    }

    pub(in crate::js::runtime) fn used_grid_axis(
        &mut self,
        node: NodeId,
        axis: usize,
    ) -> RuntimeResult<crate::layout::UsedGridAxis> {
        self.node_geometry(node)?;
        Ok(self
            .geometry_for(node)
            .and_then(|geometry| geometry.grid_tracks.get(&node))
            .map_or_else(Default::default, |tracks| tracks[axis].clone()))
    }

    pub(super) fn layout_rect_value(&mut self, rect: Rect, readonly: bool) -> RuntimeResult<Value> {
        if let Some(factory) = self.intrinsics.rect_factory {
            return self.call(
                Value::Object(factory),
                Value::Undefined,
                vec![
                    Value::Number(rect.x),
                    Value::Number(rect.y),
                    Value::Number(rect.width),
                    Value::Number(rect.height),
                    Value::Boolean(readonly),
                ],
            );
        }
        let id = self.object(ObjectKind::Ordinary)?;
        for (name, value) in [
            ("x", rect.x),
            ("y", rect.y),
            ("width", rect.width),
            ("height", rect.height),
            ("top", rect.y),
            ("right", rect.right()),
            ("bottom", rect.bottom()),
            ("left", rect.x),
        ] {
            self.objects[id.0]
                .properties
                .insert(name.into(), Value::Number(value));
            self.objects[id.0].descriptors.insert(
                name.into(),
                crate::js::runtime::properties::Attributes::data(!readonly, true, true),
            );
        }
        Ok(Value::Object(id))
    }
}

/// Collect the line boxes of an inline element from its contents in order.
/// `area` holds everything seen before `rect`.
fn add_to_line(pieces: &mut HashMap<NodeId, Vec<Rect>>, node: NodeId, area: Rect, rect: Rect) {
    let same_line = |line: &Rect| {
        let shared = line.bottom().min(rect.bottom()) - line.y.max(rect.y);
        shared > 0.5 * line.height.min(rect.height)
    };
    if let Some(lines) = pieces.get_mut(&node) {
        match lines.last_mut() {
            Some(line) if same_line(line) => *line = union(*line, rect),
            _ => lines.push(rect),
        }
    } else if !same_line(&area) {
        pieces.insert(node, vec![area, rect]);
    }
}

pub(super) fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect {
        x,
        y,
        width: a.right().max(b.right()) - x,
        height: a.bottom().max(b.bottom()) - y,
    }
}

impl Realm {
    // CSSOM rectangles and pointer hits use the same sticky constraints as
    // painting. Keep normal-flow geometry for offsetTop and scroll extents.
    pub(super) fn ensure_hit_scene(&mut self) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        let viewport = dom.viewport;
        let revision = dom.scroll.revision;
        if self.layout_geometry_current(viewport)
            && dom
                .geometry
                .as_ref()
                .unwrap()
                .hit_scene
                .as_ref()
                .is_some_and(|(scroll, _)| *scroll == revision)
        {
            return Ok(());
        }
        let mut layout = self.measure_geometry(viewport)?;
        self.remember_layout_geometry(&layout, viewport);
        let dom = self.dom.as_mut().unwrap();
        let geometry = dom.geometry.as_mut().unwrap();
        layout.offset_scroll_contents(|id| {
            let offset = dom.scroll.offsets.get(&id)?;
            let entry = geometry.boxes.get(&id)?;
            Some(entry.clamp_scroll(*offset))
        });
        layout.position_viewport(viewport, self.window_scroll);
        if layout.has_viewport_positions() {
            for (_, fragment) in layout.fragments() {
                if let FragmentKind::Box(paint) = &fragment.kind
                    && let Some(offset) = paint.sticky_offset()
                    && let Some(entry) = fragment.node.and_then(|id| geometry.boxes.get_mut(&id))
                {
                    entry.sticky_offset = offset;
                }
            }
        }
        geometry.hit_scene = Some((revision, layout));
        Ok(())
    }

    pub(super) fn elements_at_point(
        &mut self,
        root: NodeId,
        x: f64,
        y: f64,
        all: bool,
    ) -> RuntimeResult<Vec<NodeId>> {
        let dom = self.dom.as_ref().unwrap();
        let viewport = dom.viewport;
        if !(0.0..viewport.width).contains(&x)
            || !(0.0..viewport.height).contains(&y)
            || (root != crate::html::Document::ROOT && !dom.shadow_hosts.contains_key(&root))
        {
            return Ok(Vec::new());
        }
        self.ensure_hit_scene()?;
        let dom = self.dom.as_ref().unwrap();
        let (_, layout) = dom.geometry.as_ref().unwrap().hit_scene.as_ref().unwrap();
        let x = x + self.window_scroll[0];
        let y = y + self.window_scroll[1];
        let hits = if all {
            layout.nodes_at(x, y)
        } else {
            layout.node_at(x, y).into_iter().collect()
        };
        let mut result = Vec::new();
        let mut seen = HashSet::default();
        for mut id in hits {
            while dom.document.node(id).name().is_none() {
                let Some(parent) = dom.tree_parent(id, true) else {
                    break;
                };
                id = parent;
            }
            // A document cannot expose the internals of a shadow tree.
            while dom.tree_root(id, false) != root {
                let Some(host) = dom.shadow_hosts.get(&dom.tree_root(id, false)) else {
                    break;
                };
                id = *host;
            }
            if dom.tree_root(id, false) == root
                && dom.document.node(id).name().is_some()
                && seen.insert(id)
            {
                result.push(id);
            }
        }
        if root == crate::html::Document::ROOT
            && (all || result.is_empty())
            && let Some(id) = dom
                .document
                .node(root)
                .children
                .iter()
                .copied()
                .find(|&id| dom.document.node(id).name().is_some())
            && seen.insert(id)
        {
            result.push(id);
        }
        Ok(result)
    }
}
