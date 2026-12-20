//! A bounded PDF viewer. Parsing and rasterization always run in the existing
//! networkless processing sandbox; the browser receives only validated pixels.
use crate::{
    js::{Limits, ScriptPage},
    resources::{RasterImage, Resources},
};
use std::{
    ffi::OsString,
    io::{self, Read, Write},
    sync::Arc,
};

const INPUT_LIMIT: usize = 32 * 1024 * 1024;
const MAX_PAGES: usize = 64;
const TOTAL_PIXELS: usize = 16_000_000;
const MAX_DIMENSION: u32 = 8192;
const OUTPUT_LIMIT: usize = TOTAL_PIXELS * 4 + MAX_PAGES * 16 + 8;
const MAGIC: &[u8; 4] = b"KPDF";

/// Called only after the executable has installed the processing sandbox.
pub fn run_pdf_worker(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > INPUT_LIMIT {
        return Err(invalid("PDF input exceeds 32 MiB"));
    }
    let pdf = hayro::hayro_syntax::Pdf::new(bytes)
        .map_err(|_| invalid("invalid or password-protected PDF"))?;
    let pages = pdf.pages();
    if pages.is_empty() || pages.len() > MAX_PAGES {
        return Err(invalid("PDF must contain 1 to 64 pages"));
    }
    let mut dimensions = Vec::with_capacity(pages.len());
    let mut pixels = 0.0f64;
    let mut scale = 4.0f64 / 3.0;
    for page in pages.iter() {
        let (width, height) = page.render_dimensions();
        let (width, height) = (width as f64, height as f64);
        if !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
            || width * 4.0 / 3.0 > MAX_DIMENSION as f64
            || height * 4.0 / 3.0 > MAX_DIMENSION as f64
        {
            return Err(invalid("PDF page dimensions exceed the viewer limit"));
        }
        pixels += width * height;
        scale = scale.min(2048.0 / width.max(height));
        dimensions.push((width, height));
    }
    scale = scale.min((TOTAL_PIXELS as f64 / pixels).sqrt());
    if !scale.is_finite() || scale <= 0.0 {
        return Err(invalid("invalid PDF dimensions"));
    }
    output.write_all(MAGIC)?;
    output.write_all(&(pages.len() as u32).to_le_bytes())?;
    let interpreter = hayro::hayro_interpret::InterpreterSettings::default();
    let settings = hayro::RenderSettings::default();
    let mut total = 0usize;
    for (page, (width, height)) in pages.iter().zip(dimensions) {
        // Separate per-page caches bound retained image/font/path data even
        // when a document contains a different resource set on every page.
        let cache = hayro::RenderCache::new();
        let pixmap = hayro::render(
            page,
            &cache,
            &interpreter,
            &settings,
            &hayro::PixmapSettings {
                x_scale: scale as f32,
                y_scale: scale as f32,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        );
        let pixel_width = pixmap.width() as u32;
        let pixel_height = pixmap.height() as u32;
        let size = image_bytes(pixel_width, pixel_height)?;
        total = total
            .checked_add(size / 4)
            .filter(|value| *value <= TOTAL_PIXELS)
            .ok_or_else(|| invalid("PDF raster budget exceeded"))?;
        let logical_width = (width * 4.0 / 3.0).round().max(1.0) as u32;
        let logical_height = (height * 4.0 / 3.0).round().max(1.0) as u32;
        for number in [logical_width, logical_height, pixel_width, pixel_height] {
            output.write_all(&number.to_le_bytes())?;
        }
        // vello's premultiplied RGBA becomes the native-endian Cairo ARGB
        // contract already used by the isolated image decoder.
        let mut cairo_pixels = Vec::with_capacity(size);
        for pixel in pixmap.data_as_u8_slice().chunks_exact(4) {
            let argb = (u32::from(pixel[3]) << 24)
                | (u32::from(pixel[0]) << 16)
                | (u32::from(pixel[1]) << 8)
                | u32::from(pixel[2]);
            cairo_pixels.extend_from_slice(&argb.to_ne_bytes());
        }
        output.write_all(&cairo_pixels)?;
    }
    Ok(())
}

pub(crate) fn open(bytes: &[u8], resources: &mut Resources) -> io::Result<ScriptPage> {
    if bytes.len() > INPUT_LIMIT {
        return Err(invalid("PDF input exceeds 32 MiB"));
    }
    let packet = crate::sandbox::capture(
        &[OsString::from("--render-pdf"), OsString::from("-")],
        bytes,
        OUTPUT_LIMIT,
    )?;
    let images = decode_packet(&packet)?;
    let mut html = String::from(crate::ui!(
        "<!doctype html><html lang=ja><meta charset=utf-8><title>PDF</title><style>body{margin:0;background:#e9eaec;font:16px sans-serif}header{padding:16px;background:white;position:sticky;top:0;z-index:1}nav a{margin-right:10px}section{margin:20px auto;max-width:100%;width:max-content}h2{font-size:14px;font-weight:400}img{display:block;background:white;max-width:100%;height:auto;box-shadow:0 2px 8px #999}</style><header><strong>PDF</strong> <a href=\"\" download>保存</a><nav>",
        "<!doctype html><html lang=en><meta charset=utf-8><title>PDF</title><style>body{margin:0;background:#e9eaec;font:16px sans-serif}header{padding:16px;background:white;position:sticky;top:0;z-index:1}nav a{margin-right:10px}section{margin:20px auto;max-width:100%;width:max-content}h2{font-size:14px;font-weight:400}img{display:block;background:white;max-width:100%;height:auto;box-shadow:0 2px 8px #999}</style><header><strong>PDF</strong> <a href=\"\" download>Save</a><nav>"
    ));
    for index in 0..images.len() {
        html.push_str(&format!(
            "<a href=\"#pdf-page-{}\">{}</a>",
            index + 1,
            index + 1
        ));
    }
    html.push_str("</nav></header><main>");
    for (index, image) in images.iter().enumerate() {
        html.push_str(&crate::ui_format!("<section id=\"pdf-page-{}\"><h2>{} / {}</h2><img id=\"pdf-image-{}\" width=\"{}\" height=\"{}\" alt=\"PDF {}ページ\"></section>", "<section id=\"pdf-page-{}\"><h2>{} / {}</h2><img id=\"pdf-image-{}\" width=\"{}\" height=\"{}\" alt=\"PDF page {}\"></section>", index+1, index+1, images.len(), index+1, image.width, image.height, index+1));
    }
    html.push_str("</main></html>");
    let document = ScriptPage::parse(&html, Limits::default());
    for (index, image) in images.into_iter().enumerate() {
        let id = document
            .document()
            .element_by_id(&format!("pdf-image-{}", index + 1))
            .ok_or_else(|| invalid("PDF page element missing"))?;
        resources.images.insert(id, Arc::new(image));
    }
    Ok(document)
}

fn image_bytes(width: u32, height: u32) -> io::Result<usize> {
    if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
        return Err(invalid("invalid PDF raster dimensions"));
    }
    (width as usize)
        .checked_mul(height as usize)
        .filter(|pixels| *pixels <= TOTAL_PIXELS)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| invalid("PDF raster too large"))
}

fn decode_packet(mut packet: &[u8]) -> io::Result<Vec<RasterImage>> {
    fn number(packet: &mut &[u8]) -> io::Result<u32> {
        let bytes = packet
            .get(..4)
            .ok_or_else(|| invalid("truncated PDF packet"))?;
        let value = u32::from_le_bytes(bytes.try_into().unwrap());
        *packet = &packet[4..];
        Ok(value)
    }
    if packet.len() > OUTPUT_LIMIT || packet.get(..4) != Some(MAGIC) {
        return Err(invalid("invalid PDF worker reply"));
    }
    packet = &packet[4..];
    let count = number(&mut packet)? as usize;
    if !(1..=MAX_PAGES).contains(&count) {
        return Err(invalid("invalid PDF page count"));
    }
    let mut images = Vec::with_capacity(count);
    let mut total = 0usize;
    for _ in 0..count {
        let width = number(&mut packet)?;
        let height = number(&mut packet)?;
        let pixel_width = number(&mut packet)?;
        let pixel_height = number(&mut packet)?;
        if !(1..=MAX_DIMENSION).contains(&width)
            || !(1..=MAX_DIMENSION).contains(&height)
            || pixel_width > width
            || pixel_height > height
        {
            return Err(invalid("invalid PDF page dimensions"));
        }
        let size = image_bytes(pixel_width, pixel_height)?;
        total = total
            .checked_add(size / 4)
            .filter(|value| *value <= TOTAL_PIXELS)
            .ok_or_else(|| invalid("PDF raster budget exceeded"))?;
        let pixels = packet
            .get(..size)
            .ok_or_else(|| invalid("truncated PDF pixels"))?
            .to_vec()
            .into_boxed_slice();
        packet = &packet[size..];
        images.push(RasterImage {
            width,
            height,
            pixel_width,
            pixel_height,
            pixels,
            webgl_rgba: None,
            animation: None,
        });
    }
    if !packet.is_empty() {
        return Err(invalid("trailing PDF worker data"));
    }
    Ok(images)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Contents 4 0 R >>",
            "<< /Length 24 >>\nstream\n1 0 0 rg 0 0 72 72 re f\nendstream",
        ];
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes
                .extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
        }
        let start = bytes.len();
        bytes.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in &offsets[1..] {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
        );
        bytes
    }
    #[test]
    fn pdf_worker_rasterizes_a_page_and_validates_the_packet() {
        let mut packet = Vec::new();
        run_pdf_worker(fixture().as_slice(), &mut packet).unwrap();
        let images = decode_packet(&packet).unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!((images[0].width, images[0].height), (96, 96));
        assert_eq!(
            u32::from_ne_bytes(images[0].pixels[..4].try_into().unwrap()),
            0xffff0000
        );
        packet.pop();
        assert!(decode_packet(&packet).is_err());
    }
    #[test]
    fn malformed_pdf_and_oversized_packets_are_rejected() {
        assert!(run_pdf_worker(b"not a PDF".as_slice(), &mut Vec::new()).is_err());
        assert!(decode_packet(b"KPDF\xff\xff\xff\xff").is_err());
        assert!(image_bytes(8192, 8192).is_err());
        assert!(image_bytes(0, 12).is_err());
    }
}
