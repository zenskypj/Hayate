//! Mobile layout width and document extents in CSS pixels.
use super::{FragmentKind, LayoutPage, Viewport};
use crate::html::Document;
pub(crate) mod search;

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

// Split the native pan into document scroll and the part of the zoomed
// viewport moving within a single layout viewport. At 1x the latter is zero.
pub(crate) fn pan_position(
    viewport: Viewport,
    extent: [f64; 2],
    pan: [f64; 2],
    zoom: f64,
) -> ([f64; 2], [f64; 2]) {
    let size = [viewport.width, viewport.height];
    let scroll = [0, 1].map(|i| pan[i].clamp(0., (extent[i] - size[i]).max(0.)));
    let offset = [0, 1].map(|i| (pan[i] - scroll[i]).clamp(0., (size[i] - size[i] / zoom).max(0.)));
    (scroll, offset)
}

impl LayoutPage {
    // Retry older fixed-width layouts only when a wide box actually forces
    // overflow. A long URL, code sample or off-canvas menu must not zoom out
    // an otherwise responsive document.
    pub(crate) fn legacy_width(&self) -> Option<f64> {
        let width = self.container.width;
        let overflow = self.content_width();
        if !self.viewport_scroll.user[0] || width >= 980. || overflow < width * 1.25 {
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
    fn pinch_keeps_layout_breakpoints_and_exposes_the_visible_area() {
        use crate::js::{Limits, ScriptPage, VisualViewport};
        let mut page = ScriptPage::parse_at_viewport(
            r#"<script>
            const view = window.visualViewport;
            function report(e) {
                console.log(e.type, innerWidth, view.width, view.height, view.scale,
                    view.pageLeft, view.pageTop, view.offsetLeft, view.offsetTop);
            }
            view.onresize = report;
            view.addEventListener('scroll', report);
            window.onresize = () => { throw 'pinch must not resize layout'; };
        </script>"#,
            Limits::default(),
            PHONE,
        );
        let (scroll, offset) = pan_position(PHONE, [360., 1000.], [70., 400.], 2.);
        assert_eq!(scroll, [0., 360.]);
        page.set_viewport_position(scroll);
        let visual = VisualViewport {
            zoom: 2.,
            scale: 2.,
            offset,
        };
        page.set_viewports(PHONE, visual);
        page.set_viewports(PHONE, visual);
        assert!(page.errors().is_empty(), "{:?}", page.errors());
        assert_eq!(
            page.take_output(),
            [
                "resize 360 180 320 2 70 400 70 40",
                "scroll 360 180 320 2 70 400 70 40"
            ]
        );
        assert_eq!(
            pan_position(PHONE, [500., 900.], [15., 200.], 1.),
            ([15., 200.], [0., 0.])
        );
    }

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
        assert!(page.position_viewport(PHONE, [0., 500.]));
        assert_eq!(page.node_at(10., 520.), doc.element_by_id("link"));
        assert!(page.position_viewport(PHONE, [0., 300.]));
        assert_eq!(page.node_at(10., 320.), doc.element_by_id("link"));
    }
}
