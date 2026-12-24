//! Resolve CSS border effects once for the desktop and Android painters.
use super::{BoxPaint, Rect};
use crate::css::{BorderStyle, Color};

/// Values are part of the Android display list (NativeEngine.kt).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pattern {
    Solid = 0,
    Dashed = 1,
    Dotted = 2,
    Double = 3,
    Bevel = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edge {
    pub pattern: Pattern,
    pub outer: Color,
    pub inner: Color,
}

pub(crate) fn corner_radii(rect: Rect, values: [[crate::css::Length; 2]; 4]) -> [(f64, f64); 4] {
    let width = rect.width.max(0.0);
    let height = rect.height.max(0.0);
    let mut radii = values.map(|[horizontal, vertical]| {
        (
            horizontal.resolve(width).max(0.0),
            vertical.resolve(height).max(0.0),
        )
    });
    let horizontal = ((radii[0].0 + radii[1].0) / width.max(1.0))
        .max((radii[2].0 + radii[3].0) / width.max(1.0));
    let vertical = ((radii[0].1 + radii[3].1) / height.max(1.0))
        .max((radii[1].1 + radii[2].1) / height.max(1.0));
    let factor = horizontal.max(vertical);
    if factor > 1.0 {
        for radius in &mut radii {
            radius.0 /= factor;
            radius.1 /= factor;
        }
    }
    radii
}

// CSS Backgrounds §4.3. The edge hit by input and the edge clipping
// replaced content must follow the same normalized elliptical curves.
pub(super) fn inside_corners(rect: Rect, radii: [(f64, f64); 4], x: f64, y: f64) -> bool {
    for (i, (rx, ry)) in radii.into_iter().enumerate() {
        if rx <= 0. || ry <= 0. {
            continue;
        }
        let dx = if i == 0 || i == 3 {
            x - rect.x
        } else {
            rect.right() - x
        };
        let dy = if i < 2 { y - rect.y } else { rect.bottom() - y };
        if dx < rx && dy < ry && (1. - dx / rx).powi(2) + (1. - dy / ry).powi(2) > 1. {
            return false;
        }
    }
    true
}

impl BoxPaint {
    pub(crate) fn has_rounded_corners(&self) -> bool {
        self.radius
            .iter()
            .flatten()
            .any(|r| r.pixels > 0. || r.percent > 0.)
    }

    pub(crate) fn clip_radii(&self, rect: Rect, clip: Rect) -> [(f64, f64); 4] {
        if self.overflow_visible != [false; 2] {
            return [(0., 0.); 4];
        }
        let outer = corner_radii(rect, self.radius);
        std::array::from_fn(|i| {
            let (rx, ry) = outer[i];
            let dx = if i == 0 || i == 3 {
                clip.x - rect.x
            } else {
                rect.right() - clip.right()
            };
            let dy = if i < 2 {
                clip.y - rect.y
            } else {
                rect.bottom() - clip.bottom()
            };
            ((rx - dx).max(0.), (ry - dy).max(0.))
        })
    }
}

impl BoxPaint {
    pub(crate) fn edge(&self, side: usize) -> Edge {
        let width = self.border_width[side];
        let color = self.border_color[side];
        let style = self.border_style[side];
        let pattern = match style {
            BorderStyle::Double if width >= 3.0 => Pattern::Double,
            BorderStyle::Dashed => Pattern::Dashed,
            BorderStyle::Dotted => Pattern::Dotted,
            BorderStyle::Groove | BorderStyle::Ridge if width >= 2.0 => Pattern::Bevel,
            _ => Pattern::Solid,
        };
        let (outer, inner) = match style {
            _ if self.native_border => (color, color),
            BorderStyle::Groove | BorderStyle::Ridge | BorderStyle::Inset | BorderStyle::Outset => {
                let dark = matches!(side, 0 | 3)
                    == matches!(style, BorderStyle::Inset | BorderStyle::Groove);
                (shade(color, dark), shade(color, !dark))
            }
            _ => (color, color),
        };
        Edge {
            pattern,
            outer,
            inner,
        }
    }
}

fn shade(Color(r, g, b, a): Color, dark: bool) -> Color {
    // Darken the shaded side for light colors and brighten the lit side
    // for dark colors. This keeps both black and white borders legible.
    let light = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) > 128000;
    let adjust = |value: u8| match (light, dark) {
        (true, true) => (u16::from(value) * 2 / 3) as u8,
        (false, false) => value + (255 - value) / 3,
        _ => value,
    };
    Color(adjust(r), adjust(g), adjust(b), a)
}
