use super::*;
use crate::layout::borders::{Edge, Pattern};

#[derive(Clone, Copy)]
struct Outline {
    rect: Rect,
    radii: [(f64, f64); 4],
}

impl Outline {
    fn inset(self, [top, right, bottom, left]: [f64; 4]) -> Self {
        let rect = Rect {
            x: self.rect.x + left,
            y: self.rect.y + top,
            width: (self.rect.width - left - right).max(0.0),
            height: (self.rect.height - top - bottom).max(0.0),
        };
        let radii = std::array::from_fn(|i| {
            let (x, y) = self.radii[i];
            (
                (x - if i == 0 || i == 3 { left } else { right })
                    .max(0.0)
                    .min(rect.width),
                (y - if i < 2 { top } else { bottom })
                    .max(0.0)
                    .min(rect.height),
            )
        });
        Self { rect, radii }
    }

    fn corners(self) -> [(f64, f64); 4] {
        let r = self.rect;
        [
            (r.x, r.y),
            (r.right(), r.y),
            (r.right(), r.bottom()),
            (r.x, r.bottom()),
        ]
    }

    fn band(self, inner: Self, color: Color, context: &Context) {
        let cr = context.0.as_ptr();
        context.color(color);
        rounded_path(cr, self.rect, self.radii);
        if inner.rect.width > 0.0 && inner.rect.height > 0.0 {
            append_rounded_path(cr, inner.rect, inner.radii);
        }
        unsafe {
            cairo_set_fill_rule(cr, 1); // even-odd
            cairo_fill(cr);
        }
    }

    fn draw(self, widths: [f64; 4], side: usize, edge: Edge, context: &Context) {
        let inner = self.inset(widths);
        match edge.pattern {
            Pattern::Solid => self.band(inner, edge.outer, context),
            Pattern::Double => {
                let stripe = widths.map(|w| (w / 3.0).round());
                self.band(self.inset(stripe), edge.outer, context);
                self.inset(std::array::from_fn(|i| widths[i] - stripe[i]))
                    .band(inner, edge.inner, context);
            }
            Pattern::Bevel => {
                let middle = self.inset(widths.map(|w| (w / 2.0).round()));
                self.band(middle, edge.outer, context);
                middle.band(inner, edge.inner, context);
            }
            Pattern::Dashed | Pattern::Dotted => {
                let width = widths[side];
                let middle = self.inset([width * 0.5; 4]);
                if middle.rect.width == 0.0 || middle.rect.height == 0.0 {
                    self.band(inner, edge.outer, context);
                    return;
                }
                let cr = context.0.as_ptr();
                // Bound the number of segments on arbitrarily long edges.
                let spacing = width.max((middle.rect.width + middle.rect.height) / 16384.0);
                let dotted = edge.pattern == Pattern::Dotted;
                let dash = if dotted {
                    [0.0, 2.0 * spacing]
                } else {
                    [3.0 * spacing, 2.0 * spacing]
                };
                context.color(edge.outer);
                rounded_path(cr, middle.rect, middle.radii);
                unsafe {
                    cairo_set_line_width(cr, width);
                    cairo_set_line_cap(cr, i32::from(dotted));
                    cairo_set_dash(cr, dash.as_ptr(), 2, 0.0);
                    cairo_stroke(cr);
                }
            }
        }
    }
}

pub(super) fn paint(rect: Rect, radii: [(f64, f64); 4], style: &BoxPaint, context: &Context) {
    let widths = if style.native_border {
        style.border_width.map(|width| width.min(1.0))
    } else {
        style.border_width
    };
    if widths.iter().all(|width| *width <= 0.0) {
        return;
    }
    let shape = Outline { rect, radii };
    let edges = [0, 1, 2, 3].map(|side| style.edge(side));
    let cr = context.0.as_ptr();
    // Uniform solid ink is one continuous ring even when opposing
    // sides have different thicknesses or only two edges are present.
    if let Some(side) = widths.iter().position(|w| *w > 0.0)
        && edges[side].pattern == Pattern::Solid
        && (0..4).all(|i| widths[i] <= 0.0 || edges[i] == edges[side])
    {
        if edges[side].outer.3 != 0 {
            unsafe { cairo_save(cr) };
            shape.band(shape.inset(widths), edges[side].outer, context);
            unsafe { cairo_restore(cr) };
        }
        return;
    }
    if (1..4).all(|i| edges[i] == edges[0] && widths[i] == widths[0]) {
        if edges[0].outer.3 != 0 {
            unsafe { cairo_save(cr) };
            shape.draw(widths, 0, edges[0], context);
            unsafe { cairo_restore(cr) };
        }
        return;
    }
    let corners = shape.corners();
    let inner = shape.inset(widths).corners();
    let rounded = radii.iter().any(|&(x, y)| x > 0.0 && y > 0.0);
    for (i, edge) in edges.into_iter().enumerate() {
        if edge.outer.3 == 0 || widths[i] <= 0.0 {
            continue;
        }
        let j = (i + 1) % 4;
        // Divide square corners diagonally using the two actual thicknesses.
        // On a rounded corner, continue to the center to cover the arc.
        unsafe {
            cairo_save(cr);
            cairo_new_path(cr);
            cairo_move_to(cr, corners[i].0, corners[i].1);
            cairo_line_to(cr, corners[j].0, corners[j].1);
            if rounded {
                cairo_line_to(cr, rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
            } else {
                cairo_line_to(cr, inner[j].0, inner[j].1);
                cairo_line_to(cr, inner[i].0, inner[i].1);
            }
            cairo_clip(cr);
        }
        shape.draw(widths, i, edge, context);
        unsafe { cairo_restore(cr) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patterned_borders_have_gaps_and_do_not_overdraw_the_interior() {
        let document = crate::html::parse(
            r#"<!doctype html><style>
            body {margin:0; background:white}
            div {border:6px solid black;width:96px;height:12px}
            </style><div style="border-style:double"></div><div style="border-style:dashed"></div><div style="border-style:dotted"></div><div style="border-style:inset"></div>"#,
        );
        let viewport = crate::css::Viewport {
            width: 120.,
            height: 100.,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let layout = crate::layout::layout(&document, viewport, &mut measure);
        let tile = Frame::new(Arc::new(layout))
            .tile(120, 100, 1.0, 0.0)
            .unwrap();
        let ink = |x: usize, y: usize| tile.pixels[(y * tile.width as usize + x) * 4];
        assert_eq!(
            [ink(35, 0), ink(35, 2), ink(35, 4), ink(35, 12)],
            [0, 255, 0, 255]
        );
        for y in [26, 50] {
            assert!((8..100).any(|x| ink(x, y) == 0));
            assert!((8..100).any(|x| ink(x, y) == 255));
        }
        assert_ne!(ink(30, 73), ink(30, 94));
    }

    #[test]
    fn a_collapsed_rule_is_shared_and_stops_at_a_spanning_cell() {
        let document = crate::html::parse(
            r#"<!doctype html><style>
            body {margin:0;background:white}
            table {table-layout:fixed;border-collapse:collapse;width:100px}
            tr {border:2px solid black}
            td {padding:0;height:16px}
            #left {border-right:4px solid black}
            #top {border-left:4px double black}
            #bottom {border-left:hidden}
            </style>
            <table><tr><td rowspan=2 id=left><td id=top><tr><td id=bottom></table>
            <table rules=groups><colgroup span=1></colgroup><colgroup></colgroup>
            <tbody><tr style="border:0"><td><td></table>"#,
        );
        let viewport = crate::css::Viewport {
            width: 100.,
            height: 80.,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let layout = crate::layout::layout(&document, viewport, &mut measure);
        let tile = Frame::new(Arc::new(layout)).tile(100, 80, 1., 0.).unwrap();
        let pixel = |x: usize, y: usize| tile.pixels[(y * tile.width as usize + x) * 4];
        assert_eq!(
            [pixel(25, 18), pixel(75, 18), pixel(75, 19), pixel(75, 20)],
            [255, 0, 0, 255]
        );
        assert_eq!(
            [pixel(48, 10), pixel(49, 10), pixel(50, 10), pixel(51, 10)],
            [0, 255, 255, 0]
        );
        assert!((46..54).all(|x| pixel(x, 27) == 255));
        assert!((49..=50).any(|x| pixel(x, 45) < 255));
        assert_eq!([pixel(0, 45), pixel(99, 45)], [255, 255]);
    }
}
