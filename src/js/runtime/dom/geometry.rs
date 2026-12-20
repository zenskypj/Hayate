use std::collections::HashMap;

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
    pub vertical: bool,
    pub layout_box: bool,
    pub(super) viewport_fixed: bool,
    pub(super) transform: Option<crate::layout::Affine>,
}

pub(super) struct Measurement {
    cascade: crate::css::LayoutCascade,
    text: RasterMeasurer,
}

pub(super) struct Geometry {
    document_revision: u64,
    form_revision: u64,
    viewport: Viewport,
    boxes: HashMap<NodeId, BoxGeometry>,
    grid_tracks: HashMap<NodeId, [Vec<f64>; 2]>,
    // Only retain the hit-test scene when a script actually requests it.
    hit_scene: Option<(u64, LayoutPage)>,
}

impl Realm {
    pub(in crate::js::runtime) fn remember_layout_geometry(
        &mut self,
        layout: &LayoutPage,
        viewport: Viewport,
    ) {
        let dom = self.dom.as_mut().unwrap();
        let mut boxes = HashMap::<NodeId, BoxGeometry>::new();
        let mut inline = HashMap::<NodeId, Rect>::new();
        let mut clips = HashMap::<NodeId, Rect>::new();
        for (rect, fragment) in layout.fragments() {
            let Some(node) = fragment.node else {
                continue;
            };
            match &fragment.kind {
                FragmentKind::Box(paint)
                    if !paint.generated && (rect.width > 0.0 || rect.height > 0.0) =>
                {
                    let [top, right, bottom, left] = paint.border_width;
                    let [pad_top, pad_right, pad_bottom, pad_left] = paint.padding;
                    let client = [
                        (rect.width - left - right).max(0.0),
                        (rect.height - top - bottom - paint.horizontal_scrollbar).max(0.0),
                    ];
                    let content = Rect {
                        x: pad_left,
                        y: pad_top,
                        width: (client[0] - pad_left - pad_right).max(0.0),
                        height: (client[1] - pad_top - pad_bottom).max(0.0),
                    };
                    boxes
                        .entry(node)
                        .and_modify(|entry| entry.border = union(entry.border, rect))
                        .or_insert_with(|| {
                            if paint.clip {
                                clips.insert(
                                    node,
                                    Rect {
                                        x: rect.x + left,
                                        y: rect.y + top,
                                        width: client[0],
                                        height: client[1],
                                    },
                                );
                            }
                            BoxGeometry {
                                border: rect,
                                content,
                                overflow: client,
                                client,
                                client_origin: [left, top],
                                scroll: [
                                    client[0] + paint.scroll_max[0],
                                    client[1] + paint.scroll_max[1],
                                ],
                                vertical: paint.vertical_writing,
                                layout_box: true,
                                viewport_fixed: paint.viewport_fixed,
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
                    let mut parent = dom.document.dom_parent(node);
                    while let Some(node) = parent {
                        if boxes.contains_key(&node) || dom.document.node(node).name().is_none() {
                            break;
                        }
                        inline
                            .entry(node)
                            .and_modify(|area| *area = union(*area, rect))
                            .or_insert(rect);
                        parent = dom.document.dom_parent(node);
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
        let mut extents: HashMap<NodeId, [f64; 2]> = HashMap::new();
        for (mut rect, fragment) in layout.fragments() {
            if matches!(&fragment.kind, FragmentKind::Box(paint) if paint.viewport_fixed) {
                continue;
            }
            let mut parent = fragment.node.and_then(|node| {
                if matches!(&fragment.kind, FragmentKind::Box(paint) if paint.generated) {
                    Some(node)
                } else {
                    dom.document.dom_parent(node)
                }
            });
            while let Some(node) = parent {
                let Some(entry) = boxes.get(&node) else {
                    parent = dom.document.dom_parent(node);
                    continue;
                };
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
                parent = dom.document.dom_parent(node);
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
            entry.overflow[0] = entry.overflow[0].max(entry.client[0]);
            entry.overflow[1] = entry.overflow[1].max(entry.client[1]);
        }
        dom.geometry = Some(Geometry {
            document_revision: dom.document.revision,
            form_revision: dom.forms.revision,
            viewport,
            boxes,
            grid_tracks: layout.grid_tracks.clone(),
            hit_scene: None,
        });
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
        self.dom
            .as_ref()
            .unwrap()
            .geometry
            .as_ref()
            .and_then(|geometry| geometry.boxes.get(&node))
            .copied()
            .unwrap_or_default()
    }

    pub(in crate::js::runtime) fn node_geometry(
        &mut self,
        node: NodeId,
    ) -> RuntimeResult<BoxGeometry> {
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

    fn measure_geometry(&mut self, viewport: Viewport) -> RuntimeResult<LayoutPage> {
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
                        style.position != Position::Static || style.has_transform()
                    })
            {
                return Ok(Some(parent));
            }
        }
        Ok(None)
    }

    pub(in crate::js::runtime) fn grid_track_sizes(
        &mut self,
        node: NodeId,
        axis: usize,
    ) -> RuntimeResult<Vec<f64>> {
        self.node_geometry(node)?;
        let dom = self.dom.as_ref().unwrap();
        Ok(dom
            .geometry
            .as_ref()
            .and_then(|geometry| geometry.grid_tracks.get(&node))
            .map_or_else(Vec::new, |tracks| tracks[axis].clone()))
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

fn union(a: Rect, b: Rect) -> Rect {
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
        let revision = dom.scroll.revision;
        if !self.layout_geometry_current(viewport)
            || dom
                .geometry
                .as_ref()
                .and_then(|g| g.hit_scene.as_ref())
                .is_none_or(|(scroll, _)| *scroll != revision)
        {
            let mut layout = self.measure_geometry(viewport)?;
            self.remember_layout_geometry(&layout, viewport);
            let dom = self.dom.as_mut().unwrap();
            layout.offset_scroll_contents(|id| dom.scroll.offsets.get(&id).copied());
            layout.update_sticky(viewport, self.window_scroll[1]);
            if self.window_scroll != [0.0; 2] {
                // Hit coordinates below are in document space. Fixed boxes
                // are anchored to the viewport, including their descendants.
                let mut pending: Vec<_> = layout.fragments.iter_mut().collect();
                while let Some(fragment) = pending.pop() {
                    if matches!(&fragment.kind, FragmentKind::Box(paint) if paint.viewport_fixed) {
                        fragment.rect = fragment
                            .rect
                            .offset(self.window_scroll[0], self.window_scroll[1]);
                    } else {
                        pending.extend(&mut fragment.children);
                    }
                }
            }
            dom.geometry.as_mut().unwrap().hit_scene = Some((revision, layout));
        }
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
        let mut seen = std::collections::HashSet::new();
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
