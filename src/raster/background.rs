use super::*;
use crate::{
    css::{BackgroundBox, Repeat},
    layout::CssImagePaint,
};

type Radii = [(f64, f64); 4];

fn box_area(rect: Rect, radii: Radii, paint: &BoxPaint, edge: BackgroundBox) -> (Rect, Radii) {
    let [top, right, bottom, left] = match edge {
        BackgroundBox::Border | BackgroundBox::Text => return (rect, radii),
        BackgroundBox::Padding => paint.border_width,
        BackgroundBox::Content => std::array::from_fn(|i| paint.border_width[i] + paint.padding[i]),
    };
    let area = Rect {
        x: rect.x + left,
        y: rect.y + top,
        width: (rect.width - left - right).max(0.0),
        height: (rect.height - top - bottom).max(0.0),
    };
    let corners = std::array::from_fn(|i| {
        let (x, y) = radii[i];
        (
            (x - if i == 0 || i == 3 { left } else { right }).max(0.0),
            (y - if i < 2 { top } else { bottom }).max(0.0),
        )
    });
    (area, corners)
}

pub(super) fn paint(rect: Rect, radii: Radii, paint: &BoxPaint, context: &Context) {
    let cairo = context.0.as_ptr();
    if paint.background.3 != 0 && paint.background_clip != BackgroundBox::Text {
        let (area, corners) = box_area(rect, radii, paint, paint.background_clip);
        if corners.iter().any(|&(x, y)| x > 0.0 && y > 0.0) {
            context.color(paint.background);
            rounded_path(cairo, area, corners);
            unsafe { cairo_fill(cairo) };
        } else {
            context.fill(area, paint.background);
        }
    }
    if paint.background_layers.is_empty() {
        if let Some(gradient) = &paint.gradient
            && rect.width > 0.0
            && rect.height > 0.0
        {
            paint_gradient(cairo, rect, radii, true, gradient);
        }
        return;
    }
    for layer in paint.background_layers.iter().rev() {
        if layer.clip == BackgroundBox::Text {
            continue;
        }
        let (clip, corners) = box_area(rect, radii, paint, layer.clip);
        if clip.width <= 0.0 || clip.height <= 0.0 || outside_clip(cairo, clip) {
            continue;
        }
        let area = match layer.fixed {
            Some((width, height)) => Rect {
                width,
                height,
                ..Default::default()
            },
            None => box_area(rect, radii, paint, layer.origin).0,
        };
        unsafe {
            cairo_save(cairo);
            rounded_path(cairo, clip, corners);
            cairo_clip(cairo);
        }
        tiles(cairo, area, layer, |dest, repeat| {
            if let Some(gradient) = &layer.gradient {
                paint_gradient(cairo, dest, [(0.0, 0.0); 4], false, gradient);
            } else {
                with_image_pattern(layer, dest, repeat, context.1, |pattern| unsafe {
                    cairo_set_source(cairo, pattern);
                    cairo_paint(cairo);
                });
            }
        });
        unsafe { cairo_restore(cairo) };
    }
}

pub(super) fn mask(cairo: *mut CairoContext, area: Rect, layer: &CssImagePaint, context: &Context) {
    tiles(cairo, area, layer, |dest, repeat| {
        if let Some(gradient) = &layer.gradient {
            if let Some(pattern) = gradient::pattern(cairo, dest, gradient) {
                unsafe { cairo_mask(cairo, pattern.get()) };
            }
            return;
        }
        with_image_pattern(layer, dest, repeat, context.1, |pattern| unsafe {
            cairo_mask(cairo, pattern)
        });
    });
}

// Cairo can repeat a bitmap pattern in both directions at once. Restrict
// the clip on a non-repeated axis. Gradients and spaced tiles need distinct
// origins. Bound those loops by the visible extent and a per-layer budget.
fn tiles(
    cairo: *mut CairoContext,
    area: Rect,
    layer: &CssImagePaint,
    mut draw: impl FnMut(Rect, bool),
) {
    let natural = if let Some(bitmap) = &layer.bitmap {
        (f64::from(bitmap.width), f64::from(bitmap.height))
    } else if layer.gradient.is_some() {
        (area.width, area.height)
    } else {
        return;
    };
    if area.width <= 0.0 || area.height <= 0.0 || natural.0 <= 0.0 || natural.1 <= 0.0 {
        return;
    }
    let dest = layer.destination(area, natural);
    if !(dest.width > 0.0 && dest.height > 0.0 && dest.width.is_finite() && dest.height.is_finite())
    {
        return;
    }
    let [rx, ry] = layer.style.repeat;
    let mut left = 0.0;
    let mut right = 0.0;
    let mut top = 0.0;
    let mut bottom = 0.0;
    unsafe { cairo_clip_extents(cairo, &mut left, &mut top, &mut right, &mut bottom) };
    if layer.gradient.is_none() && rx != Repeat::Space && ry != Repeat::Space {
        if rx == Repeat::NoRepeat {
            left = left.max(dest.x);
            right = right.min(dest.right());
        }
        if ry == Repeat::NoRepeat {
            top = top.max(dest.y);
            bottom = bottom.min(dest.bottom());
        }
        if left < right && top < bottom {
            unsafe {
                cairo_save(cairo);
                cairo_rectangle(cairo, left, top, right - left, bottom - top);
                cairo_clip(cairo);
            }
            draw(dest, rx != Repeat::NoRepeat || ry != Repeat::NoRepeat);
            unsafe { cairo_restore(cairo) };
        }
        return;
    }
    let axis =
        |repeat: Repeat, start: f64, size: f64, origin: f64, area: f64, min: f64, max: f64| {
            let n = (area / size).floor();
            let (origin, step) = match repeat {
                Repeat::Space if n >= 2.0 => (origin, (area - size) / (n - 1.0)),
                Repeat::NoRepeat | Repeat::Space => return (start, 0.0, 1),
                _ => (start, size),
            };
            let first = origin + ((min - origin) / step).floor() * step;
            (
                first,
                step,
                ((max - first) / step).ceil().clamp(0.0, 8192.0) as usize,
            )
        };
    let (x, dx, nx) = axis(rx, dest.x, dest.width, area.x, area.width, left, right);
    let (y, dy, ny) = axis(ry, dest.y, dest.height, area.y, area.height, top, bottom);
    for i in 0..(nx * ny).min(8192) {
        let tile = Rect {
            x: x + (i % nx) as f64 * dx,
            y: y + (i / nx) as f64 * dy,
            ..dest
        };
        if tile.x.is_finite() && tile.y.is_finite() {
            unsafe {
                cairo_save(cairo);
                cairo_rectangle(cairo, tile.x, tile.y, tile.width, tile.height);
                cairo_clip(cairo);
            }
            draw(tile, false);
            unsafe { cairo_restore(cairo) };
        }
    }
}
