//! Three-dimensional transforms, and their projection onto the page.
use super::geometry::{Affine, BoxPaint, Rect};
use crate::css::TransformOp;

/// A column-major 4 × 4 matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mat4(pub [f64; 16]);

impl Mat4 {
    pub(crate) const IDENTITY: Self = Self([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]);

    pub(crate) fn translate(x: f64, y: f64, z: f64) -> Self {
        let mut m = Self::IDENTITY;
        m.0[12..15].copy_from_slice(&[x, y, z]);
        m
    }

    fn affine(m: Affine) -> Self {
        Self([
            m.a, m.b, 0., 0., m.c, m.d, 0., 0., 0., 0., 1., 0., m.e, m.f, 0., 1.,
        ])
    }

    fn perspective(depth: f64) -> Self {
        let mut m = Self::IDENTITY;
        // CSS Transforms 2 renders distances below one pixel as one pixel.
        m.0[11] = -1.0 / depth.max(1.0);
        m
    }

    fn rotate([x, y, z]: [f64; 3], degrees: f64) -> Self {
        let length = (x * x + y * y + z * z).sqrt();
        if length == 0.0 || !length.is_finite() {
            return Self::IDENTITY;
        }
        let [x, y, z] = [x / length, y / length, z / length];
        let (s, c) = degrees.to_radians().sin_cos();
        let t = 1.0 - c;
        Self([
            t * x * x + c,
            t * x * y + s * z,
            t * x * z - s * y,
            0.,
            t * x * y - s * z,
            t * y * y + c,
            t * y * z + s * x,
            0.,
            t * x * z + s * y,
            t * y * z - s * x,
            t * z * z + c,
            0.,
            0.,
            0.,
            0.,
            1.,
        ])
    }

    pub(crate) fn multiply(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| {
            let (column, row) = (i / 4, i % 4);
            (0..4)
                .map(|k| self.0[k * 4 + row] * other.0[column * 4 + k])
                .sum()
        }))
    }

    pub(crate) fn is_flat(self) -> bool {
        let m = self.0;
        [m[2], m[3], m[6], m[7], m[8], m[9], m[11], m[14]]
            .iter()
            .all(|v| v.abs() < 1e-12)
            && (m[10] - 1.0).abs() < 1e-12
            && (m[15] - 1.0).abs() < 1e-12
    }

    fn determinant(self) -> f64 {
        let m = self.0;
        let minor = |r: [usize; 3], c: [usize; 3]| {
            let at = |i: usize, j: usize| m[c[j] * 4 + r[i]];
            at(0, 0) * (at(1, 1) * at(2, 2) - at(1, 2) * at(2, 1))
                - at(0, 1) * (at(1, 0) * at(2, 2) - at(1, 2) * at(2, 0))
                + at(0, 2) * (at(1, 0) * at(2, 1) - at(1, 1) * at(2, 0))
        };
        m[0] * minor([1, 2, 3], [1, 2, 3]) - m[4] * minor([1, 2, 3], [0, 2, 3])
            + m[8] * minor([1, 2, 3], [0, 1, 3])
            - m[12] * minor([1, 2, 3], [0, 1, 2])
    }

    /// Whether the reverse side of the transformed plane faces the viewer.
    pub(crate) fn shows_back(self) -> bool {
        self.determinant() * self.flatten().determinant() < 0.0
    }

    /// Where the plane `z = 0` lands on the page.
    pub(crate) fn flatten(self) -> Homography {
        let m = self.0;
        Homography([m[0], m[1], m[3], m[4], m[5], m[7], m[12], m[13], m[15]])
    }

    /// The depth of a point on the plane `z = 0`; larger is closer.
    pub(crate) fn depth(self, x: f64, y: f64) -> f64 {
        let m = self.0;
        let w = m[3] * x + m[7] * y + m[15];
        (m[2] * x + m[6] * y + m[14]) / if w.abs() < 1e-9 { 1e-9 } else { w }
    }
}

/// A column-major 3 × 3 projective map of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Homography(pub [f64; 9]);

impl Homography {
    fn determinant(self) -> f64 {
        let [a, b, c, d, e, f, g, h, i] = self.0;
        a * (e * i - f * h) - d * (b * i - c * h) + g * (b * f - c * e)
    }

    pub(crate) fn affine(self) -> Option<Affine> {
        let [a, b, p, c, d, q, e, f, w] = self.0;
        (p.abs() < 1e-9 && q.abs() < 1e-9 && w > 0.0).then(|| Affine {
            a: a / w,
            b: b / w,
            c: c / w,
            d: d / w,
            e: e / w,
            f: f / w,
        })
    }

    pub(crate) fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f, g, h, i] = self.0;
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        Some(Self(
            [
                e * i - f * h,
                c * h - b * i,
                b * f - c * e,
                f * g - d * i,
                a * i - c * g,
                c * d - a * f,
                d * h - e * g,
                b * g - a * h,
                a * e - b * d,
            ]
            .map(|v| v / det),
        ))
    }

    pub(crate) fn multiply(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| {
            let (column, row) = (i / 3, i % 3);
            (0..3)
                .map(|k| self.0[k * 3 + row] * other.0[column * 3 + k])
                .sum()
        }))
    }

    /// Like `apply`, for an inverse, whose scale has an arbitrary sign.
    pub(crate) fn apply_any(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = self.0;
        let w = m[2] * x + m[5] * y + m[8];
        (w.abs() > 1e-12).then(|| {
            (
                (m[0] * x + m[3] * y + m[6]) / w,
                (m[1] * x + m[4] * y + m[7]) / w,
            )
        })
    }

    /// The projected point, or `None` behind the viewer.
    pub(crate) fn apply(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = self.0;
        let w = m[2] * x + m[5] * y + m[8];
        (w > 1e-6).then(|| {
            (
                (m[0] * x + m[3] * y + m[6]) / w,
                (m[1] * x + m[4] * y + m[7]) / w,
            )
        })
    }

    /// Bounds of a projected rectangle. Parts behind the viewer make it huge.
    pub(crate) fn bounds(self, rect: Rect) -> Rect {
        let corners = [
            (rect.x, rect.y),
            (rect.right(), rect.y),
            (rect.x, rect.bottom()),
            (rect.right(), rect.bottom()),
        ]
        .map(|(x, y)| self.apply(x, y));
        let mut result: Option<Rect> = None;
        for corner in corners {
            let Some((x, y)) = corner else {
                return Rect {
                    x: -1e7,
                    y: -1e7,
                    width: 2e7,
                    height: 2e7,
                };
            };
            let point = Rect {
                x,
                y,
                ..Rect::default()
            };
            result = Some(result.map_or(point, |area| {
                let (left, top) = (area.x.min(x), area.y.min(y));
                Rect {
                    x: left,
                    y: top,
                    width: area.right().max(x) - left,
                    height: area.bottom().max(y) - top,
                }
            }));
        }
        result.unwrap_or_default()
    }
}

pub(crate) fn has_depth(ops: &[TransformOp]) -> bool {
    use TransformOp::{Matrix3, Perspective, Rotate3, Scale3, Translate3};
    ops.iter().any(|op| {
        matches!(
            op,
            Translate3(..) | Scale3(..) | Rotate3(..) | Matrix3(_) | Perspective(_)
        )
    })
}

pub(crate) fn ops_matrix(rect: Rect, ops: &[TransformOp]) -> Mat4 {
    ops.iter().fold(Mat4::IDENTITY, |matrix, op| {
        matrix.multiply(match *op {
            TransformOp::Translate3(x, y, z) => {
                Mat4::translate(x.resolve(rect.width), y.resolve(rect.height), z)
            }
            TransformOp::Scale3(x, y, z) => {
                let mut m = Mat4::IDENTITY;
                (m.0[0], m.0[5], m.0[10]) = (x, y, z);
                m
            }
            TransformOp::Rotate3(axis, degrees) => Mat4::rotate(axis, degrees),
            TransformOp::Matrix3(values) => Mat4(values),
            // `none` as a perspective is stored as an infinite distance.
            TransformOp::Perspective(depth) => Mat4::perspective(depth),
            _ => Mat4::affine(super::geometry::transform_matrix(
                rect,
                std::slice::from_ref(op),
            )),
        })
    })
}

/// The complete matrix of a box, including the perspective of its parent.
pub(crate) fn box_space(rect: Rect, paint: &BoxPaint) -> Mat4 {
    let x = rect.x + paint.transform_origin[0].resolve(rect.width);
    let y = rect.y + paint.transform_origin[1].resolve(rect.height);
    let own = Mat4::translate(x, y, paint.transform_origin_z)
        .multiply(ops_matrix(rect, &paint.transform))
        .multiply(Mat4::translate(-x, -y, -paint.transform_origin_z));
    match paint.perspective {
        Some([depth, x, y]) => {
            let (x, y) = (rect.x + x, rect.y + y);
            Mat4::translate(x, y, 0.0)
                .multiply(Mat4::perspective(depth))
                .multiply(Mat4::translate(-x, -y, 0.0))
                .multiply(own)
        }
        None => own,
    }
}

/// The matrix of a box that is not simply an affine map of its container.
/// `outer` is the matrix of a container with `transform-style: preserve-3d`.
pub(crate) fn placed(rect: Rect, paint: &BoxPaint, outer: Option<Mat4>) -> Option<Mat4> {
    if outer.is_none() && !paint.preserve_3d && !paint.hides_back && !has_depth(&paint.transform) {
        return None;
    }
    let own = box_space(rect, paint);
    Some(outer.map_or(own, |outer| outer.multiply(own)))
}

/// The children of a `preserve-3d` box, from the farthest to the closest.
/// `None` is the plane of the box, which also holds its text.
pub(crate) fn depth_order(
    rect: Rect,
    children: &[super::geometry::Fragment],
    origin: [f64; 2],
    space: Mat4,
) -> Vec<Option<usize>> {
    let center = |rect: Rect| [rect.x + rect.width / 2.0, rect.y + rect.height / 2.0];
    let [x, y] = center(rect);
    let mut order = vec![(space.depth(x, y), None)];
    for (index, child) in children.iter().enumerate() {
        if let super::geometry::FragmentKind::Box(paint) = &child.kind {
            let rect = child.rect.offset(origin[0], origin[1]);
            let [x, y] = center(rect);
            let own = space.multiply(box_space(rect, paint));
            order.push((own.depth(x, y), Some(index)));
        }
    }
    // Rounding must not reorder boxes in the same plane.
    order.sort_by(|a, b| {
        let far = |depth: f64| (depth * 1024.0).round();
        far(a.0).total_cmp(&far(b.0))
    });
    order.into_iter().map(|(_, index)| index).collect()
}

/// Bounds of `area` after the transform of its box.
pub(crate) fn box_bounds(rect: Rect, paint: &BoxPaint, area: Rect) -> Rect {
    if has_depth(&paint.transform) {
        box_space(rect, paint).flatten().bounds(area)
    } else {
        super::geometry::box_matrix(rect, paint).bounds(area)
    }
}

/// The best affine map for a projection, around one point.
pub(super) fn linearized(map: Homography, x: f64, y: f64) -> Affine {
    if let Some(affine) = map.affine() {
        return affine;
    }
    let m = map.0;
    let w = m[2] * x + m[5] * y + m[8];
    let w = if w.abs() < 1e-6 { 1e-6 } else { w };
    let (px, py) = (
        (m[0] * x + m[3] * y + m[6]) / w,
        (m[1] * x + m[4] * y + m[7]) / w,
    );
    let (a, b) = ((m[0] - px * m[2]) / w, (m[1] - py * m[2]) / w);
    let (c, d) = ((m[3] - px * m[5]) / w, (m[4] - py * m[5]) / w);
    Affine {
        a,
        b,
        c,
        d,
        e: px - a * x - c * y,
        f: py - b * x - d * y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projections_invert_and_report_their_visible_side() {
        let turned =
            |degrees| Mat4::perspective(500.0).multiply(Mat4::rotate([0.0, 1.0, 0.0], degrees));
        assert!(!turned(60.0).shows_back());
        assert!(turned(120.0).shows_back());
        // A mirrored plane still shows its front.
        let mut mirrored = Mat4::IDENTITY;
        mirrored.0[0] = -1.0;
        assert!(!mirrored.shows_back());
        let map = turned(40.0).flatten();
        let (x, y) = map.apply(30.0, 20.0).unwrap();
        let (x, y) = map.inverse().unwrap().apply(x, y).unwrap();
        assert!((x - 30.0).abs() < 1e-9 && (y - 20.0).abs() < 1e-9);
    }
}
