//! `offset-path: path()`, CSS Motion Path 1.
use std::sync::Arc;

use super::{Component, Length, Token, TransformOp, ident, non_space, values::signed_angle};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OffsetPath {
    text: String,
    /// The path as lines, with the distance of each point from the start.
    points: Vec<([f64; 2], f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OffsetRotate {
    pub auto: bool,
    pub degrees: f64,
}

impl OffsetRotate {
    pub(super) fn parse(values: &[&Component]) -> Option<Self> {
        let mut result = Self {
            auto: false,
            degrees: 0.0,
        };
        let (mut keyword, mut turned) = (false, false);
        for value in values {
            match ident(value).map(str::to_ascii_lowercase).as_deref() {
                Some("auto") if !keyword => (result.auto, keyword) = (true, true),
                Some("reverse") if !keyword => {
                    (result.auto, keyword) = (true, true);
                    result.degrees += 180.0;
                }
                None if !turned => {
                    result.degrees += signed_angle(value)?;
                    turned = true;
                }
                _ => return None,
            }
        }
        (keyword || turned).then_some(result)
    }

    pub(super) fn css(self) -> String {
        match (self.auto, self.degrees) {
            (true, 0.0) => "auto".into(),
            (true, degrees) => format!("auto {degrees}deg"),
            (false, degrees) => format!("{degrees}deg"),
        }
    }
}

impl OffsetPath {
    pub(super) fn parse(value: &Component) -> Option<Option<Arc<Self>>> {
        if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("none")) {
            return Some(None);
        }
        let Component::Function { name, arguments } = value else {
            return None;
        };
        let arguments = non_space(arguments);
        let [Component::Token(Token::String(text))] = arguments.as_slice() else {
            return None;
        };
        if !name.eq_ignore_ascii_case("path") {
            return None;
        }
        let mut points: Vec<([f64; 2], f64)> = Vec::new();
        for point in crate::js::path_polygons(text)?.into_iter().flatten() {
            let along = points.last().map_or(0.0, |([x, y], along)| {
                along + (point[0] - x).hypot(point[1] - y)
            });
            points.push((point, along));
        }
        (!points.is_empty()).then(|| {
            Some(Arc::new(Self {
                text: text.clone(),
                points,
            }))
        })
    }

    pub(super) fn css(&self) -> String {
        format!("path({:?})", self.text)
    }

    /// Moves the transform origin of a box along the path.
    pub(super) fn transform(
        &self,
        distance: Length,
        rotate: OffsetRotate,
        origin: [Length; 2],
    ) -> [TransformOp; 2] {
        let length = self.points.last().map_or(0.0, |point| point.1);
        let at = distance.resolve(length).clamp(0.0, length);
        let next = self
            .points
            .partition_point(|point| point.1 <= at)
            .clamp(1, self.points.len().max(2) - 1);
        let ([x1, y1], start) = self.points[next - 1];
        let ([x2, y2], end) = self.points.get(next).copied().unwrap_or(([x1, y1], start));
        let share = if end > start {
            (at - start) / (end - start)
        } else {
            0.0
        };
        let place = [x1 + (x2 - x1) * share, y1 + (y2 - y1) * share];
        let direction = if rotate.auto {
            (y2 - y1).atan2(x2 - x1).to_degrees()
        } else {
            0.0
        };
        let [x, y] = [0, 1].map(|axis| Length {
            pixels: place[axis] - origin[axis].pixels,
            percent: -origin[axis].percent,
        });
        [
            TransformOp::Translate(x, y),
            TransformOp::Rotate(direction + rotate.degrees),
        ]
    }
}
