//! `Path2D`: reusable canvas paths, including the SVG path-data syntax the
//! constructor accepts.

use super::{Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
use crate::html::canvas::PathPart;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor,
    Interface,
    MoveTo,
    LineTo,
    Bezier,
    Quadratic,
    Arc,
    ArcTo,
    Ellipse,
    Rect,
    RoundRect,
    Close,
    AddPath,
}

impl Realm {
    pub(super) fn install_path2d(&mut self, target: ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(target);
        let constructor = self.path_function("Path2D", 0, Method::Constructor);
        self.link_constructor(constructor, prototype);
        self.define_global("Path2D", constructor);
        for (name, method) in [
            ("moveTo", Method::MoveTo),
            ("lineTo", Method::LineTo),
            ("bezierCurveTo", Method::Bezier),
            ("quadraticCurveTo", Method::Quadratic),
            ("arc", Method::Arc),
            ("arcTo", Method::ArcTo),
            ("ellipse", Method::Ellipse),
            ("rect", Method::Rect),
            ("roundRect", Method::RoundRect),
            ("closePath", Method::Close),
            ("addPath", Method::AddPath),
        ] {
            let function = self.path_function(name, 0, method);
            self.install_builtin_method(prototype, name, function);
        }
        let tag = self.symbol_key(crate::js::runtime::symbols::WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("Path2D".into()));
        self.objects[prototype.0].descriptors.insert(
            tag,
            crate::js::runtime::properties::Attributes::data(false, false, true),
        );
        self.path2d_prototype = Some(prototype);
    }

    fn path_function(&mut self, name: &str, arity: u8, method: Method) -> ObjectId {
        self.function_builtin(name, arity, Native::Path2D(method))
    }

    pub(in crate::js::runtime) fn construct_path2d(
        &mut self,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let argument = arguments.first().cloned().unwrap_or(Value::Undefined);
        let parts = match &argument {
            Value::Undefined => Vec::new(),
            Value::String(text) => {
                let text = text.to_string_lossy();
                self.charge(1 + text.len() / 8)?;
                parse_path_data(&text)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "invalid SVG path data"))?
            }
            Value::Object(id) => match &self.objects[id.0].kind {
                ObjectKind::Path2D(parts) => (**parts).clone(),
                _ => {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Path2D requires path data or another Path2D",
                    )
                    .into());
                }
            },
            _ => {
                return Err(Error::new(
                    ErrorKind::Type,
                    "Path2D requires path data or another Path2D",
                )
                .into());
            }
        };
        let object = self.object(ObjectKind::Path2D(Box::new(parts)))?;
        if let Value::Object(id) = receiver
            && let Value::Object(prototype) =
                self.read_property(&Value::Object(id), &"prototype".into())?
        {
            self.objects[object.0].prototype = Some(prototype);
        }
        Ok(Value::Object(object))
    }

    pub(in crate::js::runtime) fn path2d_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor) {
            return Err(Error::new(ErrorKind::Type, "Path2D must be constructed with new").into());
        }
        if matches!(method, Method::Interface) {
            return Err(Error::new(ErrorKind::Type, "Illegal constructor").into());
        }
        let Value::Object(id) = &receiver else {
            return Err(Error::new(ErrorKind::Type, "Path2D receiver required").into());
        };
        let ObjectKind::Path2D(_) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "Path2D receiver required").into());
        };
        let id = *id;
        if matches!(method, Method::AddPath) {
            let source = arguments.first().cloned().unwrap_or(Value::Undefined);
            let Value::Object(source_id) = &source else {
                return Err(Error::new(ErrorKind::Type, "addPath requires a Path2D").into());
            };
            let ObjectKind::Path2D(parts) = &self.objects[source_id.0].kind else {
                return Err(Error::new(ErrorKind::Type, "addPath requires a Path2D").into());
            };
            let parts = (**parts).clone();
            if let ObjectKind::Path2D(target) = &mut self.objects[id.0].kind {
                target.extend(parts);
            }
            return Ok(Value::Undefined);
        }
        let mut numbers = Vec::new();
        for value in &arguments {
            let number = self.as_number(value.clone())?;
            numbers.push(number);
        }
        if numbers.iter().any(|value| !value.is_finite()) {
            return Ok(Value::Undefined);
        }
        let mut parts: Vec<PathPart> = Vec::new();
        match method {
            Method::MoveTo => {
                if numbers.len() >= 2 {
                    parts.push(PathPart::Move(numbers[0], numbers[1]));
                }
            }
            Method::LineTo => {
                if numbers.len() >= 2 {
                    parts.push(PathPart::Line(numbers[0], numbers[1]));
                }
            }
            Method::Bezier => {
                if numbers.len() >= 6 {
                    let start = self.path2d_end(id);
                    flatten_cubic(
                        start,
                        [numbers[0], numbers[1]],
                        [numbers[2], numbers[3]],
                        [numbers[4], numbers[5]],
                        &mut parts,
                    );
                }
            }
            Method::Quadratic => {
                if numbers.len() >= 4 {
                    let start = self.path2d_end(id);
                    flatten_quadratic(
                        start,
                        [numbers[0], numbers[1]],
                        [numbers[2], numbers[3]],
                        &mut parts,
                    );
                }
            }
            Method::Arc => {
                if numbers.len() >= 5 && numbers[2] >= 0.0 {
                    parts.push(PathPart::Arc(
                        [numbers[0], numbers[1], numbers[2], numbers[3], numbers[4]],
                        numbers.get(5).is_some_and(|value| *value != 0.0),
                    ));
                }
            }
            Method::ArcTo => {
                if numbers.len() >= 5 {
                    let start = self.path2d_end(id);
                    arc_to(
                        start,
                        [numbers[0], numbers[1]],
                        [numbers[2], numbers[3]],
                        numbers[4],
                        &mut parts,
                    );
                }
            }
            Method::Ellipse => {
                if numbers.len() >= 7 && numbers[2] >= 0.0 && numbers[3] >= 0.0 {
                    let [x, y, rx, ry, rotation, start, end] = [
                        numbers[0], numbers[1], numbers[2], numbers[3], numbers[4], numbers[5],
                        numbers[6],
                    ];
                    let counter = numbers.get(7).is_some_and(|value| *value != 0.0);
                    ellipse_parts([x, y], [rx, ry], rotation, start, end, counter, &mut parts);
                }
            }
            Method::Rect => {
                if numbers.len() >= 4 {
                    parts.push(PathPart::Rect([
                        numbers[0], numbers[1], numbers[2], numbers[3],
                    ]));
                }
            }
            Method::RoundRect => {
                if numbers.len() >= 4 {
                    let rect = [numbers[0], numbers[1], numbers[2], numbers[3]];
                    let radii = round_radii(&numbers, 4, rect);
                    round_rect_parts(rect, radii, &mut parts);
                }
            }
            Method::Close => parts.push(PathPart::Close),
            Method::Constructor | Method::Interface | Method::AddPath => {}
        }
        if let ObjectKind::Path2D(target) = &mut self.objects[id.0].kind {
            target.extend(parts);
        }
        Ok(Value::Undefined)
    }

    fn path2d_end(&self, id: ObjectId) -> [f64; 2] {
        let ObjectKind::Path2D(parts) = &self.objects[id.0].kind else {
            return [0.0, 0.0];
        };
        path_end(parts)
    }
}

pub(in crate::js::runtime) fn path_end(parts: &[PathPart]) -> [f64; 2] {
    let mut point = [0.0, 0.0];
    for part in parts {
        match *part {
            PathPart::Move(x, y) | PathPart::Line(x, y) => point = [x, y],
            PathPart::Rect([x, y, width, height]) => point = [x + width, y + height],
            PathPart::Arc([x, y, radius, _, end], _) => {
                point = [x + radius * end.cos(), y + radius * end.sin()];
            }
            PathPart::Close => {}
        }
    }
    point
}

pub(in crate::js::runtime) fn flatten_cubic(
    start: [f64; 2],
    control1: [f64; 2],
    control2: [f64; 2],
    end: [f64; 2],
    parts: &mut Vec<PathPart>,
) {
    let steps = 24;
    for step in 1..=steps {
        let t = f64::from(step) / f64::from(steps);
        let u = 1.0 - t;
        let x = u * u * u * start[0]
            + 3.0 * u * u * t * control1[0]
            + 3.0 * u * t * t * control2[0]
            + t * t * t * end[0];
        let y = u * u * u * start[1]
            + 3.0 * u * u * t * control1[1]
            + 3.0 * u * t * t * control2[1]
            + t * t * t * end[1];
        parts.push(PathPart::Line(x, y));
    }
}

pub(in crate::js::runtime) fn flatten_quadratic(
    start: [f64; 2],
    control: [f64; 2],
    end: [f64; 2],
    parts: &mut Vec<PathPart>,
) {
    let steps = 16;
    for step in 1..=steps {
        let t = f64::from(step) / f64::from(steps);
        let u = 1.0 - t;
        let x = u * u * start[0] + 2.0 * u * t * control[0] + t * t * end[0];
        let y = u * u * start[1] + 2.0 * u * t * control[1] + t * t * end[1];
        parts.push(PathPart::Line(x, y));
    }
}

pub(in crate::js::runtime) fn arc_to(
    start: [f64; 2],
    corner: [f64; 2],
    end: [f64; 2],
    radius: f64,
    parts: &mut Vec<PathPart>,
) {
    if radius <= 0.0 {
        parts.push(PathPart::Line(corner[0], corner[1]));
        return;
    }
    let vector = |from: [f64; 2], to: [f64; 2]| {
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let length = dx.hypot(dy);
        if length == 0.0 {
            None
        } else {
            Some([dx / length, dy / length])
        }
    };
    let (Some(u), Some(v)) = (vector(corner, start), vector(corner, end)) else {
        parts.push(PathPart::Line(corner[0], corner[1]));
        return;
    };
    let dot = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0);
    let angle = dot.acos();
    if angle < 1e-6 || (std::f64::consts::PI - angle).abs() < 1e-6 {
        parts.push(PathPart::Line(corner[0], corner[1]));
        return;
    }
    let tangent_length = radius / (angle / 2.0).tan();
    let tangent_start = [
        corner[0] + u[0] * tangent_length,
        corner[1] + u[1] * tangent_length,
    ];
    let tangent_end = [
        corner[0] + v[0] * tangent_length,
        corner[1] + v[1] * tangent_length,
    ];
    let bisector = [u[0] + v[0], u[1] + v[1]];
    let length = bisector[0].hypot(bisector[1]);
    if length == 0.0 {
        parts.push(PathPart::Line(corner[0], corner[1]));
        return;
    }
    let distance = radius / (angle / 2.0).sin();
    let center = [
        corner[0] + bisector[0] / length * distance,
        corner[1] + bisector[1] / length * distance,
    ];
    parts.push(PathPart::Line(tangent_start[0], tangent_start[1]));
    let from = (tangent_start[1] - center[1]).atan2(tangent_start[0] - center[0]);
    let to = (tangent_end[1] - center[1]).atan2(tangent_end[0] - center[0]);
    let steps = 16;
    let mut delta = to - from;
    while delta > std::f64::consts::PI {
        delta -= std::f64::consts::TAU;
    }
    while delta < -std::f64::consts::PI {
        delta += std::f64::consts::TAU;
    }
    for step in 1..=steps {
        let angle = from + delta * f64::from(step) / f64::from(steps);
        parts.push(PathPart::Line(
            center[0] + radius * angle.cos(),
            center[1] + radius * angle.sin(),
        ));
    }
}

fn ellipse_parts(
    center: [f64; 2],
    radii: [f64; 2],
    rotation: f64,
    start: f64,
    end: f64,
    counter: bool,
    parts: &mut Vec<PathPart>,
) {
    let tau = std::f64::consts::TAU;
    let mut delta = end - start;
    if counter && delta > 0.0 {
        delta -= tau * (delta / tau).ceil();
    } else if !counter && delta < 0.0 {
        delta += tau * (-delta / tau).ceil();
    }
    let (sin_rotation, cos_rotation) = rotation.sin_cos();
    let steps = 48;
    for step in 0..=steps {
        let angle = start + delta * f64::from(step) / f64::from(steps);
        let (sin, cos) = angle.sin_cos();
        let x = center[0] + radii[0] * cos * cos_rotation - radii[1] * sin * sin_rotation;
        let y = center[1] + radii[0] * cos * sin_rotation + radii[1] * sin * cos_rotation;
        parts.push(if step == 0 {
            PathPart::Move(x, y)
        } else {
            PathPart::Line(x, y)
        });
    }
}

fn round_radii(numbers: &[f64], start: usize, rect: [f64; 4]) -> [f64; 4] {
    let limit = (rect[2] / 2.0).min(rect[3] / 2.0);
    let values = &numbers[start.min(numbers.len())..];
    let mut radii = [0.0; 4];
    if values.len() >= 4 {
        radii.copy_from_slice(&values[..4]);
    } else if let Some(radius) = values.first() {
        radii = [*radius; 4];
    }
    for radius in &mut radii {
        *radius = radius.max(0.0).min(limit);
    }
    radii
}

fn round_rect_parts(rect: [f64; 4], radii: [f64; 4], parts: &mut Vec<PathPart>) {
    let [x, y, width, height] = rect;
    let [top_left, top_right, bottom_right, bottom_left] = radii;
    parts.push(PathPart::Move(x + top_left, y));
    parts.push(PathPart::Line(x + width - top_right, y));
    if top_right > 0.0 {
        parts.push(PathPart::Arc(
            [
                x + width - top_right,
                y + top_right,
                top_right,
                -std::f64::consts::FRAC_PI_2,
                0.0,
            ],
            false,
        ));
    }
    parts.push(PathPart::Line(x + width, y + height - bottom_right));
    if bottom_right > 0.0 {
        parts.push(PathPart::Arc(
            [
                x + width - bottom_right,
                y + height - bottom_right,
                bottom_right,
                0.0,
                std::f64::consts::FRAC_PI_2,
            ],
            false,
        ));
    }
    parts.push(PathPart::Line(x + bottom_left, y + height));
    if bottom_left > 0.0 {
        parts.push(PathPart::Arc(
            [
                x + bottom_left,
                y + height - bottom_left,
                bottom_left,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
            ],
            false,
        ));
    }
    parts.push(PathPart::Line(x, y + top_left));
    if top_left > 0.0 {
        parts.push(PathPart::Arc(
            [
                x + top_left,
                y + top_left,
                top_left,
                std::f64::consts::PI,
                std::f64::consts::PI + std::f64::consts::FRAC_PI_2,
            ],
            false,
        ));
    }
    parts.push(PathPart::Close);
}

#[allow(dead_code)]
fn apply_transform(parts: &[PathPart], transform: [f64; 6]) -> Vec<PathPart> {
    let [a, b, c, d, e, f] = transform;
    let point = |x: f64, y: f64| [a * x + c * y + e, b * x + d * y + f];
    let scale = ((a * a + b * b).sqrt() + (c * c + d * d).sqrt()) / 2.0;
    parts
        .iter()
        .map(|part| match *part {
            PathPart::Move(x, y) => {
                let [x, y] = point(x, y);
                PathPart::Move(x, y)
            }
            PathPart::Line(x, y) => {
                let [x, y] = point(x, y);
                PathPart::Line(x, y)
            }
            PathPart::Rect([x, y, width, height]) => {
                let corners = [
                    point(x, y),
                    point(x + width, y),
                    point(x, y + height),
                    point(x + width, y + height),
                ];
                let mut left = f64::INFINITY;
                let mut top = f64::INFINITY;
                let mut right = f64::NEG_INFINITY;
                let mut bottom = f64::NEG_INFINITY;
                for [px, py] in corners {
                    left = left.min(px);
                    top = top.min(py);
                    right = right.max(px);
                    bottom = bottom.max(py);
                }
                PathPart::Rect([left, top, right - left, bottom - top])
            }
            PathPart::Arc([x, y, radius, start, end], reverse) => {
                let [x, y] = point(x, y);
                PathPart::Arc([x, y, radius * scale, start, end], reverse)
            }
            PathPart::Close => PathPart::Close,
        })
        .collect()
}

/// Parses the SVG path-data grammar. Arcs are flattened into line segments
/// because the canvas raster only knows circular arcs.
pub(in crate::js::runtime) fn parse_path_data(text: &str) -> Option<Vec<PathPart>> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut parts = Vec::new();
    let mut current = [0.0f64; 2];
    let mut start = [0.0f64; 2];
    let mut last_control: Option<[f64; 2]> = None;
    let mut last_command = b'M';
    let mut command;
    loop {
        skip_separators(bytes, &mut index);
        if index >= bytes.len() {
            break;
        }
        if bytes[index].is_ascii_alphabetic() {
            command = bytes[index];
            index += 1;
        } else {
            command = match last_command {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            };
        }
        last_command = command;
        let relative = command.is_ascii_lowercase();
        let base = if relative { current } else { [0.0, 0.0] };
        match command.to_ascii_uppercase() {
            b'M' => {
                let x = number(bytes, &mut index)?;
                let y = number(bytes, &mut index)?;
                current = [base[0] + x, base[1] + y];
                start = current;
                parts.push(PathPart::Move(current[0], current[1]));
                last_control = None;
            }
            b'L' => {
                let x = number(bytes, &mut index)?;
                let y = number(bytes, &mut index)?;
                current = [base[0] + x, base[1] + y];
                parts.push(PathPart::Line(current[0], current[1]));
                last_control = None;
            }
            b'H' => {
                let x = number(bytes, &mut index)?;
                current[0] = base[0] + x;
                parts.push(PathPart::Line(current[0], current[1]));
                last_control = None;
            }
            b'V' => {
                let y = number(bytes, &mut index)?;
                current[1] = base[1] + y;
                parts.push(PathPart::Line(current[0], current[1]));
                last_control = None;
            }
            b'C' => {
                let c1 = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                let c2 = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                let end = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                flatten_cubic(current, c1, c2, end, &mut parts);
                current = end;
                last_control = Some(c2);
            }
            b'S' => {
                let reflected = last_control.map_or(current, |control| {
                    [2.0 * current[0] - control[0], 2.0 * current[1] - control[1]]
                });
                let c2 = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                let end = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                flatten_cubic(current, reflected, c2, end, &mut parts);
                current = end;
                last_control = Some(c2);
            }
            b'Q' => {
                let control = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                let end = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                flatten_quadratic(current, control, end, &mut parts);
                current = end;
                last_control = Some(control);
            }
            b'T' => {
                let control = last_control.map_or(current, |control| {
                    [2.0 * current[0] - control[0], 2.0 * current[1] - control[1]]
                });
                let end = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                flatten_quadratic(current, control, end, &mut parts);
                current = end;
                last_control = Some(control);
            }
            b'A' => {
                let rx = number(bytes, &mut index)?;
                let ry = number(bytes, &mut index)?;
                let rotation = number(bytes, &mut index)?;
                let large = number(bytes, &mut index)? != 0.0;
                let sweep = number(bytes, &mut index)? != 0.0;
                let end = [
                    base[0] + number(bytes, &mut index)?,
                    base[1] + number(bytes, &mut index)?,
                ];
                svg_arc(current, [rx, ry], rotation, large, sweep, end, &mut parts);
                current = end;
                last_control = None;
            }
            b'Z' => {
                parts.push(PathPart::Close);
                current = start;
                last_control = None;
            }
            _ => return None,
        }
    }
    Some(parts)
}

fn skip_separators(bytes: &[u8], index: &mut usize) {
    while *index < bytes.len() && (bytes[*index].is_ascii_whitespace() || bytes[*index] == b',') {
        *index += 1;
    }
}

fn number(bytes: &[u8], index: &mut usize) -> Option<f64> {
    skip_separators(bytes, index);
    let start = *index;
    if *index < bytes.len() && (bytes[*index] == b'+' || bytes[*index] == b'-') {
        *index += 1;
    }
    let mut digits = false;
    while *index < bytes.len() && bytes[*index].is_ascii_digit() {
        *index += 1;
        digits = true;
    }
    if *index < bytes.len() && bytes[*index] == b'.' {
        *index += 1;
        while *index < bytes.len() && bytes[*index].is_ascii_digit() {
            *index += 1;
            digits = true;
        }
    }
    if !digits {
        *index = start;
        return None;
    }
    if *index < bytes.len() && (bytes[*index] == b'e' || bytes[*index] == b'E') {
        let exponent = *index;
        *index += 1;
        if *index < bytes.len() && (bytes[*index] == b'+' || bytes[*index] == b'-') {
            *index += 1;
        }
        let mut exponent_digits = false;
        while *index < bytes.len() && bytes[*index].is_ascii_digit() {
            *index += 1;
            exponent_digits = true;
        }
        if !exponent_digits {
            *index = exponent;
        }
    }
    std::str::from_utf8(&bytes[start..*index])
        .ok()?
        .parse()
        .ok()
}

fn svg_arc(
    start: [f64; 2],
    radii: [f64; 2],
    rotation_degrees: f64,
    large: bool,
    sweep: bool,
    end: [f64; 2],
    parts: &mut Vec<PathPart>,
) {
    let (mut rx, mut ry) = (radii[0].abs(), radii[1].abs());
    if rx == 0.0 || ry == 0.0 || (start[0] - end[0]).abs() + (start[1] - end[1]).abs() < 1e-9 {
        parts.push(PathPart::Line(end[0], end[1]));
        return;
    }
    let phi = rotation_degrees.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx = (start[0] - end[0]) / 2.0;
    let dy = (start[1] - end[1]) / 2.0;
    let x1 = cos_phi * dx + sin_phi * dy;
    let y1 = -sin_phi * dx + cos_phi * dy;
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let numerator = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut factor = if denominator == 0.0 {
        0.0
    } else {
        (numerator / denominator).sqrt()
    };
    if large == sweep {
        factor = -factor;
    }
    let cx1 = factor * rx * y1 / ry;
    let cy1 = -factor * ry * x1 / rx;
    let cx = cos_phi * cx1 - sin_phi * cy1 + (start[0] + end[0]) / 2.0;
    let cy = sin_phi * cx1 + cos_phi * cy1 + (start[1] + end[1]) / 2.0;
    let angle = |x: f64, y: f64| (y / ry).atan2(x / rx);
    let theta1 = angle((x1 - cx1) / 1.0, (y1 - cy1) / 1.0);
    let theta2 = angle((-x1 - cx1) / 1.0, (-y1 - cy1) / 1.0);
    let mut delta = theta2 - theta1;
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }
    let steps = 24;
    for step in 0..=steps {
        let t = theta1 + delta * f64::from(step) / f64::from(steps);
        let (sin_t, cos_t) = t.sin_cos();
        let x = cx + rx * cos_t * cos_phi - ry * sin_t * sin_phi;
        let y = cy + rx * cos_t * sin_phi + ry * sin_t * cos_phi;
        parts.push(if step == 0 {
            PathPart::Move(x, y)
        } else {
            PathPart::Line(x, y)
        });
    }
}
