//! Bound repeated loading skeletons and streamed answer snapshots on Google search pages.
//! Only edit this frame. A later frame with a populated overview uses the
//! original DOM, styles and cached layout boxes.
use super::{Fragment, FragmentKind, LayoutPage, Rect, borders::corner_radii};
use crate::html::Document;
use url::Url;

// Fixed navigation is separate from the scrollable results. Its controls can
// overlap the entire folded range vertically and must stay in viewport space.
fn fixed_to_viewport(fragment: &Fragment) -> bool {
    matches!(&fragment.kind, FragmentKind::Box(paint) if paint.viewport_fixed)
}

fn search_results(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some("google.com" | "www.google.com" | "google.co.jp" | "www.google.co.jp")
        )
        && url.path() == "/search"
        && url
            .query_pairs()
            .any(|(key, value)| key == "q" && !value.is_empty())
}

// While a stream is updating or its patcher has stopped, answers can remain mounted
// side by side. Match component identities within one stream, never wording:
// unrelated paragraphs and separate turns can legitimately repeat text.
pub(crate) fn answer_fallback(doc: &Document, url: &Url) -> Option<Document> {
    if !search_results(url) {
        return None;
    }
    let mut snapshot = None;
    let mut populated = crate::hash::HashSet::default();
    for (container_id, container) in doc.walk(Document::ROOT) {
        if container.children.len() < 2 || container.attribute("data-container-id").is_none() {
            continue;
        }
        let mut latest = crate::hash::HashMap::default();
        let mut repeated = false;
        for &id in container.children.iter().rev() {
            let node = doc.node(id);
            if node.attribute("data-sfc-root") != Some("c")
                || node.attribute("data-sfc-cp").is_none()
                || node.children.is_empty()
                || node.attribute("hidden").is_some()
                || node.attribute("aria-hidden") == Some("true")
            {
                continue;
            }
            let Some(uid) = node.attribute("jsuid").filter(|s| !s.is_empty()) else {
                continue;
            };
            let key = (uid, node.name(), node.attribute("data-hveid"));
            let selected = latest.entry(key).or_insert(id);
            if *selected == id {
                continue;
            }
            // The next patch can mount its wrapper before filling it.
            // Keep the previous answer until the replacement has content.
            let obsolete = if loading_only(doc, *selected) && !loading_only(doc, id) {
                std::mem::replace(selected, id)
            } else {
                id
            };
            let tree = snapshot.get_or_insert_with(|| {
                let mut tree = doc.clone();
                tree.translations.clone_from(&doc.translations);
                tree
            });
            tree.detach(obsolete);
            repeated = true;
        }
        if repeated {
            for parent in std::iter::successors(Some(container_id), |&id| doc.node(id).parent) {
                let node = doc.node(parent);
                if node.attribute("data-scope-id") == Some("turn") {
                    if let Some(uid) = node.attribute("jsuid").filter(|s| !s.is_empty()) {
                        populated.insert(uid);
                    }
                    break;
                }
            }
        }
    }

    // AI Mode also leaves loading copies of the same turn outside the
    // populated container. Preserve any copy with answer components of its own.
    let mut tree = snapshot?;
    if !populated.is_empty() {
        for (id, node) in doc.walk(Document::ROOT) {
            if node.attribute("data-dvz-sf") == Some("aim")
                && node.attribute("data-scope-id") == Some("turn")
                && node
                    .attribute("jsuid")
                    .is_some_and(|uid| populated.contains(uid))
                && loading_only(doc, id)
            {
                tree.detach(id);
            }
        }
    }
    Some(tree)
}

// A later turn can already contain plain answer text before Google installs
// component wrappers. Only discard copies consisting of a heading and loader.
fn loading_only(doc: &Document, root: crate::html::NodeId) -> bool {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let node = doc.node(id);
        if matches!(node.name(), Some("script" | "style" | "template"))
            || (node.name() == Some("h3") && node.attribute("data-ignore-copy").is_some())
        {
            continue;
        }
        if matches!(&node.kind, crate::html::NodeKind::Text(text)
            if !matches!(text.trim(), "" | "…" | "..." | "⋯"))
            || matches!(
                node.name(),
                Some("a" | "button" | "img" | "video" | "input" | "textarea" | "iframe")
            )
            || (node.attribute("data-container-id").is_some()
                && node
                    .children
                    .iter()
                    .any(|&child| doc.node(child).attribute("data-sfc-cp").is_some()))
        {
            return false;
        }
        stack.extend_from_slice(&node.children);
    }
    true
}

pub(crate) fn compact(page: &mut LayoutPage, doc: &Document, url: &Url) -> bool {
    if !search_results(url) {
        return false;
    }
    let width = page.container.width;
    // Desktop results occupy a column even when the window is maximized.
    let min_width = (width * 0.55).min(280.);
    let mut bars = Vec::new();
    for (rect, fragment) in page.fragments_skipping(fixed_to_viewport) {
        let FragmentKind::Box(paint) = &fragment.kind else {
            continue;
        };
        if (9.0..=36.).contains(&rect.height)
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
    // A separate placeholder above the overview must not prevent a match.
    let matches = |first: &[Rect], group: &[Rect]| {
        group.len() == first.len()
            && group.iter().zip(first).all(|(a, b)| {
                (a.width - b.width).abs() <= 2.
                    && (a.height - b.height).abs() <= 2.
                    && (a.x - b.x).abs() <= 2.
                    && (a.y - group[0].y - (b.y - first[0].y)).abs() <= 2.
            })
    };
    let Some(mut first) = groups.next() else {
        return false;
    };
    let mut start = first.last().unwrap().bottom();
    let mut end = start;
    for group in groups {
        if group[0].y >= end && matches(first, group) {
            end = group.last().unwrap().bottom();
        } else if end > start {
            break;
        } else {
            first = group;
            start = first.last().unwrap().bottom();
            end = start;
        }
    }
    if end <= start {
        return false;
    }
    // Don't cut across text, media, controls or links, even if the page
    // contains several independently loading sections.
    for (rect, fragment) in page.fragments_skipping(fixed_to_viewport) {
        if rect.bottom() <= start || rect.y >= end {
            continue;
        }
        if first.len() == 8
            && rect.width <= 36.
            && rect.height <= 36.
            && (rect.x - first[0].x).abs() <= 3.
            && matches!(&fragment.kind,FragmentKind::Text(t) if matches!(t.text.trim(),"…"|"..."|"⋯"))
        {
            continue;
        }
        let FragmentKind::Box(paint) = &fragment.kind else {
            return false;
        };
        if paint.sticky.is_some()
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
    let Some(fragments) = fold(&page.fragments, start, end) else {
        return false;
    };
    page.fragments = fragments;
    page.container.height = (page.container.height - (end - start)).max(start);
    true
}

// Copy only lists whose local geometry changes. The descendants of a moved
// result normally keep their coordinates and stay shared with the layout cache.
fn fold(items: &[Fragment], start: f64, end: f64) -> Option<Vec<Fragment>> {
    let project = |y: f64| y - (y.clamp(start, end) - start);
    let mut output: Option<Vec<Fragment>> = None;
    for (index, item) in items.iter().enumerate() {
        let top = item.rect.y;
        let bottom = item.rect.bottom();
        let fixed = fixed_to_viewport(item);
        // Even a zero-height wrapper can contain overflowing children.
        let children = if fixed || item.children.is_empty() {
            None
        } else {
            fold(&item.children, start - top, end - top)
        };
        let remove = !fixed
            && top >= start
            && bottom <= end
            && children.as_ref().unwrap_or(&item.children).is_empty();
        let unchanged = fixed || (start >= 0. && bottom <= start) || (end <= 0. && top >= end);
        if unchanged && !remove && children.is_none() {
            if let Some(list) = &mut output {
                list.push(item.clone());
            }
            continue;
        }
        let list = output.get_or_insert_with(|| items[..index].to_vec());
        if !remove {
            let mut next = item.clone();
            if !unchanged {
                next.rect.y = project(top) - project(0.);
                next.rect.height = project(bottom) - project(top);
            }
            if let Some(children) = children {
                next.children = children.into();
            }
            list.push(next);
        }
    }
    output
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
    #[test]
    fn interrupted_answers_keep_latest_components_per_container_only() {
        let doc = parse(
            r#"
            <div data-container-id="7">
                <div data-sfc-root=c data-sfc-cp jsuid=a data-hveid=x>途中</div>
                <div data-sfc-root=c data-sfc-cp jsuid=b>見出し</div>
                <div data-sfc-root=c data-sfc-cp jsuid=a data-hveid=x>本文</div>
                <div data-sfc-root=c data-sfc-cp jsuid=b>見出し</div>
                <div data-sfc-root=c data-sfc-cp jsuid=a data-hveid=x hidden>非表示</div>
                <div data-sfc-root=c data-sfc-cp jsuid=a data-hveid=y>引用</div>
            </div>
            <div data-container-id="8">
                <div data-sfc-root=c data-sfc-cp jsuid=a data-hveid=x>本文</div>
                <div jsuid=a>通常</div>
            </div>"#,
        );
        let original = doc.text_content(Document::ROOT);
        for url in [SEARCH, "https://www.google.co.jp/search?udm=50&q=test"] {
            let url = Url::parse(url).unwrap();
            let tree = answer_fallback(&doc, &url).unwrap();
            assert_eq!(
                tree.text_content(Document::ROOT)
                    .split_whitespace()
                    .collect::<Vec<_>>(),
                ["本文", "見出し", "非表示", "引用", "本文", "通常"]
            );
            assert!(answer_fallback(&tree, &url).is_none());
        }
        assert_eq!(doc.text_content(Document::ROOT), original);
        assert!(
            answer_fallback(
                &doc,
                &Url::parse("https://example.org/search?q=test").unwrap()
            )
            .is_none()
        );
    }

    #[test]
    fn restarted_word_fades_are_visible_only_in_the_deduplicated_answer() {
        use crate::js::{Limits, ScriptPage, Value};
        let mut page = ScriptPage::parse(
            r#"<!doctype html><main data-container-id=main-col>
            <div data-container-id=7>
              <div data-sfc-root=c data-sfc-cp jsuid=x>previous</div>
              <div data-sfc-root=c data-sfc-cp jsuid=x>
                <span id=word style="opacity:0;pointer-events:none">answer</span>
                <mark id=highlight style="opacity:0;pointer-events:none">highlight</mark>
                <span id=paused style="opacity:0;pointer-events:none">paused</span>
                <span style="opacity:0;pointer-events:none">untouched</span>
              </div>
            </div></main>
            <span id=outside style="opacity:0;pointer-events:none">outside</span>
            <script>
            const effects = Array.from(document.querySelectorAll('[id]')).map(
              el => el.animate([{opacity:0},{opacity:1}],{duration:100,delay:60000,fill:'both'}));
            effects[2].pause();
            </script>"#,
            Limits::default(),
        );
        assert!(page.errors().is_empty(), "{:?}", page.errors());
        let mut measure = RasterMeasurer::new().unwrap();
        for (url, expected) in [
            ("https://www.google.com/search?udm=50&q=test", true),
            ("https://example.org/search?udm=50&q=test", false),
        ] {
            page.set_location(&Url::parse(url).unwrap());
            let layout = page.render_layout(
                Viewport {
                    width: 1280.,
                    height: 800.,
                },
                &mut measure,
            );
            let visible = |word: &str| {
                layout.fragments().any(|(_, f)| matches!(&f.kind,FragmentKind::Text(t) if t.text.trim()==word && t.color.3>0))
            };
            assert_eq!(visible("answer"), expected);
            assert_eq!(visible("highlight"), expected);
            assert_eq!(visible("previous"), !expected);
            assert!(!visible("paused") && !visible("untouched") && !visible("outside"));
            assert_eq!(page.evaluate("document.getElementById('word').style.opacity === '0' && effects[0].playState === 'running'").unwrap(),Value::Boolean(true));
        }
    }

    #[test]
    fn an_unfilled_patch_does_not_erase_an_answer() {
        let url = Url::parse("https://www.google.com/search?udm=50&q=test").unwrap();
        for (next, expected) in [
            ("<span>…</span>", "回答"),
            ("<span> </span>", "回答"),
            ("続き", "続き"),
        ] {
            let doc = parse(&format!(
                r#"<div data-container-id="7"><div data-sfc-root=c data-sfc-cp jsuid=a>最初</div><div data-sfc-root=c data-sfc-cp jsuid=a>回答</div><div data-sfc-root=c data-sfc-cp jsuid=a>{next}</div></div>"#
            ));
            let tree = answer_fallback(&doc, &url).unwrap();
            assert_eq!(tree.text_content(Document::ROOT).trim(), expected);
            assert!(doc.text_content(Document::ROOT).contains("最初"));
        }
    }

    #[test]
    fn only_remove_loading_copies_of_a_populated_ai_turn() {
        let doc = parse(
            r#"
            <div data-dvz-sf=aim data-scope-id=turn jsuid=a>
                <main data-container-id=7>
                    <div data-sfc-root=c data-sfc-cp jsuid=x>old</div>
                    <div data-sfc-root=c data-sfc-cp jsuid=x>new</div>
                </main>
            </div>
            <div data-dvz-sf=aim data-scope-id=turn jsuid=a><h3 data-ignore-copy>title</h3>…</div>
            <div data-dvz-sf=aim data-scope-id=turn jsuid=a>continuation</div>
            <div data-dvz-sf=aim data-scope-id=turn jsuid=b>other</div>
            <div data-dvz-sf=aim data-scope-id=turn jsuid=a>
                <div data-container-id=8><div data-sfc-cp>more</div></div>
            </div>"#,
        );
        let tree = answer_fallback(&doc, &Url::parse(SEARCH).unwrap()).unwrap();
        assert_eq!(
            tree.text_content(Document::ROOT)
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["new", "continuation", "other", "more"]
        );
    }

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
        let descendants = |p: &LayoutPage| {
            p.fragments()
                .find(|(_, f)| f.node == Some(link))
                .unwrap()
                .1
                .children
                .clone()
        };
        let shared = descendants(&page);
        assert!(!shared.is_empty());
        let before = page.box_rect(link).unwrap();
        let height = page.container.height;
        let url = Url::parse(SEARCH).unwrap();
        assert!(compact(&mut page, &doc, &url));
        let after = page.box_rect(link).unwrap();
        assert!(shared.same(&descendants(&page)));
        assert_eq!(after.y, before.y - 31. * 320.);
        assert_eq!(page.container.height, height - 31. * 320.);
        assert_eq!(page.node_at(after.x + 4., after.y + 40.), Some(link));
        assert!(!compact(&mut page, &doc, &url));
        // Cached layout used by later JS updates stays in document coordinates.
        page.fragments = original;
        assert_eq!(page.box_rect(link).unwrap().y, before.y);
    }

    #[test]
    fn a_different_loading_group_above_the_overview_is_preserved() {
        let (doc, mut page) = fixture(
            4,
            "<style>section:first-of-type i:first-child{width:70%}</style>",
        );
        let first = doc
            .walk(Document::ROOT)
            .find(|(_, n)| n.name() == Some("i"))
            .unwrap()
            .0;
        let before = page.box_rect(first);
        let height = page.container.height;
        assert!(compact(&mut page, &doc, &Url::parse(SEARCH).unwrap()));
        assert_eq!(page.box_rect(first), before);
        assert_eq!(page.container.height, height - 640.);
    }

    #[test]
    fn desktop_overview_with_a_fixed_navigation_rail() {
        // Dimensions from a 1440 x 900 results page. The third group starts
        // lower than the others, with 383 additional blank pixels before it.
        let rows = [695, 688, 610, 603, 631, 610, 702, 610]
            .map(|w| format!("<i style='width:{w}px'></i>"))
            .join("");
        let cards = format!("<section><span>…</span>{rows}</section>").repeat(11);
        let doc = parse(&format!(
            "<style>body{{margin:0}}main{{margin-left:162px;padding-top:186px}}
             nav{{position:fixed;left:0;top:0;width:64px;height:900px;background:#eee}}
             nav a{{display:block;margin-top:520px;height:40px}}
             section{{height:355px}}section:nth-child(3){{padding-top:383px}}
             span{{display:block;font-size:24px;height:44px}}
             i{{display:block;height:22px;margin-bottom:8px;border-radius:11px;background:linear-gradient(white,blue)}}
             #result{{display:block;height:48px}}</style>
             <nav><a id=side href='/side'>Menu</a></nav><main>{cards}<a id=result href='/next'>Result</a></main>"
        ));
        let mut page = layout(
            &doc,
            Viewport {
                width: 1440.,
                height: 900.,
            },
            &mut RasterMeasurer::new().unwrap(),
        );
        let side = doc.element_by_id("side").unwrap();
        let result = doc.element_by_id("result").unwrap();
        let menu = page.box_rect(side).unwrap();
        let before = page.box_rect(result).unwrap();
        assert_eq!(before.y, 4474.);
        assert!(compact(&mut page, &doc, &Url::parse(SEARCH).unwrap()));
        let after = page.box_rect(result).unwrap();
        assert_eq!(after.y, 541.);
        assert_eq!(page.box_rect(side), Some(menu));
        assert_eq!(page.node_at(menu.x + 4., menu.y + 32.), Some(side));
        assert_eq!(page.node_at(after.x + 4., after.y + 40.), Some(result));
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
