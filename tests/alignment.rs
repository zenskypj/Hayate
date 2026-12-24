//! Baselines of flex items and table cells, and widths of table columns.
use hayate::{
    css::Viewport,
    html::{Document, parse},
    layout::{FragmentKind, LayoutPage, Rect, layout},
    raster::RasterMeasurer,
};

fn page(html: &str) -> (Document, LayoutPage) {
    let document = parse(&format!(
        "<!doctype html><style>body{{margin:0;font:16px/20px sans-serif}}td{{padding:0}}</style>{html}"
    ));
    let viewport = Viewport {
        width: 400.0,
        height: 300.0,
    };
    let page = layout(&document, viewport, &mut RasterMeasurer::new().unwrap());
    (document, page)
}

fn rect((document, page): &(Document, LayoutPage), id: &str) -> Rect {
    page.box_rect(document.element_by_id(id).unwrap()).unwrap()
}

fn baseline((_, page): &(Document, LayoutPage), wanted: &str) -> f64 {
    page.fragments()
        .find_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(text) if text.text == wanted => Some(rect.y + text.baseline),
            _ => None,
        })
        .unwrap()
}

#[test]
fn flex_items_share_a_baseline() {
    let page = page(
        "<div id=f style='display:flex;align-items:baseline'><b style='font-size:32px;line-height:40px'>Big</b>\
         <i>small</i><u style='padding:20px 0 4px'>pad</u><div id=box style='width:9px;height:10px'></div></div>",
    );
    let line = baseline(&page, "Big");
    assert!((baseline(&page, "small") - line).abs() < 0.01);
    assert!((baseline(&page, "pad") - line).abs() < 0.01);
    // A box without text stands on the baseline.
    assert!((rect(&page, "box").bottom() - line).abs() < 0.01);
    assert!(rect(&page, "f").height > 40.0);
}

#[test]
fn cells_share_a_baseline_only_when_asked() {
    let html = |align: &str| {
        format!(
            "<table cellspacing=0><tr style='vertical-align:{align}'><td style='font-size:32px;line-height:40px'>Big</td><td>small</td></tr></table>"
        )
    };
    let aligned = page(&html("baseline"));
    assert!((baseline(&aligned, "Big") - baseline(&aligned, "small")).abs() < 0.01);
    let top = page(&html("top"));
    assert!(baseline(&top, "Big") > baseline(&top, "small") + 5.0);
}

#[test]
fn percentage_columns_take_their_share_and_the_rest_follows_the_contents() {
    let table = page(
        "<table width=400 cellspacing=0><tr><td id=a style='width:25%'>a</td><td id=b><div style='width:30px'></div></td><td id=c><div style='width:60px'></div></td></tr></table>",
    );
    assert_eq!(rect(&table, "a").width, 100.0);
    assert_eq!(rect(&table, "b").width, 100.0);
    assert_eq!(rect(&table, "c").width, 200.0);
    let whole = page(
        "<table width=400 cellspacing=0><tr><td id=a width=100%>a</td><td id=b><div style='width:30px'></div></td></tr></table>",
    );
    assert_eq!(rect(&whole, "b").width, 30.0);
}
