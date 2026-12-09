use std::{collections::HashMap, fmt::Write, sync::Arc};

use crate::{
    css::{Color, Viewport, svg_intrinsic_length},
    html::{Document, Namespace, Node, NodeId, NodeKind},
    resources::RasterImage,
};

use super::Space;

const MAX_SOURCE_BYTES: usize = 256 * 1024;

pub(super) fn is_root(node: &Node) -> bool {
    node.namespace() == Some(Namespace::Svg) && node.name() == Some("svg")
}

pub(super) struct IntrinsicSize {
    width: Option<f64>,
    height: Option<f64>,
    pub(super) ratio: Option<f64>,
}

impl IntrinsicSize {
    pub(super) fn ratio_only(&self) -> bool {
        self.width.is_none() && self.height.is_none() && self.ratio.is_some()
    }

    pub(super) fn resolve(&self, available_width: Option<f64>) -> (f64, f64) {
        match (self.width, self.height, self.ratio) {
            (Some(width), Some(height), _) => (width, height),
            (Some(width), None, Some(ratio)) => (width, width / ratio),
            (None, Some(height), Some(ratio)) => (height * ratio, height),
            (None, None, Some(ratio)) => {
                let width = available_width.unwrap_or(0.0);
                (width, width / ratio)
            }
            (width, height, _) => (width.unwrap_or(300.0), height.unwrap_or(150.0)),
        }
    }
}

pub(super) fn intrinsic_size(
    node: &Node,
    font: f64,
    root: f64,
    viewport: Viewport,
) -> IntrinsicSize {
    let dimension = |name| svg_intrinsic_length(node.attribute(name)?, font, root, viewport);
    let viewbox_ratio = node.attribute("viewBox").and_then(|viewbox| {
        let mut values = viewbox
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|value| !value.is_empty());
        let width = values.nth(2)?.parse::<f64>().ok()?;
        let height = values.next()?.parse::<f64>().ok()?;
        let ratio = width / height;
        (width > 0.0 && height > 0.0 && ratio.is_finite() && ratio > 0.0)
            .then(|| ratio.clamp(0.00001, 100_000.0))
    });
    let width = dimension("width");
    let height = dimension("height");
    let ratio = width
        .zip(height)
        .filter(|&(width, height)| width > 0.0 && height > 0.0)
        .map(|(width, height)| width / height)
        .or(viewbox_ratio);
    IntrinsicSize {
        width,
        height,
        ratio,
    }
}

/// Rasterised inline SVG artwork, shared across layout passes and invalidated
/// by the document revision.
#[derive(Default)]
pub(crate) struct Images {
    entries: HashMap<(u64, u32, u32, bool), Option<Arc<RasterImage>>>,
    pixels: u64,
    epoch: u64,
}

impl Images {
    pub(crate) fn render(
        &mut self,
        document: &Document,
        node: NodeId,
        space: Space,
        Color(r, g, b, _): Color,
        isolated: bool,
    ) -> Option<Arc<RasterImage>> {
        // Only changes inside an SVG subtree invalidate the artwork; ordinary
        // DOM churn (list updates, animations) keeps the cache warm.
        if document.svg_epoch != self.epoch {
            self.entries.clear();
            self.pixels = 0;
            self.epoch = document.svg_epoch;
        }
        let width = space.width.ceil() as u32;
        let height = space.height?.ceil() as u32;
        let pixels = u64::from(width) * u64::from(height);
        if width > 8192 || height > 8192 || pixels == 0 {
            return None;
        }
        let color = format!("#{r:02x}{g:02x}{b:02x}");
        let mut source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}""#,
        );
        serialize(document, node, &mut source, Some(&color), 0)?;
        // Icons repeat across a page (every list row draws the same glyph), so
        // the cache is addressed by the drawing itself rather than by node.
        let key = (fingerprint(&source), width, height, isolated);
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        if self.entries.len() >= 2048 || self.pixels + pixels > 8_000_000 {
            self.entries.clear();
            self.pixels = 0;
        }
        let image = if isolated {
            RasterImage::decode_isolated(source.as_bytes())
        } else {
            RasterImage::decode(source.as_bytes())
        }
        .filter(|bitmap| {
            let size = u64::from(bitmap.width) * u64::from(bitmap.height);
            if self.pixels + size > 8_000_000 {
                return false;
            }
            self.pixels += size;
            true
        })
        .map(Arc::new);
        self.entries.insert(key, image.clone());
        image
    }
}

/// 64-bit content fingerprint of a serialized SVG drawing.
fn fingerprint(source: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

fn serialize(
    document: &Document,
    id: NodeId,
    out: &mut String,
    root_color: Option<&str>,
    depth: usize,
) -> Option<()> {
    if depth >= 64 || out.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let node = document.node(id);
    match &node.kind {
        NodeKind::Element {
            namespace: Namespace::Svg,
            name,
            attributes,
        } if xml_name(name) => {
            if root_color.is_none() {
                write!(out, "<{name}").ok()?;
            }
            for attribute in attributes {
                if attribute.name.len() + attribute.value.len()
                    > MAX_SOURCE_BYTES.saturating_sub(out.len())
                {
                    return None;
                }
                if !xml_name(&attribute.name)
                    || attribute.name == "xmlns"
                    || attribute.name.starts_with("xmlns:")
                    || root_color.is_some() && matches!(attribute.name.as_str(), "width" | "height")
                {
                    continue;
                }
                write!(out, " {}=\"", attribute.name).ok()?;
                escape(&attribute.value, out)?;
                out.push('"');
            }
            if let Some(color) = root_color.filter(|_| node.attribute("color").is_none()) {
                write!(out, " color=\"{color}\"").ok()?;
            }
            out.push('>');
            for &child in &node.children {
                serialize(document, child, out, None, depth + 1)?;
            }
            write!(out, "</{name}>").ok()?;
        }
        NodeKind::Text(text) => escape(text, out)?,
        _ => {}
    }
    (out.len() <= MAX_SOURCE_BYTES).then_some(())
}

fn xml_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}

fn escape(value: &str, out: &mut String) -> Option<()> {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            ch => out.push(ch),
        }
        if out.len() > MAX_SOURCE_BYTES {
            return None;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use crate::{css::Viewport, layout::FragmentKind, raster::RasterMeasurer};

    #[test]
    fn inline_svg_uses_css_size_and_inherited_color() {
        let document = crate::html::parse(
            r#"<style>nav { color: #008040 } svg { width: 20px }</style>
               <nav>Label <svg id=icon viewBox="0 0 10 5">
               <rect width="10" height="5" fill="currentColor"></rect></svg> Text</nav>"#,
        );
        let icon = document.element_by_id("icon").unwrap();
        let layout = crate::layout::layout(
            &document,
            Viewport {
                width: 320.0,
                height: 100.0,
            },
            &mut RasterMeasurer::new().unwrap(),
        );
        let (area, bitmap) = layout
            .fragments()
            .find_map(|(area, fragment)| {
                if fragment.node == Some(icon)
                    && let FragmentKind::Image(paint) = &fragment.kind
                {
                    return Some((area, &paint.image));
                }
                None
            })
            .expect("inline SVG must produce an image fragment");
        assert_eq!((area.width, area.height), (20.0, 10.0));
        assert_eq!((bitmap.width, bitmap.height), (20, 10));
        assert_eq!(&bitmap.pixels[0..4], &0xff008040_u32.to_ne_bytes());
    }
}
