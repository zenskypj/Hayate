use crate::css::{Clear, Float};

use super::Rect;

#[derive(Clone, Copy)]
struct Exclusion {
    rect: Rect,
    side: Float,
}

#[derive(Default)]
pub(super) struct Exclusions {
    // Rectangles stay in the formatting context's coordinates as blocks lay out.
    items: Vec<Exclusion>,
    origin_x: f64,
    origin_y: f64,
    max_bottom: f64,
}

impl Exclusions {
    pub fn translate_origin(&mut self, x: f64, y: f64) {
        self.origin_x += x;
        self.origin_y += y;
    }

    pub fn push(&mut self, rect: Rect, side: Float) {
        let rect = rect.offset(self.origin_x, self.origin_y);
        self.max_bottom = self.max_bottom.max(rect.bottom());
        self.items.push(Exclusion { rect, side });
    }

    pub fn bounds(&self, y: f64, height: f64, width: f64) -> (f64, f64) {
        let y = y + self.origin_y;
        if y >= self.max_bottom {
            return (0.0, width);
        }
        let mut left = 0.0_f64;
        let mut right = width;
        for exclusion in self.items.iter().filter(|exclusion| {
            exclusion.rect.y < y + height.max(0.001) && exclusion.rect.bottom() > y
        }) {
            match exclusion.side {
                Float::Left => left = left.max(exclusion.rect.right() - self.origin_x),
                Float::Right => right = right.min(exclusion.rect.x - self.origin_x),
                Float::None => {}
            }
        }
        (left.min(width), right.max(0.0))
    }

    pub fn next_bottom(&self, y: f64) -> Option<f64> {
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
