//! Boxes of inline elements: edges take up space, wrap with their words, are
//! painted once per line, and describe the element to scripts.
use hayate::{
    css::Viewport,
    html::parse,
    layout::{BoxPaint, FragmentKind, LayoutPage, Rect, layout},
    raster::RasterMeasurer,
};

fn page(html: &str) -> LayoutPage {
    let viewport = Viewport {
        width: 400.0,
        height: 300.0,
    };
    layout(
        &parse(&format!(
            "<!doctype html><style>body{{margin:0;font:16px/24px sans-serif}}p{{margin:0}}\
             .t{{border:2px solid red;padding:3px 5px;margin:0 7px;border-radius:4px;background:lime}}</style>{html}"
        )),
        viewport,
        &mut RasterMeasurer::new().unwrap(),
    )
}

fn boxes(page: &LayoutPage) -> Vec<(Rect, &BoxPaint)> {
    page.fragments()
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Box(paint) if paint.border_width.iter().any(|&width| width == 2.0) => {
                Some((rect, &**paint))
            }
            _ => None,
        })
        .collect()
}

fn text(page: &LayoutPage, wanted: &str) -> Rect {
    page.fragments()
        .find(|(_, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(text) if text.text == wanted)
        })
        .unwrap_or_else(|| panic!("no text {wanted:?}"))
        .0
}

#[test]
fn edges_surround_the_text_without_growing_the_line() {
    let page = page("<p id=p>a<span class=t>tag</span>b</p>");
    let found = boxes(&page);
    assert_eq!(found.len(), 1);
    let (rect, paint) = found[0];
    let (a, tag, b) = (text(&page, "a"), text(&page, "tag"), text(&page, "b"));
    assert!((rect.x - a.right() - 7.0).abs() < 0.01);
    assert!((tag.x - rect.x - 7.0).abs() < 0.01);
    assert!((b.x - tag.right() - 14.0).abs() < 0.01);
    assert_eq!(paint.border_width, [2.0; 4]);
    assert_eq!((a.y, a.height), (0.0, 24.0));
}

#[test]
fn a_wrapped_element_is_open_where_it_continues() {
    let page = page("<p style='width:110px'>x <span class=t>several words that wrap</span></p>");
    let found = boxes(&page);
    assert!(found.len() > 1);
    let (first, last) = (found[0].1, found[found.len() - 1].1);
    assert_eq!(first.border_width, [2.0, 0.0, 2.0, 2.0]);
    assert_eq!(last.border_width, [2.0, 2.0, 2.0, 0.0]);
    for (rect, _) in found {
        assert!(rect.right() <= 110.0 + 0.01, "{rect:?}");
    }
}

#[test]
fn white_space_at_the_end_of_a_line_is_removed_inside_an_element() {
    let alone = page("<p><span class=t>New</span></p>");
    let spaced = page("<p><span class=t>\n New\n</span></p>");
    assert_eq!(boxes(&alone)[0].0, boxes(&spaced)[0].0);
    // The space before the end edge separates words once.
    let page = page("<p><span class=t>New </span> next</p>");
    let (rect, _) = boxes(&page)[0];
    assert!((text(&page, "next").x - rect.right() - 7.0).abs() < 0.01);
}

#[test]
fn an_empty_element_shows_its_edges() {
    let page = page("<p>a<span class=t></span>b</p>");
    let found = boxes(&page);
    assert_eq!(found.len(), 1);
    assert!((found[0].0.width - 14.0).abs() < 0.01);
}

#[test]
fn right_to_left_lines_mirror_the_edges() {
    let page = page("<p dir=rtl>אב<span class=t style='padding-right:20px'>גד</span></p>");
    let (rect, _) = boxes(&page)[0];
    let inner = text(&page, "גד");
    assert!((rect.right() - inner.right() - 22.0).abs() < 0.01);
    assert!((text(&page, "אב").x - rect.right() - 7.0).abs() < 0.01);
}

#[test]
fn positioned_contents_use_the_box_of_a_relative_inline_element() {
    let page = page(
        "<p>text <a style='position:relative'>label<i style='position:absolute;right:0;top:0;width:6px;height:5px;background:blue'></i></a></p>",
    );
    let label = text(&page, "label");
    let dot = page
        .fragments()
        .find(|(rect, _)| rect.height == 5.0)
        .unwrap()
        .0;
    assert!(
        (dot.right() - label.right()).abs() < 0.01,
        "{dot:?} {label:?}"
    );
}

#[test]
fn unbreakable_and_fallback_text_keep_the_height_of_the_line() {
    let page = page(
        "<p id=p style='width:90px'>first <span class=t style='white-space:nowrap'>no wrap</span></p><p>日本語 text</p>",
    );
    let (rect, _) = boxes(&page)[0];
    assert!((24.0..48.0).contains(&text(&page, "no").y), "{rect:?}");
    assert_eq!(text(&page, "日本語").y, 48.0);
    assert_eq!(text(&page, "text").y, 48.0);
}
