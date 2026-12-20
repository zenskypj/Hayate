//! Mobile layout width and document extents in CSS pixels.
use super::{FragmentKind, LayoutPage, Viewport, overflow_edge};
use crate::html::Document;

pub(crate) fn width_hint(doc: &Document, device: f64) -> Option<f64> {
    let content = doc.walk(Document::ROOT).find_map(|(_, node)| {
        (node.name() == Some("meta") && node.attribute("name")?.eq_ignore_ascii_case("viewport"))
            .then(|| node.attribute("content"))
            .flatten()
    })?;
    let mut width = None;
    let mut scale = None;
    // Some sites separate descriptors with whitespace alone.
    let separator = |c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';');
    let mut rest = content;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(separator);
        let end = rest
            .find(|c| separator(c) || c == '=')
            .unwrap_or(rest.len());
        let key = &rest[..end];
        rest = rest[end..].trim_start();
        let Some(tail) = rest.strip_prefix('=') else {
            continue;
        };
        rest = tail.trim_start();
        let end = rest.find(separator).unwrap_or(rest.len());
        let value = &rest[..end];
        rest = &rest[end..];
        let number = value
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.);
        if key.trim().eq_ignore_ascii_case("width") {
            if value.eq_ignore_ascii_case("device-width") {
                width = Some(device);
            } else if number.is_some() {
                width = number;
            }
        } else if key.trim().eq_ignore_ascii_case("initial-scale") {
            scale = number.or(scale);
        }
    }
    width
        .or_else(|| scale.map(|s| device / s))
        .map(|w| w.clamp(device, device.max(2048.)))
}

pub(crate) fn viewport(device: Viewport, width: f64) -> Viewport {
    Viewport {
        width,
        height: device.height * width / device.width,
    }
}

impl LayoutPage {
    pub(crate) fn content_width(&self) -> f64 {
        self.fragments
            .iter()
            .map(|f| overflow_edge(f, 0., true))
            .fold(self.container.width, f64::max)
            .min(16384.)
    }

    // Retry older fixed-width layouts only when a wide box actually forces
    // overflow. A long URL, code sample or off-canvas menu must not zoom out
    // an otherwise responsive document.
    pub(crate) fn legacy_width(&self) -> Option<f64> {
        let width = self.container.width;
        let overflow = self.content_width();
        if width >= 980. || overflow < width * 1.25 {
            return None;
        }
        self.fragments()
            .any(|(r, f)| {
                matches!(&f.kind, FragmentKind::Box(b) if !b.viewport_fixed)
                    && r.x >= -1.
                    && r.x < width * 0.25
                    && r.width >= width * 1.25
                    && r.right() <= overflow + 1.
                    && r.height >= 64.
            })
            .then(|| overflow.ceil().clamp(980., 1440.))
    }

    // Keep painting and hit testing on the same fragment tree.
    pub(crate) fn move_fixed(&mut self, delta: f64) -> bool {
        if delta == 0. {
            return false;
        }
        let mut changed = false;
        let mut todo = self.fragments.iter_mut().collect::<Vec<_>>();
        while let Some(f) = todo.pop() {
            if matches!(&f.kind, FragmentKind::Box(b) if b.viewport_fixed) {
                f.rect.y += delta;
                changed = true;
            } else {
                todo.extend(f.children.iter_mut());
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{html::parse, layout::layout, raster::RasterMeasurer};
    const PHONE: Viewport = Viewport {
        width: 360.,
        height: 640.,
    };

    #[test]
    fn explicit_viewport_keeps_responsive_width_or_fits_declared_width() {
        for (meta, expected) in [
            ("width=device-width, initial-scale=1", 360.),
            ("WIDTH = 960", 960.),
            ("width = 960 initial-scale=1 width=broken", 960.),
            ("user-scalable=no initial-scale = 0.5", 720.),
            ("initial-scale=0.5", 720.),
        ] {
            let doc = parse(&format!("<meta name=viewport content='{meta}'>"));
            assert_eq!(width_hint(&doc, 360.), Some(expected));
        }
        assert_eq!(viewport(PHONE, 720.).height, 1280.);
    }

    #[test]
    fn fixed_width_pages_fit_but_scroll_containers_do_not_shrink_the_page() {
        let mut measure = RasterMeasurer::new().unwrap();
        let doc = parse("<style>body{margin:0}main{width:960px;height:600px}</style><main></main>");
        let page = layout(&doc, PHONE, &mut measure);
        assert_eq!(page.content_width(), 960.);
        assert_eq!(page.legacy_width(), Some(980.));
        let doc = parse(
            "<style>body{margin:0}div{overflow:hidden}main{width:960px;height:600px}</style><div><main></main></div>",
        );
        let page = layout(&doc, PHONE, &mut measure);
        assert_eq!(page.content_width(), 360.);
        assert_eq!(page.legacy_width(), None);
    }

    #[test]
    fn fixed_link_moves_with_viewport_and_stays_tappable() {
        let doc = parse(
            "<style>body{margin:0;height:1800px}a{position:fixed;top:0;left:0;width:120px;height:60px;display:block;z-index:2}</style><a id=link href='/a'></a>",
        );
        let mut page = layout(&doc, PHONE, &mut RasterMeasurer::new().unwrap());
        assert!(page.move_fixed(500.));
        assert_eq!(page.node_at(10., 520.), doc.element_by_id("link"));
        assert!(page.move_fixed(-200.));
        assert_eq!(page.node_at(10., 320.), doc.element_by_id("link"));
    }
}
