use crate::hash::HashMap;
use std::{
    borrow::Cow,
    io::{self, Cursor, Read, Write},
    sync::Arc,
    time::Instant,
};

use crate::{css::Stylesheet, html::NodeId};

pub(crate) mod gif;

const IMAGE_PIXELS: usize = 8_000_000;
const IMAGE_HEADER: usize = 16;
/// Upper bound for the encoded bytes handed to the isolated image worker.
const IMAGE_INPUT_LIMIT: u64 = 64 * 1024 * 1024;

fn valid_dimensions(width: u32, height: u32) -> bool {
    (1..=8192).contains(&width) && (1..=8192).contains(&height)
}

fn pixel_bytes(width: u32, height: u32) -> Option<usize> {
    if !valid_dimensions(width, height) {
        return None;
    }
    let count = width as usize * height as usize;
    (count <= IMAGE_PIXELS).then_some(count * 4)
}

/// The worker receives only image bytes and returns native-endian Cairo ARGB pixels.
pub fn run_image_worker(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let bytes = read_worker_input(&mut input, IMAGE_INPUT_LIMIT)?;
    let image =
        RasterImage::decode_artwork(&bytes).ok_or_else(|| io::Error::other("invalid image"))?;
    output.write_all(&image.width.to_le_bytes())?;
    output.write_all(&image.height.to_le_bytes())?;
    output.write_all(&image.pixel_width.to_le_bytes())?;
    output.write_all(&image.pixel_height.to_le_bytes())?;
    output.write_all(&image.pixels)?;
    if let Some(animation) = &image.animation {
        animation.write(output)?;
    }
    Ok(())
}

fn read_worker_input(input: &mut impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other("image input too large"));
    }
    Ok(bytes)
}

pub(crate) fn straight_rgba(pixel: &[u8]) -> [u8; 4] {
    let [alpha, red, green, blue] =
        u32::from_ne_bytes(pixel.try_into().expect("ARGB32 pixel")).to_be_bytes();
    let straight = |channel| {
        if alpha == 0 {
            0
        } else {
            ((u16::from(channel) * 255 + u16::from(alpha) / 2) / u16::from(alpha)).min(255) as u8
        }
    };
    [straight(red), straight(green), straight(blue), alpha]
}

#[derive(Clone, Debug)]
pub struct RasterImage {
    pub width: u32,
    pub height: u32,
    pub(crate) pixel_width: u32,
    pub(crate) pixel_height: u32,
    pub(crate) pixels: Box<[u8]>,
    pub(crate) webgl_rgba: Option<Box<[u8]>>,
    pub(crate) animation: Option<Arc<gif::Animation>>,
}

impl RasterImage {
    pub(crate) fn frame_pixels(&self, time: Option<Instant>) -> Cow<'_, [u8]> {
        time.zip(self.animation.as_ref())
            .and_then(|(time, animation)| animation.pixels(animation.frame(time).0))
            .unwrap_or_else(|| Cow::Borrowed(self.pixels.as_ref()))
    }

    pub(crate) fn next_frame_after(&self, time: Instant) -> Option<Instant> {
        self.animation.as_ref()?.frame(time).1
    }

    pub(crate) fn tab_icon_rgba(&self) -> Option<Vec<u8>> {
        let side = 16;
        let width = self.pixel_width as usize;
        let height = self.pixel_height as usize;
        if width == 0
            || height == 0
            || width.checked_mul(height)?.checked_mul(4)? != self.pixels.len()
        {
            return None;
        }
        let longest = width.max(height);
        let scaled_width = (width * side / longest).max(1);
        let scaled_height = (height * side / longest).max(1);
        let mut rgba = vec![0; side * side * 4];
        for y in 0..scaled_height {
            for x in 0..scaled_width {
                let source_x = (2 * x + 1) * width / (2 * scaled_width);
                let source_y = (2 * y + 1) * height / (2 * scaled_height);
                let source = (source_y * width + source_x) * 4;
                let destination =
                    ((y + (side - scaled_height) / 2) * side + x + (side - scaled_width) / 2) * 4;
                rgba[destination..destination + 4]
                    .copy_from_slice(&straight_rgba(&self.pixels[source..source + 4]));
            }
        }
        Some(rgba)
    }

    pub(crate) fn clipboard_png(&self) -> Option<Vec<u8>> {
        let mut rgba = Vec::with_capacity(self.pixels.len());
        for source in self.pixels.chunks_exact(4) {
            rgba.extend_from_slice(&straight_rgba(source));
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, self.pixel_width, self.pixel_height);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_color(png::ColorType::Rgba);
            encoder.write_header().ok()?.write_image_data(&rgba).ok()?;
        }
        Some(bytes)
    }

    pub(crate) fn transparent(width: u32, height: u32) -> Option<Self> {
        Some(Self {
            width,
            height,
            pixel_width: width,
            pixel_height: height,
            webgl_rgba: None,
            animation: None,
            pixels: vec![0; pixel_bytes(width, height)?].into_boxed_slice(),
        })
    }

    pub fn decode(input: &[u8]) -> Option<Self> {
        Self::decode_with_text(input, false).or_else(|| Self::decode_artwork(input))
    }

    /// SVG images with text need fonts, which the image worker cannot read.
    /// This process turns the text into outlines, as it does for inline
    /// artwork, and then rasterizes the result like any other image.
    fn decode_with_text(input: &[u8], isolate: bool) -> Option<Self> {
        if input.len() > 4 * 1024 * 1024 || !input.windows(5).any(|part| part == b"<text") {
            return None;
        }
        let source = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
        crate::layout::svg::rasterize_document(std::str::from_utf8(source).ok()?, isolate)
    }

    /// Decode without fonts. SVG text that is still there is left out.
    pub(crate) fn decode_artwork(input: &[u8]) -> Option<Self> {
        fn reader(input: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
            let mut reader = image::ImageReader::new(Cursor::new(input))
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(64 * 1024 * 1024);
            reader.limits(limits);
            Some(reader)
        }
        let dimensions = reader(input)?;
        let format = dimensions.format();
        if format.is_none() {
            return Self::decode_svg(input);
        }
        if format == Some(image::ImageFormat::Gif) {
            return gif::decode(input);
        }
        let (width, height) = dimensions.into_dimensions().ok()?;
        if pixel_bytes(width, height).is_none() {
            return if format == Some(image::ImageFormat::Png) && valid_dimensions(width, height) {
                Self::decode_large_png(input, width, height)
            } else {
                None
            };
        }
        let mut pixels = reader(input)?.decode().ok()?.into_rgba8().into_raw();
        for color in pixels.chunks_exact_mut(4) {
            color.copy_from_slice(&argb(color[0], color[1], color[2], color[3]));
        }
        Some(Self {
            width,
            height,
            pixel_width: width,
            pixel_height: height,
            webgl_rgba: None,
            animation: None,
            pixels: pixels.into_boxed_slice(),
        })
    }

    fn decode_large_png(input: &[u8], width: u32, height: u32) -> Option<Self> {
        use png::{BitDepth, ColorType, Transformations};

        let mut decoder = png::Decoder::new(Cursor::new(input));
        decoder.set_transformations(Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().ok()?;
        if reader.info().interlaced {
            return None;
        }
        let (color, depth) = reader.output_color_type();
        if depth != BitDepth::Eight || color == ColorType::Indexed {
            return None;
        }
        // Decode scanlines in order and retain only a bounded sample surface.
        // The original dimensions still drive CSS layout and object fitting.
        let stride = (2..)
            .find(|&step| pixel_bytes(width.div_ceil(step), height.div_ceil(step)).is_some())?;
        let pixel_width = width.div_ceil(stride);
        let pixel_height = height.div_ceil(stride);
        let expected = pixel_bytes(pixel_width, pixel_height)?;
        let mut pixels = Vec::with_capacity(expected);
        for y in 0..height {
            let row = reader.next_row().ok()??;
            if y % stride != 0 {
                continue;
            }
            for sample in row
                .data()
                .chunks_exact(color.samples())
                .step_by(stride as usize)
            {
                let rgba = match sample {
                    [gray] => argb(*gray, *gray, *gray, 255),
                    [gray, alpha] => argb(*gray, *gray, *gray, *alpha),
                    [r, g, b] => argb(*r, *g, *b, 255),
                    [r, g, b, a] => argb(*r, *g, *b, *a),
                    _ => return None,
                };
                pixels.extend_from_slice(&rgba);
            }
        }
        reader.finish().ok()?;
        (pixels.len() == expected).then(|| Self {
            width,
            height,
            pixel_width,
            pixel_height,
            webgl_rgba: None,
            animation: None,
            pixels: pixels.into_boxed_slice(),
        })
    }

    pub(crate) fn pixel_count(&self) -> u64 {
        let frames = self
            .animation
            .as_ref()
            .map_or(1, |animation| animation.frame_count());
        u64::from(self.pixel_width) * u64::from(self.pixel_height) * frames as u64
    }

    fn decode_svg(input: &[u8]) -> Option<Self> {
        use resvg::{tiny_skia, usvg};

        if input.len() > 4 * 1024 * 1024 {
            return None;
        }
        let (encoding, skip) =
            encoding_rs::Encoding::for_bom(input).unwrap_or((encoding_rs::UTF_8, 0));
        let source =
            encoding.decode_without_bom_handling_and_without_replacement(&input[skip..])?;
        let xml = roxmltree::Document::parse_with_options(
            &source,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                nodes_limit: 50_000,
                ..Default::default()
            },
        )
        .ok()?;
        if !xml
            .root_element()
            .has_tag_name(("http://www.w3.org/2000/svg", "svg"))
        {
            return None;
        }
        let options = usvg::Options {
            // An image may use local SVG definitions, but cannot read other resources.
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            max_depth: 64,
            ..Default::default()
        };
        let tree = usvg::Tree::from_xmltree(&xml, &options).ok()?;
        let size = tree.size();
        let (width, height) = (size.width().ceil() as u32, size.height().ceil() as u32);
        pixel_bytes(width, height)?;
        // Keep the CSS intrinsic size while rasterizing small icons at screen density.
        let factor = if width <= 512 && height <= 512 {
            crate::css::device_pixel_ratio().ceil().clamp(1., 3.) as u32
        } else {
            1
        };
        let (pixel_width, pixel_height) = (width * factor, height * factor);
        pixel_bytes(pixel_width, pixel_height)?;
        let mut pixmap = tiny_skia::Pixmap::new(pixel_width, pixel_height)?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(factor as f32, factor as f32),
            &mut pixmap.as_mut(),
        );
        let mut pixels = pixmap.take();
        for color in pixels.chunks_exact_mut(4) {
            let [r, g, b, a] = <[u8; 4]>::try_from(&*color).ok()?;
            color.copy_from_slice(&u32::from_be_bytes([a, r, g, b]).to_ne_bytes());
        }
        Some(Self {
            width,
            height,
            pixel_width,
            pixel_height,
            webgl_rgba: None,
            animation: None,
            pixels: pixels.into_boxed_slice(),
        })
    }

    pub(crate) fn decode_isolated(input: &[u8]) -> Option<Self> {
        Self::decode_with_text(input, true).or_else(|| Self::decode_isolated_artwork(input))
    }

    pub(crate) fn decode_isolated_artwork(input: &[u8]) -> Option<Self> {
        let mut frame = crate::sandbox::capture(
            &["--decode-image".into(), "-".into()],
            input,
            // Each GIF frame's encoded overhead covers its packet header.
            IMAGE_HEADER + IMAGE_PIXELS * 4 + gif::PACKET_HEADER + input.len(),
        )
        .ok()?;
        let width = u32::from_le_bytes(frame.get(..4)?.try_into().ok()?);
        let height = u32::from_le_bytes(frame.get(4..8)?.try_into().ok()?);
        let pixel_width = u32::from_le_bytes(frame.get(8..12)?.try_into().ok()?);
        let pixel_height = u32::from_le_bytes(frame.get(12..IMAGE_HEADER)?.try_into().ok()?);
        if !valid_dimensions(width, height) || pixel_width > width || pixel_height > height {
            return None;
        }
        let length = pixel_bytes(pixel_width, pixel_height)?;
        let trailer = frame.get(IMAGE_HEADER + length..)?;
        let animation = if trailer.is_empty() {
            None
        } else {
            Some(gif::Animation::unpack(trailer, length)?)
        };
        frame.copy_within(IMAGE_HEADER..IMAGE_HEADER + length, 0);
        frame.truncate(length);
        Some(Self {
            width,
            height,
            pixel_width,
            pixel_height,
            webgl_rgba: None,
            animation,
            pixels: frame.into_boxed_slice(),
        })
    }
}

pub(crate) fn argb(r: u8, g: u8, b: u8, alpha: u8) -> [u8; 4] {
    let alpha = u32::from(alpha);
    let premultiply = |channel| (u32::from(channel) * alpha + 127) / 255;
    (alpha << 24 | premultiply(r) << 16 | premultiply(g) << 8 | premultiply(b)).to_ne_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, codecs::png::PngEncoder};

    #[test]
    fn large_png_keeps_intrinsic_dimensions_and_bounds_the_worker_surface() {
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(
                &vec![90; 4096 * 2048],
                4096,
                2048,
                image::ExtendedColorType::L8,
            )
            .unwrap();
        let mut packet = Vec::new();
        run_image_worker(png.as_slice(), &mut packet).unwrap();
        let dimensions = packet[..IMAGE_HEADER]
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(dimensions, [4096, 2048, 2048, 1024]);
        assert_eq!(packet.len(), IMAGE_HEADER + 2048 * 1024 * 4);
        assert_eq!(
            &packet[IMAGE_HEADER..IMAGE_HEADER + 4],
            &0xff5a5a5a_u32.to_ne_bytes()
        );
    }

    #[test]
    fn image_worker_rejects_inputs_over_the_limit() {
        let mut oversized = io::repeat(0).take(9);
        let error = read_worker_input(&mut oversized, 8).unwrap_err();
        assert_eq!(error.to_string(), "image input too large");

        let mut exact = io::repeat(0).take(8);
        assert_eq!(read_worker_input(&mut exact, 8).unwrap().len(), 8);
    }
}

/// An image element may share a decoded bitmap with other elements whose
/// sizes (and therefore natural CSS dimensions) differ.
#[derive(Clone, Default)]
pub(crate) struct ImageRequest {
    pub urls: Arc<[url::Url]>,
    pub densities: Arc<[f64]>,
    pub selected: usize,
    /// Last rendered content width for HTML's sizes=auto. Keep it when
    /// the image becomes unrendered, until auto sizing is disabled.
    pub auto_width: Option<f64>,
    pub needs_selection: bool,
    /// URL resolution belongs to the request, even if the document's
    /// <base> changes after the image finishes loading.
    pub base: Option<Arc<url::Url>>,
    pub generation: u64,
}

impl ImageRequest {
    pub(crate) fn density(&self) -> f64 {
        self.densities
            .get(self.selected)
            .copied()
            // A width descriptor divided by sizes="0px" gives +infinity,
            // so both density-corrected natural dimensions are zero.
            .filter(|d| *d > 0.0)
            .unwrap_or(1.0)
    }
}

impl Resources {
    pub(crate) fn image_url(&self, node: NodeId) -> Option<&url::Url> {
        let request = self.image_requests.get(&node)?;
        request.urls.get(request.selected)
    }

    pub(crate) fn natural_size(&self, node: NodeId) -> Option<(f64, f64)> {
        let image = self.images.get(&node)?;
        let density = self
            .image_requests
            .get(&node)
            .map_or(1.0, ImageRequest::density);
        let dimension = |n: u32| (f64::from(n) / density).min(f64::from(i32::MAX));
        Some((dimension(image.width), dimension(image.height)))
    }
}

#[derive(Clone, Default)]
pub struct Resources {
    pub(crate) web_fonts: Option<Arc<crate::fonts::WebFonts>>,
    pub(crate) font_files: HashMap<String, Arc<crate::fonts::FontFile>>,
    pub(crate) attempted_fonts: crate::hash::HashSet<String>,
    pub(crate) styles: HashMap<NodeId, StylesheetResource>,
    pub(crate) hidden_selectors: Vec<String>,
    pub(crate) extension_styles: Vec<Arc<Stylesheet>>,
    pub(crate) isolate_stylesheets: bool,
    pub(crate) isolate_images: bool,
    pub(crate) defer_images: bool,
    pub images: HashMap<NodeId, Arc<RasterImage>>,
    pub(crate) image_requests: HashMap<NodeId, ImageRequest>,
    pub(crate) failed_images: HashMap<NodeId, Instant>,
    pub(crate) backgrounds: HashMap<NodeId, Arc<RasterImage>>,
    pub(crate) svg_uses: crate::browser::svg_use::SvgUses,
    /// Rasterised inline SVG, kept across layout passes.
    pub(crate) svg: std::sync::Arc<std::sync::Mutex<crate::layout::SvgImages>>,
}

#[derive(Clone)]
pub(crate) struct StylesheetResource {
    pub sheet: Arc<Stylesheet>,
    pub inline_source: Option<Arc<str>>,
}
