use std::sync::Arc;

use crate::resources::RasterImage;

use super::{Document, NodeId};

use crate::css::{Color, Font};

#[derive(Clone, Copy, Debug)]
pub(crate) enum PathPart {
    Move(f64, f64),
    Line(f64, f64),
    Rect([f64; 4]),
    Arc([f64; 5], bool),
    Close,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CanvasDraw<'a> {
    Path {
        path: &'a [PathPart],
        stroke: bool,
        even_odd: bool,
    },
    Rect([f64; 4], RectOp),
    Text {
        text: &'a str,
        x: f64,
        y: f64,
        max_width: Option<f64>,
        stroke: bool,
    },
    /// `drawImage`. The source pixels are premultiplied ARGB in native byte
    /// order, exactly as Cairo stores them, so the rasterizer can hand the
    /// slice to `cairo_image_surface_create_for_data` unchanged.
    Image {
        pixels: &'a [u8],
        stride: usize,
        width: u32,
        height: u32,
        /// `[sx, sy, sw, sh]` in source pixels.
        source: [f64; 4],
        /// `[dx, dy, dw, dh]` in the canvas user space before `transform`.
        dest: [f64; 4],
        transform: [f64; 6],
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum RectOp {
    Fill,
    Stroke,
    Clear,
}

#[derive(Clone, Debug)]
pub(crate) struct CanvasTextStyle {
    pub font: Font,
    pub font_css: String,
    pub align: &'static str,
    pub baseline: &'static str,
    pub direction: &'static str,
    pub language: String,
    pub letter_spacing: f64,
    pub word_spacing: f64,
    pub fill: Color,
    pub stroke: Color,
    pub line_width: f64,
    pub line_cap: &'static str,
    pub line_join: &'static str,
    pub miter_limit: f64,
    pub path: Vec<PathPart>,
    /// Current transformation matrix `[a, b, c, d, e, f]`.
    pub transform: [f64; 6],
    pub stack: Vec<CanvasTextStyle>,
    pub global_alpha: f64,
    pub dash: Vec<f64>,
    pub dash_offset: f64,
    /// Clip regions pushed by `clip()`, each one a closed path in device
    /// space. Later regions intersect earlier ones because Cairo keeps the
    /// current clip as the intersection.
    pub clip: Vec<Vec<PathPart>>,
}

impl Default for CanvasTextStyle {
    fn default() -> Self {
        Self {
            font: Font {
                web_context: None,
                family: "sans-serif".into(),
                size: 10.0,
                weight: 400,
                italic: false,
                language: None,
                letter_spacing: 0.0,
                word_spacing: 0.0,
                features: Default::default(),
            },
            font_css: "10px sans-serif".into(),
            align: "start",
            baseline: "alphabetic",
            direction: "inherit",
            language: "inherit".into(),
            letter_spacing: 0.0,
            word_spacing: 0.0,
            fill: Color::BLACK,
            stroke: Color::BLACK,
            line_width: 1.0,
            line_cap: "butt",
            line_join: "miter",
            miter_limit: 10.0,
            path: Vec::new(),
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            stack: Vec::new(),
            global_alpha: 1.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            clip: Vec::new(),
        }
    }
}

pub(crate) fn dimension(node: &super::Node, width: bool) -> u32 {
    let (attribute, default) = if width {
        ("width", 300)
    } else {
        ("height", 150)
    };
    let Some(value) = node.attribute(attribute) else {
        return default;
    };
    let value = value.trim_start_matches(['\t', '\n', '\x0c', '\r', ' ']);
    let value = value.strip_prefix('+').unwrap_or(value);
    let digits = value.bytes().take_while(u8::is_ascii_digit).count();
    value[..digits]
        .parse::<u32>()
        .ok()
        .filter(|&value| value <= i32::MAX as u32)
        .unwrap_or(default)
}

impl Document {
    pub(crate) fn canvas_surface(
        &mut self,
        node: NodeId,
        width: u32,
        height: u32,
        straight_alpha: bool,
    ) -> Option<&mut RasterImage> {
        const MAX_SURFACE_PIXELS: u64 = 24_000_000;
        if !self.canvas_images.contains_key(&node) {
            let used = self
                .canvas_images
                .values()
                .map(|image| image.pixel_count() * (1 + u64::from(image.webgl_rgba.is_some())))
                .sum::<u64>();
            let additional = u64::from(width) * u64::from(height) * (1 + u64::from(straight_alpha));
            if additional > MAX_SURFACE_PIXELS.saturating_sub(used) {
                return None;
            }
            self.canvas_images
                .insert(node, Arc::new(RasterImage::transparent(width, height)?));
        }
        self.canvas_images.get_mut(&node).map(Arc::make_mut)
    }
}
