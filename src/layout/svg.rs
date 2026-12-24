use crate::hash::{HashMap, HashSet};
use std::{borrow::Cow, fmt::Write, rc::Rc, sync::Arc};

use crate::{
    css::{Color, ComputedStyle, Viewport, svg_intrinsic_length},
    html::{Document, Namespace, Node, NodeId, NodeKind},
    resources::{RasterImage, Resources},
};

use super::{
    Affine, Space, TextMeasurer,
    svg_shapes::{Artwork, Region},
    svg_text::{self, Inherited, Outliner},
};

// Outlined labels take about a kilobyte per word.
const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;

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
    let mut ids = HashMap::default();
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
        let mut included = HashSet::default();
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
                None,
                &mut |_, _| None,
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
    regions: HashMap<NodeId, (u64, Arc<Vec<Region>>)>,
    /// The drawing that was rendered last.
    latest: u64,
}

impl Images {
    /// The elements of the artwork that was just rendered, for hit testing.
    pub(super) fn regions(
        &mut self,
        document: &Document,
        node: NodeId,
        space: Space,
        styles: &HashMap<NodeId, Rc<ComputedStyle>>,
        measure: &mut impl TextMeasurer,
    ) -> Option<Arc<Vec<Region>>> {
        if let Some((key, regions)) = self.regions.get(&node)
            && *key == self.latest
        {
            return Some(regions.clone());
        }
        let artwork = Artwork {
            document,
            styles: &|id| styles.get(&id).map(Rc::as_ref),
        };
        let regions = Arc::new(artwork.regions(
            node,
            [space.width, space.height?],
            &mut |font, text| Some(("".into(), measure.measure(font, text))),
        ));
        self.regions.insert(node, (self.latest, regions.clone()));
        Some(regions)
    }

    fn include_symbols(
        &mut self,
        document: &Document,
        root: NodeId,
        source: &mut String,
        references: References<'_>,
        inherited: &Inherited,
        outline: Outliner<'_>,
    ) -> Option<()> {
        let ids = self.definitions.get_or_insert_with(|| svg_ids(document));
        let mut pending = vec![root];
        let mut included = crate::hash::HashSet::from_iter([root]);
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
                serialize(
                    document,
                    target,
                    &mut defs,
                    false,
                    1,
                    references,
                    Some(inherited),
                    &mut *outline,
                )?;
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
        measure: &mut impl TextMeasurer,
    ) -> Option<Arc<RasterImage>> {
        let isolated = resources.isolate_images;
        // Only changes inside an SVG subtree invalidate the artwork; ordinary
        // DOM churn (list updates, animations) keeps the cache warm.
        if document.svg_epoch != self.epoch {
            self.entries.clear();
            self.regions.clear();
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
        let inherited = Inherited::new(
            document.node(node),
            styles.get(&node).map(Rc::as_ref),
            [space.width, space.height?],
        );
        let outline: Outliner<'_> =
            &mut |font, text| Some((measure.outline(font, text)?, measure.measure(font, text)));
        serialize(
            document,
            node,
            &mut source,
            true,
            0,
            references,
            Some(&inherited),
            &mut *outline,
        )?;
        // A sprite can be declared in a separate, hidden SVG on this page.
        // Only copy local targets into the standalone rasterizer input.
        if source.contains("<use") {
            self.include_symbols(document, node, &mut source, references, &inherited, outline)?;
            let mut seen = HashSet::default();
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
        let drawing = fingerprint(&source);
        self.latest = drawing ^ (u64::from(width) << 32 | u64::from(height)).rotate_left(17);
        let key = (drawing, width, height, isolated);
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        if self.entries.len() >= 2048 || self.pixels + pixels > 8_000_000 {
            self.entries.clear();
            self.pixels = 0;
        }
        let image = if isolated {
            RasterImage::decode_isolated_artwork(source.as_bytes())
        } else {
            RasterImage::decode_artwork(source.as_bytes())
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

/// Draw an SVG image that contains text. Going through the layout gives its
/// text the same styles and fonts as inline artwork.
pub(crate) fn rasterize_document(source: &str, isolate: bool) -> Option<RasterImage> {
    let document = crate::html::parse_xhtml(source).ok()?;
    let root = document.document_element(Document::ROOT)?;
    if !is_root(document.node(root)) {
        return None;
    }
    let mut measure = crate::raster::RasterMeasurer::new().ok()?;
    let space = Viewport {
        width: 300.0,
        height: 150.0,
    };
    let (width, height) =
        intrinsic_size(document.node(root), 16.0, 16.0, space).resolve(Some(space.width));
    let resources = Resources {
        isolate_images: isolate,
        ..Resources::default()
    };
    let page = super::layout_with_resources(
        &document,
        &resources,
        Viewport { width, height },
        &mut measure,
    );
    let image = page
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            super::FragmentKind::Image(paint) if fragment.node == Some(root) => {
                Some(paint.image.clone())
            }
            _ => None,
        })?;
    // Give up the other references to the image.
    drop(page);
    drop(resources);
    Arc::try_unwrap(image).ok()
}

/// 64-bit content fingerprint of a serialized SVG drawing.
fn fingerprint(source: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// Values that style sheets give an SVG element. The standalone rasterizer
/// has no access to the page's rules. Only changes from the parent count, so
/// inherited CSS does not override an attribute on an intermediate group.
fn css_attributes(
    node: &Node,
    style: &ComputedStyle,
    parent: Option<&ComputedStyle>,
    root: bool,
) -> Vec<(&'static str, String)> {
    let mut values = Vec::new();
    if parent.is_none_or(|parent| parent.color != style.color)
        && (parent.is_some() || node.attribute("color").is_none())
    {
        let Color(r, g, b, _) = style.color;
        values.push(("color", format!("#{r:02x}{g:02x}{b:02x}")));
    }
    let same = parent.is_some_and(|parent| parent.same_svg_attributes(style));
    let names = crate::css::SVG_ATTRIBUTES.into_iter();
    for name in names.filter(|_| !same) {
        if let Some(value) = style.svg_attribute(name)
            && parent.is_none_or(|parent| parent.svg_attribute(name).as_ref() != Some(&value))
        {
            values.push((name, value));
        }
    }
    // The box of the outer element already applies these to the image.
    if !root {
        if style.opacity != 1.0 {
            values.push(("opacity", style.opacity.to_string()));
        }
        if style.display == crate::css::Display::None {
            values.push(("display", "none".into()));
        }
        if parent.is_some_and(|parent| parent.visible != style.visible) {
            let value = if style.visible { "visible" } else { "hidden" };
            values.push(("visibility", value.into()));
        }
    }
    values
}

/// Drop the declarations of a style attribute that the cascade has already
/// resolved, or that only make sense together with the page's variables.
fn own_style(value: &str, resolved: &[(&'static str, String)]) -> String {
    value
        .split_inclusive(';')
        .filter(|declaration| {
            let name = declaration.split(':').next().unwrap_or_default().trim();
            !declaration.contains("var(")
                && !resolved
                    .iter()
                    .any(|(other, _)| name.eq_ignore_ascii_case(other))
        })
        .collect()
}

fn write_attributes(
    document: &Document,
    id: NodeId,
    out: &mut String,
    root: bool,
    references: References<'_>,
    transform: Option<Affine>,
    skip: &[&str],
) -> Option<()> {
    let node = document.node(id);
    let NodeKind::Element { attributes, .. } = &node.kind else {
        return Some(());
    };
    let mut resolved = match references {
        References::Inline(_, styles) => styles.get(&id).map_or_else(Vec::new, |style| {
            let parent = node.parent.filter(|_| !root).and_then(|id| styles.get(&id));
            css_attributes(node, style, parent.map(Rc::as_ref), root)
        }),
        References::Sprite(_) => Vec::new(),
    };
    if let Some(Affine { a, b, c, d, e, f }) = transform {
        resolved.push(("transform", format!("matrix({a} {b} {c} {d} {e} {f})")));
    }
    for attribute in attributes {
        if attribute.name.len() + attribute.value.len() > MAX_SOURCE_BYTES.saturating_sub(out.len())
        {
            return None;
        }
        if !xml_name(&attribute.name)
            || attribute.name == "xmlns"
            || attribute.name.starts_with("xmlns:")
            || root && matches!(attribute.name.as_str(), "width" | "height")
            || skip.contains(&attribute.name.as_str())
            || resolved.iter().any(|(name, _)| *name == attribute.name)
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
            References::Inline(..) if attribute.name == "style" => {
                Cow::Owned(own_style(&attribute.value, &resolved))
            }
            References::Sprite(prefix) => {
                sprite_attribute(&attribute.name, &attribute.value, prefix)
            }
            _ => Cow::Borrowed(attribute.value.as_str()),
        };
        escape(&value, out)?;
        out.push('"');
    }
    for (name, value) in &resolved {
        write!(out, " {name}=\"").ok()?;
        escape(value, out)?;
        out.push('"');
    }
    Some(())
}

#[allow(clippy::too_many_arguments)]
fn serialize(
    document: &Document,
    id: NodeId,
    out: &mut String,
    root: bool,
    depth: usize,
    references: References<'_>,
    inherited: Option<&Inherited>,
    outline: Outliner<'_>,
) -> Option<()> {
    if depth >= 64 || out.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let node = document.node(id);
    match &node.kind {
        NodeKind::Element {
            namespace: Namespace::Svg,
            name,
            ..
        } if xml_name(name)
            && (!matches!(references, References::Sprite(_))
                || !matches!(name.as_str(), "style" | "script" | "foreignObject")) =>
        {
            let style = |id: NodeId| match references {
                References::Inline(_, styles) => styles.get(&id).map(Rc::as_ref),
                References::Sprite(_) => None,
            };
            let own = inherited.map(|inherited| {
                if root {
                    inherited.clone()
                } else {
                    let parent = node.parent.and_then(style);
                    inherited.child(node, style(id), parent)
                }
            });
            // The box of the outer element applies its own transform.
            let transform = own.as_ref().filter(|_| !root).and_then(|own| {
                Artwork {
                    document,
                    styles: &style,
                }
                .css_transform(id, own)
            });
            if name == "text"
                && let Some(own) = &own
            {
                let start = out.len();
                let written = svg_text::write(
                    document,
                    id,
                    own.clone(),
                    &style,
                    &mut *outline,
                    out,
                    |element, out| {
                        // Positions are part of the outlines. Copies of a
                        // group for each run must not repeat its ID.
                        let mut skip = vec!["x", "y", "dx", "dy", "rotate", "href", "xlink:href"];
                        if element != id {
                            skip.push("id");
                        }
                        out.push_str("<g");
                        let transform = transform.filter(|_| element == id);
                        write_attributes(
                            document, element, out, false, references, transform, &skip,
                        )?;
                        out.push('>');
                        Some(())
                    },
                );
                if written.is_some() {
                    return (out.len() <= MAX_SOURCE_BYTES).then_some(());
                }
                out.truncate(start);
            }
            if !root {
                write!(out, "<{name}").ok()?;
            }
            write_attributes(document, id, out, root, references, transform, &[])?;
            out.push('>');
            for &child in &node.children {
                serialize(
                    document,
                    child,
                    out,
                    false,
                    depth + 1,
                    references,
                    own.as_ref(),
                    &mut *outline,
                )?;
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

    /// Ink of the first image of a page in a rectangle, as pixels of one color.
    fn count(html: &str, [left, top, right, bottom]: [usize; 4], color: u32) -> usize {
        let page = crate::layout::layout(
            &crate::html::parse(html),
            Viewport {
                width: 400.0,
                height: 200.0,
            },
            &mut RasterMeasurer::new().unwrap(),
        );
        let image = page
            .fragments()
            .find_map(|(_, fragment)| match &fragment.kind {
                FragmentKind::Image(paint) => Some(paint.image.clone()),
                _ => None,
            })
            .expect("the artwork must be drawn");
        let width = image.pixel_width as usize;
        let scale = width / image.width as usize;
        let mut found = 0;
        for y in top * scale..bottom * scale {
            for x in left * scale..right * scale {
                let at = (y * width + x) * 4;
                found += usize::from(image.pixels[at..at + 4] == color.to_ne_bytes());
            }
        }
        found
    }

    #[test]
    fn text_is_drawn_with_page_fonts_styles_and_anchors() {
        let page = |text: &str| {
            format!(
                "<style>.t{{font:bold 40px sans-serif;fill:#ff0000}}.gone{{display:none}}</style>\
                 <svg width=200 height=100>{text}</svg>"
            )
        };
        let red = 0xffff0000;
        let start = page("<text class=t x=100 y=60>HH</text>");
        assert!(count(&start, [100, 30, 200, 60], red) > 100);
        assert_eq!(count(&start, [0, 0, 100, 100], red), 0);
        let end = page("<text class=t x=100 y=60 text-anchor=end>HH</text>");
        assert!(count(&end, [0, 30, 100, 60], red) > 100);
        assert_eq!(count(&end, [101, 0, 200, 100], red), 0);
        let nested =
            page("<text class=t x=0 y=40>H<tspan x=100 y=90 fill='#0000ff'>H</tspan></text>");
        assert!(count(&nested, [100, 60, 200, 90], 0xff0000ff) > 50);
        assert_eq!(count(&nested, [100, 0, 200, 50], red), 0);
        let hidden = page("<text class='t gone' x=0 y=60>HH</text>");
        assert_eq!(count(&hidden, [0, 0, 200, 100], red), 0);
    }

    #[test]
    fn style_sheets_set_strokes_and_beat_presentation_attributes() {
        let html = "<style>:root{--c:#0000ff}line{stroke:var(--c);stroke-width:10px}rect{fill:#ff0000}</style>\
             <svg width=100 height=100><line x2=100 y1=20 y2=20 stroke='#00ff00' stroke-width=1 />\
             <rect y=50 width=50 height=50 fill='#00ff00' />\
             <rect x=50 y=50 width=50 height=50 style='fill:var(--c)' /></svg>";
        assert!(count(html, [10, 16, 90, 24], 0xff0000ff) >= 80 * 8);
        assert!(count(html, [5, 55, 45, 95], 0xffff0000) >= 40 * 40);
        assert!(count(html, [55, 55, 95, 95], 0xff0000ff) >= 40 * 40);
    }

    #[test]
    fn css_transforms_apply_to_shapes_around_their_own_origin() {
        let page = |css: &str| {
            format!(
                "<style>rect{{{css}}}</style><svg width=100 height=100>\
                 <rect width=20 height=20 fill='#ff0000' transform='translate(70 70)' /></svg>"
            )
        };
        let red = 0xffff0000;
        assert_eq!(count(&page(""), [71, 71, 89, 89], red), 18 * 18);
        assert_eq!(
            count(&page("transform:translate(40px,0)"), [41, 1, 59, 19], red),
            18 * 18
        );
        assert_eq!(
            count(&page("transform:scale(2)"), [1, 1, 39, 39], red),
            38 * 38
        );
        let centered = "transform:rotate(180deg);transform-origin:center";
        assert_eq!(count(&page(centered), [81, 81, 99, 99], red), 18 * 18);
        let own_box = "transform:scale(.5);transform-origin:100% 0;transform-box:fill-box";
        assert_eq!(count(&page(own_box), [11, 1, 19, 9], red), 8 * 8);
    }
}
