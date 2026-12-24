//! CSS Shapes for `clip-path`, flattened into polygons once the size of the
//! reference box is known.
use super::{
    Component, Length, Token, Units, ident, length, non_space, paint_image::position, radius,
    serialized,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ShapeRadius {
    ClosestSide,
    FarthestSide,
    Length(Length),
}

type Polygons = Vec<Vec<[f64; 2]>>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ClipPath {
    Inset([Length; 4], Option<[[Length; 2]; 4]>),
    Rect([Option<Length>; 4], Option<[[Length; 2]; 4]>),
    Circle(ShapeRadius, [Length; 2]),
    Ellipse([ShapeRadius; 2], [Length; 2]),
    Polygon(bool, Vec<[Length; 2]>),
    Path(bool, Arc<Polygons>, Arc<str>),
}

/// A clip in the coordinates of the border box.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClipShape {
    pub even_odd: bool,
    pub polygons: Vec<Vec<[f64; 2]>>,
}

impl ClipShape {
    pub(crate) fn contains(&self, x: f64, y: f64) -> bool {
        let mut winding = 0;
        let mut crossings = 0;
        for polygon in &self.polygons {
            for (i, &[x1, y1]) in polygon.iter().enumerate() {
                let [x2, y2] = polygon[(i + 1) % polygon.len()];
                if (y1 <= y) != (y2 <= y) && x < x1 + (y - y1) / (y2 - y1) * (x2 - x1) {
                    winding += if y2 > y1 { 1 } else { -1 };
                    crossings += 1;
                }
            }
        }
        if self.even_odd {
            crossings % 2 == 1
        } else {
            winding != 0
        }
    }

    /// Left, top, right and bottom.
    pub(crate) fn bounds(&self) -> Option<[f64; 4]> {
        self.polygons
            .iter()
            .flatten()
            .fold(None, |area: Option<[f64; 4]>, &[x, y]| {
                Some(area.map_or([x, y, x, y], |[l, t, r, b]| {
                    [l.min(x), t.min(y), r.max(x), b.max(y)]
                }))
            })
    }
}

fn arc(points: &mut Vec<[f64; 2]>, center: [f64; 2], radii: [f64; 2], start: f64, sweep: f64) {
    let largest = radii[0].max(radii[1]).max(1.0);
    let steps = (largest.sqrt() * 8.0 * sweep.abs() / std::f64::consts::TAU)
        .ceil()
        .clamp(6.0, 512.0) as usize;
    for step in 0..=steps {
        let (sin, cos) = (start + sweep * step as f64 / steps as f64).sin_cos();
        points.push([center[0] + radii[0] * cos, center[1] + radii[1] * sin]);
    }
}

fn rounded([left, top, right, bottom]: [f64; 4], corners: [[f64; 2]; 4]) -> Vec<[f64; 2]> {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut points = Vec::new();
    for (i, [rx, ry]) in corners.into_iter().enumerate() {
        let (x, inward) = if i == 0 || i == 3 {
            (left, 1.0)
        } else {
            (right, -1.0)
        };
        let (y, down) = if i < 2 { (top, 1.0) } else { (bottom, -1.0) };
        if rx <= 0.0 || ry <= 0.0 {
            points.push([x, y]);
        } else {
            arc(
                &mut points,
                [x + inward * rx, y + down * ry],
                [rx, ry],
                PI + FRAC_PI_2 * i as f64,
                FRAC_PI_2,
            );
        }
    }
    points
}

impl ClipPath {
    /// The clip for a box of this size. An empty shape hides everything.
    pub(crate) fn resolve(&self, width: f64, height: f64) -> ClipShape {
        let mut even_odd = false;
        let polygons = match self {
            Self::Inset(..) | Self::Rect(..) => {
                let (edges, corners) = match self {
                    Self::Inset([top, right, bottom, left], corners) => {
                        let meet = |start: f64, end: f64, size: f64| {
                            if start + end > size {
                                let at = size * (start / (start + end));
                                (at, at)
                            } else {
                                (start, size - end)
                            }
                        };
                        let (left, right) = meet(left.resolve(width), right.resolve(width), width);
                        let (top, bottom) =
                            meet(top.resolve(height), bottom.resolve(height), height);
                        ([left, top, right, bottom], corners)
                    }
                    Self::Rect([top, right, bottom, left], corners) => {
                        let left = left.map_or(0.0, |v| v.resolve(width));
                        let top = top.map_or(0.0, |v| v.resolve(height));
                        (
                            [
                                left,
                                top,
                                right.map_or(width, |v| v.resolve(width)).max(left),
                                bottom.map_or(height, |v| v.resolve(height)).max(top),
                            ],
                            corners,
                        )
                    }
                    _ => unreachable!(),
                };
                let area = crate::layout::Rect {
                    x: edges[0],
                    y: edges[1],
                    width: edges[2] - edges[0],
                    height: edges[3] - edges[1],
                };
                let corners = corners.map_or([[0.0; 2]; 4], |corners| {
                    // Percentages refer to the reference box, not the inset.
                    let corners = corners.map(|[x, y]| {
                        [Length::px(x.resolve(width)), Length::px(y.resolve(height))]
                    });
                    crate::layout::borders::corner_radii(area, corners).map(|(x, y)| [x, y])
                });
                vec![rounded(edges, corners)]
            }
            Self::Circle(radius, center) => {
                let [x, y] = [center[0].resolve(width), center[1].resolve(height)];
                let sides = [x.abs(), (width - x).abs(), y.abs(), (height - y).abs()];
                let radius = match radius {
                    ShapeRadius::ClosestSide => sides.into_iter().fold(f64::MAX, f64::min),
                    ShapeRadius::FarthestSide => sides.into_iter().fold(0.0, f64::max),
                    ShapeRadius::Length(v) => {
                        v.resolve((width * width + height * height).sqrt() / 2f64.sqrt())
                    }
                };
                let mut points = Vec::new();
                arc(&mut points, [x, y], [radius; 2], 0.0, std::f64::consts::TAU);
                vec![points]
            }
            Self::Ellipse(radii, center) => {
                let extents = [width, height];
                let at = [center[0].resolve(width), center[1].resolve(height)];
                let radii = std::array::from_fn(|i| {
                    let sides = [at[i].abs(), (extents[i] - at[i]).abs()];
                    match radii[i] {
                        ShapeRadius::ClosestSide => sides[0].min(sides[1]),
                        ShapeRadius::FarthestSide => sides[0].max(sides[1]),
                        ShapeRadius::Length(v) => v.resolve(extents[i]),
                    }
                });
                let mut points = Vec::new();
                arc(&mut points, at, radii, 0.0, std::f64::consts::TAU);
                vec![points]
            }
            Self::Polygon(rule, points) => {
                even_odd = *rule;
                vec![
                    points
                        .iter()
                        .map(|[x, y]| [x.resolve(width), y.resolve(height)])
                        .collect(),
                ]
            }
            Self::Path(rule, polygons, _) => {
                even_odd = *rule;
                polygons.as_ref().clone()
            }
        };
        ClipShape { even_odd, polygons }
    }

    /// Whether the clip is an axis-aligned rectangle.
    pub(crate) fn is_rectangle(&self) -> bool {
        matches!(self, Self::Inset(_, None) | Self::Rect(_, None))
    }

    pub(super) fn css(&self) -> String {
        let round = |corners: &Option<[[Length; 2]; 4]>| {
            corners.map_or_else(String::new, |corners| {
                let axis =
                    |i: usize| serialized::shorthand(corners.map(|c| serialized::length(c[i])));
                let (x, y) = (axis(0), axis(1));
                if x == y {
                    format!(" round {x}")
                } else {
                    format!(" round {x} / {y}")
                }
            })
        };
        let radius = |radius: &ShapeRadius| match radius {
            ShapeRadius::ClosestSide => "closest-side".into(),
            ShapeRadius::FarthestSide => "farthest-side".into(),
            ShapeRadius::Length(v) => serialized::length(*v),
        };
        let at =
            |[x, y]: [Length; 2]| format!("at {} {}", serialized::length(x), serialized::length(y));
        let rule = |even_odd: bool| if even_odd { "evenodd, " } else { "" };
        match self {
            Self::Inset(sides, corners) => format!(
                "inset({}{})",
                serialized::shorthand(sides.map(serialized::length)),
                round(corners)
            ),
            Self::Rect(sides, corners) => {
                let sides = sides
                    .map(|side| side.map_or_else(|| "auto".into(), serialized::length))
                    .join(" ");
                format!("rect({sides}{})", round(corners))
            }
            Self::Circle(ShapeRadius::ClosestSide, center) => format!("circle({})", at(*center)),
            Self::Circle(r, center) => format!("circle({} {})", radius(r), at(*center)),
            Self::Ellipse([ShapeRadius::ClosestSide, ShapeRadius::ClosestSide], center) => {
                format!("ellipse({})", at(*center))
            }
            Self::Ellipse([x, y], center) => {
                format!("ellipse({} {} {})", radius(x), radius(y), at(*center))
            }
            Self::Polygon(even_odd, points) => {
                let points: Vec<_> = points
                    .iter()
                    .map(|[x, y]| format!("{} {}", serialized::length(*x), serialized::length(*y)))
                    .collect();
                format!("polygon({}{})", rule(*even_odd), points.join(", "))
            }
            Self::Path(even_odd, _, text) => format!(
                "path({}{})",
                rule(*even_odd),
                serialized::serialize_components(&[Component::Token(Token::String(
                    text.to_string()
                ))])
            ),
        }
    }

    pub(super) fn interpolate(a: &Self, b: &Self, at: f64) -> Option<Self> {
        let mix = |a: Length, b: Length| Length {
            pixels: a.pixels + (b.pixels - a.pixels) * at,
            percent: a.percent + (b.percent - a.percent) * at,
        };
        let pair = |a: [Length; 2], b: [Length; 2]| [mix(a[0], b[0]), mix(a[1], b[1])];
        let radius = |a: ShapeRadius, b: ShapeRadius| match (a, b) {
            (ShapeRadius::Length(a), ShapeRadius::Length(b)) => {
                Some(ShapeRadius::Length(mix(a, b)))
            }
            _ => (a == b).then_some(a),
        };
        Some(match (a, b) {
            (Self::Inset(a, x), Self::Inset(b, y)) => {
                let square = [[Length::ZERO; 2]; 4];
                let corners = (x.is_some() || y.is_some()).then(|| {
                    let (x, y) = (x.unwrap_or(square), y.unwrap_or(square));
                    std::array::from_fn(|i| pair(x[i], y[i]))
                });
                Self::Inset(std::array::from_fn(|i| mix(a[i], b[i])), corners)
            }
            (Self::Circle(a, x), Self::Circle(b, y)) => Self::Circle(radius(*a, *b)?, pair(*x, *y)),
            (Self::Ellipse(a, x), Self::Ellipse(b, y)) => {
                Self::Ellipse([radius(a[0], b[0])?, radius(a[1], b[1])?], pair(*x, *y))
            }
            (Self::Polygon(rule, a), Self::Polygon(other, b))
                if rule == other && a.len() == b.len() =>
            {
                Self::Polygon(*rule, a.iter().zip(b).map(|(a, b)| pair(*a, *b)).collect())
            }
            _ => return None,
        })
    }
}

fn split_at<'a, 'b>(
    values: &'a [&'b Component],
    word: &str,
) -> (&'a [&'b Component], Option<&'a [&'b Component]>) {
    match values
        .iter()
        .position(|v| ident(v).is_some_and(|s| s.eq_ignore_ascii_case(word)))
    {
        Some(i) => (&values[..i], Some(&values[i + 1..])),
        None => (values, None),
    }
}

fn corners(values: Option<&[&Component]>, units: Units) -> Option<Option<[[Length; 2]; 4]>> {
    values.map_or(Some(None), |values| radius(values, units).map(Some))
}

pub(super) fn parse(value: &Component, units: Units) -> Option<Option<Arc<ClipPath>>> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
        return Some(None);
    }
    let Component::Function { name, arguments } = value else {
        return None;
    };
    let units = Units {
        length_percentage: true,
        ..units
    };
    let values = non_space(arguments);
    let shape_radius = |value: &Component| match ident(value).map(str::to_ascii_lowercase) {
        Some(word) => match word.as_str() {
            "closest-side" => Some(ShapeRadius::ClosestSide),
            "farthest-side" => Some(ShapeRadius::FarthestSide),
            _ => None,
        },
        None => length(value, units)
            .filter(|v| v.pixels >= 0.0 && v.percent >= 0.0)
            .map(ShapeRadius::Length),
    };
    let center = |values: Option<&[&Component]>| match values {
        Some(values) => position(values, units),
        None => Some([Length::percent(0.5); 2]),
    };
    let path = match name.to_ascii_lowercase().as_str() {
        "inset" => {
            let (sides, round) = split_at(&values, "round");
            let sides = sides
                .iter()
                .map(|value| length(value, units))
                .collect::<Option<Vec<_>>>()?;
            let sides = match sides.as_slice() {
                [a] => [*a; 4],
                [a, b] => [*a, *b, *a, *b],
                [a, b, c] => [*a, *b, *c, *b],
                [a, b, c, d] => [*a, *b, *c, *d],
                _ => return None,
            };
            ClipPath::Inset(sides, corners(round, units)?)
        }
        "rect" => {
            let (sides, round) = split_at(&values, "round");
            if sides.len() != 4 {
                return None;
            }
            let mut edges = [None; 4];
            for (edge, value) in edges.iter_mut().zip(sides) {
                if !ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
                    *edge = Some(length(value, units)?);
                }
            }
            ClipPath::Rect(edges, corners(round, units)?)
        }
        "xywh" => {
            let (parts, round) = split_at(&values, "round");
            let [x, y, w, h] = parts else {
                return None;
            };
            let [x, y, w, h] = [
                length(x, units)?,
                length(y, units)?,
                length(w, units)?,
                length(h, units)?,
            ];
            if [w, h].iter().any(|v| v.pixels < 0.0 || v.percent < 0.0) {
                return None;
            }
            let far = |start: Length, size: Length| Length {
                pixels: -start.pixels - size.pixels,
                percent: 1.0 - start.percent - size.percent,
            };
            ClipPath::Inset([y, far(x, w), far(y, h), x], corners(round, units)?)
        }
        "circle" => {
            let (radii, at) = split_at(&values, "at");
            let radius = match radii {
                [] => ShapeRadius::ClosestSide,
                [value] => shape_radius(value)?,
                _ => return None,
            };
            ClipPath::Circle(radius, center(at)?)
        }
        "ellipse" => {
            let (radii, at) = split_at(&values, "at");
            let radii = match radii {
                [] => [ShapeRadius::ClosestSide; 2],
                [x, y] => [shape_radius(x)?, shape_radius(y)?],
                _ => return None,
            };
            ClipPath::Ellipse(radii, center(at)?)
        }
        "polygon" => {
            let mut parts = values
                .split(|v| matches!(v, Component::Token(Token::Comma)))
                .peekable();
            let rule = fill_rule(parts.peek()?);
            if rule.is_some() {
                parts.next();
            }
            let points = parts
                .map(|point| {
                    let [x, y] = point else {
                        return None;
                    };
                    Some([length(x, units)?, length(y, units)?])
                })
                .collect::<Option<Vec<_>>>()?;
            if points.is_empty() || points.len() > 4096 {
                return None;
            }
            ClipPath::Polygon(rule.unwrap_or(false), points)
        }
        "path" => {
            let parts = values
                .split(|v| matches!(v, Component::Token(Token::Comma)))
                .collect::<Vec<_>>();
            let (rule, text) = match parts.as_slice() {
                [[text]] => (false, text),
                [rule, [text]] => (fill_rule(rule)?, text),
                _ => return None,
            };
            let Component::Token(Token::String(text)) = text else {
                return None;
            };
            ClipPath::Path(
                rule,
                Arc::new(crate::js::path_polygons(text)?),
                text.as_str().into(),
            )
        }
        _ => return None,
    };
    Some(Some(Arc::new(path)))
}

fn fill_rule(values: &[&Component]) -> Option<bool> {
    let [value] = values else {
        return None;
    };
    match ident(value)?.to_ascii_lowercase().as_str() {
        "nonzero" => Some(false),
        "evenodd" => Some(true),
        _ => None,
    }
}

/// The value of `shape-outside`: a shape, its reference box, or both.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FloatShape {
    shape: Option<Arc<ClipPath>>,
    area: ShapeBox,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ShapeBox {
    Margin,
    Border,
    Padding,
    Content,
}

impl FloatShape {
    pub(super) fn parse(values: &[&Component], units: Units) -> Option<Option<Arc<Self>>> {
        if matches!(values, [v] if ident(v).is_some_and(|s| s.eq_ignore_ascii_case("none"))) {
            return Some(None);
        }
        let (mut shape, mut area) = (None, None);
        for value in values {
            if let Some(word) = ident(value) {
                let named = match word.to_ascii_lowercase().as_str() {
                    "margin-box" => ShapeBox::Margin,
                    "border-box" => ShapeBox::Border,
                    "padding-box" => ShapeBox::Padding,
                    "content-box" => ShapeBox::Content,
                    _ => return None,
                };
                if area.replace(named).is_some() {
                    return None;
                }
            } else if shape.replace(parse(value, units)??).is_some() {
                return None;
            }
        }
        (shape.is_some() || area.is_some()).then(|| {
            Some(Arc::new(Self {
                shape,
                area: area.unwrap_or(ShapeBox::Margin),
            }))
        })
    }

    pub(super) fn css(&self) -> String {
        let area = match self.area {
            ShapeBox::Margin => "margin-box",
            ShapeBox::Border => "border-box",
            ShapeBox::Padding => "padding-box",
            ShapeBox::Content => "content-box",
        };
        match &self.shape {
            Some(shape) if self.area == ShapeBox::Margin => shape.css(),
            Some(shape) => format!("{} {area}", shape.css()),
            None => area.to_owned(),
        }
    }

    /// The outline inside a margin box. `insets` are the margins, borders and
    /// paddings of the float.
    pub(crate) fn outline(
        &self,
        margin_box: crate::layout::Rect,
        insets: [[f64; 4]; 3],
        radius: [[Length; 2]; 4],
    ) -> Vec<Vec<[f64; 2]>> {
        let count = self.area as usize;
        let edges: [f64; 4] =
            std::array::from_fn(|side| insets[..count].iter().map(|inset| inset[side]).sum());
        let [top, right, bottom, left] = edges;
        let width = (margin_box.width - left - right).max(0.0);
        let height = (margin_box.height - top - bottom).max(0.0);
        let shape = match &self.shape {
            Some(shape) => shape.resolve(width, height),
            // A bare box keeps the corners of the border.
            None => ClipPath::Inset(
                [Length::ZERO; 4],
                (self.area == ShapeBox::Border || self.area == ShapeBox::Margin).then_some(radius),
            )
            .resolve(width, height),
        };
        let (x, y) = (margin_box.x + left, margin_box.y + top);
        shape
            .polygons
            .into_iter()
            .map(|polygon| polygon.into_iter().map(|[a, b]| [a + x, b + y]).collect())
            .collect()
    }
}
