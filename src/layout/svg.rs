use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt::Write,
    rc::Rc,
    sync::Arc,
};

use crate::{
    css::{Color, ComputedStyle, Viewport, svg_intrinsic_length},
    html::{Document, Namespace, Node, NodeId, NodeKind},
    resources::{RasterImage, Resources},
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

/// A same-origin SVG document read as inert artwork, with its own ID space.
pub(crate) struct Sprite {
    document: Document,
    prefix: String,
    ids: HashMap<String, NodeId>,
}

fn svg_ids(document: &Document) -> HashMap<String, NodeId> {
    let mut ids = HashMap::new();
    for (id, node) in document.walk(Document::ROOT) {
        if node.namespace() == Some(Namespace::Svg)
            && let Some(name) = node.attribute("id")
            && !name.is_empty()
            && name.len() <= 512
        {
            ids.entry(name.to_owned()).or_insert(id);
        }
    }
    ids
}

fn fragment_urls(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|part| {
        let (target, _) = part.split_once(')')?;
        target.trim().trim_matches(['\'', '"']).strip_prefix('#')
    })
}

impl Sprite {
    pub(crate) fn parse(source: &str, url: &str) -> Option<Self> {
        let document = crate::html::parse_xhtml(source).ok()?;
        let root = document.document_element(Document::ROOT)?;
        if !is_root(document.node(root)) {
            return None;
        }
        let ids = svg_ids(&document);
        Some(Self {
            document,
            prefix: format!("hayate-svg-{:016x}-", fingerprint(url)),
            ids,
        })
    }

    pub(crate) fn definition(&self, name: &str) -> Option<(String, Arc<str>)> {
        let target = *self.ids.get(name)?;
        let mut pending = vec![target];
        let mut included = HashSet::new();
        let mut definitions = String::new();
        while let Some(root) = pending.pop() {
            if included.contains(&root) {
                continue;
            }
            for (id, node) in self.document.walk(root) {
                if !included.insert(id) {
                    continue;
                }
                if included.len() > 4096 {
                    return None;
                }
                if let NodeKind::Element { attributes, .. } = &node.kind {
                    for attribute in attributes {
                        let value = attribute.value.as_str();
                        let link = matches!(attribute.name.as_str(), "href" | "xlink:href")
                            .then(|| value.strip_prefix('#'))
                            .flatten();
                        pending.extend(link.into_iter().chain(fragment_urls(value)).filter_map(
                            |name| {
                                self.ids
                                    .get(name)
                                    .copied()
                                    .filter(|id| !included.contains(id))
                            },
                        ));
                    }
                }
            }
            serialize(
                &self.document,
                root,
                &mut definitions,
                false,
                0,
                References::Sprite(&self.prefix),
            )?;
        }
        Some((format!("{}{}", self.prefix, name), definitions.into()))
    }
}

#[derive(Clone, Copy)]
enum References<'a> {
    Inline(
        &'a crate::browser::svg_use::SvgUses,
        &'a HashMap<NodeId, Rc<ComputedStyle>>,
    ),
    Sprite(&'a str),
}

fn append_definitions(source: &mut String, defs: &str) -> Option<()> {
    if !defs.is_empty() {
        if source.len() + defs.len() + 13 > MAX_SOURCE_BYTES {
            return None;
        }
        source.truncate(source.len() - "</svg>".len());
        write!(source, "<defs>{defs}</defs></svg>").ok()?;
    }
    Some(())
}

/// Rasterised inline SVG artwork, shared across layout passes and invalidated
/// by the document revision.
#[derive(Default)]
pub(crate) struct Images {
    entries: HashMap<(u64, u32, u32, bool), Option<Arc<RasterImage>>>,
    pixels: u64,
    epoch: u64,
    definitions: Option<HashMap<String, NodeId>>,
}

impl Images {
    fn include_symbols(
        &mut self,
        document: &Document,
        root: NodeId,
        source: &mut String,
        references: References<'_>,
    ) -> Option<()> {
        let ids = self.definitions.get_or_insert_with(|| svg_ids(document));
        let mut pending = vec![root];
        let mut included = std::collections::HashSet::from([root]);
        let mut defs = String::new();
        while let Some(parent) = pending.pop() {
            for (_, node) in document.walk(parent) {
                if node.name() != Some("use") || node.namespace() != Some(Namespace::Svg) {
                    continue;
                }
                let Some(target) = node
                    .attribute("href")
                    .or_else(|| node.attribute("xlink:href"))
                    .and_then(|href| href.strip_prefix('#'))
                    .and_then(|name| ids.get(name))
                    .copied()
                else {
                    continue;
                };
                if included.len() > 32 || !included.insert(target) {
                    continue;
                }
                if document.walk(root).any(|(id, _)| id == target) {
                    continue;
                }
                serialize(document, target, &mut defs, false, 1, references)?;
                pending.push(target);
            }
        }
        append_definitions(source, &defs)
    }

    pub(crate) fn render(
        &mut self,
        document: &Document,
        node: NodeId,
        space: Space,
        styles: &HashMap<NodeId, Rc<ComputedStyle>>,
        resources: &Resources,
    ) -> Option<Arc<RasterImage>> {
        let isolated = resources.isolate_images;
        // Only changes inside an SVG subtree invalidate the artwork; ordinary
        // DOM churn (list updates, animations) keeps the cache warm.
        if document.svg_epoch != self.epoch {
            self.entries.clear();
            self.pixels = 0;
            self.epoch = document.svg_epoch;
            self.definitions = None;
        }
        let width = space.width.ceil() as u32;
        let height = space.height?.ceil() as u32;
        let pixels = u64::from(width) * u64::from(height);
        if width > 8192 || height > 8192 || pixels == 0 {
            return None;
        }
        let mut source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}""#,
        );
        let references = References::Inline(&resources.svg_uses, styles);
        serialize(document, node, &mut source, true, 0, references)?;
        // A sprite can be declared in a separate, hidden SVG on this page.
        // Only copy local targets into the standalone rasterizer input.
        if source.contains("<use") {
            self.include_symbols(document, node, &mut source, references)?;
            let mut seen = HashSet::new();
            let mut definitions = String::new();
            for (id, entry) in document.walk(node) {
                if let Some(reference) = resources.svg_uses.get(id, entry)
                    && seen.insert(reference.target.as_str())
                {
                    if definitions.len() + reference.definitions.len() > MAX_SOURCE_BYTES {
                        return None;
                    }
                    definitions.push_str(&reference.definitions);
                }
            }
            append_definitions(&mut source, &definitions)?;
        }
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
            let size = u64::from(bitmap.pixel_width) * u64::from(bitmap.pixel_height);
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
    root: bool,
    depth: usize,
    references: References<'_>,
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
        } if xml_name(name)
            && (!matches!(references, References::Sprite(_))
                || !matches!(name.as_str(), "style" | "script" | "foreignObject")) =>
        {
            if !root {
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
                    || root && matches!(attribute.name.as_str(), "width" | "height")
                {
                    continue;
                }
                write!(out, " {}=\"", attribute.name).ok()?;
                let value = match references {
                    References::Inline(uses, _)
                        if matches!(attribute.name.as_str(), "href" | "xlink:href") =>
                    {
                        uses.get(id, node)
                            .filter(|reference| reference.href == attribute.value)
                            .map_or(Cow::Borrowed(attribute.value.as_str()), |reference| {
                                Cow::Owned(format!("#{}", reference.target))
                            })
                    }
                    References::Sprite(prefix) => {
                        sprite_attribute(&attribute.name, &attribute.value, prefix)
                    }
                    _ => Cow::Borrowed(attribute.value.as_str()),
                };
                escape(&value, out)?;
                out.push('"');
            }
            // Standalone SVG rasterization has no access to the page's stylesheets.
            // Emit only changes from the parent, so inherited CSS does not
            // override a presentation attribute on an intermediate group.
            if let References::Inline(_, styles) = references
                && let Some(style) = styles.get(&id)
            {
                let parent = node.parent.filter(|_| !root).and_then(|id| styles.get(&id));
                if node.attribute("color").is_none()
                    && parent.is_none_or(|p| p.color != style.color)
                {
                    let Color(r, g, b, _) = style.color;
                    write!(out, " color=\"#{r:02x}{g:02x}{b:02x}\"").ok()?;
                }
                for (key, paint, inherited) in [
                    ("fill", style.svg_fill, parent.and_then(|p| p.svg_fill)),
                    (
                        "stroke",
                        style.svg_stroke,
                        parent.and_then(|p| p.svg_stroke),
                    ),
                ] {
                    if paint != inherited
                        && node.attribute(key).is_none()
                        && let Some(Color(r, g, b, a)) = paint
                    {
                        if a == 0 {
                            write!(out, " {key}=\"none\"").ok()?;
                        } else {
                            write!(out, " {key}=\"#{r:02x}{g:02x}{b:02x}{a:02x}\"").ok()?;
                        }
                    }
                }
            }
            out.push('>');
            for &child in &node.children {
                serialize(document, child, out, false, depth + 1, references)?;
            }
            write!(out, "</{name}>").ok()?;
        }
        NodeKind::Text(text) => escape(text, out)?,
        _ => {}
    }
    (out.len() <= MAX_SOURCE_BYTES).then_some(())
}

fn sprite_attribute<'a>(name: &str, value: &'a str, prefix: &str) -> Cow<'a, str> {
    if name == "id" {
        return Cow::Owned(format!("{prefix}{value}"));
    }
    if matches!(name, "href" | "xlink:href") {
        return value.strip_prefix('#').map_or(Cow::Borrowed(""), |target| {
            Cow::Owned(format!("#{prefix}{target}"))
        });
    }
    if !value.contains("url(") {
        return Cow::Borrowed(value);
    }
    let mut parts = value.split("url(");
    let mut result = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if let Some((target, tail)) = part.split_once(')') {
            if let Some(id) = target.trim().trim_matches(['\'', '"']).strip_prefix('#') {
                write!(result, "url(#{prefix}{id})").ok();
            } else {
                result.push_str("none");
            }
            result.push_str(tail);
        } else {
            result.push_str(part);
        }
    }
    Cow::Owned(result)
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
    fn stylesheet_paints_icons_and_preserves_path_overrides() {
        let doc = crate::html::parse(
            r##"<style>.icon { color:#147850; fill:currentColor; stroke:none }</style>
            <svg class="icon" width="20" height="10"><path d="M0 0H10V10H0Z"/><path fill="#ee0000" d="M10 0H20V10H10Z"/></svg>"##,
        );
        let layout = crate::layout::layout(
            &doc,
            Viewport::default(),
            &mut RasterMeasurer::new().unwrap(),
        );
        let image = layout
            .fragments()
            .find_map(|(_, f)| {
                if let FragmentKind::Image(p) = &f.kind {
                    Some(&p.image)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(&image.pixels[..4], &0xff147850_u32.to_ne_bytes());
        assert_eq!(&image.pixels[60..64], &0xffee0000_u32.to_ne_bytes());
    }

    #[test]
    fn document_css_colors_individual_svg_paths() {
        let doc = crate::html::parse(
            r##"<style>svg{--accent:#55aaff} .mark{fill:var(--accent)} .label{fill:white}</style>
            <svg width="30" height="10"><path class="mark" d="M0 0H10V10H0Z"/>
            <path class="label" d="M10 0H20V10H10Z"/>
            <g fill="#00aa00"><path d="M20 0H30V10H20Z"/></g></svg>"##,
        );
        let layout = crate::layout::layout(
            &doc,
            Viewport::default(),
            &mut RasterMeasurer::new().unwrap(),
        );
        let image = layout
            .fragments()
            .find_map(|(_, f)| match &f.kind {
                FragmentKind::Image(p) => Some(&p.image),
                _ => None,
            })
            .unwrap();
        for (x, expected) in [(5, 0xff55aaff_u32), (15, 0xffffffff), (25, 0xff00aa00)] {
            assert_eq!(&image.pixels[x * 4..x * 4 + 4], &expected.to_ne_bytes());
        }
    }

    #[test]
    fn inline_svg_resolves_shared_symbols() {
        for attr in ["href", "xlink:href"] {
            let document = crate::html::parse(&format!(
                r##"
                <svg style="display:none"><symbol id="house" viewBox="0 0 10 10"><path fill="currentColor" d="M0 0H10V10H0Z"/></symbol></svg>
                <svg id="icon" width="20" height="20" style="color:#008040"><use {attr}="#house"/></svg>"##
            ));
            let icon = document.element_by_id("icon").unwrap();
            let layout = crate::layout::layout(
                &document,
                Viewport {
                    width: 320.,
                    height: 100.,
                },
                &mut RasterMeasurer::new().unwrap(),
            );
            assert!(layout.fragments().any(|(_, f)| f.node == Some(icon) && matches!(&f.kind, FragmentKind::Image(p) if p.image.pixels.chunks_exact(4).any(|v| v == 0xff008040_u32.to_ne_bytes()))), "{attr}");
        }
    }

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
