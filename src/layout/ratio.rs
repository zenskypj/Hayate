//! CSS sizing uses border-box dimensions internally. Transfer a size through
//! the preferred ratio using the box that supplied it. A natural ratio (or
//! an "auto <ratio>" fallback) always refers to the content box.
use super::{BoxSizing, ComputedStyle, Edges, Size, box_dimension, constrain};

#[derive(Clone, Copy)]
pub(super) struct Ratio {
    value: f64,
    frame_x: f64,
    frame_y: f64,
}

impl Ratio {
    pub(super) fn new(style: &ComputedStyle, natural: Option<f64>, edges: Edges) -> Option<Self> {
        let ratio = style.aspect_ratio;
        let border =
            !ratio.auto && ratio.preferred(None).is_some() && style.box_sizing == BoxSizing::Border;
        Some(Self {
            value: ratio.preferred(natural)?,
            frame_x: if border { 0.0 } else { edges.horizontal() },
            frame_y: if border { 0.0 } else { edges.vertical() },
        })
    }

    pub(super) fn width(self, height: f64) -> f64 {
        ((height - self.frame_y).max(0.0) * self.value + self.frame_x).min(1_000_000.0)
    }

    pub(super) fn height(self, width: f64) -> f64 {
        ((width - self.frame_x).max(0.0) / self.value + self.frame_y).min(1_000_000.0)
    }

    /// A definite block size (including its own min/max constraints)
    /// determines an automatic inline size. In the absence of a block size,
    /// transfer any definite block constraints, then enforce inline ones.
    pub(super) fn auto_width(
        self,
        style: &ComputedStyle,
        edges: Edges,
        basis: Option<f64>,
        height: Option<f64>,
        fallback: f64,
    ) -> f64 {
        let frame = edges.vertical();
        if let Some(height) = height {
            return self.width(constrain(
                height,
                style.min_height,
                style.max_height,
                basis,
                frame,
                style.box_sizing,
            ));
        }
        let transfer =
            |size: Size| box_dimension(size, basis, frame, style.box_sizing).map(|h| self.width(h));
        fallback
            .min(transfer(style.max_height).unwrap_or(f64::INFINITY))
            .max(transfer(style.min_height).unwrap_or(0.0))
    }
}
