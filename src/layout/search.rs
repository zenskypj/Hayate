//! Bound repeated loading skeletons on Google search pages.
//! Only edit this frame. A later frame with a populated overview uses the
//! original DOM, styles and cached layout boxes.
use super::{Fragment, FragmentKind, LayoutPage, borders::corner_radii};
use crate::html::Document;
use url::Url;

pub(crate) fn compact(page: &mut LayoutPage, doc: &Document, url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !matches!(
            url.host_str(),
            Some("google.com" | "www.google.com" | "google.co.jp" | "www.google.co.jp")
        )
        || url.path() != "/search"
        || !url
            .query_pairs()
            .any(|(key, value)| key == "q" && !value.is_empty())
    {
        return false;
    }
    let width = page.container.width;
    // Desktop results occupy a column even when the window is maximized.
    let min_width = (width * 0.55).min(280.);
    let mut bars = Vec::new();
    for (rect, fragment) in page.fragments() {
        let FragmentKind::Box(paint) = &fragment.kind else {
            continue;
        };
        if !paint.viewport_fixed
            && (9.0..=36.).contains(&rect.height)
            && (min_width..=width).contains(&rect.width)
            && rect.x >= 0.
            && rect.right() <= width + 1.
            && (paint.background.3 > 0
                || paint.gradient.is_some()
                || paint
                    .background_layers
                    .iter()
                    .any(|layer| layer.gradient.is_some()))
            && corner_radii(rect, paint.radius)
                .iter()
                .all(|&(x, y)| x.min(y) >= rect.height * 0.35)
        {
            bars.push(rect);
        }
    }
    bars.sort_by(|a, b| a.y.total_cmp(&b.y));
    // The same query can produce a four-line skeleton or an eight-line
    // variant with an ellipsis. Match whole groups, never a sliding subset.
    bars.dedup_by(|a, b| (a.y - b.y).abs() < 1. && (a.x - b.x).abs() < 1.);
    let mut groups = bars
        .chunk_by(|a, b| {
            (a.x - b.x).abs() <= 2.
                && (a.height - b.height).abs() <= 2.
                && (a.height..=a.height * 2.).contains(&(b.y - a.y))
        })
        .filter(|rows| {
            matches!(rows.len(), 4 | 8) && rows.iter().any(|r| (r.width - rows[0].width).abs() > 4.)
        });
    let Some(first) = groups.next() else {
        return false;
    };
    let start = first.last().unwrap().bottom();
    let mut end = start;
    for group in groups {
        if group.len() != first.len()
            || group[0].y < end
            || !group.iter().zip(first).all(|(a, b)| {
                (a.width - b.width).abs() <= 2.
                    && (a.height - b.height).abs() <= 2.
                    && (a.x - b.x).abs() <= 2.
                    && (a.y - group[0].y - (b.y - first[0].y)).abs() <= 2.
            })
        {
            break;
        }
        end = group.last().unwrap().bottom();
    }
    if end <= start {
        return false;
    }
    // Don't cut across text, media, controls or links, even if the page
    // contains several independently loading sections.
    for (rect, fragment) in page.fragments() {
        if rect.bottom() <= start || rect.y >= end {
            continue;
        }
        if first.len() == 8
            && rect.width <= 30.
            && rect.height <= 30.
            && (rect.x - first[0].x).abs() <= 3.
            && matches!(&fragment.kind,FragmentKind::Text(t) if matches!(t.text.trim(),"…"|"..."|"⋯"))
        {
            continue;
        }
        let FragmentKind::Box(paint) = &fragment.kind else {
            return false;
        };
        if paint.viewport_fixed
            || paint.sticky.is_some()
            || paint.background_layers.iter().any(|l| l.bitmap.is_some())
            || fragment.node.is_some_and(|id| {
                if id.index() >= doc.node_count() {
                    return true;
                }
                let node = doc.node(id);
                matches!(
                    node.name(),
                    Some(
                        "a" | "button"
                            | "input"
                            | "select"
                            | "textarea"
                            | "video"
                            | "iframe"
                            | "svg"
                    )
                ) || ["onclick", "href"]
                    .iter()
                    .any(|attr| node.attribute(attr).is_some())
                    || node.attribute("tabindex").is_some_and(|v| v != "-1")
                    || matches!(node.attribute("role"), Some("link" | "button"))
            })
        {
            return false;
        }
    }
    // Keep hit testing, document height and painting on the same coordinates.
    fold(&mut page.fragments, start, end);
    page.container.height = (page.container.height - (end - start)).max(start);
    true
}

fn fold(items: &mut Vec<Fragment>, start: f64, end: f64) {
    let project = |y: f64| y - (y.clamp(start, end) - start);
    items.retain_mut(|item| {
        if matches!(&item.kind, FragmentKind::Box(p) if p.viewport_fixed) {
            return true;
        }
        let top = item.rect.y;
        let bottom = item.rect.bottom();
        // A zero-height wrapper may have visible descendants outside it.
        // Project those too before deciding whether the wrapper can go.
        if !item.children.is_empty() {
            fold(&mut item.children, start - top, end - top);
        }
        if top >= start && bottom <= end && item.children.is_empty() {
            return false;
        }
        item.rect.y = project(top) - project(0.);
        item.rect.height = project(bottom) - project(top);
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        html::parse,
        layout::{Viewport, layout},
        raster::RasterMeasurer,
    };
    const SEARCH: &str = "https://www.google.com/search?q=test";
    fn fixture(count: usize, content: &str) -> (Document, LayoutPage) {
        let cards =
            format!("<section><i></i><i></i><i></i><i></i>{content}</section>").repeat(count);
        let doc = parse(&format!(
            r#"<style>
            section {{height:320px}}
            i {{display:block;width:80%;height:22px;border-radius:14px;margin-bottom:8px;background:linear-gradient(white,blue)}}
            i:nth-child(2),i:nth-child(4) {{width:83%}}
            i:nth-child(3) {{width:86%}}
            a {{display:block;height:48px}}
            </style><header>Google</header>{cards}<a id=result href='/next'>Next result</a>"#
        ));
        let page = layout(
            &doc,
            Viewport {
                width: 360.,
                height: 640.,
            },
            &mut RasterMeasurer::new().unwrap(),
        );
        (doc, page)
    }

    #[test]
    fn repeated_loading_cards_leave_one_and_keep_the_next_link_tappable() {
        let (doc, mut page) = fixture(32, "");
        let original = page.fragments.clone();
        let link = doc.element_by_id("result").unwrap();
        let before = page.box_rect(link).unwrap();
        let height = page.container.height;
        let url = Url::parse(SEARCH).unwrap();
        assert!(compact(&mut page, &doc, &url));
        let after = page.box_rect(link).unwrap();
        assert_eq!(after.y, before.y - 31. * 320.);
        assert_eq!(page.container.height, height - 31. * 320.);
        assert_eq!(page.node_at(after.x + 4., after.y + 40.), Some(link));
        assert!(!compact(&mut page, &doc, &url));
        // Cached layout used by later JS updates stays in document coordinates.
        page.fragments = original;
        assert_eq!(page.box_rect(link).unwrap().y, before.y);
    }

    #[test]
    fn eight_line_overview_at_phone_width() {
        // Measured on a 360 CSS pixel Google results page, including the
        // 355px repeat interval and the small leading ellipsis.
        let rows = [313, 313, 273, 273, 285, 282, 298, 282]
            .map(|w| format!("<i style='width:{w}px'></i>"))
            .join("");
        for label in ["…", "記事"] {
            let cards = format!("<section><span>{label}</span>{rows}</section>").repeat(8);
            let doc = parse(&format!(
                "<style>body{{margin:0 16px}}section{{height:355px}}span{{display:block;height:44px}}i{{display:block;border-radius:11px;height:22px;margin-bottom:8px;background:linear-gradient(white,blue)}}</style>{cards}<a id=result href='/'>Result</a>"
            ));
            let mut page = layout(
                &doc,
                Viewport {
                    width: 360.,
                    height: 618.,
                },
                &mut RasterMeasurer::new().unwrap(),
            );
            let initial = page.container.height;
            let applied = compact(&mut page, &doc, &Url::parse(SEARCH).unwrap());
            assert_eq!(applied, label == "…");
            assert_eq!(
                page.container.height,
                initial - if applied { 7. * 355. } else { 0. }
            );
        }
    }

    #[test]
    fn leave_real_content_and_unrelated_pages_intact() {
        for (count, content, url) in [
            (1, "", SEARCH),
            (3, "Actual content", SEARCH),
            (2, "<button></button>", SEARCH),
            (3, "", "https://www.google.com.example.org/search?q=test"),
            (3, "", "https://www.google.com/"),
        ] {
            let (doc, mut page) = fixture(count, content);
            assert!(
                !compact(&mut page, &doc, &Url::parse(url).unwrap()),
                "{content} {url}"
            );
        }
    }
}
