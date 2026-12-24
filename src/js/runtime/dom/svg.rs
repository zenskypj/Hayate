//! Native part of the SVG DOM: boxes, coordinate systems and path lengths.
use std::rc::Rc;

use super::{NodeId, Realm, RuntimeResult, Value};
use crate::{
    css::ComputedStyle,
    hash::HashMap,
    html::{Namespace, NodeKind},
    layout::{
        Affine, Rect,
        svg_shapes::{self, Artwork},
    },
};

/// Everything a geometry query of one element needs.
struct Query {
    styles: HashMap<NodeId, Rc<ComputedStyle>>,
    root: NodeId,
    size: [f64; 2],
}

impl Realm {
    /// Styles of the ancestors in the artwork, and of the contents when the
    /// result depends on them.
    fn svg_query(&mut self, node: NodeId, contents: bool) -> RuntimeResult<Option<Query>> {
        let document = &self.dom.as_ref().unwrap().document;
        let none = |_: NodeId| None;
        let artwork = Artwork {
            document,
            styles: &none,
        };
        let Some(root) = artwork.root(node) else {
            return Ok(None);
        };
        let mut nodes: Vec<_> = std::iter::successors(Some(node), |&id| {
            (id != root).then(|| document.node(id).parent)?
        })
        .collect();
        if contents {
            nodes.extend(
                document
                    .walk(node)
                    .filter(|(_, entry)| matches!(entry.kind, NodeKind::Element { .. }))
                    .map(|(id, _)| id),
            );
        }
        self.charge(nodes.len())?;
        let geometry = self.node_geometry(root)?;
        let mut styles = HashMap::default();
        for id in nodes {
            if let Some(style) = self.computed_css(Some((id, None)))? {
                styles.insert(id, Rc::new(style));
            }
        }
        Ok(Some(Query {
            styles,
            root,
            size: [geometry.content.width, geometry.content.height],
        }))
    }

    fn svg_measure<T>(
        &mut self,
        query: &Query,
        run: impl FnOnce(&Artwork<'_>, crate::layout::SvgOutliner<'_>) -> T,
    ) -> RuntimeResult<T> {
        if self.dom.as_ref().unwrap().measurement.is_none() {
            let viewport = self.dom.as_ref().unwrap().viewport;
            let layout = self.measure_geometry(viewport)?;
            self.remember_layout_geometry(&layout, viewport);
        }
        let dom = self.dom.as_mut().unwrap();
        let text = &mut dom.measurement.as_mut().unwrap().text;
        let artwork = Artwork {
            document: &dom.document,
            styles: &|id| query.styles.get(&id).map(Rc::as_ref),
        };
        use crate::layout::TextMeasurer;
        Ok(run(&artwork, &mut |font, value| {
            Some(("".into(), text.measure(font, value)))
        }))
    }

    /// From an element's coordinates to the client area.
    fn svg_screen_matrix(&mut self, node: NodeId, query: &Query) -> RuntimeResult<Option<Affine>> {
        let geometry = self.node_geometry(query.root)?;
        if !geometry.layout_box {
            return Ok(None);
        }
        let origin = Affine::translate(
            geometry.border.x + geometry.client_origin[0] + geometry.content.x,
            geometry.border.y + geometry.client_origin[1] + geometry.content.y,
        );
        let outer = self.client_matrix(query.root, false)?;
        let size = query.size;
        let inner = self.svg_measure(query, |artwork, _| artwork.matrix(node, size))?;
        Ok(inner.map(|inner| outer.multiply(origin).multiply(inner)))
    }

    fn svg_box(&mut self, node: NodeId, query: &Query) -> RuntimeResult<Option<Rect>> {
        let size = query.size;
        self.svg_measure(query, |artwork, measure| {
            let inherited = artwork.inherited(node, size)?;
            artwork.bounding_box(node, &inherited, measure, 0)
        })
    }

    /// The client rectangle of an element inside SVG artwork. None for
    /// everything that has a box of its own.
    pub(super) fn svg_client_rect(&mut self, node: NodeId) -> RuntimeResult<Option<Rect>> {
        let document = &self.dom.as_ref().unwrap().document;
        let inside = |id: NodeId| document.node(id).namespace() == Some(Namespace::Svg);
        if !inside(node) || !document.node(node).parent.is_some_and(inside) {
            return Ok(None);
        }
        if self.ensure_frame_layout(node)? {
            return Ok(None);
        }
        let Some(query) = self.svg_query(node, true)? else {
            return Ok(None);
        };
        let (Some(area), Some(matrix)) = (
            self.svg_box(node, &query)?,
            self.svg_screen_matrix(node, &query)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(matrix.bounds(area)))
    }

    /// Queries of the SVG prelude, as arrays of numbers:
    /// 0 bounding box, 1 matrix to the client area, 2 matrix to the nearest
    /// viewport, 3 outlines as polygons, 4 total advance of a text, 5 matrix
    /// of a transform list in text form.
    pub(super) fn svg_native(
        &mut self,
        operation: u32,
        subject: Value,
        extra: &[Value],
    ) -> RuntimeResult<Value> {
        if operation == 5 {
            let text = self.as_string(subject)?.to_string_lossy();
            return self.svg_matrix_value(svg_shapes::parse_transform(&text));
        }
        let node = self.node_id(&subject)?;
        let Some(query) = self.svg_query(node, matches!(operation, 0 | 4))? else {
            return Ok(Value::Null);
        };
        let size = query.size;
        match operation {
            0 => {
                let area = self.svg_box(node, &query)?.unwrap_or_default();
                self.svg_numbers([area.x, area.y, area.width, area.height])
            }
            1 => {
                let matrix = self.svg_screen_matrix(node, &query)?;
                self.svg_matrix_value(matrix)
            }
            2 => {
                let root = query.root;
                let matrix = self.svg_measure(&query, |artwork, _| {
                    let mut matrix = Affine::IDENTITY;
                    let mut current = node;
                    loop {
                        let inherited = artwork.inherited(current, size)?;
                        matrix = artwork
                            .contents_matrix(current, Some(root), &inherited)
                            .multiply(matrix);
                        let viewport = svg_shapes::is_svg(artwork.document.node(current), "svg");
                        if current == root || viewport && current != node {
                            return Some(matrix);
                        }
                        current = artwork.document.node(current).parent?;
                    }
                })?;
                self.svg_matrix_value(matrix)
            }
            3 => {
                let outline = self.svg_measure(&query, |artwork, _| {
                    let inherited = artwork.inherited(node, size)?;
                    svg_shapes::outline(artwork.document.node(node), &inherited)
                })?;
                let Some(outline) = outline else {
                    return Ok(Value::Null);
                };
                if let [Value::Number(x), Value::Number(y), reach] = extra {
                    let hit = match reach {
                        Value::Number(reach) => svg_shapes::near(&outline, [*x, *y], *reach),
                        _ => {
                            let inherited = self.svg_measure(&query, |artwork, _| {
                                artwork.inherited(node, size).map(|values| values.even_odd)
                            })?;
                            svg_shapes::inside(&outline, [*x, *y], inherited == Some(true))
                        }
                    };
                    return Ok(Value::Boolean(hit));
                }
                self.charge(outline.iter().map(Vec::len).sum::<usize>() / 4)?;
                let mut polygons = Vec::with_capacity(outline.len());
                for polygon in outline {
                    let numbers: Vec<f64> = polygon.into_iter().flatten().collect();
                    polygons.push(self.svg_numbers(numbers)?);
                }
                self.array_values(polygons.into_iter())
            }
            _ => {
                let advance = self.svg_measure(&query, |artwork, measure| {
                    let inherited = artwork.inherited(node, size)?;
                    artwork.text_advance(node, inherited, measure)
                })?;
                Ok(Value::Number(advance.unwrap_or(0.0)))
            }
        }
    }

    fn svg_numbers(&mut self, numbers: impl IntoIterator<Item = f64>) -> RuntimeResult<Value> {
        let values: Vec<_> = numbers.into_iter().map(Value::Number).collect();
        self.array_values(values.into_iter())
    }

    fn svg_matrix_value(&mut self, matrix: Option<Affine>) -> RuntimeResult<Value> {
        match matrix {
            Some(Affine { a, b, c, d, e, f }) => self.svg_numbers([a, b, c, d, e, f]),
            None => Ok(Value::Null),
        }
    }
}
