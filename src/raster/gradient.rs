//! CSS gradients as Cairo patterns.
use super::{effects::*, *};
use crate::css::{GradientShape, LinearGradient, PaintStop, RadialSize, mix_colors};

fn solid(stop: Option<&PaintStop>) -> Option<Pattern> {
    let [r, g, b, a] = stop?.1;
    Pattern::new(unsafe { cairo_pattern_create_rgba(r, g, b, a) })
}

/// The color at one place of the gradient line.
fn color_at(stops: &[PaintStop], at: f64) -> [f64; 4] {
    let next = stops.partition_point(|stop| stop.0 <= at);
    let (Some(before), Some(after)) = (
        next.checked_sub(1).map(|index| stops[index]),
        stops.get(next).copied(),
    ) else {
        return stops[next.min(stops.len() - 1)].1;
    };
    mix_colors(before.1, after.1, (at - before.0) / (after.0 - before.0))
}

/// The part of the gradient line that the pattern describes. `least` is the
/// start of the line, if it has one.
fn period(stops: &[PaintStop], repeating: bool, least: Option<f64>) -> Option<(f64, f64)> {
    let (first, last) = (stops.first()?.0, stops.last()?.0);
    if !repeating {
        return Some((least.unwrap_or(first.min(0.0)), last.max(1.0)));
    }
    let length = last - first;
    if length <= 0.0 {
        return None;
    }
    // A line that starts somewhere shows a later repetition instead.
    let skip = match least {
        Some(least) if first < least => ((least - first) / length).ceil() * length,
        _ => 0.0,
    };
    Some((first + skip, last + skip))
}

fn add_stops(pattern: &Pattern, stops: &[PaintStop], repeating: bool, (start, end): (f64, f64)) {
    let add = |at: f64, [r, g, b, a]: [f64; 4]| unsafe {
        cairo_pattern_add_color_stop_rgba(pattern.get(), at, r, g, b, a);
    };
    let shift = if repeating { start - stops[0].0 } else { 0.0 };
    if !repeating && stops[0].0 < start {
        add(0.0, color_at(stops, start));
    }
    for &(at, color) in stops {
        let at = (at + shift - start) / (end - start);
        if at >= 0.0 {
            add(at.min(1.0), color);
        }
    }
    unsafe { cairo_pattern_set_extend(pattern.get(), if repeating { 1 } else { 3 }) };
}

/// Paint for the gradient box `rect`.
pub(super) fn pattern(
    cairo: *mut CairoContext,
    rect: Rect,
    gradient: &LinearGradient,
) -> Option<Pattern> {
    let place = |center: [crate::css::Length; 2]| {
        [
            center[0].resolve(rect.width),
            center[1].resolve(rect.height),
        ]
    };
    match gradient.shape {
        GradientShape::Linear | GradientShape::Corner(..) => {
            let (dx, dy) = match gradient.shape {
                // The middle of the line meets the other two corners.
                GradientShape::Corner(x, y) if rect.width > 0.0 && rect.height > 0.0 => {
                    let length = rect.width.hypot(rect.height);
                    (x * rect.height / length, y * rect.width / length)
                }
                _ => {
                    let (sine, cosine) = gradient.angle.to_radians().sin_cos();
                    (sine, -cosine)
                }
            };
            let line = rect.width * dx.abs() + rect.height * dy.abs();
            let stops = gradient.resolved(line);
            let Some((start, end)) = period(&stops, gradient.repeating, None) else {
                return solid(stops.last());
            };
            let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
            let at = |place: f64| {
                let along = (place - 0.5) * line;
                (x + dx * along, y + dy * along)
            };
            let ((x0, y0), (x1, y1)) = (at(start), at(end));
            let pattern = Pattern::new(unsafe { cairo_pattern_create_linear(x0, y0, x1, y1) })?;
            add_stops(&pattern, &stops, gradient.repeating, (start, end));
            Some(pattern)
        }
        GradientShape::Radial {
            circle,
            size,
            center,
        } => {
            let [x, y] = place(center);
            let [rx, ry] = radii(circle, size, [x, y], rect);
            let stops = gradient.resolved(rx);
            if rx <= 1e-6 || ry <= 1e-6 {
                return solid(stops.last());
            }
            let Some((start, end)) = period(&stops, gradient.repeating, Some(0.0)) else {
                return solid(stops.last());
            };
            let pattern = Pattern::new(unsafe {
                cairo_pattern_create_radial(0.0, 0.0, start, 0.0, 0.0, end)
            })?;
            let matrix = Matrix {
                xx: 1.0 / rx,
                yy: 1.0 / ry,
                x0: -(rect.x + x) / rx,
                y0: -(rect.y + y) / ry,
                ..Matrix::IDENTITY
            };
            unsafe { cairo_pattern_set_matrix(pattern.get(), &matrix) };
            add_stops(&pattern, &stops, gradient.repeating, (start, end));
            Some(pattern)
        }
        GradientShape::Conic { from, center } => {
            let [x, y] = place(center);
            conic(
                cairo,
                rect,
                [rect.x + x, rect.y + y],
                from,
                &gradient.resolved(0.0),
                gradient.repeating,
            )
        }
    }
}

fn radii(circle: bool, size: RadialSize, [x, y]: [f64; 2], rect: Rect) -> [f64; 2] {
    let sides_x = [x.abs(), (rect.width - x).abs()];
    let sides_y = [y.abs(), (rect.height - y).abs()];
    let near = [sides_x[0].min(sides_x[1]), sides_y[0].min(sides_y[1])];
    let far = [sides_x[0].max(sides_x[1]), sides_y[0].max(sides_y[1])];
    // An ellipse through a corner keeps the proportions of the sides.
    let through = |[x, y]: [f64; 2]| {
        if circle {
            [x.hypot(y); 2]
        } else {
            [x, y].map(|side| side * std::f64::consts::SQRT_2)
        }
    };
    match size {
        RadialSize::ClosestSide if circle => [near[0].min(near[1]); 2],
        RadialSize::FarthestSide if circle => [far[0].max(far[1]); 2],
        RadialSize::ClosestSide => near,
        RadialSize::FarthestSide => far,
        RadialSize::ClosestCorner => through(near),
        RadialSize::FarthestCorner => through(far),
        RadialSize::Fixed(x, y) => [x.resolve(rect.width), y.resolve(rect.height)],
    }
}

/// Cairo has no conic gradients. Paints the visible pixels.
fn conic(
    cairo: *mut CairoContext,
    rect: Rect,
    [center_x, center_y]: [f64; 2],
    from: f64,
    stops: &[PaintStop],
    repeating: bool,
) -> Option<Pattern> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return None;
    };
    let length = last.0 - first.0;
    if repeating && length <= 0.0 {
        return solid(Some(last));
    }
    let user = current_matrix(cairo);
    let visible = user
        .device_area(rect)
        .intersection(grow(device_clip(cairo), 1.0))?;
    let scale = resolution(cairo);
    let (x, y) = ((visible.x * scale).floor(), (visible.y * scale).floor());
    let matrix = user.onto(scale, x, y);
    let mut layer = Layer::sized(
        ((visible.right() * scale).ceil() - x).max(1.0),
        ((visible.bottom() * scale).ceil() - y).max(1.0),
        matrix,
    )?;
    // Running sums over the turn give the exact mean color of a pixel, which
    // smooths hard edges.
    const STEPS: usize = 4096;
    let mut sums = Vec::with_capacity(STEPS + 1);
    let mut sum = [0.0; 4];
    sums.push(sum);
    for step in 0..STEPS {
        let mut at = (step as f64 + 0.5) / STEPS as f64;
        if repeating {
            at = first.0 + (at - first.0).rem_euclid(length);
        }
        let [r, g, b, a] = color_at(stops, at);
        for (total, value) in sum.iter_mut().zip([a, r * a, g * a, b * a]) {
            *total += value * 255.0;
        }
        sums.push(sum);
    }
    let total = |turn: f64| {
        let whole = turn.floor();
        let place = (turn - whole) * STEPS as f64;
        let index = (place as usize).min(STEPS - 1);
        let part = place - index as f64;
        std::array::from_fn::<f64, 4, _>(|i| {
            whole * sum[i] + sums[index][i] + (sums[index + 1][i] - sums[index][i]) * part
        })
    };
    let determinant = matrix.xx * matrix.yy - matrix.xy * matrix.yx;
    if determinant == 0.0 || !determinant.is_finite() {
        return None;
    }
    let pixel_size = determinant.abs().sqrt().recip();
    let (origin_x, origin_y) = matrix.apply(center_x, center_y);
    let start = from / 360.0;
    let columns = layer.width() as usize;
    for (row, line) in layer.pixels().chunks_exact_mut(columns).enumerate() {
        let py = row as f64 + 0.5 - origin_y;
        for (column, pixel) in line.iter_mut().enumerate() {
            let px = column as f64 + 0.5 - origin_x;
            let dx = (matrix.yy * px - matrix.xy * py) / determinant;
            let dy = (matrix.xx * py - matrix.yx * px) / determinant;
            let turn = dx.atan2(-dy) / std::f64::consts::TAU - start;
            // Half of the angle that this pixel covers.
            let half = (pixel_size / dx.hypot(dy).max(1e-9) / std::f64::consts::TAU / 2.0)
                .clamp(0.5 / STEPS as f64 / 4.0, 0.5);
            let (low, high) = (total(turn - half), total(turn + half));
            let share = 1.0 / (half * 2.0 * STEPS as f64);
            let [a, r, g, b] = std::array::from_fn(|i| {
                ((high[i] - low[i]) * share).round().clamp(0.0, 255.0) as u32
            });
            *pixel = a << 24 | r.min(a) << 16 | g.min(a) << 8 | b.min(a);
        }
    }
    let pattern = layer.pattern()?;
    unsafe { cairo_pattern_set_extend(pattern.get(), 3) };
    Some(pattern)
}
