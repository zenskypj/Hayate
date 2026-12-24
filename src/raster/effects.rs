//! Filters, text shadows and projections, painted through bitmap layers.
use super::*;
use crate::{
    css::{ColorFilter, InkShadow},
    layout::space::{Homography, Mat4},
};

/// Pixels per unit of targets that do not consist of pixels, such as PDF.
const PRINT_SCALE: f64 = 3.0;
const MAX_LAYER_PIXELS: f64 = 32.0 * 1024.0 * 1024.0;

pub(super) fn current_matrix(cairo: *mut CairoContext) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    unsafe { cairo_get_matrix(cairo, &mut matrix) };
    matrix
}

impl Matrix {
    pub(super) const IDENTITY: Self = Self {
        xx: 1.0,
        yx: 0.0,
        xy: 0.0,
        yy: 1.0,
        x0: 0.0,
        y0: 0.0,
    };

    pub(super) fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.xx * x + self.xy * y + self.x0,
            self.yx * x + self.yy * y + self.y0,
        )
    }

    pub(super) fn device_area(&self, rect: Rect) -> Rect {
        let corners = [
            self.apply(rect.x, rect.y),
            self.apply(rect.right(), rect.y),
            self.apply(rect.x, rect.bottom()),
            self.apply(rect.right(), rect.bottom()),
        ];
        let edge = |pick: fn(f64, f64) -> f64, axis: fn(&(f64, f64)) -> f64| {
            corners.iter().map(axis).reduce(pick).unwrap_or_default()
        };
        let (x, y) = (edge(f64::min, |p| p.0), edge(f64::min, |p| p.1));
        Rect {
            x,
            y,
            width: edge(f64::max, |p| p.0) - x,
            height: edge(f64::max, |p| p.1) - y,
        }
    }

    /// The same map onto the pixels of a layer.
    pub(super) fn onto(&self, scale: f64, x: f64, y: f64) -> Self {
        Self {
            xx: self.xx * scale,
            yx: self.yx * scale,
            xy: self.xy * scale,
            yy: self.yy * scale,
            x0: self.x0 * scale - x,
            y0: self.y0 * scale - y,
        }
    }
}

pub(super) fn grow(rect: Rect, margin: f64) -> Rect {
    Rect {
        x: rect.x - margin,
        y: rect.y - margin,
        width: rect.width + margin * 2.0,
        height: rect.height + margin * 2.0,
    }
}

/// The clip in the space where the current matrix ends.
pub(super) fn device_clip(cairo: *mut CairoContext) -> Rect {
    let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, 0.0, 0.0);
    unsafe {
        cairo_save(cairo);
        cairo_identity_matrix(cairo);
        cairo_clip_extents(cairo, &mut left, &mut top, &mut right, &mut bottom);
        cairo_restore(cairo);
    }
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

pub(super) fn resolution(cairo: *mut CairoContext) -> f64 {
    let image = unsafe { cairo_surface_get_type(cairo_get_group_target(cairo)) } == 0;
    if image { 1.0 } else { PRINT_SCALE }
}

/// A Cairo pattern that this program holds a reference to.
pub(super) struct Pattern(NonNull<c_void>);

impl Pattern {
    /// Takes over the reference that a constructor returned.
    pub(super) fn new(pattern: *mut c_void) -> Option<Self> {
        NonNull::new(pattern).map(Self)
    }

    pub(super) fn get(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        unsafe { cairo_pattern_destroy(self.0.as_ptr()) }
    }
}

/// A bitmap of a part of the target.
pub(super) struct Layer {
    surface: Surface,
    width: i32,
    height: i32,
    /// From the user space where it was opened to its pixels.
    matrix: Matrix,
}

impl Layer {
    /// A layer for whatever `area` contributes to the clip when effects can
    /// move ink by `margin`. Both are in user space.
    fn covering(cairo: *mut CairoContext, area: Rect, margin: f64) -> Option<Self> {
        let user = current_matrix(cairo);
        let reach = margin * (user.xx.hypot(user.xy)).max(user.yx.hypot(user.yy));
        let visible = grow(user.device_area(area), reach + 2.0)
            .intersection(grow(device_clip(cairo), reach + 2.0))?;
        let size = visible.width * visible.height;
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let scale = resolution(cairo).min((MAX_LAYER_PIXELS / size).sqrt());
        // Whole pixels keep the result independent of the visible part.
        let (x, y) = ((visible.x * scale).floor(), (visible.y * scale).floor());
        Self::sized(
            (visible.right() * scale).ceil() - x,
            (visible.bottom() * scale).ceil() - y,
            user.onto(scale, x, y),
        )
    }

    pub(super) fn sized(width: f64, height: f64, matrix: Matrix) -> Option<Self> {
        if !(1.0..=32000.0).contains(&width) || !(1.0..=32000.0).contains(&height) {
            return None;
        }
        let (width, height) = (width as i32, height as i32);
        Some(Self {
            surface: Surface::image(width, height).ok()?,
            width,
            height,
            matrix,
        })
    }

    fn context(&self, parent: &Context) -> Option<Context> {
        let mut context = Context::new(&self.surface).ok()?;
        context.1 = parent.1;
        context.2.clone_from(&parent.2);
        unsafe { cairo_transform(context.0.as_ptr(), &self.matrix) };
        Some(context)
    }

    pub(super) fn width(&self) -> i32 {
        self.width
    }

    pub(super) fn pixels(&mut self) -> &mut [u32] {
        let surface = self.surface.0.as_ptr();
        // ARGB32 rows are never padded. The exclusive borrow of the layer
        // keeps Cairo away from the pixels.
        unsafe {
            cairo_surface_flush(surface);
            let data = cairo_image_surface_get_data(surface).cast::<u32>();
            if data.is_null() {
                return &mut [];
            }
            std::slice::from_raw_parts_mut(data, self.width as usize * self.height as usize)
        }
    }

    /// The layer as paint for the user space where it was opened.
    pub(super) fn pattern(&self) -> Option<Pattern> {
        unsafe {
            cairo_surface_mark_dirty(self.surface.0.as_ptr());
            let pattern = Pattern::new(cairo_pattern_create_for_surface(self.surface.0.as_ptr()))?;
            cairo_pattern_set_matrix(pattern.get(), &self.matrix);
            Some(pattern)
        }
    }

    pub(super) fn set_source(&self, cairo: *mut CairoContext) {
        if let Some(pattern) = self.pattern() {
            unsafe { cairo_set_source(cairo, pattern.get()) };
        }
    }

    /// Standard deviations of a circular blur, in pixels of the layer.
    fn deviation(&self, sigma: f64) -> [f64; 2] {
        [
            sigma * self.matrix.xx.hypot(self.matrix.xy),
            sigma * self.matrix.yx.hypot(self.matrix.yy),
        ]
    }

    fn filter(&mut self, filters: &[ColorFilter], edge: Edge) {
        for filter in filters {
            let (width, height) = (self.width as usize, self.height as usize);
            match *filter {
                ColorFilter::Blur(radius) => {
                    let sigma = self.deviation(radius);
                    blur(self.pixels(), width, height, sigma, edge);
                }
                ColorFilter::DropShadow(shadow) => self.drop_shadow(shadow, edge),
                color => {
                    for row in self.pixels().chunks_exact_mut(width) {
                        recolor(row, std::slice::from_ref(&color));
                    }
                }
            }
        }
    }

    fn drop_shadow(&mut self, shadow: InkShadow, edge: Edge) {
        let Ok(copy) = Surface::image(self.width, self.height) else {
            return;
        };
        let mut below = Self {
            surface: copy,
            matrix: self.matrix,
            ..*self
        };
        below.pixels().copy_from_slice(self.pixels());
        below.silhouette(shadow.color, shadow.blur, edge);
        let [x, y] = shadow.offset;
        let (dx, dy) = (
            self.matrix.xx * x + self.matrix.xy * y,
            self.matrix.yx * x + self.matrix.yy * y,
        );
        if let Ok(context) = Context::new(&self.surface) {
            let cairo = context.0.as_ptr();
            unsafe {
                cairo_surface_mark_dirty(self.surface.0.as_ptr());
                cairo_surface_mark_dirty(below.surface.0.as_ptr());
                cairo_set_source_surface(cairo, below.surface.0.as_ptr(), dx, dy);
                cairo_set_operator(cairo, 7); // CAIRO_OPERATOR_DEST_OVER
                cairo_paint(cairo);
            }
        }
    }

    /// Keeps only the shape, in one color. `sigma` is in user space.
    fn silhouette(&mut self, color: Color, sigma: f64, edge: Edge) {
        let (width, height) = (self.width as usize, self.height as usize);
        let deviation = self.deviation(sigma);
        for pixel in self.pixels() {
            *pixel &= 0xff00_0000;
        }
        blur(self.pixels(), width, height, deviation, edge);
        let tint: [u32; 256] = std::array::from_fn(|coverage| {
            let alpha = coverage as f64 * f64::from(color.3) / 255.0;
            let channel = |value: u8| (f64::from(value) * alpha / 255.0).round() as u32;
            (alpha.round() as u32) << 24
                | channel(color.0) << 16
                | channel(color.1) << 8
                | channel(color.2)
        });
        for pixel in self.pixels() {
            *pixel = tint[(*pixel >> 24) as usize];
        }
    }
}

impl Clone for Matrix {
    fn clone(&self) -> Self {
        *self
    }
}

impl Copy for Matrix {}

/// Applies filters that work on single pixels to premultiplied ARGB.
pub(super) fn recolor(pixels: &mut [u32], filters: &[ColorFilter]) {
    enum Step {
        Colors([[f64; 4]; 3]),
        Opacity(f64),
    }
    let steps: Vec<Step> = filters
        .iter()
        .map(|filter| match *filter {
            ColorFilter::Opacity(amount) => Step::Opacity(amount),
            other => Step::Colors(other.matrix()),
        })
        .collect();
    // Flat areas are common, and rounding is the slow part.
    let mut last = (0, 0);
    for pixel in pixels {
        if *pixel == last.0 {
            *pixel = last.1;
            continue;
        }
        let source = *pixel;
        let mut alpha = f64::from(source >> 24);
        if alpha == 0.0 {
            continue;
        }
        let mut rgb = [16, 8, 0].map(|shift| f64::from((source >> shift) & 255));
        for step in &steps {
            match step {
                Step::Colors(matrix) => {
                    rgb = matrix.map(|m| {
                        (m[0] * rgb[0] + m[1] * rgb[1] + m[2] * rgb[2] + m[3] * alpha)
                            .clamp(0.0, alpha)
                    });
                }
                Step::Opacity(amount) => {
                    alpha *= amount;
                    rgb = rgb.map(|value| value * amount);
                }
            }
        }
        *pixel = (alpha.round() as u32) << 24
            | (rgb[0].round() as u32) << 16
            | (rgb[1].round() as u32) << 8
            | rgb[2].round() as u32;
        last = (source, *pixel);
    }
}

/// What a blur reads outside of its bitmap.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Edge {
    Transparent,
    Repeat,
}

/// A Gaussian blur, approximated by three box blurs as in SVG `feGaussianBlur`.
fn blur(pixels: &mut [u32], width: usize, height: usize, sigma: [f64; 2], edge: Edge) {
    if width == 0 || height == 0 || pixels.len() < width * height {
        return;
    }
    if sigma[0] > 0.05 {
        let kernel = Kernel::new(sigma[0]);
        let mut line = Line::default();
        for row in pixels.chunks_exact_mut(width) {
            if edge == Edge::Transparent && row.iter().all(|pixel| *pixel == 0) {
                continue;
            }
            line.load(row.iter().copied());
            line.blur(&kernel, edge);
            row.iter_mut()
                .zip(&line.values)
                .for_each(|(pixel, value)| *pixel = pack(*value));
        }
    }
    if sigma[1] > 0.05 {
        let kernel = Kernel::new(sigma[1]);
        // Neighboring columns share cache lines.
        const GROUP: usize = 16;
        let mut lines: [Line; GROUP] = Default::default();
        for left in (0..width).step_by(GROUP) {
            let count = GROUP.min(width - left);
            lines.iter_mut().for_each(|line| line.values.clear());
            for y in 0..height {
                let start = y * width + left;
                for (line, pixel) in lines.iter_mut().zip(&pixels[start..start + count]) {
                    line.values.push(unpack(*pixel));
                }
            }
            for line in &mut lines[..count] {
                line.blur(&kernel, edge);
            }
            for y in 0..height {
                let start = y * width + left;
                for (line, pixel) in lines.iter().zip(&mut pixels[start..start + count]) {
                    *pixel = pack(line.values[y]);
                }
            }
        }
    }
}

// Channels with eight fractional bits, so that the passes do not add bands.
fn unpack(pixel: u32) -> [u32; 4] {
    [24, 16, 8, 0].map(|shift| ((pixel >> shift) & 255) << 8)
}

fn pack(value: [u32; 4]) -> u32 {
    let [a, r, g, b] = value.map(|channel| ((channel + 128) >> 8).min(255));
    a << 24 | r.min(a) << 16 | g.min(a) << 8 | b.min(a)
}

struct Kernel {
    /// Pixels before the center, and the weights of the box and of the two
    /// pixels next to it. Fractional sizes keep small blurs accurate.
    radius: usize,
    inner: f32,
    outer: f32,
}

impl Kernel {
    fn new(sigma: f64) -> Self {
        // Three boxes of this width have the variance of the Gaussian.
        let width = (4.0 * sigma * sigma + 1.0).sqrt().max(1.0);
        let radius = ((width - 1.0) / 2.0).floor();
        let whole = 2.0 * radius + 1.0;
        // The variance of a box with partial end pixels.
        let sum: f64 = 2.0 * (1..=radius as usize).map(|i| (i * i) as f64).sum::<f64>();
        let target = sigma * sigma / 3.0;
        let far = (radius + 1.0) * (radius + 1.0);
        let rest = ((target * whole - sum) / (2.0 * (far - target))).clamp(0.0, 1.0);
        let total = whole + 2.0 * rest;
        Self {
            radius: radius as usize,
            inner: (1.0 / total) as f32,
            outer: (rest / total) as f32,
        }
    }
}

#[derive(Default)]
struct Line {
    values: Vec<[u32; 4]>,
    padded: Vec<[u32; 4]>,
}

impl Line {
    fn load(&mut self, pixels: impl Iterator<Item = u32>) {
        self.values.clear();
        self.values.extend(pixels.map(unpack));
    }

    fn blur(&mut self, kernel: &Kernel, edge: Edge) {
        let count = self.values.len();
        let pad = kernel.radius + 1;
        // Ink that leaves the bitmap in one pass can come back in the next.
        let margin = pad * 3;
        let (first, last) = match edge {
            Edge::Transparent => ([0; 4], [0; 4]),
            Edge::Repeat => (self.values[0], self.values[count - 1]),
        };
        self.padded.clear();
        self.padded.resize(margin, first);
        self.padded.append(&mut self.values);
        self.padded.resize(margin * 2 + count, last);
        for pass in 1..=3 {
            // Each pass makes one more margin of pixels final.
            let start = pad * pass;
            let end = self.padded.len() - start;
            self.values.clear();
            let window = start - kernel.radius..=start + kernel.radius;
            let mut sum = [0u32; 4];
            for value in &self.padded[window] {
                for (total, channel) in sum.iter_mut().zip(value) {
                    *total += channel;
                }
            }
            for at in start..end {
                let (before, after) = (&self.padded[at - pad], &self.padded[at + pad]);
                self.values.push(std::array::from_fn(|i| {
                    (sum[i] as f32 * kernel.inner
                        + (before[i] + after[i]) as f32 * kernel.outer
                        + 0.5) as u32
                }));
                let leaving = &self.padded[at - kernel.radius];
                for i in 0..4 {
                    sum[i] = sum[i] + after[i] - leaving[i];
                }
            }
            self.padded[start..end].copy_from_slice(&self.values);
        }
        self.values.clear();
        self.values
            .extend_from_slice(&self.padded[margin..margin + count]);
    }
}

/// Paints `draw` into a layer, filters it and makes it the source of `context`.
/// `area` bounds the ink before the filters. `None` leaves nothing to paint.
pub(super) fn filtered(
    context: &Context,
    area: Rect,
    filters: &[ColorFilter],
    draw: impl FnOnce(&Context),
) -> Option<()> {
    let margin = filters.iter().map(|filter| filter.reach()).sum();
    let mut layer = Layer::covering(context.0.as_ptr(), area, margin)?;
    draw(&layer.context(context)?);
    layer.filter(filters, Edge::Transparent);
    layer.set_source(context.0.as_ptr());
    Some(())
}

/// Paints the shape of `draw` as a shadow.
pub(super) fn shadow(
    context: &Context,
    area: Rect,
    shadow: InkShadow,
    draw: impl FnOnce(&Context),
) {
    let cairo = context.0.as_ptr();
    // The radius of a text or box shadow is twice the standard deviation.
    let sigma = shadow.blur / 2.0;
    unsafe {
        cairo_save(cairo);
        cairo_translate(cairo, shadow.offset[0], shadow.offset[1]);
    }
    if let Some(mut layer) = Layer::covering(cairo, area, sigma * 3.0)
        && let Some(inner) = layer.context(context)
    {
        draw(&inner);
        drop(inner);
        layer.silhouette(shadow.color, sigma, Edge::Transparent);
        layer.set_source(cairo);
        unsafe { cairo_paint(cairo) };
    }
    unsafe { cairo_restore(cairo) };
}

/// A filtered copy of what the target already shows behind a box.
pub(super) fn backdrop(context: &Context, rect: Rect, filters: &[ColorFilter]) -> Option<Layer> {
    let cairo = context.0.as_ptr();
    let target = unsafe { cairo_get_group_target(cairo) };
    if unsafe { cairo_surface_get_type(target) } != 0 || outside_clip(cairo, rect) {
        return None;
    }
    unsafe { cairo_surface_flush(target) };
    let (width, height, stride, data) = unsafe {
        (
            cairo_image_surface_get_width(target),
            cairo_image_surface_get_height(target),
            cairo_image_surface_get_stride(target) as usize / 4,
            cairo_image_surface_get_data(target).cast::<u32>(),
        )
    };
    if data.is_null() || width <= 0 || height <= 0 {
        return None;
    }
    let (mut left, mut top) = (0.0, 0.0);
    unsafe { cairo_surface_get_device_offset(target, &mut left, &mut top) };
    let user = current_matrix(cairo).onto(1.0, -left, -top);
    let area = user.device_area(rect).intersection(Rect {
        width: f64::from(width),
        height: f64::from(height),
        ..Rect::default()
    })?;
    let (x, y) = (area.x.floor(), area.y.floor());
    let mut layer = Layer::sized(
        area.right().ceil() - x,
        area.bottom().ceil() - y,
        user.onto(1.0, x, y),
    )?;
    let columns = layer.width as usize;
    for (row, line) in layer.pixels().chunks_exact_mut(columns).enumerate() {
        let start = (y as usize + row) * stride + x as usize;
        // Another reference to the target must not exist while Cairo draws.
        line.copy_from_slice(unsafe { std::slice::from_raw_parts(data.add(start), columns) });
    }
    layer.filter(filters, Edge::Repeat);
    Some(layer)
}

/// Paints `draw` on a plane that `space` projects onto the page. `area` bounds
/// its ink on the plane.
pub(super) fn project(context: &Context, space: Mat4, area: Rect, draw: impl FnOnce(&Context)) {
    let cairo = context.0.as_ptr();
    let map = space.flatten();
    let user = current_matrix(cairo);
    let resolution = resolution(cairo);
    let Some(clip) = user
        .device_area(map.bounds(area))
        .intersection(device_clip(cairo))
        .map(|area| grow(area, 1.0))
        .filter(|area| area.width * area.height > 0.0)
    else {
        return;
    };
    let resolution = resolution.min((MAX_LAYER_PIXELS / (clip.width * clip.height)).sqrt());
    let (x, y) = ((clip.x * resolution).floor(), (clip.y * resolution).floor());
    let onto = user.onto(resolution, x, y);
    let Some(mut output) = Layer::sized(
        (clip.right() * resolution).ceil() - x,
        (clip.bottom() * resolution).ceil() - y,
        onto,
    ) else {
        return;
    };
    let Some(back) = Homography([
        onto.xx, onto.yx, 0.0, onto.xy, onto.yy, 0.0, onto.x0, onto.y0, 1.0,
    ])
    .multiply(map)
    .inverse() else {
        return;
    };
    // The densest sampling decides the resolution of the plane, and the
    // visible corners decide which part of it is needed.
    let mut scale: f64 = 0.0;
    let mut needed: Option<Rect> = None;
    let mut complete = true;
    const GRID: i32 = 8;
    for step in 0..(GRID + 1) * (GRID + 1) {
        let px = f64::from(output.width) * f64::from(step % (GRID + 1)) / f64::from(GRID);
        let py = f64::from(output.height) * f64::from(step / (GRID + 1)) / f64::from(GRID);
        let points = [(px, py), (px + 1.0, py), (px, py + 1.0)].map(|(x, y)| {
            back.apply_any(x, y)
                .filter(|&(x, y)| map.apply(x, y).is_some())
        });
        let [Some(at), Some(right), Some(below)] = points else {
            complete = false;
            continue;
        };
        let near = grow(area, 1.0);
        if near.contains(at.0, at.1) {
            for next in [right, below] {
                let length = (next.0 - at.0).hypot(next.1 - at.1);
                scale = scale.max(1.0 / length.max(1e-6));
            }
        }
        let point = Rect {
            x: at.0,
            y: at.1,
            ..Rect::default()
        };
        needed = Some(needed.map_or(point, |area| area.union(point)));
    }
    let natural = onto.xx.hypot(onto.yx).max(onto.xy.hypot(onto.yy));
    if scale == 0.0 {
        scale = natural;
    }
    let plane = if complete {
        needed.and_then(|needed| grow(needed, 2.0).intersection(area))
    } else {
        Some(area)
    };
    let Some(plane) = plane.filter(|plane| plane.width * plane.height > 0.0) else {
        return;
    };
    let scale = scale
        .clamp(natural * 0.25, natural * 4.0)
        .min((MAX_LAYER_PIXELS / (plane.width * plane.height)).sqrt());
    // One transparent pixel around the plane smooths its edges.
    let origin = (plane.x * scale - 1.0, plane.y * scale - 1.0);
    let Some(mut source) = Layer::sized(
        (plane.width * scale).ceil() + 2.0,
        (plane.height * scale).ceil() + 2.0,
        Matrix::IDENTITY.onto(scale, origin.0, origin.1),
    ) else {
        return;
    };
    if let Some(inner) = source.context(context) {
        // Whole pixels of the plane, so that its edges stay inside the border.
        inner.rectangle(plane);
        unsafe { cairo_clip(inner.0.as_ptr()) };
        draw(&inner);
    }
    let (width, height) = (source.width as usize, source.height as usize);
    let texture = source.pixels();
    let columns = output.width as usize;
    for (row, line) in output.pixels().chunks_exact_mut(columns).enumerate() {
        for (column, pixel) in line.iter_mut().enumerate() {
            let Some((x, y)) = back
                .apply_any(column as f64 + 0.5, row as f64 + 0.5)
                .filter(|&(x, y)| map.apply(x, y).is_some())
            else {
                continue;
            };
            *pixel = sample(
                texture,
                width,
                height,
                x * scale - origin.0,
                y * scale - origin.1,
            );
        }
    }
    unsafe {
        cairo_save(cairo);
        output.set_source(cairo);
        cairo_paint(cairo);
        cairo_restore(cairo);
    }
}

/// Bilinear sampling with transparent surroundings.
fn sample(pixels: &[u32], width: usize, height: usize, x: f64, y: f64) -> u32 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (left, top) = (x.floor(), y.floor());
    if !(-1.0..width as f64).contains(&left) || !(-1.0..height as f64).contains(&top) {
        return 0;
    }
    let (fx, fy) = (((x - left) * 256.0) as u32, ((y - top) * 256.0) as u32);
    let at = |dx: i64, dy: i64| {
        let (column, row) = (left as i64 + dx, top as i64 + dy);
        if column < 0 || row < 0 || column >= width as i64 || row >= height as i64 {
            0
        } else {
            pixels[row as usize * width + column as usize]
        }
    };
    let corners = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
    if corners.iter().all(|corner| *corner == corners[0]) {
        return corners[0];
    }
    let weights = [
        (256 - fx) * (256 - fy),
        fx * (256 - fy),
        (256 - fx) * fy,
        fx * fy,
    ];
    [24, 16, 8, 0].iter().fold(0, |result, shift| {
        let sum: u32 = corners
            .iter()
            .zip(weights)
            .map(|(corner, weight)| ((corner >> shift) & 255) * weight)
            .sum();
        result | ((sum + 0x8000) >> 16) << shift
    })
}

/// Clips to a `clip-path`, relative to a box.
pub(super) fn clip_shape(cairo: *mut CairoContext, rect: Rect, shape: &crate::css::ClipShape) {
    unsafe {
        cairo_new_path(cairo);
        for polygon in &shape.polygons {
            for (index, [x, y]) in polygon.iter().enumerate() {
                let (x, y) = (rect.x + x, rect.y + y);
                if index == 0 {
                    cairo_move_to(cairo, x, y);
                } else {
                    cairo_line_to(cairo, x, y);
                }
            }
            cairo_close_path(cairo);
        }
        cairo_set_fill_rule(cairo, i32::from(shape.even_odd));
        cairo_clip(cairo);
        cairo_set_fill_rule(cairo, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(source: &str) -> crate::layout::LayoutPage {
        let document = crate::html::parse(&format!(
            "<!doctype html><style>body {{ margin: 0; background: white }}</style>{source}"
        ));
        let viewport = crate::css::Viewport {
            width: 200.0,
            height: 120.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        crate::layout::layout(&document, viewport, &mut measure)
    }

    /// The red, green and blue channels at each point.
    fn colors<const N: usize>(source: &str, points: [(usize, usize); N]) -> [[u8; 3]; N] {
        let tile = Frame::new(Arc::new(page(source)))
            .tile(200, 120, 1.0, 0.0)
            .unwrap();
        points.map(|(x, y)| {
            let at = (y * 200 + x) * 4;
            [tile.pixels[at + 2], tile.pixels[at + 1], tile.pixels[at]]
        })
    }

    const WHITE: [u8; 3] = [255; 3];

    #[test]
    fn blurs_spread_evenly_and_keep_their_ink() {
        for sigma in [0.6, 1.0, 2.3, 5.0, 12.0] {
            let mut pixels = vec![0u32; 121 * 121];
            pixels[60 * 121 + 60] = 0xff00_0000;
            // One pixel is too faint for eight bits. Use a block.
            for y in 50..=70 {
                for x in 50..=70 {
                    pixels[y * 121 + x] = 0xffff_ffff;
                }
            }
            blur(&mut pixels, 121, 121, [sigma; 2], Edge::Transparent);
            let at = |x: usize, y: usize| f64::from(pixels[y * 121 + x] >> 24);
            for step in 0..60 {
                assert!((at(60 - step, 60) - at(60 + step, 60)).abs() <= 1.0);
                assert!((at(60, 60 - step) - at(60 + step, 60)).abs() <= 1.0);
            }
            // The edge of a wide block has half of the ink.
            if sigma < 4.0 {
                let edge = (at(49, 60) + at(50, 60)) / 2.0;
                assert!((edge - 127.5).abs() < 4.0, "{sigma}: {edge}");
            }
            let total: f64 = pixels.iter().map(|pixel| f64::from(pixel >> 24)).sum();
            let expected = 21.0 * 21.0 * 255.0;
            assert!((total / expected - 1.0).abs() < 0.06, "{sigma}: {total}");
        }
    }

    #[test]
    fn gradients_follow_their_shape_and_repeat() {
        let area = "width: 100px; height: 100px; background:";
        let [center, side, corner] = colors(
            &format!("<div style='{area} radial-gradient(circle closest-side, red 50%, blue 0)'>"),
            [(50, 50), (90, 50), (2, 2)],
        );
        assert_eq!(
            [center, side, corner],
            [[255, 0, 0], [0, 0, 255], [0, 0, 255]]
        );
        let quarters = colors(
            &format!(
                "<div style='{area} conic-gradient(red 25%, lime 0 50%, blue 0 75%, black 0)'>"
            ),
            [(75, 25), (75, 75), (25, 75), (25, 25)],
        );
        assert_eq!(quarters, [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0; 3]]);
        let stripes = colors(
            &format!(
                "<div style='{area} repeating-linear-gradient(90deg, red 0 10px, blue 10px 20px)'>"
            ),
            [(5, 5), (15, 5), (45, 5), (95, 5)],
        );
        let (red, blue) = ([255, 0, 0], [0, 0, 255]);
        assert_eq!(stripes, [red, blue, red, blue]);
        let rings = colors(
            &format!(
                "<div style='{area} repeating-radial-gradient(circle, red 0 10px, blue 10px 20px)'>"
            ),
            [(55, 50), (65, 50), (75, 50), (50, 15)],
        );
        assert_eq!(rings, [red, blue, red, blue]);
        // The middle of a corner gradient meets the other two corners.
        let [above, below] = colors(
            "<div style='width: 200px; height: 100px;
                background: linear-gradient(to top right, red 50%, blue 0)'>",
            [(100, 40), (100, 60)],
        );
        assert_eq!([above, below], [blue, red]);
    }

    #[test]
    fn clip_paths_and_masks_hide_pixels() {
        let shape = |clip: &str, points| {
            colors(
                &format!(
                    "<div style='width: 100px; height: 100px; background: black; {clip}'></div>"
                ),
                points,
            )
        };
        assert_eq!(
            shape("clip-path: circle(40px)", [(50, 50), (50, 15), (15, 15)]),
            [[0; 3], [0; 3], WHITE]
        );
        assert_eq!(
            shape(
                "clip-path: polygon(50% 0, 100% 100%, 0 100%)",
                [(50, 60), (10, 95), (10, 10)]
            ),
            [[0; 3], [0; 3], WHITE]
        );
        assert_eq!(
            shape("clip-path: inset(10px 20px)", [(50, 50), (15, 50), (50, 5)]),
            [[0; 3], WHITE, WHITE]
        );
        let [top, middle, bottom] = shape(
            "mask-image: linear-gradient(black, transparent)",
            [(50, 1), (50, 50), (50, 98)],
        );
        assert!(top[0] < 8 && middle[0].abs_diff(128) < 6 && bottom[0] > 245);
    }

    #[test]
    fn filters_recolor_blur_and_cast_shadows() {
        let body = "width: 40px; height: 40px; position: absolute; left: 40px; top: 40px";
        let [gray] = colors(
            &format!("<div style='{body}; background: red; filter: grayscale(1)'>"),
            [(60, 60)],
        );
        assert!(gray[0] == gray[1] && gray[1] == gray[2] && gray[0].abs_diff(54) <= 1);
        let [inside, edge, outside, far] = colors(
            &format!("<div style='{body}; background: black; filter: blur(4px)'>"),
            [(60, 60), (40, 60), (36, 60), (20, 60)],
        );
        assert!(
            inside[0] < 4 && edge[0].abs_diff(120) < 16,
            "{inside:?} {edge:?}"
        );
        assert!((200..250).contains(&outside[0]) && far == WHITE);
        let [own, shadow] = colors(
            &format!("<div style='{body}; background: blue; filter: drop-shadow(30px 0 0 red)'>"),
            [(60, 60), (95, 60)],
        );
        assert_eq!([own, shadow], [[0, 0, 255], [255, 0, 0]]);
        let [ink, below] = colors(
            "<p style='margin: 0; font: 60px/1 monospace; color: transparent;
                text-shadow: 0 0 0 red'>M<p style='margin: 0; height: 40px'>",
            [(18, 30), (180, 110)],
        );
        assert!(ink != WHITE && ink[0] == 255, "{ink:?}");
        assert_eq!(below, WHITE);
    }

    #[test]
    fn backdrops_are_filtered_inside_the_box_only() {
        let source = "<div style='width: 100px; height: 100px;
                background: linear-gradient(90deg, black 50%, white 0)'></div>
            <div style='position: absolute; left: 20px; top: 20px; width: 60px; height: 60px;
                backdrop-filter: blur(6px) invert(1)'></div>";
        let [outside, inside, middle] = colors(source, [(10, 10), (25, 50), (50, 50)]);
        assert_eq!(outside, [0; 3]);
        assert!(
            inside[0] > 250 && middle[0].abs_diff(128) < 24,
            "{middle:?}"
        );
    }

    #[test]
    fn boxes_turn_in_space() {
        let card = "position: absolute; left: 50px; top: 10px; width: 100px; height: 100px";
        let turned = |degrees: i32| {
            colors(
                &format!(
                    "<div style='perspective: 200px; width: 200px; height: 120px'>
                    <div style='{card}; background: black; transform: rotateY({degrees}deg)'></div>"
                ),
                [(100, 60), (60, 60), (80, 12), (126, 12)],
            )
        };
        assert_eq!(turned(0), [[0; 3]; 4]);
        // The left side comes closer, and the right side moves away.
        let [middle, side, near, far] = turned(60);
        assert_eq!([middle, side, near, far], [[0; 3], WHITE, [0; 3], WHITE]);
        for (degrees, expected) in [(0, [255, 0, 0]), (180, [0, 0, 255])] {
            let [seen] = colors(
                &format!(
                    "<div style='perspective: 400px; width: 200px; height: 120px'>
                    <div style='{card}; transform-style: preserve-3d; transform: rotateY({degrees}deg)'>
                    <div style='position: absolute; inset: 0; background: red;
                        backface-visibility: hidden'></div>
                    <div style='position: absolute; inset: 0; background: blue;
                        backface-visibility: hidden; transform: rotateY(180deg)'></div>"
                ),
                [(100, 60)],
            );
            assert_eq!(seen, expected);
        }
        // The closer box covers the later one.
        let [seen] = colors(
            &format!(
                "<div style='transform-style: preserve-3d; width: 200px; height: 120px'>
                <div style='{card}; background: red; transform: translateZ(20px)'></div>
                <div style='{card}; background: blue'></div>"
            ),
            [(100, 60)],
        );
        assert_eq!(seen, [255, 0, 0]);
    }

    #[test]
    fn effects_do_not_depend_on_the_visible_part() {
        // Cairo can rasterize LCD glyph fringes differently when the run is
        // clipped. Compare the blurred shadow independently of that foreground.
        let source = "<div style='padding: 9px; perspective: 300px'>
            <b style='font: 30px serif; color: transparent; text-shadow: 3px 2px 5px red'>Shadow</b>
            <i style='display: block; width: 90px; height: 20px; background: green;
                filter: blur(5px) drop-shadow(8px 9px 4px blue)'></i>
            <i style='display: block; width: 90px; height: 30px; background: conic-gradient(red, blue)'></i>
            <i style='display: block; width: 90px; height: 20px; background: black;
                transform: rotate(9deg); filter: blur(2px)'></i></div>";
        let frame = Frame::new(Arc::new(page(source)));
        let whole = frame.tile(200, 120, 1.0, 0.0).unwrap();
        for area in [[0, 0, 60, 50], [40, 30, 71, 33], [13, 61, 90, 41]] {
            let mut part = vec![0; 200 * 120 * 4];
            let [x, y, width, height] = area;
            frame
                .paint_pixels(
                    &mut part,
                    [200, 120],
                    1.0,
                    [0.0; 2],
                    Rect {
                        x: f64::from(x),
                        y: f64::from(y),
                        width: f64::from(width),
                        height: f64::from(height),
                    },
                    None,
                )
                .unwrap();
            if area == [0, 0, 60, 50] {
                assert!(
                    part.chunks_exact(4).any(|pixel| {
                        let [_, r, g, b] =
                            u32::from_ne_bytes(pixel.try_into().unwrap()).to_be_bytes();
                        r > g && r > b
                    }),
                    "the red text shadow must be visible in the first clip"
                );
            }
            for row in y..y + height {
                for column in x..x + width {
                    let at = ((row * 200 + column) * 4) as usize;
                    for channel in at..at + 4 {
                        // Conic pixels depend on rounding of their origin.
                        assert!(
                            part[channel].abs_diff(whole.pixels[channel]) <= 1,
                            "{column},{row}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn backdrops_and_file_buttons_use_their_own_styles() {
        let document = crate::html::parse(
            "<!doctype html><style>body { margin: 0; background: white }\
             dialog { width: 40px; height: 20px; padding: 0; border: 0; background: lime }\
             dialog::backdrop { background: rgb(0, 0, 200) }</style>\
             <dialog open></dialog>",
        );
        let mut forms = crate::html::forms::FormState::default();
        let dialog = document
            .walk(crate::html::Document::ROOT)
            .find(|(_, node)| node.name() == Some("dialog"))
            .unwrap()
            .0;
        let viewport = crate::css::Viewport {
            width: 200.0,
            height: 120.0,
        };
        let render = |forms: &crate::html::forms::FormState| {
            let page = crate::layout::layout_with_forms(
                &document,
                &Default::default(),
                forms,
                viewport,
                &mut RasterMeasurer::new().unwrap(),
            );
            let tile = Frame::new(Arc::new(page)).tile(200, 120, 1.0, 0.0).unwrap();
            [(5, 110), (100, 60)].map(|(x, y)| {
                let at = (y * 200 + x) * 4;
                [tile.pixels[at + 2], tile.pixels[at + 1], tile.pixels[at]]
            })
        };
        assert_eq!(render(&forms)[0], WHITE);
        forms.modal_dialogs.push((dialog, None));
        assert_eq!(render(&forms), [[0, 0, 200], [0, 255, 0]]);

        let [before, face, after] = colors(
            "<style>input { display: block; border: 0; padding: 0; width: 200px }\
             input::file-selector-button { width: 60px; height: 40px; border: 0; margin: 0 0 0 10px;\
             color: transparent; border-radius: 0; background: rgb(200, 0, 0) }</style><input type=file>",
            [(5, 20), (15, 3), (85, 38)],
        );
        assert_eq!([before, face, after], [WHITE, [200, 0, 0], WHITE]);
    }
}
