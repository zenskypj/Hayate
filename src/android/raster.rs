//! Android text shaping, HTML canvas and display list for the native view.
use crate::{
    css::{Color, Font},
    html::canvas::{CanvasDraw, CanvasTextStyle, PathPart, RectOp},
    layout::{Fragment, FragmentKind, LayoutPage, Rect, TextMeasurer, TextMetrics},
    resources::RasterImage,
};
use jni::{JavaVM, objects::JValue};
use std::{collections::HashMap, sync::OnceLock};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) static VM: OnceLock<JavaVM> = OnceLock::new();
thread_local! {
    pub(crate) static MEASURE_NANOS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    pub(crate) static MEASURE_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
pub(crate) fn refresh_ui_fonts() {}
pub(crate) fn grapheme_ends(text: &str) -> Vec<usize> {
    text.grapheme_indices(true)
        .map(|(i, g)| i + g.len())
        .collect()
}

pub struct RasterMeasurer {
    widths: HashMap<(String, u64, i32, String), f64>,
}
fn font_path(font: &Font, text: &str) -> String {
    font.web_context
        .and_then(crate::fonts::WebFonts::lookup)
        .and_then(|fonts| fonts.android_path(font, text).map(str::to_owned))
        .unwrap_or_default()
}

fn flags(font: &Font) -> i32 {
    let family = font.family.to_ascii_lowercase();
    let face = if family.contains("mono") {
        4
    } else if family.ends_with("serif") && !family.ends_with("sans-serif") {
        8
    } else {
        0
    };
    face | i32::from(font.weight >= 600) | (i32::from(font.italic) << 1)
}
impl RasterMeasurer {
    // DOM Range offsets here are UTF-8 byte boundaries. Measure both prefixes
    // with the same Android font, spacing and width cache used for layout.
    pub(crate) fn text_ranges(
        &mut self,
        font: &Font,
        text: &str,
        start: usize,
        end: usize,
    ) -> Vec<(f64, f64)> {
        let Some(_) = text.get(start..end) else {
            return Vec::new();
        };
        let left = self.measure(font, &text[..start]).advance;
        let right = self.measure(font, &text[..end]).advance;
        vec![(left.min(right), left.max(right))]
    }

    pub fn new() -> Result<Self, &'static str> {
        Ok(Self {
            widths: HashMap::new(),
        })
    }
}
impl TextMeasurer for RasterMeasurer {
    fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
        let size = font.size;
        let style = flags(font);
        let path = font_path(font, text);
        if self.widths.len() >= 8192 {
            self.widths.clear();
        }
        let width = *self
            .widths
            .entry((text.into(), size.to_bits(), style, path.clone()))
            .or_insert_with(|| {
                let measure = || -> Option<f64> {
                    if !crate::android::on_thread_stack() {
                        return None;
                    }
                    let mut env = VM.get()?.get_env().ok()?;
                    env.with_local_frame(4, |env| -> jni::errors::Result<f64> {
                        let s = env.new_string(text)?;
                        let path = env.new_string(&path)?;
                        Ok(env
                            .call_static_method(
                                "jp/kaze/browser/ui/NativeEngine",
                                "measure",
                                "(Ljava/lang/String;FILjava/lang/String;)F",
                                &[
                                    JValue::Object(&s),
                                    JValue::Float(size as f32),
                                    JValue::Int(style),
                                    JValue::Object(&path),
                                ],
                            )?
                            .f()? as f64)
                    })
                    .ok()
                };
                measure().unwrap_or_else(|| size * text.chars().count() as f64 * 0.6)
            });
        TextMetrics {
            advance: width
                + font.letter_spacing * text.chars().count() as f64
                + font.word_spacing * text.matches(' ').count() as f64,
            ascent: size * 0.93,
            descent: size * 0.25,
        }
    }
}
pub(crate) struct CanvasTextMetrics {
    pub width: f64,
    pub ink: Rect,
    pub font_ascent: f64,
    pub font_descent: f64,
}
pub(crate) fn canvas_text_metrics(
    font: &Font,
    text: &str,
    _rtl: bool,
    letter: f64,
    word: f64,
) -> Result<CanvasTextMetrics, &'static str> {
    let mut font = font.clone();
    font.letter_spacing = letter;
    font.word_spacing = word;
    let m = RasterMeasurer::new()?.measure(&font, text);
    Ok(CanvasTextMetrics {
        width: m.advance,
        ink: Rect {
            x: 0.,
            y: -m.ascent,
            width: m.advance,
            height: m.ascent + m.descent,
        },
        font_ascent: m.ascent,
        font_descent: m.descent,
    })
}

pub(crate) fn draw_canvas(
    bitmap: &mut RasterImage,
    style: &CanvasTextStyle,
    command: CanvasDraw<'_>,
) -> Result<(), &'static str> {
    use tiny_skia::*;
    let mut pixmap =
        PixmapMut::from_bytes(&mut bitmap.pixels, bitmap.pixel_width, bitmap.pixel_height)
            .ok_or("canvas size")?;
    let transform = |[a, b, c, d, e, f]: [f64; 6]| {
        Transform::from_row(a as _, b as _, c as _, d as _, e as _, f as _)
    };
    let mut path = PathBuilder::new();
    let mut paint = Paint::default();
    let mut rule = FillRule::Winding;
    let rect = |[x, y, w, h]: [f64; 4]| {
        Rect::from_xywh(
            x.min(x + w) as _,
            y.min(y + h) as _,
            w.abs() as _,
            h.abs() as _,
        )
    };
    let stroke = match command {
        CanvasDraw::Image {
            pixels,
            width,
            height,
            source: [sx, sy, sw, sh],
            dest: [x, y, w, h],
            transform: matrix,
            ..
        } => {
            if let Some(image) = PixmapRef::from_bytes(pixels, width, height)
                && let Some(area) = rect([x, y, w, h])
            {
                paint.shader = Pattern::new(
                    image,
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.,
                    transform([w / sw, 0., 0., h / sh, x - sx * w / sw, y - sy * h / sh]),
                );
                pixmap.fill_rect(area, &paint, transform(matrix), None);
            }
            return Ok(());
        }
        CanvasDraw::Rect(r, op) => {
            if let Some(r) = rect(r) {
                path.push_rect(r)
            }
            if matches!(op, RectOp::Clear) {
                paint.blend_mode = BlendMode::Clear
            }
            matches!(op, RectOp::Stroke)
        }
        CanvasDraw::Path {
            path: parts,
            stroke,
            even_odd,
        } => {
            if even_odd {
                rule = FillRule::EvenOdd
            }
            for part in parts {
                match *part {
                    PathPart::Move(x, y) => path.move_to(x as _, y as _),
                    PathPart::Line(x, y) => path.line_to(x as _, y as _),
                    PathPart::Rect(r) => {
                        if let Some(r) = rect(r) {
                            path.push_rect(r)
                        }
                    }
                    PathPart::Close => path.close(),
                    PathPart::Arc([x, y, r, start, end], ccw) => {
                        let tau = std::f64::consts::TAU;
                        let mut sweep = (end - start).clamp(-tau, tau);
                        if ccw && sweep > 0. {
                            sweep -= tau
                        } else if !ccw && sweep < 0. {
                            sweep += tau
                        }
                        for n in 0..=64 {
                            let a = start + sweep * n as f64 / 64.;
                            let (px, py) = ((x + r * a.cos()) as f32, (y + r * a.sin()) as f32);
                            if n == 0 && path.is_empty() {
                                path.move_to(px, py)
                            } else {
                                path.line_to(px, py)
                            }
                        }
                    }
                }
            }
            stroke
        }
        CanvasDraw::Text {
            text,
            x,
            y,
            max_width,
            stroke,
        } => {
            if !crate::android::on_thread_stack() {
                return Err("canvas stack");
            }
            let mut env = VM
                .get()
                .and_then(|vm| vm.get_env().ok())
                .ok_or("canvas worker")?;
            let crate::css::Color(r, g, b, a) = if stroke { style.stroke } else { style.fill };
            // Keep Cairo's BGRA byte order by swapping the source paint channels.
            let args = serde_json::json!({
                "w": bitmap.pixel_width, "h": bitmap.pixel_height, "x": x, "y": y,
                "path":font_path(&style.font,text), "style": flags(&style.font), "size": style.font.size, "max": max_width,
                "color": i32::from_be_bytes([a,b,g,r]), "stroke": stroke, "width": style.line_width,
                "align": style.align, "baseline": style.baseline, "transform": style.transform,
            });
            return env
                .with_local_frame(6, |env| -> jni::errors::Result<()> {
                    let params = env.new_string(args.to_string())?;
                    let text = env.new_string(text)?;
                    let pixels = env.byte_array_from_slice(&bitmap.pixels)?;
                    env.call_static_method(
                        "jp/kaze/browser/ui/NativeEngine",
                        "canvasText",
                        "([BLjava/lang/String;Ljava/lang/String;)V",
                        &[
                            JValue::Object(&pixels),
                            JValue::Object(&params),
                            JValue::Object(&text),
                        ],
                    )?;
                    bitmap
                        .pixels
                        .copy_from_slice(&env.convert_byte_array(pixels)?);
                    Ok(())
                })
                .map_err(|_| "canvas text");
        }
    };
    let crate::css::Color(r, g, b, a) = if stroke { style.stroke } else { style.fill };
    paint.set_color_rgba8(b, g, r, a);
    if let Some(path) = path.finish() {
        if stroke {
            pixmap.stroke_path(
                &path,
                &paint,
                &Stroke {
                    width: style.line_width as _,
                    ..Default::default()
                },
                transform(style.transform),
                None,
            )
        } else {
            pixmap.fill_path(&path, &paint, rule, transform(style.transform), None)
        }
    }
    Ok(())
}

// Little-endian records consumed by NativePage. Image pixels are premultiplied BGRA.
#[derive(Default)]
pub(crate) struct DisplayList(
    pub Vec<u8>,
    std::collections::HashMap<*const RasterImage, u32>,
    usize,
);
impl DisplayList {
    pub fn int(&mut self, n: u32) {
        self.0.extend(n.to_le_bytes())
    }
    fn float(&mut self, x: f64) {
        self.int((x as f32).to_bits())
    }
    fn color(&mut self, Color(r, g, b, a): Color) {
        self.int(u32::from_be_bytes([a, r, g, b]))
    }
    fn rect(&mut self, r: Rect) {
        for v in [r.x, r.y, r.x + r.width, r.y + r.height] {
            self.float(v)
        }
    }
    fn radii(&mut self, corners: [(f64, f64); 4]) {
        let rounded = corners.iter().any(|&(x, y)| x > 0. && y > 0.);
        self.int(rounded as u32);
        if rounded {
            for (rx, ry) in corners {
                self.float(rx);
                self.float(ry);
            }
        }
    }

    fn image(&mut self, r: Rect, image: &RasterImage, clip: Rect, repeat: u32) {
        if r.width <= 0. || r.height <= 0. || clip.width <= 0. || clip.height <= 0. {
            return;
        }
        // Layout holds every image alive throughout this packet. Repeated
        // logos, sprites and masks only need one bitmap in the Android Picture.
        let key = std::ptr::from_ref(image);
        let existing = self.1.get(&key).copied();
        let bytes = if existing.is_some() {
            0
        } else {
            image.pixel_width as usize * image.pixel_height as usize * 4
        };
        // Reserve room for text, transforms and controls when many large
        // photos finish together. Scale oversized surfaces before transport.
        let mut stride = 1u32;
        let mut width = image.pixel_width;
        let mut height = image.pixel_height;
        let mut cost = bytes;
        while cost > 4 * 1024 * 1024 || (cost > 64 * 1024 && self.2 + cost > 23 * 1024 * 1024) {
            stride *= 2;
            width = image.pixel_width.div_ceil(stride);
            height = image.pixel_height.div_ceil(stride);
            cost = width as usize * height as usize * 4;
        }
        if self.2 + cost > 24 * 1024 * 1024 || self.0.len() + cost + 52 > 32 * 1024 * 1024 {
            return;
        }
        self.int(4);
        self.rect(r);
        self.rect(clip);
        self.int(repeat);
        if let Some(index) = existing {
            self.int(index);
            return;
        }
        let index = self.1.len() as u32;
        self.1.insert(key, index);
        self.int(index);
        let pixels = image.frame_pixels(Some(std::time::Instant::now()));
        self.2 += cost;
        self.int(width);
        self.int(height);
        for row in pixels
            .chunks_exact(image.pixel_width as usize * 4)
            .step_by(stride as usize)
        {
            for p in row.chunks_exact(4).step_by(stride as usize) {
                self.0.extend([p[2], p[1], p[0], p[3]])
            }
        }
    }
    fn fragments(&mut self, items: &[Fragment], depth: usize, can_split: bool, budget: &mut usize) {
        if depth > 256 {
            return;
        }
        for f in items {
            if self.0.len() > 32 * 1024 * 1024 {
                break;
            }
            let r = f.rect;
            match &f.kind {
                FragmentKind::Box(b) => {
                    if b.opacity <= 0.
                        || b.clip_rect
                            .is_some_and(|clip| clip.width <= 0. || clip.height <= 0.)
                    {
                        continue;
                    }
                    if b.mask_image
                        .as_ref()
                        .is_some_and(|mask| mask.bitmap.is_none())
                    {
                        continue;
                    }
                    // Preserve paint order by splitting the recording before and
                    // after each moving subtree, never through a clip or layer.
                    let moving = can_split
                        && *budget > 0
                        && (b.viewport_fixed || b.sticky_top_range().is_some());
                    if moving {
                        *budget -= 1;
                        if b.viewport_fixed {
                            self.int(8);
                        } else if let Some(range) = b.sticky_top_range() {
                            self.int(9);
                            for value in range {
                                self.float(value);
                            }
                        }
                    } else if b.viewport_fixed || b.sticky_offset().is_some() {
                        // A scroll may still need a replacement recording.
                        self.int(11);
                    }
                    self.int(1);
                    let m = crate::layout::box_matrix(r, b);
                    for v in [m.a, m.b, m.c, m.d, m.e, m.f, r.x, r.y, b.opacity] {
                        self.float(v)
                    }
                    let local = Rect { x: 0., y: 0., ..r };
                    self.rect(local);
                    self.int(b.clip_rect.is_some() as u32);
                    if let Some(clip) = b.clip_rect {
                        self.rect(clip);
                    }
                    self.radii(crate::layout::borders::corner_radii(local, b.radius));
                    self.color(b.background);
                    self.int(b.clip as u32);
                    if b.clip {
                        let clip = b.overflow_clip(local);
                        self.rect(clip);
                        self.radii(b.clip_radii(local, clip));
                    }
                    self.int(b.mask_image.is_some() as u32);
                    for i in 0..4 {
                        self.float(b.border_width[i]);
                        let edge = b.edge(i);
                        self.color(edge.outer);
                        if b.border_width[i] as f32 > 0.0 {
                            self.int(edge.pattern as u32);
                            if edge.pattern == crate::layout::borders::Pattern::Bevel {
                                self.color(edge.inner);
                            }
                        }
                    }
                    if let Some(g) = b
                        .background_layers
                        .iter()
                        .find_map(|layer| layer.gradient.as_ref())
                        .or(b.gradient.as_ref())
                        .filter(|g| !g.stops.is_empty())
                    {
                        self.int(g.stops.len() as u32);
                        self.float(g.angle);
                        for &(pos, c) in &g.stops {
                            self.float(pos);
                            self.color(c)
                        }
                    } else {
                        self.int(0)
                    }
                    for layer in b.background_layers.iter().rev() {
                        if layer.clip == crate::css::BackgroundBox::Text {
                            continue;
                        }
                        if let Some(image) = &layer.bitmap {
                            let [x, y] = layer
                                .style
                                .repeat
                                .map(|axis| u32::from(axis != crate::css::Repeat::NoRepeat));
                            self.image(
                                layer.destination(local, (image.width as _, image.height as _)),
                                image,
                                local,
                                x | (y << 1),
                            )
                        }
                    }
                    let plain = !moving
                        && !b.clip
                        && b.clip_rect.is_none()
                        && b.mask_image.is_none()
                        && b.opacity >= 1.
                        && b.transform.is_empty()
                        && b.sticky_offset().is_none();
                    self.fragments(&f.children, depth + 1, can_split && plain, budget);
                    if let Some(mask) = &b.mask_image
                        && let Some(image) = &mask.bitmap
                    {
                        let [x, y] = mask
                            .style
                            .repeat
                            .map(|axis| u32::from(axis != crate::css::Repeat::NoRepeat));
                        self.int(6);
                        self.rect(local);
                        self.image(
                            mask.destination(local, (image.width as _, image.height as _)),
                            image,
                            local,
                            x | y << 1,
                        );
                        self.int(7);
                    }
                    self.int(2);
                    if moving {
                        self.int(10);
                    }
                }
                FragmentKind::Text(t) => {
                    self.int(3);
                    self.rect(r);
                    self.float(t.baseline);
                    self.float(t.font.size);
                    self.int(flags(&t.font) as _);
                    let path = font_path(&t.font, &t.text);
                    self.int(path.len() as _);
                    self.0.extend(path.as_bytes());
                    self.float(t.font.letter_spacing);
                    self.float(t.font.word_spacing);
                    self.int(t.searchable as _);
                    self.int(t.search_space_before as _);
                    self.int(u32::from(t.underline) | (u32::from(t.line_through) << 1));
                    self.color(
                        t.gradient
                            .as_ref()
                            .and_then(|g| g.stops.first())
                            .map_or(t.color, |entry| entry.1),
                    );
                    self.color(t.background);
                    self.int(t.text.len() as _);
                    self.0.extend(t.text.as_bytes());
                }
                FragmentKind::Image(i) if i.visible => {
                    let mut dst = crate::layout::fit_rect(
                        r,
                        (i.image.width as _, i.image.height as _),
                        i.fit,
                    );
                    dst.x += i.position[0].resolve(r.width - dst.width);
                    dst.y += i.position[1].resolve(r.height - dst.height);
                    self.image(dst, &i.image, r, 0);
                    if i.media.is_some() {
                        self.int(5);
                        self.rect(r);
                    }
                }
                FragmentKind::TiledBackground(i) => self.image(
                    Rect {
                        width: i.width as _,
                        height: i.height as _,
                        ..r
                    },
                    i,
                    r,
                    3,
                ),
                _ => {}
            }
        }
    }
    pub fn paint(&mut self, layout: &LayoutPage) {
        for coordinate in layout.viewport_scroll.position {
            self.float(coordinate);
        }
        self.color(layout.background);
        let mut budget = 64;
        self.fragments(&layout.fragments, 0, true, &mut budget)
    }
}
