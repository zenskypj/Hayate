//! Geometry of the elements inside SVG artwork: outlines, bounding boxes,
//! coordinate systems and the element at a point.
use crate::{
    css::ComputedStyle,
    html::{Document, Namespace, Node, NodeId},
};

use super::{
    Affine, Rect,
    svg_text::{self, Inherited, Outliner, length, number},
};

type Polygon = Vec<[f64; 2]>;

/// Styles by node; absent for content that is not rendered.
pub(crate) type Styles<'a> = &'a dyn Fn(NodeId) -> Option<&'a ComputedStyle>;

pub(crate) fn is_svg(node: &Node, name: &str) -> bool {
    node.namespace() == Some(Namespace::Svg) && node.name() == Some(name)
}

fn numbers(text: &str) -> Vec<f64> {
    text.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map_while(number)
        .collect()
}

pub(crate) fn view_box(node: &Node) -> Option<[f64; 4]> {
    <[f64; 4]>::try_from(numbers(node.attribute("viewBox")?))
        .ok()
        .filter(|view| view[2] > 0.0 && view[3] > 0.0)
}

/// The mapping from the coordinates of a viewBox to a viewport at `area`.
fn view_matrix(node: &Node, view: [f64; 4], area: Rect) -> Affine {
    let align = node.attribute("preserveAspectRatio").unwrap_or_default();
    let mut scale = [area.width / view[2], area.height / view[3]];
    let align = align.trim().strip_prefix("defer").unwrap_or(align).trim();
    if !align.starts_with("none") {
        let uniform = if align.ends_with("slice") {
            scale[0].max(scale[1])
        } else {
            scale[0].min(scale[1])
        };
        scale = [uniform; 2];
    }
    let share = |low: &str, high: &str| {
        if align.contains(low) {
            0.0
        } else if align.contains(high) {
            1.0
        } else {
            0.5
        }
    };
    let spare = [
        area.width - view[2] * scale[0],
        area.height - view[3] * scale[1],
    ];
    Affine {
        a: scale[0],
        b: 0.0,
        c: 0.0,
        d: scale[1],
        e: area.x + spare[0] * share("xMin", "xMax") - view[0] * scale[0],
        f: area.y + spare[1] * share("YMin", "YMax") - view[1] * scale[1],
    }
}

/// The transform attribute in the syntax of SVG.
pub(crate) fn parse_transform(text: &str) -> Option<Affine> {
    let mut matrix = Affine::IDENTITY;
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (name, tail) = rest.split_once('(')?;
        let (inner, tail) = tail.split_once(')')?;
        rest = tail.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
        let values = numbers(inner);
        let step = match (name.trim(), values.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => Affine { a, b, c, d, e, f },
            ("translate", &[x]) => Affine::translate(x, 0.0),
            ("translate", &[x, y]) => Affine::translate(x, y),
            ("scale", &[x]) => Affine::scale(x, x),
            ("scale", &[x, y]) => Affine::scale(x, y),
            ("rotate", &[angle]) => Affine::rotate(angle.to_radians()),
            ("rotate", &[angle, x, y]) => Affine::translate(x, y)
                .multiply(Affine::rotate(angle.to_radians()))
                .multiply(Affine::translate(-x, -y)),
            ("skewX", &[angle]) => Affine {
                c: angle.to_radians().tan(),
                ..Affine::IDENTITY
            },
            ("skewY", &[angle]) => Affine {
                b: angle.to_radians().tan(),
                ..Affine::IDENTITY
            },
            _ => return None,
        };
        matrix = matrix.multiply(step);
    }
    Some(matrix)
}

fn arc(out: &mut Polygon, center: [f64; 2], radius: [f64; 2], from: f64, sweep: f64) {
    // Steps of five degrees include the extreme points on both axes.
    let steps = (sweep.abs() / 5.0).ceil().max(1.0) as usize;
    for step in 0..=steps {
        let angle = (from + sweep * step as f64 / steps as f64).to_radians();
        out.push([
            center[0] + radius[0] * angle.cos(),
            center[1] + radius[1] * angle.sin(),
        ]);
    }
}

/// The outline of a basic shape or path in its own coordinates. None for
/// every other element.
pub(crate) fn outline(node: &Node, inherited: &Inherited) -> Option<Vec<Polygon>> {
    if node.namespace() != Some(Namespace::Svg) {
        return None;
    }
    let [width, height] = inherited.size;
    let diagonal = ((width * width + height * height) / 2.0).sqrt();
    let read = |name: &str, base: f64| length(node.attribute(name)?, &inherited.font, base);
    let x = |name| read(name, width).unwrap_or(0.0);
    let y = |name| read(name, height).unwrap_or(0.0);
    Some(match node.name()? {
        "path" => {
            crate::js::path_polygons(node.attribute("d").unwrap_or_default()).unwrap_or_default()
        }
        "rect" => {
            let (left, top) = (x("x"), y("y"));
            let (w, h) = (x("width"), y("height"));
            if w <= 0.0 || h <= 0.0 {
                return Some(Vec::new());
            }
            let (rx, ry) = (read("rx", width), read("ry", height));
            let rx_used = rx.or(ry).unwrap_or(0.0).clamp(0.0, w / 2.0);
            let ry_used = ry.or(rx).unwrap_or(0.0).clamp(0.0, h / 2.0);
            let mut points = Vec::new();
            if rx_used > 0.0 && ry_used > 0.0 {
                for (corner, from) in [
                    ([left + w - rx_used, top + ry_used], -90.0),
                    ([left + w - rx_used, top + h - ry_used], 0.0),
                    ([left + rx_used, top + h - ry_used], 90.0),
                    ([left + rx_used, top + ry_used], 180.0),
                ] {
                    arc(&mut points, corner, [rx_used, ry_used], from, 90.0);
                }
            } else {
                points.extend([
                    [left, top],
                    [left + w, top],
                    [left + w, top + h],
                    [left, top + h],
                ]);
            }
            points.push(points[0]);
            vec![points]
        }
        "circle" | "ellipse" => {
            let radius = if node.name() == Some("circle") {
                [read("r", diagonal).unwrap_or(0.0); 2]
            } else {
                let (rx, ry) = (read("rx", width), read("ry", height));
                [rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0)]
            };
            if radius[0] <= 0.0 || radius[1] <= 0.0 {
                return Some(Vec::new());
            }
            let mut points = Vec::new();
            arc(&mut points, [x("cx"), y("cy")], radius, 0.0, 360.0);
            vec![points]
        }
        "line" => vec![vec![[x("x1"), y("y1")], [x("x2"), y("y2")]]],
        name @ ("polyline" | "polygon") => {
            let values = numbers(node.attribute("points").unwrap_or_default());
            let mut points: Polygon = values.chunks_exact(2).map(|p| [p[0], p[1]]).collect();
            if name == "polygon" && points.len() > 1 {
                points.push(points[0]);
            }
            vec![points]
        }
        _ => return None,
    })
}

fn bounds<'a>(points: impl Iterator<Item = &'a [f64; 2]>) -> Option<Rect> {
    let mut edges: Option<[f64; 4]> = None;
    for &[x, y] in points {
        let [left, top, right, bottom] = edges.unwrap_or([x, y, x, y]);
        edges = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
    }
    edges.map(|[left, top, right, bottom]| Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

/// A view of a document's artwork for geometry queries.
pub(crate) struct Artwork<'a> {
    pub document: &'a Document,
    pub styles: Styles<'a>,
}

/// An element that can be hit, with its outline in the root's viewport.
#[derive(Debug)]
pub(crate) struct Region {
    pub node: NodeId,
    outline: Vec<Polygon>,
    area: Rect,
    filled: bool,
    even_odd: bool,
    /// Half of the stroke width, or zero without a stroke.
    reach: f64,
}

impl<'a> Artwork<'a> {
    /// The outermost svg element around `node`, if the node is SVG content.
    pub fn root(&self, node: NodeId) -> Option<NodeId> {
        std::iter::successors(Some(node), |&id| self.document.node(id).parent)
            .take_while(|&id| self.document.node(id).namespace() == Some(Namespace::Svg))
            .last()
            .filter(|&id| is_svg(self.document.node(id), "svg"))
    }

    /// Values inherited by the contents of `node`. `size` is the size of the
    /// outermost viewport.
    pub fn inherited(&self, node: NodeId, size: [f64; 2]) -> Option<Inherited> {
        let root = self.root(node)?;
        let mut path: Vec<_> =
            std::iter::successors(Some(node), |&id| self.document.node(id).parent)
                .take_while(|&id| id != root)
                .collect();
        path.reverse();
        let mut values = Inherited::new(self.document.node(root), (self.styles)(root), size);
        let mut parent = root;
        for id in path {
            values = values.child(
                self.document.node(id),
                (self.styles)(id),
                (self.styles)(parent),
            );
            parent = id;
        }
        Some(values)
    }

    /// The transform of an element itself, without the viewBox it may have.
    /// CSS replaces the attribute.
    pub fn transform(&self, node: NodeId, own: &Inherited) -> Affine {
        self.css_transform(node, own)
            .or_else(|| parse_transform(self.document.node(node).attribute("transform")?))
            .unwrap_or(Affine::IDENTITY)
    }

    /// The transform that style sheets give an element.
    pub fn css_transform(&self, node: NodeId, own: &Inherited) -> Option<Affine> {
        let style = (self.styles)(node)?;
        let steps: Vec<_> = style
            .individual_transforms()
            .chain(style.transform.iter().cloned())
            .collect();
        if steps.is_empty() {
            return None;
        }
        let own_box = matches!(
            style.svg_text("transform-box"),
            Some("fill-box" | "content-box" | "border-box" | "stroke-box")
        );
        let area = own_box
            .then(|| self.bounding_box(node, own, &mut |_, _| None, 0))
            .flatten()
            .unwrap_or(Rect {
                width: own.size[0],
                height: own.size[1],
                ..Rect::default()
            });
        let origin = style.svg_origin();
        let x = area.x + origin[0].resolve(area.width);
        let y = area.y + origin[1].resolve(area.height);
        Some(
            Affine::translate(x, y)
                .multiply(super::transform_matrix(area, &steps))
                .multiply(Affine::translate(-x, -y)),
        )
    }

    /// From the contents of `node` to its parent's coordinates. For the root
    /// this is the mapping to a viewport of `size` at the origin.
    pub fn contents_matrix(
        &self,
        node: NodeId,
        root: Option<NodeId>,
        inherited: &Inherited,
    ) -> Affine {
        let element = self.document.node(node);
        let [width, height] = inherited.size;
        if root == Some(node) {
            return self.root_matrix(node, inherited.viewport);
        }
        let own = self.transform(node, inherited);
        let read = |name: &str, base: f64| {
            element
                .attribute(name)
                .and_then(|value| length(value, &inherited.font, base))
        };
        if is_svg(element, "svg") {
            let area = Rect {
                x: read("x", width).unwrap_or(0.0),
                y: read("y", height).unwrap_or(0.0),
                width: read("width", width).unwrap_or(width),
                height: read("height", height).unwrap_or(height),
            };
            return own.multiply(view_box(element).map_or_else(
                || Affine::translate(area.x, area.y),
                |view| view_matrix(element, view, area),
            ));
        }
        own
    }

    fn root_matrix(&self, root: NodeId, size: [f64; 2]) -> Affine {
        let node = self.document.node(root);
        let area = Rect {
            width: size[0],
            height: size[1],
            ..Rect::default()
        };
        view_box(node).map_or(Affine::IDENTITY, |view| view_matrix(node, view, area))
    }

    /// From the coordinates of `node` to the viewport of the root.
    pub fn matrix(&self, node: NodeId, size: [f64; 2]) -> Option<Affine> {
        let root = self.root(node)?;
        let mut matrix = Affine::IDENTITY;
        let mut current = node;
        loop {
            let inherited = self.inherited(current, size)?;
            matrix = self
                .contents_matrix(current, Some(root), &inherited)
                .multiply(matrix);
            if current == root {
                return Some(matrix);
            }
            current = self.document.node(current).parent?;
        }
    }

    fn hidden(&self, node: NodeId) -> bool {
        self.document.node(node).attribute("display") == Some("none")
            || (self.styles)(node).is_some_and(|style| style.display == crate::css::Display::None)
    }

    fn target(&self, node: NodeId) -> Option<NodeId> {
        let element = self.document.node(node);
        let name = element
            .attribute("href")
            .or_else(|| element.attribute("xlink:href"))?
            .trim()
            .strip_prefix('#')?;
        self.document.element_by_id(name)
    }

    pub fn text_advance(
        &self,
        node: NodeId,
        inherited: Inherited,
        measure: Outliner<'_>,
    ) -> Option<f64> {
        svg_text::extent(self.document, node, inherited, self.styles, measure)
            .map(|(_, advance)| advance)
    }

    /// getBBox(): the union of the geometry in the element's own coordinates,
    /// without strokes.
    pub fn bounding_box(
        &self,
        node: NodeId,
        inherited: &Inherited,
        measure: Outliner<'_>,
        depth: usize,
    ) -> Option<Rect> {
        if depth > 32 {
            return None;
        }
        let element = self.document.node(node);
        if let Some(polygons) = outline(element, inherited) {
            return bounds(polygons.iter().flatten());
        }
        let read = |name: &str, base: f64| {
            element
                .attribute(name)
                .and_then(|value| length(value, &inherited.font, base))
        };
        let [width, height] = inherited.size;
        match element.name()? {
            "text" => {
                svg_text::extent(self.document, node, inherited.clone(), self.styles, measure)
                    .map(|(area, _)| area)
            }
            "image" | "foreignObject" => Some(Rect {
                x: read("x", width).unwrap_or(0.0),
                y: read("y", height).unwrap_or(0.0),
                width: read("width", width).unwrap_or(0.0),
                height: read("height", height).unwrap_or(0.0),
            }),
            "use" => {
                let target = self.target(node)?;
                let inner = inherited.child(self.document.node(target), None, None);
                let area = self.bounding_box(target, &inner, measure, depth + 1)?;
                let area = self.transform(target, &inner).bounds(area);
                Some(area.offset(
                    read("x", width).unwrap_or(0.0),
                    read("y", height).unwrap_or(0.0),
                ))
            }
            "svg" | "g" | "a" | "switch" | "symbol" | "clipPath" | "mask" | "pattern"
            | "marker" => {
                let mut result: Option<Rect> = None;
                for &child in &element.children {
                    let entry = self.document.node(child);
                    if entry.namespace() != Some(Namespace::Svg)
                        || self.hidden(child)
                        || matches!(
                            entry.name(),
                            Some("symbol" | "clipPath" | "mask" | "pattern" | "marker" | "defs")
                        )
                    {
                        continue;
                    }
                    let inner = inherited.child(entry, (self.styles)(child), (self.styles)(node));
                    let Some(area) = self.bounding_box(child, &inner, &mut *measure, depth + 1)
                    else {
                        continue;
                    };
                    let area = self.transform(child, &inner).bounds(area);
                    result = Some(result.map_or(area, |all| all.union(area)));
                }
                result
            }
            _ => None,
        }
    }
}

impl Artwork<'_> {
    /// Everything in the artwork that can be the target of a pointer, in
    /// paint order.
    pub fn regions(&self, root: NodeId, size: [f64; 2], measure: Outliner<'_>) -> Vec<Region> {
        let inherited = Inherited::new(self.document.node(root), (self.styles)(root), size);
        let matrix = self.root_matrix(root, size);
        let mut regions = Vec::new();
        self.add_regions(root, None, matrix, &inherited, measure, 0, &mut regions);
        regions
    }

    /// `target` is the use element whose copy is being visited.
    #[allow(clippy::too_many_arguments)]
    fn add_regions(
        &self,
        parent: NodeId,
        target: Option<NodeId>,
        matrix: Affine,
        inherited: &Inherited,
        measure: Outliner<'_>,
        depth: usize,
        out: &mut Vec<Region>,
    ) {
        if depth > 32 {
            return;
        }
        for &child in &self.document.node(parent).children {
            if out.len() >= 20_000 {
                return;
            }
            let entry = self.document.node(child);
            if entry.namespace() != Some(Namespace::Svg)
                || self.hidden(child)
                || matches!(
                    entry.name(),
                    Some("defs" | "symbol" | "clipPath" | "mask" | "pattern" | "marker")
                )
            {
                continue;
            }
            let own = inherited.child(entry, (self.styles)(child), (self.styles)(parent));
            self.add_region(child, target, matrix, &own, &mut *measure, depth, out);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_region(
        &self,
        node: NodeId,
        target: Option<NodeId>,
        matrix: Affine,
        own: &Inherited,
        measure: Outliner<'_>,
        depth: usize,
        out: &mut Vec<Region>,
    ) {
        let entry = self.document.node(node);
        let matrix = matrix.multiply(self.contents_matrix(node, None, own));
        match entry.name() {
            Some("g" | "a" | "svg" | "switch") => {
                self.add_regions(node, target, matrix, own, measure, depth + 1, out);
                return;
            }
            Some("use") => {
                let Some(copied) = self.target(node) else {
                    return;
                };
                let offset = ["x", "y"].map(|name| {
                    entry
                        .attribute(name)
                        .and_then(|value| {
                            length(value, &own.font, own.size[usize::from(name == "y")])
                        })
                        .unwrap_or(0.0)
                });
                let matrix = matrix.multiply(Affine::translate(offset[0], offset[1]));
                let element = self.document.node(copied);
                let inner = own.child(element, None, None);
                let target = target.or(Some(node));
                if element.name() == Some("symbol") {
                    self.add_regions(copied, target, matrix, &inner, measure, depth + 1, out);
                } else if depth < 32 {
                    self.add_region(copied, target, matrix, &inner, measure, depth + 1, out);
                }
                return;
            }
            _ => {}
        }
        let style = (self.styles)(node);
        let events = entry.attribute("pointer-events").unwrap_or_default();
        if events == "none" || style.is_some_and(|style| !style.pointer_events || !style.visible) {
            return;
        }
        let shape = outline(entry, own);
        let always = shape.is_none() || matches!(events, "all" | "fill" | "bounding-box");
        let filled = always || own.filled();
        let stroke = if own.stroked() || matches!(events, "all" | "stroke") {
            own.stroke_width
        } else {
            0.0
        };
        if !filled && stroke <= 0.0 {
            return;
        }
        let polygons = match shape {
            Some(polygons) => polygons,
            None => {
                let Some(area) = self.bounding_box(node, own, measure, depth) else {
                    return;
                };
                vec![vec![
                    [area.x, area.y],
                    [area.right(), area.y],
                    [area.right(), area.bottom()],
                    [area.x, area.bottom()],
                ]]
            }
        };
        let outline: Vec<Polygon> = polygons
            .into_iter()
            .map(|polygon| {
                polygon
                    .into_iter()
                    .map(|[x, y]| <[f64; 2]>::from(matrix.apply(x, y)))
                    .collect()
            })
            .collect();
        let Some(area) = bounds(outline.iter().flatten()) else {
            return;
        };
        let scale = (matrix.a * matrix.d - matrix.b * matrix.c).abs().sqrt();
        let reach = stroke * scale / 2.0;
        out.push(Region {
            node: target.unwrap_or(node),
            outline,
            area: Rect {
                x: area.x - reach,
                y: area.y - reach,
                width: area.width + 2.0 * reach,
                height: area.height + 2.0 * reach,
            },
            filled,
            even_odd: own.even_odd,
            reach,
        });
    }
}

impl Region {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        if x < self.area.x || y < self.area.y || x > self.area.right() || y > self.area.bottom() {
            return false;
        }
        self.filled && inside(&self.outline, [x, y], self.even_odd)
            || self.reach > 0.0 && near(&self.outline, [x, y], self.reach)
    }
}

pub(crate) fn inside(outline: &[Polygon], [x, y]: [f64; 2], even_odd: bool) -> bool {
    let mut winding = 0;
    for polygon in outline {
        let closing = polygon.last().zip(polygon.first());
        let edges = polygon.windows(2).map(|pair| (&pair[0], &pair[1]));
        for (&[x1, y1], &[x2, y2]) in edges.chain(closing) {
            if (y1 <= y) != (y2 <= y) && x1 + (y - y1) / (y2 - y1) * (x2 - x1) > x {
                winding += if y2 > y1 { 1 } else { -1 };
            }
        }
    }
    if even_odd {
        winding % 2 != 0
    } else {
        winding != 0
    }
}

pub(crate) fn near(outline: &[Polygon], [x, y]: [f64; 2], reach: f64) -> bool {
    outline.iter().any(|polygon| {
        polygon.windows(2).any(|pair| {
            let [[x1, y1], [x2, y2]] = [pair[0], pair[1]];
            let (dx, dy) = (x2 - x1, y2 - y1);
            let square = dx * dx + dy * dy;
            let along = if square > 0.0 {
                (((x - x1) * dx + (y - y1) * dy) / square).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (x1 + dx * along - x).hypot(y1 + dy * along - y) <= reach
        })
    })
}

/// The topmost region at a point of the artwork's viewport.
pub(crate) fn hit(regions: &[Region], x: f64, y: f64) -> Option<NodeId> {
    regions
        .iter()
        .rev()
        .find(|region| region.contains(x, y))
        .map(|region| region.node)
}
