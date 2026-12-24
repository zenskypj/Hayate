//! CSS Backgrounds 3 § 7.1 box shadows, and CSS UI 4 § 3 outlines.
use super::{Context, append_rounded_path, border, outside_clip, rounded_path};
use super::{
    CairoContext, cairo_clip, cairo_fill, cairo_new_path, cairo_rectangle, cairo_restore,
    cairo_save, cairo_set_fill_rule, cairo_set_source_rgba,
};
use crate::{
    css::{Border, BorderStyle, BoxShadow, Color, Length, Outline},
    layout::{BoxPaint, Rect, borders::corner_radii},
};

const EVEN_ODD: i32 = 1;
const WINDING: i32 = 0;

fn grown(rect: Rect, by: f64) -> Rect {
    Rect {
        x: rect.x - by,
        y: rect.y - by,
        width: rect.width + 2.0 * by,
        height: rect.height + 2.0 * by,
    }
}

/// Rounded corners keep their center when a box grows. Square ones stay so.
fn reach(radii: [(f64, f64); 4], by: f64) -> [(f64, f64); 4] {
    radii.map(|(x, y)| {
        if x > 0.0 && y > 0.0 {
            ((x + by).max(0.0), (y + by).max(0.0))
        } else {
            (0.0, 0.0)
        }
    })
}

/// Share of a Gaussian blur that is left at a distance outside of an edge.
fn coverage(distance: f64, sigma: f64) -> f64 {
    let x = (distance / sigma).abs();
    // Abramowitz and Stegun 26.2.17.
    let t = 1.0 / (1.0 + 0.231_641_9 * x);
    let tail = (-x * x / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt()
        * t
        * (0.319_381_53
            + t * (-0.356_563_782
                + t * (1.781_477_937 + t * (-1.821_255_978 + t * 1.330_274_429))));
    if distance < 0.0 { 1.0 - tail } else { tail }
}

/// Distances of the layers that build up a blurred edge, from the outermost,
/// with the opacity that each one adds over those before it.
fn layers(blur: f64, alpha: f64) -> Vec<(f64, f64)> {
    if blur <= 0.0 {
        return vec![(0.0, alpha)];
    }
    let count = (blur * 1.5).ceil().clamp(2.0, 32.0) as usize;
    let mut before = 0.0;
    (0..count)
        .map(|index| {
            let step = 2.0 * blur / count as f64;
            let distance = blur - step * index as f64;
            let target = if index + 1 == count {
                alpha
            } else {
                alpha * coverage(distance - step / 2.0, blur / 2.0)
            };
            let added = (target - before) / (1.0 - before).max(f64::EPSILON);
            before = target;
            (distance, added)
        })
        .collect()
}

fn source(cairo: *mut CairoContext, color: Color, alpha: f64) {
    let [red, green, blue] = [color.0, color.1, color.2].map(|value| f64::from(value) / 255.0);
    unsafe { cairo_set_source_rgba(cairo, red, green, blue, alpha) };
}

fn moved(rect: Rect, shadow: &BoxShadow) -> Rect {
    rect.offset(
        shadow.offset[0].resolve(rect.width),
        shadow.offset[1].resolve(rect.height),
    )
}

// Blurring rounds off square corners.
fn layer_radii(radii: [(f64, f64); 4], distance: f64, blur: f64) -> [(f64, f64); 4] {
    let soft = distance + 0.6 * blur;
    radii.map(|(x, y)| ((x + soft).max(0.0), (y + soft).max(0.0)))
}

fn fitted(rect: Rect, radii: [(f64, f64); 4]) -> [(f64, f64); 4] {
    corner_radii(
        rect,
        radii.map(|(x, y)| [Length::px(x), Length::px(y)]),
    )
}

pub(super) fn outside(
    cairo: *mut CairoContext,
    rect: Rect,
    radius: [[Length; 2]; 4],
    shadow: &BoxShadow,
) {
    let base = grown(moved(rect, shadow), shadow.spread);
    if base.width <= 0.0 || base.height <= 0.0 || shadow.color.3 == 0 {
        return;
    }
    // Bound the inverse rounded clip to the largest shadow layer. Otherwise
    // Cairo builds a viewport-sized mask for every button.
    let bounds = grown(base, shadow.blur + 2.0);
    if outside_clip(cairo, bounds) {
        return;
    }
    let corners = corner_radii(rect, radius);
    unsafe {
        cairo_save(cairo);
        if rect.width > 0.0 && rect.height > 0.0 {
            cairo_rectangle(cairo, bounds.x, bounds.y, bounds.width, bounds.height);
            cairo_clip(cairo);
            rounded_path(cairo, rect, corners);
            cairo_rectangle(cairo, bounds.x, bounds.y, bounds.width, bounds.height);
            cairo_set_fill_rule(cairo, EVEN_ODD);
            cairo_clip(cairo);
            cairo_set_fill_rule(cairo, WINDING);
        }
        let corners = reach(corners, shadow.spread);
        for (distance, alpha) in layers(shadow.blur, f64::from(shadow.color.3) / 255.0) {
            let layer = grown(base, distance);
            if layer.width <= 0.0 || layer.height <= 0.0 {
                break;
            }
            let radii = fitted(layer, layer_radii(corners, distance, shadow.blur));
            source(cairo, shadow.color, alpha);
            rounded_path(cairo, layer, radii);
            cairo_fill(cairo);
        }
        cairo_restore(cairo);
    }
}

pub(super) fn inside(
    cairo: *mut CairoContext,
    rect: Rect,
    radii: [(f64, f64); 4],
    border: [f64; 4],
    shadow: &BoxShadow,
) {
    let [top, right, bottom, left] = border;
    let area = Rect {
        x: rect.x + left,
        y: rect.y + top,
        width: rect.width - left - right,
        height: rect.height - top - bottom,
    };
    if area.width <= 0.0
        || area.height <= 0.0
        || shadow.color.3 == 0
        || outside_clip(cairo, area)
    {
        return;
    }
    let sides = [(left, top), (right, top), (right, bottom), (left, bottom)];
    let radii: [(f64, f64); 4] = std::array::from_fn(|corner| {
        let ((x, y), (across, down)) = (radii[corner], sides[corner]);
        ((x - across).max(0.0), (y - down).max(0.0))
    });
    let hole = grown(moved(area, shadow), -shadow.spread);
    let corners = reach(radii, -shadow.spread);
    unsafe {
        cairo_save(cairo);
        rounded_path(cairo, area, radii);
        cairo_clip(cairo);
        cairo_set_fill_rule(cairo, EVEN_ODD);
        for (distance, alpha) in layers(shadow.blur, f64::from(shadow.color.3) / 255.0) {
            let hole = grown(hole, -distance);
            source(cairo, shadow.color, alpha);
            cairo_new_path(cairo);
            cairo_rectangle(cairo, area.x, area.y, area.width, area.height);
            if hole.width > 0.0 && hole.height > 0.0 {
                let radii = layer_radii(corners, -distance, shadow.blur);
                // Everything outside the hole, which may leave the area.
                let outer = area.union(hole);
                cairo_new_path(cairo);
                cairo_rectangle(cairo, outer.x, outer.y, outer.width, outer.height);
                append_rounded_path(cairo, hole, fitted(hole, radii));
            }
            cairo_fill(cairo);
        }
        cairo_set_fill_rule(cairo, WINDING);
        cairo_restore(cairo);
    }
}

pub(super) fn outline(
    rect: Rect,
    radius: [[Length; 2]; 4],
    outline: &Outline,
    context: &Context,
) {
    // A negative offset cannot turn the outline inside out.
    let offset = outline.offset.max(-rect.width.min(rect.height).max(0.0) / 2.0);
    let by = offset + outline.width;
    let frame = grown(rect, by);
    let mut radii = reach(corner_radii(rect, radius), by);
    if outline.style.is_none() {
        radii = radii.map(|(x, y)| (x.max(2.0), y.max(2.0)));
    }
    let line = Border {
        width: Length::px(outline.width),
        style: outline.style.unwrap_or(BorderStyle::Solid),
        color: Some(outline.color),
    };
    let paint = BoxPaint::new(
        Color::TRANSPARENT,
        [line; 4],
        [outline.width; 4],
        outline.color,
        false,
    );
    border::paint(frame, fitted(frame, radii), &paint, context);
}

#[cfg(test)]
mod tests {
    use super::super::{Frame, RasterMeasurer};
    use std::sync::Arc;

    /// Red values of a black-on-white drawing.
    fn draw(css: &str) -> impl Fn(usize, usize) -> u8 {
        let document = crate::html::parse(&format!(
            "<!doctype html><style>body{{margin:0;background:white}}div{{position:absolute;\
             left:30px;top:30px;width:40px;height:40px;{css}}}</style><div></div>"
        ));
        let viewport = crate::css::Viewport {
            width: 100.0,
            height: 100.0,
        };
        let layout =
            crate::layout::layout(&document, viewport, &mut RasterMeasurer::new().unwrap());
        let tile = Frame::new(Arc::new(layout)).tile(100, 100, 1., 0.).unwrap();
        move |x, y| tile.pixels[(y * 100 + x) * 4]
    }

    #[test]
    fn a_blurred_edge_is_half_covered_and_fades_on_both_sides() {
        let pixel = draw("box-shadow:0 0 20px black");
        assert!((100..160).contains(&pixel(29, 50)), "{}", pixel(29, 50));
        assert!(pixel(20, 50) > pixel(25, 50));
        assert!(pixel(12, 50) > 245);
        assert_eq!(pixel(50, 50), 255);
    }

    #[test]
    fn inset_shadows_stay_inside_the_border() {
        let pixel = draw("border:2px solid white;box-shadow:inset 0 5px black");
        assert_eq!(pixel(50, 31), 255);
        assert_eq!(pixel(50, 34), 0);
        assert_eq!(pixel(50, 38), 255);
        assert_eq!(pixel(50, 25), 255);
        let pixel = draw("box-shadow:inset 0 0 10px black");
        assert!(pixel(30, 50) < pixel(34, 50) && pixel(34, 50) < pixel(42, 50));
        assert_eq!(pixel(50, 50), 255);
    }

    #[test]
    fn outlines_surround_the_box_at_their_offset() {
        let pixel = draw("outline:3px solid black;outline-offset:4px");
        assert_eq!([pixel(29, 50), pixel(25, 50), pixel(22, 50)], [255, 0, 255]);
        let pixel = draw("outline:3px solid black;outline-offset:-10px");
        assert_eq!([pixel(29, 50), pixel(38, 50), pixel(45, 50)], [255, 0, 255]);
    }
}
