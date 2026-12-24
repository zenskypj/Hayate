use crate::css::{Clear, Float};

use super::Rect;

struct Exclusion {
    rect: Rect,
    side: Float,
    /// What lines avoid instead of the rectangle.
    outline: Option<Outline>,
}

/// Polygons with a margin around them.
pub(super) struct Outline {
    pub polygons: Vec<Vec<[f64; 2]>>,
    pub margin: f64,
}

impl Outline {
    /// The left and right ends between two heights.
    fn extent(&self, top: f64, bottom: f64) -> Option<(f64, f64)> {
        const STEPS: i32 = 6;
        let mut result: Option<(f64, f64)> = None;
        for step in -STEPS..=STEPS {
            let shift = self.margin * f64::from(step) / f64::from(STEPS);
            let grown = (self.margin * self.margin - shift * shift).max(0.0).sqrt();
            let (top, bottom) = (top + shift, bottom + shift);
            for polygon in &self.polygons {
                for (index, &[x1, y1]) in polygon.iter().enumerate() {
                    let [x2, y2] = polygon[(index + 1) % polygon.len()];
                    let (from, to) = (y1.min(y2).max(top), y1.max(y2).min(bottom));
                    if from > to {
                        continue;
                    }
                    for y in [from, to] {
                        let ends = if y1 == y2 {
                            [x1, x2]
                        } else {
                            [x1 + (x2 - x1) * (y - y1) / (y2 - y1); 2]
                        };
                        for x in ends {
                            let (left, right) = result.unwrap_or((x, x));
                            result = Some((left.min(x - grown), right.max(x + grown)));
                        }
                    }
                }
            }
            if self.margin == 0.0 {
                break;
            }
        }
        result
    }
}

#[derive(Default)]
pub(super) struct Exclusions {
    // Rectangles stay in the formatting context's coordinates as blocks lay out.
    items: Vec<Exclusion>,
    origin_x: f64,
    origin_y: f64,
    max_bottom: f64,
    /// The highest edge compared with floats since the last `watch`.
    lowest: std::cell::Cell<Option<f64>>,
}

impl Exclusions {
    /// Starts to watch a box. Returns the earlier state.
    pub fn watch(&mut self) -> (Option<f64>, usize) {
        (self.lowest.take(), self.items.len())
    }

    fn compare(&self, y: f64) {
        self.lowest
            .set(Some(self.lowest.get().map_or(y, |lowest| lowest.min(y))));
    }

    /// The highest compared edge in the coordinates of the context.
    pub fn watched(&self) -> f64 {
        self.lowest.get().unwrap_or(f64::INFINITY)
    }

    pub fn unwatch(&mut self, earlier: Option<f64>, lowest: f64) {
        self.lowest.set(earlier);
        self.compare(lowest);
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// Whether no float reaches below `y`, in the coordinates of the context.
    pub fn clear_from(&self, y: f64) -> bool {
        self.items.is_empty() || y >= self.max_bottom
    }

    pub fn absolute(&self, y: f64) -> f64 {
        y + self.origin_y
    }

    pub fn origin(&self) -> [f64; 2] {
        [self.origin_x, self.origin_y]
    }

    /// Undoes `translate_origin` without rounding.
    pub fn restore_origin(&mut self, [x, y]: [f64; 2]) {
        self.origin_x = x;
        self.origin_y = y;
    }

    pub fn translate_origin(&mut self, x: f64, y: f64) {
        self.origin_x += x;
        self.origin_y += y;
    }

    /// `outline` uses the same coordinates as `rect`.
    pub fn push_shaped(&mut self, rect: Rect, side: Float, mut outline: Option<Outline>) {
        for [x, y] in outline
            .iter_mut()
            .flat_map(|outline| outline.polygons.iter_mut().flatten())
        {
            *x += self.origin_x;
            *y += self.origin_y;
        }
        let rect = rect.offset(self.origin_x, self.origin_y);
        self.max_bottom = self.max_bottom.max(rect.bottom());
        self.items.push(Exclusion {
            rect,
            side,
            outline,
        });
    }

    /// Room for other floats and for boxes that avoid floats.
    pub fn bounds(&self, y: f64, height: f64, width: f64) -> (f64, f64) {
        self.room(y, height, width, None)
    }

    /// Room at the top of a line. Shapes are followed down to its bottom.
    pub fn line_bounds(&self, y: f64, line: f64, width: f64) -> (f64, f64) {
        self.room(y, 1.0, width, Some(line))
    }

    fn room(&self, y: f64, height: f64, width: f64, line: Option<f64>) -> (f64, f64) {
        let y = y + self.origin_y;
        self.compare(y);
        if y >= self.max_bottom {
            return (0.0, width);
        }
        let mut left = 0.0_f64;
        let mut right = width;
        for exclusion in self.items.iter().filter(|exclusion| {
            exclusion.rect.y < y + height.max(0.001) && exclusion.rect.bottom() > y
        }) {
            let (mut start, mut end) = (exclusion.rect.x, exclusion.rect.right());
            if let Some(line) = line
                && let Some(outline) = &exclusion.outline
            {
                // The shape never reaches past the margin box.
                let Some((from, to)) = outline.extent(y, y + line.max(0.001)) else {
                    continue;
                };
                (start, end) = (from.max(start), to.min(end));
            }
            match exclusion.side {
                Float::Left => left = left.max(end - self.origin_x),
                Float::Right => right = right.min(start - self.origin_x),
                Float::None => {}
            }
        }
        (left.min(width), right.max(0.0))
    }

    pub fn next_bottom(&self, y: f64) -> Option<f64> {
        self.compare(y + self.origin_y);
        if y + self.origin_y >= self.max_bottom {
            return None;
        }
        self.items
            .iter()
            .map(|exclusion| exclusion.rect.bottom() - self.origin_y)
            .filter(|bottom| *bottom > y)
            .reduce(f64::min)
    }

    pub fn clearance(&self, y: f64, clear: Clear) -> f64 {
        if clear == Clear::None {
            return y;
        }
        self.compare(y + self.origin_y);
        self.items
            .iter()
            .filter(|exclusion| {
                matches!(
                    (clear, exclusion.side),
                    (Clear::Both, _) | (Clear::Left, Float::Left) | (Clear::Right, Float::Right)
                )
            })
            .map(|exclusion| exclusion.rect.bottom() - self.origin_y)
            .fold(y, f64::max)
    }

    pub fn place(&self, mut y: f64, width: f64, size: Rect, side: Float) -> Rect {
        if let Some(previous) = self.items.last() {
            y = y.max(previous.rect.y - self.origin_y);
        }
        loop {
            let (left, right) = self.bounds(y, size.height, width);
            if right - left + 0.00001 < size.width
                && let Some(next) = self.next_bottom(y)
            {
                y = next;
                continue;
            }
            return Rect {
                x: if side == Float::Right {
                    right - size.width
                } else {
                    left
                },
                y,
                ..size
            };
        }
    }
}
