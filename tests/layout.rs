use hayate::{
    css::{Color, Font, Viewport},
    html::{Document, parse},
    js::{Limits, ScriptPage},
    layout::{FragmentKind, LayoutPage, Rect, TextMeasurer, TextMetrics, layout},
};

struct Metrics;
impl TextMeasurer for Metrics {
    fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
        TextMetrics {
            advance: text.chars().count() as f64 * font.size / 2.0,
            ascent: font.size * 0.75,
            descent: font.size * 0.25,
        }
    }
}

fn calculate(document: &Document, width: f64) -> LayoutPage {
    layout(
        document,
        Viewport {
            width,
            height: 200.0,
        },
        &mut Metrics,
    )
}

fn bounds(page: &LayoutPage, document: &Document, id: &str) -> Rect {
    page.box_rect(document.element_by_id(id).unwrap()).unwrap()
}

#[test]
fn nested_layout_retains_child_geometry_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let source = format!(
                "<style>article {{ display: flex; width: 120px }}</style>{}<article><div id=child style='width:40px;height:24px'>Title</div></article>{}",
                "<section>".repeat(28),
                "</section>".repeat(28),
            );
            let document = parse(&source);
            let page = calculate(&document, 640.0);
            let child = bounds(&page, &document, "child");
            assert_eq!((child.width, child.height), (40.0, 24.0));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn svg_viewbox_provides_a_ratio_without_inventing_intrinsic_dimensions() {
    let document = parse(
        r#"
        <style>body{margin:0} .narrow{width:24px} .flex{display:flex;width:100px}
        .flex div{flex:0 0 55px;height:1px} .shrink{display:inline-block}
        .percent{width:100px;height:60px} .relative{width:100px;font-size:12px}
        .positioned{position:relative;width:100px;height:100px}</style>
        <div class=narrow><svg id=block viewBox="0 0 24 24"></svg></div>
        <div class=flex><svg id=flex viewBox="0 0 2 1"></svg><div>X</div></div>
        <div class=shrink><svg id=shrink viewBox="0 0 2 1"></svg></div>
        <div class=percent><svg id=percent width="50%" height="25%" viewBox="0 0 2 1"></svg></div>
        <div class=relative><svg id=relative width="2em" viewBox="0 0 2 1"></svg></div>
        <div class=relative><svg id=reset width="2em" viewBox="0 0 2 1" style="width:auto"></svg></div>
        <div class=flex style="height:42px"><svg id=cross viewBox="0 0 2 1" style="height:50%"></svg></div>
        <div class=positioned><svg id=abs viewBox="0 0 2 1" style="position:absolute;left:10px"></svg></div>
        <div class=narrow><svg id=fixed viewBox="0 0 2 1" width="30" height="30" style="height:10px"></svg></div>
        <div class=narrow><svg id=fallback></svg></div>
    "#,
    );
    let page = calculate(&document, 640.0);
    for (id, expected) in [
        ("block", (24.0, 24.0)),
        ("flex", (45.0, 22.5)),
        ("shrink", (0.0, 0.0)),
        ("percent", (50.0, 15.0)),
        ("relative", (24.0, 12.0)),
        ("reset", (24.0, 12.0)),
        ("cross", (42.0, 21.0)),
        ("abs", (90.0, 45.0)),
        ("fixed", (30.0, 10.0)),
        ("fallback", (300.0, 150.0)),
    ] {
        let rect = bounds(&page, &document, id);
        assert_eq!((rect.width, rect.height), expected, "{id}");
    }
}

#[test]
fn positioned_auto_margins_use_the_inset_space_and_fixed_boxes_use_the_viewport() {
    let document = parse(
        r#"
        <style>
        body { margin: 8px }
        .parent { position: relative; margin-left: 40px; width: 800px; height: 100px }
        #fixed { position: fixed; inset: 0; margin: auto; width: 760px; height: 40px }
        #absolute { position: absolute; left: 10px; right: 30px; top: 5px;
                    width: 200px; height: 25px; margin-left: auto; margin-right: 10px }
        #edge { position: fixed; right: 10%; bottom: 10px; width: 60px; height: 20px }
        </style>
        <div class="parent"><div id="fixed"></div><div id="absolute"></div><div id="edge"></div></div>
    "#,
    );
    let page = calculate(&document, 1280.0);
    let fixed = bounds(&page, &document, "fixed");
    let absolute = bounds(&page, &document, "absolute");
    let edge = bounds(&page, &document, "edge");
    assert_eq!((fixed.x, fixed.y, fixed.width), (260.0, 80.0, 760.0));
    assert_eq!((absolute.x, absolute.y), (608.0, 13.0));
    assert_eq!((edge.x, edge.y), (1092.0, 170.0));
}

#[test]
fn absolute_insets_use_the_initial_containing_block_across_static_ancestors() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 8px }
        .static { width: 200px; margin: 20px 30px 0 }
        .target { position: absolute; top: 5%; right: 10%; width: 100px; height: 10%; margin-top: 5px }
        .local { position: relative; width: 400px; height: 180px; margin-left: 60px }
        #static-x { left: auto; right: auto; top: 10px }
        #static-y { top: auto; left: 10px; margin-top: 0 }
        </style>
        <div class="static">
            <div class="target" id="panel"></div>
            <div class="target" id="static-x"></div>
            <div class="target" id="static-y"></div>
        </div>
        <div class="local"><div class="target" id="local"></div></div>
    "#,
    );
    let page = calculate(&document, 1280.0);
    for (id, expected) in [
        ("panel", (1052.0, 15.0, 20.0)),
        ("static-x", (38.0, 15.0, 20.0)),
        ("static-y", (10.0, 20.0, 20.0)),
        ("local", (328.0, 34.0, 18.0)),
    ] {
        let rect = bounds(&page, &document, id);
        assert_eq!((rect.x, rect.y, rect.height), expected, "{id}");
    }
}

#[test]
fn iframe_frame_border_reflects_the_attribute_and_updates_layout() {
    let mut script = ScriptPage::parse(
        r#"
        <iframe id="plain" width="100" height="30"></iframe>
        <iframe id="panel" width="100" height="30"></iframe>
        <iframe id="legacy" width="100" height="30" frameborder="false"></iframe>
        <iframe id="positive" width="100" height="30" frameborder=" 1px"></iframe>
        <iframe id="override" width="100" height="30" frameborder="0" style="border: 3px solid"></iframe>
    "#,
        Limits::default(),
    );
    script
        .evaluate(
            r##"
        const panel = document.querySelector("#panel");
        if (panel.frameBorder !== "") throw new Error("missing frameBorder");
        panel.frameBorder = 0;
        if (panel.frameBorder !== "0" || panel.getAttribute("frameborder") !== "0")
            throw new Error("frameBorder did not reflect");
    "##,
        )
        .unwrap();
    let document = script.document();
    let page = calculate(document, 1280.0);
    for (id, expected) in [
        ("plain", (104.0, 34.0)),
        ("panel", (100.0, 30.0)),
        ("legacy", (100.0, 30.0)),
        ("positive", (104.0, 34.0)),
        ("override", (106.0, 36.0)),
    ] {
        let rect = bounds(&page, document, id);
        assert_eq!((rect.width, rect.height), expected, "{id}");
    }
}

#[test]
fn document_rules_keep_valid_selectors_grouped_with_shadow_host() {
    let document = parse(
        "<style>:host, html { font-family: sans-serif } :host, :invalid-pseudo { color: red }</style><p>Label</p>",
    );
    let page = calculate(&document, 390.0);
    let paint = page
        .fragments()
        .find_map(|(_, fragment)| {
            if let FragmentKind::Text(paint) = &fragment.kind {
                return Some(paint);
            }
            None
        })
        .unwrap();
    assert_eq!(paint.font.family, "sans-serif");
    assert_eq!(paint.color, Color(0, 0, 0, 255));
}

#[test]
fn block_children_of_inline_elements_still_fill_the_block_formatting_context() {
    let document = parse(
        r#"
        <style>body { margin: 0 } header { display: flex; width: 100%; height: 30px; }
        .inner { margin-left: auto; width: 30px }</style>
        <site-section><span><header id="header"><div>Menu</div><div id="right" class="inner">End</div></header></span></site-section>
        <main id="main">Content</main>
    "#,
    );
    let page = calculate(&document, 320.0);
    let header = bounds(&page, &document, "header");
    assert_eq!((header.x, header.width), (0.0, 320.0));
    assert_eq!(bounds(&page, &document, "right").right(), 320.0);
    assert_eq!(bounds(&page, &document, "main").y, 30.0);
}

#[test]
fn logical_insets_and_placeholder_styles_keep_a_floating_label_readable() {
    let document = parse(
        r#"
        <style>
        body { margin:0 }
        .field { position:relative; width:200px; height:64px }
        .field label {position:absolute;inset-block-start:50%;inset-inline-start:16px}
        input::placeholder {opacity:0}
        input:placeholder-shown {background:#123456}
        </style>
        <div class="field"><label id="label" for="email">Email address</label>
            <input id="email" placeholder="you@example.org"></div>
    "#,
    );
    let page = calculate(&document, 320.0);
    let label = bounds(&page, &document, "label");
    assert_eq!((label.x, label.y), (16.0, 32.0));
    assert_eq!(label.width, 104.0);
    let input = document.element_by_id("email").unwrap();
    let parts = page
        .fragments()
        .filter(|(_, fragment)| fragment.node == Some(input))
        .collect::<Vec<_>>();
    assert!(parts.iter().any(|(_, fragment)| {
        matches!(&fragment.kind, FragmentKind::Text(paint) if paint.text == "you@example.org" && paint.color.3 == 0)
    }));
    assert!(parts.iter().any(|(_, fragment)| {
        matches!(&fragment.kind, FragmentKind::Box(paint) if paint.background == Color(18, 52, 86, 255))
    }));
}

#[test]
fn a_flexible_grid_track_respects_a_grid_items_explicit_minimum_width() {
    let document = parse(
        r#"
        <style>
        body { margin:0 }
        main { display:grid; width:240px; grid-template-columns:1fr; }
        article { width:100%; min-width:0 }
        .nowrap { white-space:nowrap }
        </style>
        <main><article id="article"><div class="nowrap">A deliberately long row of content with no allowed line wrapping</div></article></main>
    "#,
    );
    let page = calculate(&document, 300.0);
    assert_eq!(bounds(&page, &document, "article").width, 240.0);
}

#[test]
fn grid_tracks_resolve_a_mixed_percentage_and_length_and_honor_legacy_gap() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        .layout { display:grid; grid-auto-flow:column; grid-gap:20px;
                  grid-template-columns:auto 0 minmax(0,calc(100% - 120px - 20px)); }
        aside { width:120px }
        section {grid-column:2/span 2}
        </style>
        <div class="layout"><aside>Profile</aside><section id="main">
          <div style="font-size:40px;white-space:nowrap">An arbitrarily wide repository name</div>
        </section></div>
    "#,
    );
    let page = calculate(&document, 620.0);
    let content = bounds(&page, &document, "main");
    assert_eq!(
        (content.x, content.width, content.right()),
        (140.0, 480.0, 620.0)
    );
}

#[test]
fn a_clipped_positioned_descendant_does_not_take_up_inline_space() {
    let document = parse(
        r#"
        <style>
        body { margin:0; font-size:16px }
        .assistive { position:absolute; width:1px; height:1px; overflow:hidden; clip-path:rect(0 0 0 0) }
        </style>
        <div><span>Start<span class="assistive" id="assistive">Loading</span>End</span></div>
    "#,
    );
    let page = calculate(&document, 320.0);
    assert_eq!(bounds(&page, &document, "assistive").width, 1.0);
    let end = page
        .fragments()
        .find_map(|(rect, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(paint) if paint.text == "End")
                .then_some(rect)
        })
        .unwrap();
    assert_eq!(end.x, 40.0);
}

#[test]
fn a_grid_inside_a_flex_control_reserves_each_icon_and_label_track() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; font-size: 16px }
        nav, a { display: flex }
        a { padding: 0 4px; }
        .content { display: grid; flex: 1 0 auto;
                   grid-template-columns: min-content minmax(0,auto) min-content;
                   grid-template-areas: "icon label suffix"; }
        .icon { grid-area: icon; width: 16px; height: 16px; margin-right: 8px; }
        .label { grid-area: label; white-space: nowrap; }
        </style>
        <nav><a id="first"><span class="content"><b class="icon"></b><span id="label" class="label">Branches</span></span></a>
        <a id="second"><span class="content"><b class="icon"></b><span class="label">Tags</span></span></a></nav>
    "#,
    );
    let page = calculate(&document, 320.0);
    let first = bounds(&page, &document, "first");
    let second = bounds(&page, &document, "second");
    let label = bounds(&page, &document, "label");
    assert_eq!((first.width, second.x, second.width), (96.0, 96.0, 64.0));
    assert!(label.right() <= first.right());
}

#[test]
fn position_only_background_resets_button_fill_and_inset_clips_hit_testing() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; }
        button { position: absolute; left: 0; top: 0; width: 80px; height: 30px; background: 0 0; }
        #clipped { position: absolute; left: 100px; top: 0; width: 40px; height: 40px; background: red; }
        #clipped:not(:focus):not(:active):not(:focus-within) { clip-path: inset(50%); }
        </style>
        <button id="button">Menu</button><div id="clipped"><a href="/">Alternate</a></div>
    "#,
    );
    let page = calculate(&document, 320.0);
    let id = document.element_by_id("button").unwrap();
    let background = page.fragments().find_map(|(_, fragment)| {
        if fragment.node == Some(id)
            && let FragmentKind::Box(paint) = &fragment.kind
        {
            return Some(paint.background);
        }
        None
    });
    assert_eq!(background, Some(Color::TRANSPARENT));
    assert_eq!(bounds(&page, &document, "clipped").width, 40.0);
    assert_ne!(page.node_at(110.0, 15.0), document.element_by_id("clipped"));
}

#[test]
fn trailing_emoji_family_does_not_capture_plain_spacing_or_digits() {
    hayate::fonts::initialize();
    let mut measure = hayate::raster::RasterMeasurer::new().unwrap();
    let mut font = hayate::css::ComputedStyle::default().font;
    font.family = "sans-serif".into();
    let base = [" ", "1", "173,361"].map(|text| measure.measure(&font, text).advance);
    font.family = "sans-serif, Apple Color Emoji, Segoe UI Emoji, Noto Color Emoji".into();
    let fallback = [" ", "1", "173,361"].map(|text| measure.measure(&font, text).advance);
    assert_eq!(base, fallback);
    assert!(measure.measure(&font, "😀").advance > base[0]);
}

#[test]
fn flex_label_fits_its_max_content_width_with_real_font_metrics() {
    let document = parse(
        r#"
        <style>
        nav { display: flex; gap: 8px; overflow-x: auto; font: 500 14px/20px Arial, sans-serif }
        a { display: flex; flex-shrink: 0; align-items: center; gap: 6px; padding: 6px 14px }
        b { display: block; width: 16px; height: 16px }
        </style>
        <nav><a><b></b><span id=label>すべて</span></a></nav>
        "#,
    );
    hayate::fonts::initialize();
    let mut measure = hayate::raster::RasterMeasurer::new().unwrap();
    let page = layout(
        &document,
        Viewport {
            width: 390.0,
            height: 200.0,
        },
        &mut measure,
    );
    let owner = document.element_by_id("label").unwrap();
    let text_node = document.node(owner).children[0];
    let text: Vec<_> = page
        .fragments()
        .filter(|(_, fragment)| fragment.node == Some(text_node))
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(paint) => Some((rect.y, paint.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(text, [(bounds(&page, &document, "label").y, "すべて")]);
}

#[test]
fn block_boxes_resolve_lengths_and_collapse_adjacent_margins() {
    let doc = parse(
        r#"
        <style>
        body { margin: 0; --gap: 2px; }
        main { display: block; width: calc(50% - 2 * var(--gap)); border: 2px solid red;
               padding: 10px; margin: 0 auto; box-sizing: border-box; }
        #one { height: 25px; margin: 0 0 7px }
        #two { height: 10px; margin: 12px 0 0 }
        </style>
        <main id="frame"><div id="one"></div><div id="two"></div></main>
    "#,
    );
    let page = calculate(&doc, 400.0);
    let frame = bounds(&page, &doc, "frame");
    let one = bounds(&page, &doc, "one");
    let two = bounds(&page, &doc, "two");
    assert_eq!(
        frame,
        Rect {
            x: 102.0,
            y: 0.0,
            width: 196.0,
            height: 71.0
        }
    );
    assert_eq!(
        one,
        Rect {
            x: 114.0,
            y: 12.0,
            width: 172.0,
            height: 25.0
        }
    );
    assert_eq!(two.y, one.bottom() + 12.0);
}

#[test]
fn viewport_queries_apply_after_cutoff_and_inline_priority_is_retained() {
    let document = parse(
        r##"
        <style>
        html { font-size: 20px; background: #f0f6ff }
        body { margin: 0; color: #c12; }
        #frame { width: 100px; padding-left: 1rem }
        @media (max-width: calc(421px - 1px)) { #frame { width: 70vw; height: 18px } }
        </style>
        <div id=frame style="height: 32px"><span>文字</span></div>
    "##,
    );
    let narrow = calculate(&document, 400.0);
    let wide = calculate(&document, 700.0);
    assert_eq!(narrow.background, Color(240, 246, 255, 255));
    assert_eq!(bounds(&narrow, &document, "frame").width, 300.0);
    assert_eq!(bounds(&narrow, &document, "frame").height, 32.0);
    assert_eq!(bounds(&wide, &document, "frame").width, 120.0);
    let text = narrow
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(text) if text.text.contains('文') => Some(text),
            _ => None,
        })
        .unwrap();
    assert_eq!(text.font.size, 20.0);
    assert_eq!(text.color, Color(204, 17, 34, 255));
}

#[test]
fn flex_distribution_freezes_items_at_bounds() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { display: flex; width: 300px; gap: 10px }
        main > div { flex: 1 1 50px; height: 20px }
        #a { max-width: 60px }
        #b { flex-grow: 2 }
        </style>
        <main><div id=a></div><div id=b></div><div id=c></div></main>
    "#,
    );
    let page = calculate(&document, 400.0);
    let a = bounds(&page, &document, "a");
    let b = bounds(&page, &document, "b");
    let c = bounds(&page, &document, "c");
    assert_eq!(a.width, 60.0);
    assert!((b.width - 130.0).abs() < 0.001);
    assert!((c.width - 90.0).abs() < 0.001);
    assert_eq!(b.x, 70.0);
    assert_eq!(c.x, 210.0);
}

#[test]
fn flex_wrap_aligns_items_and_preserves_gap() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { display: flex; flex-flow: row-reverse wrap; width: 110px; gap: 7px 10px }
        div { width: 45px; height: 20px; flex: none }
        </style>
        <main><div id=a></div><div id=b></div><div id=c></div></main>
    "#,
    );
    let page = calculate(&document, 350.0);
    assert_eq!(bounds(&page, &document, "a").x, 65.0);
    assert_eq!(bounds(&page, &document, "b").x, 10.0);
    assert_eq!(bounds(&page, &document, "c").y, 27.0);
}

#[test]
fn renderer_consumes_js_updated_dom_and_wraps_inherited_text() {
    let script = ScriptPage::parse(
        r##"
        <style>body{margin:0}#result{width:55px;font-size:10px;line-height:12px}</style>
        <div id="result">initial</div>
        <script>document.querySelector("#result").textContent="alpha beta 日本語";</script>
    "##,
        Limits::default(),
    );
    assert!(script.errors().is_empty(), "{:?}", script.errors());
    let document = script.document();
    let page = calculate(document, 120.0);
    let fragments = page
        .fragments()
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(text) => Some((rect, text.text.as_str())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(fragments.iter().any(|(_, text)| *text == "alpha"));
    assert!(fragments.iter().any(|(rect, _)| rect.y >= 12.0));
    assert!(!fragments.iter().any(|(_, text)| *text == "initial"));
}

#[test]
fn grid_tracks_resolve_explicit_implicit_and_spanned_areas() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { display: grid; width: 320px; grid-template-columns: 80px repeat(2, minmax(0, 1fr));
               grid-template-rows: 30px; grid-auto-rows: 25px; gap: 8px 10px; }
        #hero { grid-column: 2 / span 2; grid-row: 1; }
        #foot { grid-column: 1 / -1; grid-row: 2; }
        </style>
        <main><div id=hero></div><div id=auto></div><div id=foot></div><div id=next></div></main>
    "#,
    );
    let page = calculate(&document, 420.0);
    assert_eq!(
        bounds(&page, &document, "hero"),
        Rect {
            x: 90.0,
            y: 0.0,
            width: 230.0,
            height: 30.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "auto"),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 30.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "foot"),
        Rect {
            x: 0.0,
            y: 38.0,
            width: 320.0,
            height: 25.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "next"),
        Rect {
            x: 0.0,
            y: 71.0,
            width: 80.0,
            height: 25.0
        }
    );
}

#[test]
fn named_grid_areas_keep_article_aligned_with_its_sidebar() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main {
            display: grid;
            width: 430px;
            grid-template: 20px auto 24px / 100px minmax(0, 1fr);
            grid-template-areas: "notice notice" "sidebar article" "footer footer";
            grid-template-areas: "notice notice" "sidebar article" "notice footer";
            gap: 8px 10px;
        }
        #notice { grid-area: notice; }
        #sidebar { grid-area: sidebar; height: 160px; }
        #article { grid-area: article; }
        #footer { grid-area: footer; }
        article { display: grid; grid-template: "title tools" 26px "text tools" / minmax(0, 240px) min-content; }
        #title { grid-area: title; }
        #tools { grid-area: tools; width: 80px; }
        #text { grid-area: text; }
        </style>
        <main><aside id=sidebar>Contents</aside><div id=notice></div>
        <article id=article><aside id=tools></aside><p id=text>Article text</p>
        <header id=title>Article title</header></article><footer id=footer></footer></main>
        "#,
    );
    let page = calculate(&document, 480.0);
    let rect = |id| bounds(&page, &document, id);
    assert_eq!(rect("notice").width, 430.0);
    assert_eq!(rect("sidebar").y, 28.0);
    assert_eq!(rect("article").y, rect("sidebar").y);
    assert_eq!(rect("article").x, 110.0);
    assert_eq!(rect("article").width, 320.0);
    assert_eq!(rect("title").x, 110.0);
    assert_eq!(rect("title").y, 28.0);
    assert_eq!(rect("title").width, 240.0);
    assert_eq!(rect("tools").x, 350.0);
    assert!(rect("text").y >= 54.0);
    assert_eq!(rect("footer").width, 430.0);
    assert_eq!(rect("footer").y, 196.0);
}

#[test]
fn grid_column_flow_creates_columns_and_aligns_items() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { display: grid; grid-auto-flow: column; grid-template-rows: repeat(2, 30px);
               grid-auto-columns: 50px; gap: 4px; justify-items: end; align-items: center }
        div { width: 20px; height: 10px }
        </style>
        <main><div id=a></div><div id=b></div><div id=c></div></main>
    "#,
    );
    let page = calculate(&document, 300.0);
    assert_eq!(
        bounds(&page, &document, "a"),
        Rect {
            x: 30.0,
            y: 10.0,
            width: 20.0,
            height: 10.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "b"),
        Rect {
            x: 30.0,
            y: 44.0,
            width: 20.0,
            height: 10.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "c"),
        Rect {
            x: 84.0,
            y: 10.0,
            width: 20.0,
            height: 10.0
        }
    );
}

#[test]
fn floats_reserve_line_space_and_clear_moves_a_following_block() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; font-size: 10px; line-height: 12px }
        main { width: 95px }
        .side { float: left; width: 40px; height: 26px }
        #right { float: right; width: 30px; height: 26px }
        #after { clear: both; height: 5px }
        </style>
        <main><div class=side id=left></div><div class=side id=right></div>aaa bbb ccc ddd<div id=after></div></main>
    "#,
    );
    let page = calculate(&document, 300.0);
    assert_eq!(bounds(&page, &document, "left").x, 0.0);
    assert_eq!(bounds(&page, &document, "right").x, 65.0);
    let first_text = page
        .fragments()
        .find_map(|(rectangle, fragment)| match &fragment.kind {
            FragmentKind::Text(text) if text.text == "aaa" => Some(rectangle),
            _ => None,
        })
        .unwrap();
    assert_eq!(first_text.x, 40.0);
    assert!(bounds(&page, &document, "after").y >= 26.0);
}

#[test]
fn long_documents_keep_layout_after_many_floats() {
    let source = format!(
        "<style>body {{ margin: 0 }} i {{ float: left; clear: left; width: 12px; height: 2px }} +         section {{ clear: both }} div {{ height: 1px }}</style><main>{}<section>{}+         <img id=last alt=End width=20 height=10></section></main>",
        "<i></i>".repeat(120),
        "<div></div>".repeat(900),
    );
    let document = parse(&source);
    let page = calculate(&document, 300.0);
    let image = bounds(&page, &document, "last");
    assert_eq!((image.width, image.height), (20.0, 10.0));
    assert!(image.y >= 900.0, "{image:?}");
}

#[test]
fn missing_table_boxes_preserve_order_and_share_tracks_across_mixed_rows() {
    let doc = parse(
        r#"<!doctype html>
        <style>
          body{margin:0;font-size:16px;line-height:20px}
          section{display:table}article{display:table-row}div{display:table-cell}
          aside{display:table-row-group} b{display:block}
        </style>
        <section id=table>
          <aside>
            <article><div style="width:50px">L</div> <div style="width:90px">M</div><div style="width:50px">R</div></article>
            <article><b id=x>X</b><div id=y>Y</div><b id=z>Z</b></article>
          </aside>
          <div>A</div><div id=b>B</div><div>C</div>
          <article><div>D</div><div id=e>E</div><div>F</div></article>
        </section>
        <main><article><div>A</div><div id=first>B</div></article>
              <article><div>wide</div><div id=second>short</div></article></main>"#,
    );
    let nodes = doc
        .walk(Document::ROOT)
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let page = calculate(&doc, 600.);
    let rect = |name| bounds(&page, &doc, name);
    assert_eq!(rect("table").width, 190.);
    for (name, x, y, width) in [
        ("x", 0., 20., 50.),
        ("y", 50., 20., 90.),
        ("z", 140., 20., 50.),
        ("b", 50., 40., 90.),
        ("e", 50., 60., 90.),
    ] {
        let item = rect(name);
        assert_eq!((item.x, item.y, item.width), (x, y, width), "{name}");
    }
    assert_eq!(rect("first").x, rect("second").x);
    assert_eq!(rect("first").x, 32.);
    assert!(
        doc.walk(Document::ROOT)
            .map(|(id, _)| id)
            .eq(nodes.iter().copied())
    );
    assert!(
        page.fragments()
            .all(|(_, fragment)| fragment.node.is_none_or(|n| nodes.contains(&n)))
    );
}

#[test]
fn the_static_position_includes_the_previous_blocks_margin_and_wraps() {
    let doc = parse(
        r#"<!doctype html>
      <style>body{margin:0}p{height:25px;margin:0 0 16px}
          nav{position:absolute;width:80px;height:20px}
          main{display:grid;height:20px}section{width:40px;font:10px/10px sans-serif}</style>
      <p></p><nav id=overlay></nav><main id=content></main>
      <section>hello world<span id=inline style="position:absolute;width:1px;height:1px"></span></section>"#,
    );
    let page = calculate(&doc, 300.);
    assert_eq!(bounds(&page, &doc, "overlay").y, 41.);
    assert_eq!(bounds(&page, &doc, "content").y, 41.);
    let inline = bounds(&page, &doc, "inline");
    assert_eq!((inline.x, inline.y), (25., 71.));
}

#[test]
fn external_link_icon_follows_the_last_line_of_aligned_text() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0;font:16px/24px sans-serif}
        section{width:100px;text-align:center}
        a{position:relative;padding-right:18px}
        a::after{content:"" / "external";position:absolute;margin-left:2px;width:16px;height:16px;background:red}
        </style><section><a id=link>abcdefgh commands</a></section>"#,
    );
    let page = calculate(&doc, 300.);
    let link = doc.element_by_id("link").unwrap();
    let icon = page
        .fragments()
        .find_map(|(r, f)| {
            (f.node == Some(link) && matches!(&f.kind, FragmentKind::Box(_)) && r.width == 16.)
                .then_some(r)
        })
        .unwrap();
    let word = page
        .fragments()
        .find_map(|(r, f)| {
            matches!(&f.kind, FragmentKind::Text(t) if t.text == "commands").then_some(r)
        })
        .unwrap();
    assert_eq!((word.x, word.y), (9., 24.));
    assert_eq!((icon.x, icon.y), (word.right() + 2., word.y));
    assert_eq!(page.node_at(icon.x + 4., icon.y + 4.), Some(link));
}

#[test]
fn inline_end_padding_keeps_the_icon_clear_of_following_text() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0;font:16px/24px sans-serif}
        a{position:relative;padding-right:18px}
        a::after{content:".";position:absolute;margin-left:2px;width:16px;height:16px}
        </style><a id=link>hello world</a>!"#,
    );
    let page = calculate(&doc, 96.);
    let link = doc.element_by_id("link").unwrap();
    let icon = page
        .fragments()
        .find_map(|(r, f)| {
            (f.node == Some(link) && matches!(&f.kind, FragmentKind::Box(_)) && r.width == 16.)
                .then_some(r)
        })
        .unwrap();
    assert_eq!((icon.x, icon.y), (42., 24.));
    let next = page
        .fragments()
        .find_map(|(r, f)| matches!(&f.kind, FragmentKind::Text(t) if t.text == "!").then_some(r))
        .unwrap();
    assert_eq!((next.x, next.y), (icon.right(), icon.y));
}

#[test]
fn adjacent_table_cells_in_normal_flow_keep_their_controls_on_one_row() {
    let doc = parse(
        r#"<style>
          body { margin: 0 }
          .cell { display: table-cell }
          .action { width: 1%; white-space: nowrap }
        </style>
        <main><div class=cell id=field><input style="width:100%"></div>
        <span class="cell action" id=action><button>Search</button></span>
        <p id=results>Results</p></main>"#,
    );
    let page = calculate(&doc, 360.0);
    let field = bounds(&page, &doc, "field");
    let action = bounds(&page, &doc, "action");
    assert_eq!(field.y, action.y);
    assert_eq!(field.right(), action.x);
    assert!(
        action.width >= 30.0 && action.right() <= 360.0,
        "{action:?}"
    );
    assert!(bounds(&page, &doc, "results").y >= action.bottom());
}

#[test]
fn full_width_table_cell_leaves_room_for_an_image_column() {
    let doc = parse(
        r#"<style>body { margin: 0 } table { width:100%; border-spacing:0 }
        #icon { width:40px } #notice { width:100%; padding:0 8px }</style>
        <table><tr><td id=icon><img width=32 height=32 alt=Icon></td><td id=notice>
        The message can wrap around a narrow screen without clipping its ending.
        </td></tr></table>"#,
    );
    let page = calculate(&doc, 260.0);
    let icon = bounds(&page, &doc, "icon");
    let notice = bounds(&page, &doc, "notice");
    assert_eq!(notice.x, icon.right());
    assert!(notice.right() <= 260.001, "{notice:?}");
}

#[test]
fn shrink_to_fit_float_has_room_for_a_row_of_floated_links() {
    let doc = parse(
        r##"<style>
          body { margin: 0 }
          nav, a { float: left }
          a { display: block; padding: 0 4px; font-size: 10px }
        </style>
        <nav><a id=first href="#first">First</a><a id=next href="#next">Next</a></nav>"##,
    );
    let page = calculate(&doc, 320.0);
    let first = bounds(&page, &doc, "first");
    let next = bounds(&page, &doc, "next");
    assert_eq!(first.y, next.y);
    assert_eq!(first.right(), next.x);
}

#[test]
fn responsive_columns_balance_block_groups_and_keep_their_links() {
    let doc = parse(
        r##"<style>
          body { margin: 0 }
          main { columns: 100px 3; column-gap: 10px }
          section { height: 20px }
        </style>
        <main>
          <section id=a><a href=#a>A</a></section><section id=b>B</section>
          <section id=c><a href=#c>C</a></section><section id=d>D</section>
          <section id=e>E</section><section id=f>F</section>
        </main>"##,
    );
    let wide = calculate(&doc, 320.0);
    assert_eq!(bounds(&wide, &doc, "a").height, 20.0);
    assert_eq!(bounds(&wide, &doc, "b").y, 20.0);
    assert_eq!(bounds(&wide, &doc, "c").x, 110.0);
    assert_eq!(bounds(&wide, &doc, "e").x, 220.0);
    let hit = wide.node_at(111.0, 4.0).unwrap();
    let heading = doc.element_by_id("c").unwrap();
    assert!(std::iter::successors(Some(hit), |&id| doc.node(id).parent).any(|id| id == heading));
    let narrow = calculate(&doc, 190.0);
    assert_eq!(bounds(&narrow, &doc, "f").x, 0.0);
    assert_eq!(bounds(&narrow, &doc, "f").y, 100.0);
}

#[test]
fn stretched_flex_columns_keep_headings_and_expand_their_content() {
    let doc = parse(
        r#"<style>
          body { margin: 0 }
          main { display: flex; flex-wrap: wrap; height: 120px }
          section { display: flex; flex: 1; flex-direction: column }
          header { flex: 0 }
          article { flex: 1 0 auto }
        </style>
        <main><section><header id=title>Title</header><article id=body>Body</article></section></main>"#,
    );
    let page = calculate(&doc, 320.0);
    let title = bounds(&page, &doc, "title");
    assert!(title.height > 0.0);
    assert!((bounds(&page, &doc, "body").bottom() - 120.0).abs() < 0.01);
}

#[test]
fn infobox_link_receives_clicks_over_the_article_block() {
    let document = parse(
        r##"<style>
            body { margin: 0 }
            table { float: right; width: 100px; background: white }
            p { margin: 0; height: 100px; background: silver }
            a { display: block }
            header { display: flow-root; height: 5px }
        </style>
        <main><section><table><tr><td><a id="reference" href="#note">注釈</a></td></tr></table></section>
        <header id="heading">見出し</header><p id="article">本文</p>
        <p id="note">注釈の内容</p></main>"##,
    );
    let page = calculate(&document, 400.0);
    let link = bounds(&page, &document, "reference");
    let (x, y) = (link.x + 1.0, link.y + link.height / 2.0);
    assert_eq!(bounds(&page, &document, "heading").right(), 300.0);
    assert!(bounds(&page, &document, "article").contains(x, y));
    let hit = page.node_at(x, y).unwrap();
    assert!(
        std::iter::successors(Some(hit), |&node| document.node(node).parent)
            .any(|node| Some(node) == document.element_by_id("reference"))
    );
}

#[test]
fn nested_flex_navigation_has_room_for_sibling_links() {
    let document = parse(
        r#"<style>
            body { margin: 0; font-size: 10px }
            header, nav, ul { display: flex }
            header > div { flex: 1 }
            ul { padding: 0; margin: 0; list-style: none; gap: 4px }
        </style>
        <header><div></div><nav id="nav"><ul>
            <li id="first"><a href="/create">アカウント作成</a></li>
            <li id="last"><a href="/login">ログイン</a></li>
        </ul></nav></header>"#,
    );
    let page = calculate(&document, 200.0);
    let first = bounds(&page, &document, "first");
    let last = bounds(&page, &document, "last");
    assert_eq!(first.width, 35.0);
    assert_eq!(last.width, 20.0);
    assert_eq!(bounds(&page, &document, "nav").width, 59.0);
}

#[test]
fn generated_content_paints_without_becoming_a_dom_element() {
    let mut script = ScriptPage::parse(
        r#"<style>
            body { margin: 0 }
            #label { position: relative; display: flex; width: 100px }
            #text { display: block; height: 30px }
            #label::after {
                content: attr(data-label);
                position: absolute; right: 3px; bottom: 2px; width: 25px; height: 10px;
                pointer-events: none;
            }
        </style>
        <div id="label" data-label="More"><span id="text">Article</span></div>"#,
        Limits::default(),
    );
    assert_eq!(
        script
            .evaluate(
                r#"getComputedStyle(document.querySelector('#label'), '::after').content
                === '"More"' && document.querySelectorAll('#label span').length === 1"#
            )
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
    let document = script.document();
    let page = calculate(document, 300.0);
    let owner = document.element_by_id("label").unwrap();
    let underline = page
        .fragments()
        .find_map(|(rect, fragment)| {
            (fragment.node == Some(owner) && rect.width == 25.0 && rect.height == 10.0)
                .then_some(rect)
        })
        .unwrap();
    assert_eq!((underline.x, underline.y), (72.0, 18.0));
    assert!(!page.fragments().all(
        |(_, fragment)| !matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "More")
    ));
}

#[test]
fn pointer_events_propagate_to_text_until_reenabled_by_a_child() {
    let document = parse(
        r#"<style>
            body { margin: 0 }
            #article { height: 40px }
            #overlay { position: absolute; inset: 0; pointer-events: none }
            #close { display: block; width: 40px; height: 20px; pointer-events: auto }
        </style>
        <div id="article">Article</div><div id="overlay"><div id="close">Close</div></div>"#,
    );
    let page = calculate(&document, 300.0);
    let owner = |x, y| {
        let target = page.node_at(x, y).unwrap();
        if document.node(target).name().is_some() {
            target
        } else {
            document.node(target).parent.unwrap()
        }
    };
    assert_eq!(Some(owner(100.0, 8.0)), document.element_by_id("article"));
    assert_eq!(Some(owner(10.0, 8.0)), document.element_by_id("close"));
}

#[test]
fn resized_image_and_bottom_caption_both_fit_an_anonymous_table_cell() {
    let document = parse(
        r#"<style>
            body { margin: 0 }
            section { width: 120px }
            figure { display: table; margin: 0 auto; border-collapse: collapse }
            a { display: block }
            img { height: auto; max-width: calc(100% - 8px) }
            figcaption { display: table-caption; caption-side: bottom }
        </style>
        <section><figure id="figure"><figcaption id="caption">図</figcaption>
        <a href="/image"><img id="picture" width="400" height="200"></a></figure></section>"#,
    );
    let mut resources = hayate::resources::Resources::default();
    let picture = document.element_by_id("picture").unwrap();
    let image = hayate::resources::RasterImage::decode(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200">
        <rect width="400" height="200" fill="blue"/></svg>"#,
    )
    .unwrap();
    resources.images.insert(picture, std::sync::Arc::new(image));
    let page = hayate::layout::layout_with_resources(
        &document,
        &resources,
        Viewport {
            width: 160.0,
            height: 200.0,
        },
        &mut Metrics,
    );
    let image = bounds(&page, &document, "picture");
    assert_eq!((image.width, image.height), (112.0, 56.0));
    assert_eq!(bounds(&page, &document, "figure").width, 120.0);
    assert!(bounds(&page, &document, "caption").y >= image.bottom());
}

#[test]
fn wrapping_captions_do_not_widen_float_tables_to_the_full_line() {
    let document = parse(
        r#"<style>
            body { margin: 0 }
            figure { display: table; float: right; margin: 0; border-collapse: collapse }
            figcaption { display: table-caption; caption-side: bottom }
        </style>
        <figure id=figure><div style="width:100px;height:30px"></div>
          <figcaption id=caption>A long caption with several ordinary words</figcaption>
        </figure><p id=article>Article text begins beside the figure.</p>
        <figure id=wide><div style="width:20px"></div>
          <figcaption>UnbreakableCaption</figcaption>
        </figure>"#,
    );
    let page = calculate(&document, 240.0);
    let figure = bounds(&page, &document, "figure");
    assert_eq!((figure.x, figure.width), (140.0, 100.0));
    assert_eq!(bounds(&page, &document, "caption").width, figure.width);
    assert!(bounds(&page, &document, "article").y < figure.bottom());
    assert!(bounds(&page, &document, "wide").width > 20.0);
}

#[test]
fn percent_width_input_contributes_its_size_to_a_flex_wrapper() {
    let document = parse(
        r#"<style>
            form { display: flex; justify-content: center; gap: 4px }
            input { width: 100%; font-size: 16px }
        </style>
        <form><label id=wrapper><input id=search type=search size=30></label>
          <button>Search</button></form>"#,
    );
    let page = calculate(&document, 400.0);
    assert_eq!(bounds(&page, &document, "wrapper").width, 248.0);
    assert_eq!(bounds(&page, &document, "search").width, 248.0);
    let narrow_page = calculate(&document, 150.0);
    let search = bounds(&narrow_page, &document, "search");
    assert!(search.width > 30.0 && search.width < 150.0);
    assert!(search.right() <= 150.0);
}

#[test]
fn table_cells_share_tracks_and_rows_receive_remaining_height() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        table { width: 180px; height: 100px; border-collapse: collapse }
        td { padding: 0 }
        #fixed { width: 60px; height: 30px }
        </style>
        <table><tr><td id=fixed>A</td><td id=right>B</td></tr>
          <tr><td colspan=2 id=second>Second row</td></tr></table>
    "#,
    );
    let page = calculate(&document, 300.0);
    assert_eq!(
        bounds(&page, &document, "fixed"),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 60.0,
            height: 30.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "right"),
        Rect {
            x: 60.0,
            y: 0.0,
            width: 120.0,
            height: 30.0
        }
    );
    assert_eq!(
        bounds(&page, &document, "second"),
        Rect {
            x: 0.0,
            y: 30.0,
            width: 180.0,
            height: 70.0
        }
    );
}

#[test]
fn positioned_table_cell_panes_fill_the_rows_and_keep_links_hittable() {
    let document = parse(
        r#"
        <!doctype html>
        <style>
        html, body { margin: 0; height: 100%; overflow: hidden }
        table { width: 100%; height: 100%; border-collapse: collapse }
        #banner { height: 50px }
        td { padding: 0 }
        #menu { width: 80px }
        #menu, #article { position: relative }
        .pane { position: absolute; inset: 0; padding: 10px; overflow-y: auto }
        h1 { margin: 0 }
        .overflow { height: 200px }
        </style>
        <table><tr><td id=banner colspan=2>Banner</td></tr>
        <tr><td id=menu><div class=pane id=menu-pane><a href="/menu">Menu</a><div class=overflow></div></div></td>
        <td id=article><div class=pane id=article-pane><h1>Article</h1>
        <a id=link href="/example">Read more</a><div class=overflow></div></div></td></tr></table>
        "#,
    );
    let page = calculate(&document, 320.0);
    assert_eq!(bounds(&page, &document, "banner").height, 50.0);
    for (cell, pane) in [("menu", "menu-pane"), ("article", "article-pane")] {
        let cell = bounds(&page, &document, cell);
        assert_eq!(cell.height, 150.0);
        assert_eq!(bounds(&page, &document, pane), cell);
    }
    let link = document.element_by_id("link").unwrap();
    let text = document.node(link).children[0];
    let label = page
        .fragments()
        .find(|(_, fragment)| fragment.node == Some(text))
        .map(|(rect, _)| rect)
        .unwrap();
    let hit = page.node_at(label.x + 2.0, label.y + 2.0).unwrap();
    assert!(
        std::iter::successors(Some(hit), |&node| document.node(node).parent)
            .any(|node| node == link)
    );
}

#[test]
fn positioned_rowspan_uses_the_padding_box_of_the_full_cell() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        table { width: 240px; border-spacing: 4px 6px }
        tr { height: 50px }
        td { padding: 0 }
        #cell { width: 100px; position: relative; padding: 8px; border: 2px solid }
        #pane { position: absolute; inset: 10% 0 }
        #auto-insets { position: absolute; width: 12px; height: 10px }
        </style>
        <table><tr><td id=cell rowspan=2><div id=pane></div>
        <div id=auto-insets></div></td><td>A</td></tr>
        <tr><td>B</td></tr></table>
        "#,
    );
    let page = calculate(&document, 320.0);
    let cell = bounds(&page, &document, "cell");
    let pane = bounds(&page, &document, "pane");
    assert_eq!(cell.height, 106.0);
    assert_eq!(pane.x, cell.x + 2.0);
    assert_eq!(pane.width, cell.width - 4.0);
    assert!((pane.y - (cell.y + 2.0 + 102.0 * 0.10)).abs() < 1e-6);
    assert!((pane.height - 102.0 * 0.80).abs() < 1e-6);
    let auto_insets = bounds(&page, &document, "auto-insets");
    assert_eq!(
        (auto_insets.x, auto_insets.y),
        (cell.x + 10.0, cell.y + 10.0)
    );
}

#[test]
fn a_table_cell_height_is_a_minimum_for_its_inline_contents() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        table { border-collapse: collapse; width: 200px }
        td { padding: 0 }
        #header { position: relative; height: 12px; line-height: 24px }
        #cover { position: absolute; inset: 0; pointer-events: none }
        </style>
        <table><tr><td id=header><button id=button>Play</button> Track title<div id=cover></div></td></tr>
        <tr><td id=body>Contents</td></tr></table>
    "#,
    );
    let page = calculate(&document, 200.0);
    let header = bounds(&page, &document, "header");
    let button = bounds(&page, &document, "button");
    let text_bottom = page
        .fragments()
        .find_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(paint) if paint.text == "title" => Some(rect.bottom()),
            _ => None,
        })
        .unwrap();
    assert!(header.height > 12.0);
    assert!(button.bottom() <= header.bottom());
    assert!(text_bottom <= header.bottom());
    assert_eq!(bounds(&page, &document, "cover"), header);
    assert_eq!(bounds(&page, &document, "body").y, header.bottom());
}

#[test]
fn legacy_block_alignment_respects_auto_margins_cascade_table_boundaries_and_direction() {
    let document = parse(
        r#"<!doctype html>
        <style>body{margin:0}article,table{width:100px;height:10px}
          table{border-spacing:0}td{padding:0}td article{width:20px}</style>
        <center>
            <article id=plain></article>
            <article id=margins style="margin:0 10px 0 40px"></article>
            <article id=automatic style="margin-left:auto"></article>
            <section><article id=nested></article></section>
            <table id=grid><tr><td><article id=cell></article></td></tr></table>
        </center>
        <div align=right><article id=right></article>
           <article id=margin style="margin-right:10px"></article>
           <article id=auto style="margin-right:auto"></article></div>
        <div align=middle><article id=middle></article></div>
        <div align=center style="text-align:left"><article id=overridden></article></div>
        <div style="text-align:center"><article id=normal></article></div>
        <section style="text-align:-webkit-center"><article id=vendor></article></section>
        <table><tr><td align=right><article id=aligned-cell></article></td></tr></table>
        <div dir=rtl><article id=rtl></article><article id=wide style="width:440px"></article></div>
    "#,
    );
    let page = calculate(&document, 400.);
    for (id, x) in [
        ("plain", 150.),
        ("margins", 165.),
        ("automatic", 300.),
        ("nested", 150.),
        ("grid", 150.),
        ("cell", 150.),
        ("right", 300.),
        ("margin", 290.),
        ("auto", 0.),
        ("middle", 150.),
        ("overridden", 0.),
        ("normal", 0.),
        ("vendor", 150.),
        ("aligned-cell", 80.),
        ("rtl", 300.),
        ("wide", -40.),
    ] {
        assert_eq!(bounds(&page, &document, id).x, x, "{id}");
    }
}

#[test]
fn legacy_image_align_floats_and_can_be_overridden_by_css() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        h1 { margin: 0 }
        #inline { float: none }
        </style>
        <section><a href="/portrait"><img id=portrait width=60 height=100 align=RIGHT></a>
        <h1 id=heading>Heading</h1></section>
        <section style="clear:both"><img id=inline width=60 height=30 align=right></section>
    "#,
    );
    let page = calculate(&document, 240.0);
    let portrait = bounds(&page, &document, "portrait");
    let heading = bounds(&page, &document, "heading");
    assert_eq!(portrait.right(), 240.0);
    assert_eq!(heading.y, portrait.y);
    assert_eq!(bounds(&page, &document, "inline").x, 0.0);
}

#[test]
fn ruby_centers_each_reading_above_its_base_without_fallback_punctuation() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; font-size: 20px }
        p { margin: 0; text-align: center }
        </style>
        <p>前<ruby>東<rp>(</rp><rt>とう</rt><rp>)</rp>京<rt>きょう</rt></ruby>後</p>
    "#,
    );
    let page = calculate(&document, 240.0);
    let text = |value: &str| {
        page.fragments()
            .find_map(|(rect, fragment)| match &fragment.kind {
                FragmentKind::Text(paint) if paint.text == value => Some((rect, paint)),
                _ => None,
            })
    };
    let (before, lead) = text("前").unwrap();
    let (after, tail) = text("後").unwrap();
    for (base, reading) in [("東", "とう"), ("京", "きょう")] {
        let (base, base_paint) = text(base).unwrap();
        let (reading, reading_paint) = text(reading).unwrap();
        assert_eq!(reading_paint.font.size, base_paint.font.size / 2.0);
        assert_eq!(reading.bottom(), base.y);
        assert_eq!(reading.x + reading.width / 2.0, base.x + base.width / 2.0);
        assert_eq!(base.y + base_paint.baseline, before.y + lead.baseline);
    }
    assert_eq!(after.y + tail.baseline, before.y + lead.baseline);
    assert!(before.right() <= text("東").unwrap().0.x);
    assert!(text("京").unwrap().0.right() <= after.x);
    assert!(text("(").is_none());
    assert!(text(")").is_none());
}

#[test]
fn the_japanese_default_font_keeps_a_gothic_fallback_and_respects_author_fonts() {
    for (language, uses_japanese_fallback) in [("ja-JP", true), ("en", false)] {
        let document = parse(&format!(
            r#"<!doctype html><html lang="{language}"><p>既定</p>
               <p style="font-family: serif">明朝</p><pre>コード</pre>"#
        ));
        let page = calculate(&document, 240.0);
        let family = |label: &str| {
            page.fragments()
                .find_map(|(_, fragment)| match &fragment.kind {
                    FragmentKind::Text(paint) if paint.text == label => Some(&paint.font.family),
                    _ => None,
                })
                .unwrap()
        };
        let default = family("既定");
        assert_eq!(default.contains("Noto Sans JP"), uses_japanese_fallback);
        if uses_japanese_fallback {
            assert!(default.starts_with("Times New Roman"));
        }
        assert_eq!(family("明朝"), "serif");
        assert_eq!(family("コード"), "monospace");
    }
}

#[test]
fn balanced_headings_keep_alignment_inline_styles_and_forced_breaks() {
    let doc = parse(
        r#"<!doctype html>
        <style>body{margin:0;font:16px/20px serif}
          main{width:160px;text-align:center;text-wrap:balance}
          aside{width:160px;text-wrap:pretty}
          footer{width:160px;text-wrap:nowrap balance}
        </style>
        <main id=title>123 567 <strong>901 345</strong> 789 123<br>ABC DEF GHI JKL MNO PQR</main>
        <aside id=pretty>123 567 901 345 789 123</aside>
        <footer id=unwrapped>123 567 901 345 789 123</footer>"#,
    );
    let page = calculate(&doc, 240.);
    assert_eq!(bounds(&page, &doc, "title").height, 80.);
    assert_eq!(bounds(&page, &doc, "pretty").height, 40.);
    assert_eq!(bounds(&page, &doc, "unwrapped").height, 20.);
    let mut lines = std::collections::BTreeMap::<i32, (f64, String)>::new();
    for (rect, fragment) in page.fragments() {
        if let FragmentKind::Text(text) = &fragment.kind {
            let line = lines
                .entry(rect.y as i32)
                .or_insert((rect.x, String::new()));
            line.1.push_str(&text.text);
        }
    }
    let rows: Vec<_> = lines
        .values()
        .map(|(x, line)| (*x, line.as_str()))
        .collect();
    assert_eq!(
        &rows[..4],
        &[
            (36., "123 567 901"),
            (36., "345 789 123"),
            (36., "ABC DEF GHI"),
            (36., "JKL MNO PQR")
        ]
    );
    assert!(rows[5].1.len() > 3);
    assert_eq!(rows[6].1, "123 567 901 345 789 123");
}

#[test]
fn min_content_and_actual_wrap_follow_the_same_cjk_break_rules() {
    let doc = parse(
        r#"<!doctype html><style>body{margin:0}
        section {display:grid;grid-template-columns:min-content}
        div {word-break:keep-all}
        article {width:32px;line-break:anywhere}
    </style><section><div id=keep>東京都市</div><div id=next>東京</div></section>
    <article id=latin>ab cdEFG</article>"#,
    );
    let page = calculate(&doc, 120.);
    assert_eq!(bounds(&page, &doc, "keep").width, 32.);
    assert_eq!(bounds(&page, &doc, "keep").height, 16.);
    assert_eq!(bounds(&page, &doc, "latin").height, 32.);
}

#[test]
fn overflow_wrapping_preserves_graphemes_and_controls_intrinsic_width() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; }
        .sample { width: 32px; }
        #alias { word-wrap: break-word; }
        #nowrap { white-space: nowrap; overflow-wrap: anywhere; }
        .grid { display: grid; width: 32px; grid-template-columns: min-content; }
        #regular { overflow-wrap: break-word; }
        #anywhere { overflow-wrap: anywhere; }
        #legacy { word-break: break-word; }
        </style>
        <div class=sample id=alias>ééééé</div>
        <div class=sample id=nowrap>abcdefghijkl</div>
        <div class=grid><div id=regular>abcdefgh</div></div>
        <div class=grid><div id=anywhere>abcdefgh</div></div>
        <div class=grid><div id=legacy>abcdefgh</div></div>
        "#,
    );
    let page = calculate(&document, 200.0);
    let alias = bounds(&page, &document, "alias");
    let runs: Vec<_> = page
        .fragments()
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(text) if rect.y < alias.bottom() => Some(text.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(runs, ["éé", "éé", "é"]);
    assert_eq!(alias.height, 48.0);
    assert_eq!(bounds(&page, &document, "nowrap").height, 16.0);
    assert_eq!(bounds(&page, &document, "regular").width, 64.0);
    assert_eq!(bounds(&page, &document, "anywhere").width, 8.0);
    assert_eq!(bounds(&page, &document, "legacy").width, 8.0);
}

#[test]
fn checkbox_dropdown_uses_live_state_and_the_height_of_its_trigger() {
    let mut page = ScriptPage::parse(
        r#"
        <style>
        body { margin: 0 }
        #dropdown { position: relative; width: 150px; }
        #toggle { position: absolute; top: 0; left: 0; width: 100%; height: 100%; opacity: 0; z-index: 1; }
        #label { display: block; height: 32px; }
        #menu { position: absolute; top: 100%; left: 0; width: 150px; height: 40px; display: none; z-index: 50; }
        #below { height: 40px; background: white; }
        #toggle:is(:checked) ~ #menu { display: block; }
        </style>
        <header><div id=dropdown><input type=checkbox id=toggle><label id=label for=toggle>Actions</label>
        <div id=menu><a id=link href="/choice">Languages</a></div></div></header>
        <div id=below>Ordinary content</div>
        <select id=options><option id=first>One</option><option id=second>Two</option></select>
        "#,
        Limits::default(),
    );
    let viewport = Viewport {
        width: 400.0,
        height: 600.0,
    };
    let toggle = page.document().element_by_id("toggle").unwrap();
    let menu = page.document().element_by_id("menu").unwrap();
    let closed = page.layout(viewport, &mut Metrics);
    assert_eq!(closed.box_rect(toggle).unwrap().height, 32.0);
    assert_eq!(closed.node_at(110.0, 28.0), Some(toggle));
    assert!(closed.box_rect(menu).is_none());
    assert_eq!(
        page.evaluate(
            r#"
            let toggle = document.querySelector('#toggle');
            let options = document.querySelector('#options');
            let defaultOption = options.querySelector(':checked').id === 'first';
            options.selectedIndex = 1;
            document.querySelector('#label').click();
            defaultOption && options.querySelector(':checked').id === 'second' &&
            toggle.matches(':checked') && !toggle.hasAttribute('checked') &&
            getComputedStyle(document.querySelector('#menu')).display === 'block';
            "#
        )
        .unwrap(),
        hayate::js::Value::Boolean(true)
    );
    let opened = page.layout(viewport, &mut Metrics);
    assert_eq!(opened.box_rect(menu).unwrap().y, 32.0);
    assert_eq!(opened.node_at(120.0, 45.0), Some(menu));
    let hit = opened.node_at(12.0, 40.0).unwrap();
    assert_eq!(
        page.document().node(hit).parent,
        page.document().element_by_id("link")
    );
    page.evaluate("toggle.checked = false;").unwrap();
    assert!(page.layout(viewport, &mut Metrics).box_rect(menu).is_none());
}

#[test]
fn intrinsic_grid_width_and_word_break_keep_adjacent_columns_inside_the_box() {
    let document = parse(
        r#"
        <style>
            body { margin: 0; font-size: 16px }
            main { display: grid; width: 150px; gap: 10px;
                   grid-template-columns: minmax(0, 140px) min-content; }
            #side { width: 60px }
            #text { word-break: break-all }
            #max { width: max-content; max-width: 120px }
            #min { width: min-content }
            #fit { width: fit-content }
        </style>
        <main><div id=text>abcdefghijklmnopqrstuvwxyz</div><aside id=side>Side</aside></main>
        <section style="width:100px">
          <div id=max>One two three four five</div>
          <div id=min>One two three four five</div>
          <div id=fit>One two three four five</div>
        </section>
    "#,
    );
    let page = calculate(&document, 200.0);
    let text = bounds(&page, &document, "text");
    assert_eq!(text.width, 80.0);
    assert_eq!(bounds(&page, &document, "side").right(), 150.0);
    let owner = document.element_by_id("text").unwrap();
    let lines = page
        .fragments()
        .filter(|(_, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(_))
                && fragment
                    .node
                    .is_some_and(|node| document.node(node).parent == Some(owner))
        })
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|(rect, _)| rect.right() <= text.right()));
    assert_eq!(bounds(&page, &document, "max").width, 120.0);
    assert_eq!(bounds(&page, &document, "min").width, 40.0);
    assert_eq!(bounds(&page, &document, "fit").width, 100.0);
}

#[test]
fn list_style_controls_markers_without_removing_list_items() {
    let document = parse(
        r#"
        <style>
        ul { list-style: none; }
        ol { list-style: upper-roman inside; }
        li:last-child { list-style-type: square; }
        </style>
        <ul><li id=hiddenMarker>Overview</li><li>References</li></ul>
        <ol reversed start=8><li id=first>First</li><li value=4>Second</li><li>Third</li><li>Fourth</li></ol>
        "#,
    );
    let page = calculate(&document, 400.0);
    let markers: Vec<_> = page
        .fragments()
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(text)
                if text.text.trim().ends_with('.') || text.text.trim() == "▪" =>
            {
                Some((rect, text.text.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        markers
            .iter()
            .map(|(_, text)| text.trim())
            .collect::<Vec<_>>(),
        ["▪", "VIII.", "IV.", "III.", "▪"]
    );
    assert_eq!(markers[1].0.x, bounds(&page, &document, "first").x);
    assert!(bounds(&page, &document, "hiddenMarker").height > 0.0);
}

#[test]
fn mixed_percentage_math_resolves_on_physical_and_logical_padding() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; }
        #shell { padding-inline: clamp(14px, 3.5%, 32px); }
        #section { padding: max(5px, 2%) 0 0; }
        #content { padding-left: min(100px, 10% + 4px); height: 20px; }
        </style>
        <div id=shell><div id=section><div id=content><div id=text>Title</div></div></div></div>
    "#,
    );
    for (viewport, inset) in [(300.0, 14.0), (800.0, 28.0), (1000.0, 32.0)] {
        let page = calculate(&document, viewport);
        let width = viewport - 2.0 * inset;
        let content_y = bounds(&page, &document, "content").y;
        let text_x = bounds(&page, &document, "text").x;
        assert!((bounds(&page, &document, "section").x - inset).abs() < 0.001);
        assert!((content_y - width * 0.02).abs() < 0.001);
        assert!((text_x - inset - (width * 0.10 + 4.0).min(100.0)).abs() < 0.001);
    }
}

#[test]
fn responsive_grid_auto_fit_resolves_calculated_track_minimum() {
    let document = parse(
        r#"
        <style>
        body { margin: 0; }
        main { display: grid; gap: 12px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 18rem), 1fr)); }
        main div { height: 24px; }
        </style>
        <main><div id=one></div><div id=two></div><div></div></main>
    "#,
    );
    let wide = calculate(&document, 872.0);
    assert_eq!(bounds(&wide, &document, "one").width, 430.0);
    assert_eq!(bounds(&wide, &document, "two").x, 442.0);
    let narrow = calculate(&document, 240.0);
    assert_eq!(bounds(&narrow, &document, "one").width, 240.0);
    assert_eq!(bounds(&narrow, &document, "two").y, 36.0);
}

#[test]
fn disclosure_marker_respects_author_styles() {
    let document = parse(
        r#"
        <style>
        .flex summary { display: flex; list-style: none; }
        .flex summary::after { content: "＋"; }
        .hidden summary::marker { display: none; }
        .webkit summary::-webkit-details-marker { display: none; }
        .empty summary::marker { content: none; }
        .custom summary::marker { content: "◆"; }
        </style>
        <details><summary>Closed</summary><p>Hidden text</p></details>
        <details open><summary>Open</summary><p>Visible text</p></details>
        <details class=flex><summary>Settings</summary></details>
        <details class=hidden><summary>Hidden</summary></details>
        <details class=webkit><summary>Legacy</summary></details>
        <details class=empty><summary>Empty</summary></details>
        <details class=custom><summary>Custom</summary></details>
    "#,
    );
    let page = calculate(&document, 400.0);
    let markers: Vec<_> = page
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(paint) if matches!(paint.text.trim(), "▸" | "▾" | "＋" | "◆") => {
                Some(paint.text.trim())
            }
            _ => None,
        })
        .collect();
    assert_eq!(markers, ["▸", "▾", "＋", "◆"]);
}

#[test]
fn supports_rules_follow_cascade_order_and_match_the_javascript_api() {
    let mut page = ScriptPage::parse(
        r##"
        <style>
            #box { width: 10px; height: 10px }
            @supports (display: flex) and (row-gap: 4px) { #box { width: 40px } }
            @supports (display: impossible) or selector(:is(.box, :unsupported)) {
                #box { width: 999px }
            }
            @supports (display: grid) and (height: 1px) or (width: 1px) {
                #box { width: 999px }
            }
            @supports not (width: -2px) {
                @media (min-width: 300px) {
                    @supports selector(.box:is(div, p)) { #box { height: 25px } }
                }
            }
            @supports ((--a: red) and (color: var(--a))) or (fake-property: initial) {
                #box { width: 44px }
            }
        </style>
        <div class=box id=box></div>
        <a id=linked href="/next">link</a><a id=plain>unlinked</a>
        "##,
        Limits::default(),
    );
    assert_eq!(
        bounds(&calculate(page.document(), 500.0), page.document(), "box").width,
        44.0
    );
    assert_eq!(
        bounds(&calculate(page.document(), 500.0), page.document(), "box").height,
        25.0
    );
    assert_eq!(
        bounds(&calculate(page.document(), 250.0), page.document(), "box").height,
        10.0
    );
    assert_eq!(
        page.evaluate(
            r#"
        CSS.supports('DISPLAY', 'flex') &&
        CSS.supports('display: grid') &&
        CSS.supports('(display: flex !important)') &&
        CSS.supports('(--example: test)') &&
        CSS.supports('not future-feature()') &&
        CSS.supports('selector(.box:is(div, p))') &&
        CSS.supports('selector(a:link.class#ident)') &&
        document.querySelector('a:any-link').id === 'linked' &&
        document.querySelector('#plain:link') === null &&
        !CSS.supports('selector(.box:is(div, :unsupported))') &&
        !CSS.supports('selector(div, p)') &&
        !CSS.supports('display', 'flex !important') &&
        !CSS.supports(' width', '1px') &&
        !CSS.supports('unknown', 'initial') &&
        !CSS.supports('width', 'var(wrong)') &&
        !CSS.supports('height', '-20px') &&
        !CSS.supports('(display:flex') &&
        !CSS.supports('(display: flex) and (height: 2px) or (width: 2px)');
    "#
        )
        .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn cascade_layers_sort_nested_rules_before_implicit_rules_and_reverse_important_order() {
    let document = parse(
        r##"
      <style>
        @layer reset, theme;
        @layer theme {
          @layer helpers { #nested { width: 50px } }
          #nested { width: 60px }
          .box { width: 70px; height: 40px !important }
          #nested-important { width: 60px !important }
          @layer helpers { #nested-important { width: 50px !important } }
        }
        @layer reset {
          #example { width: 20px; height: 20px !important }
        }
        #unlayered { width: 100px; height: 90px !important }
        @layer { #unlayered { width: 11px; height: 15px !important } }
        @layer { #anonymous { width: 23px } }
        @layer { #anonymous { width: 27px } }
        @layer framework.components.buttons { #dotted { width: 42px } }
        @layer framework { @layer components { @layer buttons { #dotted { width: 55px } } } }
        @supports (display: unsupported) { @layer skipped { #conditional { width: 2px } } }
        @layer conditional, skipped;
        @layer conditional { #conditional { width: 33px } }
        @layer skipped { #conditional { width: 43px } }
      </style>
      <div id=example class=box></div><div id=nested></div><div id=nested-important></div>
      <div id=unlayered style="height:120px !important"></div>
      <div id=anonymous></div><div id=dotted></div><div id=conditional></div>
    "##,
    );
    let page = calculate(&document, 500.0);
    let rect = |id| bounds(&page, &document, id);
    assert_eq!(rect("example").width, 70.0);
    assert_eq!(rect("example").height, 20.0);
    assert_eq!(rect("nested").width, 60.0);
    assert_eq!(rect("nested-important").width, 50.0);
    assert_eq!(rect("unlayered").width, 100.0);
    assert_eq!(rect("unlayered").height, 120.0);
    assert_eq!(rect("anonymous").width, 27.0);
    assert_eq!(rect("dotted").width, 55.0);
    assert_eq!(rect("conditional").width, 43.0);
}

#[test]
fn rolling_back_layers_restores_longhands_variables_and_inline_fallbacks() {
    let document = parse(
        r##"
      <style>
        @layer base, overrides, final;
        @layer base {
          #box { padding: 3px 5px; --width: 20px; width: var(--width) }
          #important { width: 21px }
          #inline, #only-inline { width: 22px }
          #inline { width: 37px !important }
          #reset { width: 38px; color: green; font-size: 27px }
        }
        @layer overrides {
          #box { padding: 7px; --width: 70px }
          #box { padding-right: revert-layer; --width: revert-layer }
          #important { width: 70px }
          #important { width: revert-layer !important }
          #reset { width: 1px; color: red; font-size: 30px; all: revert-layer; --kept: 14px }
        }
        @layer final {
          #box { padding-left: revert-layer }
          #important { width: 77px !important }
          #reset { padding: var(--kept) }
        }
        #reset { all: orange }
      </style>
      <div id=box></div><div id=important></div>
      <div id=inline style="width: 87px; width: revert-layer !important"></div>
      <div id=only-inline style="width: 88px; width: revert-layer !important"></div>
      <div id=reset></div>
    "##,
    );
    let viewport = Viewport {
        width: 500.0,
        height: 200.0,
    };
    let cascade = hayate::css::Cascade::for_viewport(&document, viewport);
    let style = |id| {
        cascade.computed(
            &document,
            document.element_by_id(id).unwrap(),
            &hayate::css::ComputedStyle::default(),
            16.0,
            viewport,
        )
    };
    let hayate::css::Size::Length(width) = style("box").width else {
        panic!("expected a length")
    };
    assert_eq!(width.resolve(500.0), 20.0);
    assert_eq!(
        style("box").padding.map(|part| part.resolve(500.0)),
        [Some(7.0), Some(5.0), Some(7.0), Some(7.0)]
    );
    let page = calculate(&document, 500.0);
    for (id, width) in [
        ("important", 21.0),
        ("inline", 37.0),
        ("only-inline", 22.0),
        ("reset", 66.0),
    ] {
        assert_eq!(bounds(&page, &document, id).width, width, "{id}");
    }
    assert_eq!(style("reset").font.size, 27.0);
    assert_eq!(style("reset").color, Color(0, 128, 0, 255));
}

#[test]
fn revert_restores_user_agent_values_and_feature_queries_accept_reset_keywords() {
    let page = ScriptPage::parse(
        r##"
      <style>
        #container { width: 100px; background: red; }
        #reset { display: inline; display: revert-layer; height: 100px; background: green; }
        #origin { display: inline; display: revert; height: 100px; }
      </style>
      <div id=container><div id=reset></div><div id=origin></div></div>
    "##,
        Limits::default(),
    );
    let rendered = calculate(page.document(), 500.0);
    assert_eq!(bounds(&rendered, page.document(), "reset").width, 100.0);
    assert_eq!(bounds(&rendered, page.document(), "origin").width, 100.0);
    let mut page = page;
    assert_eq!(
        page.evaluate(
            r#"
        CSS.supports('all', 'revert-layer') && CSS.supports('display', 'revert') &&
        CSS.supports('--color', 'revert-layer') && !CSS.supports('all', 'red') &&
        !CSS.supports('unknown', 'revert-layer')
    "#
        )
        .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn absolute_percent_insets_use_the_initial_containing_block_under_static_ancestors() {
    let document = parse(
        "<!doctype html><style>body{margin:0} #target{position:absolute;top:50%;height:20px;width:50px}</style><main><div id=target></div></main>",
    );
    let page = calculate(&document, 400.0);
    assert_eq!(bounds(&page, &document, "target").y, 100.0);
}

#[test]
fn indexed_selectors_preserve_groups_specificity_and_source_order() {
    let document = parse(
        r#"
        <!doctype html><style>
        [data-match], p, .preserve { width:25px }
        main .preserve { width:50px }
        #target, main .one.tWo { width:100px }
        #target, section { width:120px }
        </style><main><p id="target" data-match class="preserve one tWo"></p><i id="other" data-match></i></main>
        "#,
    );
    let page = calculate(&document, 400.0);
    assert_eq!(bounds(&page, &document, "target").width, 120.0);
    let declarations = hayate::css::Cascade::from_document(&document)
        .declarations(&document, document.element_by_id("other").unwrap());
    assert!(declarations.contains_key("width"));
}

#[test]
fn automatic_submit_width_reserves_room_for_its_label() {
    let document = parse("<!doctype html><input id=submit type=submit value='Long search label'>");
    let page = calculate(&document, 400.0);
    // Buttons use 13.3333px text, half as wide as high in this measurer.
    assert!(bounds(&page, &document, "submit").width >= 17.0 * 6.66);
}

#[test]
fn font_shorthand_sets_and_resets_longhands() {
    let document = parse(
        r#"
      <style>
        #a { font-size: 30px; font-family: serif; font-weight: 700; line-height: 3 }
        #a { font: 13px/1.4 monospace }
        #b { font: italic 700 20px "DejaVu Serif" }
        #c { font: normal 12px serif }
      </style>
      <div id=a></div><div id=b></div><div id=c></div>
    "#,
    );
    let viewport = Viewport {
        width: 500.0,
        height: 200.0,
    };
    let cascade = hayate::css::Cascade::for_viewport(&document, viewport);
    let style = |id| {
        cascade.computed(
            &document,
            document.element_by_id(id).unwrap(),
            &hayate::css::ComputedStyle::default(),
            16.0,
            viewport,
        )
    };
    let a = style("a");
    assert_eq!(a.font.size, 13.0);
    assert_eq!(a.font.family, "monospace");
    assert_eq!(a.font.weight, 400);
    assert_eq!(a.line_height, hayate::css::LineHeight::Factor(1.4));
    let b = style("b");
    assert_eq!(b.font.size, 20.0);
    assert_eq!(b.font.family, "DejaVu Serif");
    assert_eq!(b.font.weight, 700);
}

#[test]
fn visual_properties_reach_computed_style_and_paint() {
    let document = parse(
        r##"
        <style>
          body { margin: 0 }
          #a { width: 100px; height: 50px; opacity: 0.5; border-radius: 12px 4px;
               background: linear-gradient(90deg, #f00, #00f) }
          #b { width: 40px; height: 40px; object-fit: cover }
        </style>
        <div id=a></div><img id=b src="x.png">
    "##,
    );
    let viewport = Viewport {
        width: 400.0,
        height: 200.0,
    };
    let cascade = hayate::css::Cascade::for_viewport(&document, viewport);
    let style = |id: &str| {
        cascade.computed(
            &document,
            document.element_by_id(id).unwrap(),
            &hayate::css::ComputedStyle::default(),
            16.0,
            viewport,
        )
    };
    let a = style("a");
    assert_eq!(a.opacity, 0.5);
    assert_eq!(
        a.radius,
        [12.0, 4.0, 12.0, 4.0].map(|px| [hayate::css::Length::px(px); 2])
    );
    let gradient = a.background_image.as_ref().unwrap();
    assert_eq!(gradient.angle, 90.0);
    assert_eq!(gradient.stops[0], (0.0, Color(255, 0, 0, 255)));
    assert_eq!(gradient.stops[1], (1.0, Color(0, 0, 255, 255)));
    assert_eq!(style("b").object_fit, hayate::css::ObjectFit::Cover);

    let page = calculate(&document, 400.0);
    let paint = page
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Box(paint) if paint.opacity < 1.0 => Some(paint),
            _ => None,
        })
        .unwrap();
    assert!(paint.gradient.is_some());
    assert_eq!(paint.radius, a.radius);
}

#[test]
fn elliptical_border_radii_cascade_and_serialize_per_corner() {
    let mut script = ScriptPage::parse(
        r#"
        <style>
        .shape { border-radius: 30% 8px 6px / 10px 20%; border-top-right-radius: 12px }
        .shape { border-bottom-left-radius: -1px; border-bottom-right-radius: initial }
        .child { border-top-left-radius: inherit }
        </style>
        <div class="shape"><div class="child"></div></div>
    "#,
        Limits::default(),
    );
    script
        .evaluate(
            r#"
        const shape = getComputedStyle(document.querySelector(".shape"));
        const child = getComputedStyle(document.querySelector(".child"));
        const expected = [
            ["border-radius", "30% 12px 0px 8px / 10px 12px 0px 20%"],
            ["border-top-left-radius", "30% 10px"],
            ["border-top-right-radius", "12px"],
            ["border-bottom-right-radius", "0px"],
            ["border-bottom-left-radius", "8px 20%"]
        ];
        for (const [name, value] of expected) {
            if (shape.getPropertyValue(name) !== value)
                throw new Error(name + ": " + shape.getPropertyValue(name));
        }
        if (child.borderTopLeftRadius !== "30% 10px")
            throw new Error("The longhand did not inherit");
    "#,
        )
        .unwrap();
}

#[test]
fn text_transform_changes_rendered_text() {
    let document = parse(
        r#"<style>body { margin: 0 } p { margin: 0 }</style>
        <p style="text-transform: uppercase">hello</p>
        <p style="text-transform: capitalize">hello</p>
        <p style="text-transform: lowercase">WORLD</p>"#,
    );
    let page = calculate(&document, 300.0);
    let text = page
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(text.contains("HELLO"), "{text}");
    assert!(text.contains("Hello"), "{text}");
    assert!(text.contains("world"), "{text}");
}

#[test]
fn transforms_shadow_and_aspect_ratio_reach_layout_and_hit_testing() {
    let document = parse(
        r#"<style>
          body { margin: 0 }
          .moved { width: 50px; height: 50px; transform: translate(60px, 10px) }
          .ratio { width: 160px; aspect-ratio: 16 / 9 }
          .shadow { width: 80px; height: 30px;
                    box-shadow: 0 4px 12px rgba(0, 0, 0, .4), 2px 1px 3px 1px red }
        </style>
        <div id=a class=moved></div>
        <div id=b class=ratio></div>
        <div id=c class=shadow></div>"#,
    );
    let page = calculate(&document, 300.0);
    let a = document.element_by_id("a").unwrap();
    assert_eq!(page.node_at(70.0, 20.0), Some(a));
    assert_ne!(page.node_at(10.0, 10.0), Some(a));
    let b = document.element_by_id("b").unwrap();
    assert_eq!(page.box_rect(b).unwrap().height, 90.0);
    let shadows = page
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Box(paint) if !paint.shadows.is_empty() => Some(&paint.shadows),
            _ => None,
        })
        .unwrap();
    assert_eq!(shadows.len(), 2);
    assert_eq!(shadows[0].blur, 12.0);
    assert_eq!(shadows[0].offset[1], hayate::css::Length::px(4.0));
    assert_eq!(shadows[1].spread, 1.0);
    assert_eq!(shadows[1].color, Color(255, 0, 0, 255));
}

#[test]
fn a_skip_link_clipped_until_focus_is_painted_and_hit_only_when_focused() {
    let mut page = ScriptPage::parse(
        r##"
        <style>
        body { margin: 0; }
        a { position: absolute; width: 100px; height: 32px; background: #0050c0; }
        a:not(:focus) { clip: rect(1px, 1px, 1px, 1px); }
        </style>
        <a id=skip href="#main">Skip to content</a><main id=main>Article</main>
        "##,
        Limits::default(),
    );
    let viewport = Viewport {
        width: 300.0,
        height: 150.0,
    };
    let skip = page.document().element_by_id("skip").unwrap();
    assert_ne!(
        page.layout(viewport, &mut Metrics).node_at(90.0, 25.0),
        Some(skip)
    );
    assert_eq!(
        page.evaluate("let a = document.querySelector('#skip'); a.focus(); document.activeElement === a && document.body.matches(':focus-within');").unwrap(),
        hayate::js::Value::Boolean(true)
    );
    assert_eq!(
        page.layout(viewport, &mut Metrics).node_at(90.0, 25.0),
        Some(skip)
    );
    page.evaluate("a.blur();").unwrap();
    assert_ne!(
        page.layout(viewport, &mut Metrics).node_at(90.0, 25.0),
        Some(skip)
    );
}

#[test]
fn isolated_negative_layers_and_filled_animations_keep_controls_visible() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { display: flex; position: relative; isolation: isolate; height: 100px;
               inline-size: min(100% - 20px, 180px); margin-inline: auto }
        #background { position: absolute; inset: 0; z-index: -1; background: blue }
        #search { width: 60px; height: 30px; opacity: 0; animation: appear .2s ease forwards }
        @keyframes appear { from { opacity: 0 } to { opacity: 1 } }
        </style>
        <main id=main><button id=search>Search</button><div id=background></div></main>
        <dialog id=dialog>Closed dialog</dialog>
        <details><summary>Summary</summary><p id=hidden>Hidden details</p></details>
    "#,
    );
    let page = calculate(&document, 160.0);
    assert_eq!(bounds(&page, &document, "main").x, 10.0);
    assert_eq!(bounds(&page, &document, "main").width, 140.0);
    let search = document.element_by_id("search").unwrap();
    assert_eq!(page.node_at(13.0, 20.0), Some(search));
    let opacity = page
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Box(paint) if fragment.node == Some(search) => Some(paint.opacity),
            _ => None,
        });
    assert_eq!(opacity, Some(1.0));
    assert!(
        page.box_rect(document.element_by_id("dialog").unwrap())
            .is_none()
    );
    assert!(
        page.box_rect(document.element_by_id("hidden").unwrap())
            .is_none()
    );
}

#[test]
fn named_size_queries_follow_the_container_content_box() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        .shell { container: cards / inline-size; width: 60%; padding: 12px }
        .inner { container-type: inline-size; width: 50% }
        #item { width: 20px; height: 10px }
        @container cards (inline-size >= 200px) { #item { width: 80px } }
        @container (min-width: 120px) { #item { height: 30px } }
        </style>
        <main class="shell"><section class="inner"><div id="item"></div></section></main>
    "#,
    );
    let small = calculate(&document, 320.0);
    let large = calculate(&document, 480.0);
    assert_eq!(
        (
            bounds(&small, &document, "item").width,
            bounds(&small, &document, "item").height
        ),
        (20.0, 10.0)
    );
    assert_eq!(
        (
            bounds(&large, &document, "item").width,
            bounds(&large, &document, "item").height
        ),
        (80.0, 30.0)
    );
}

#[test]
fn subgrid_items_share_parent_columns_and_rows() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { display: grid; grid-template-columns: 40px 80px 100px;
               grid-template-rows: 25px 60px 80px; gap: 10px }
        section { display: grid; grid-template-columns: subgrid; grid-template-rows: subgrid;
                  grid-column: 2 / 4; grid-row: 2 / 4 }
        #first { grid-area: 1 / 1 }
        #last { grid-area: 2 / 2 }
        </style>
        <main><section><div id="first"></div><div id="last"></div></section></main>
    "#,
    );
    let page = calculate(&document, 300.0);
    let first = bounds(&page, &document, "first");
    let last = bounds(&page, &document, "last");
    assert_eq!(
        (first.x, first.y, first.width, first.height),
        (50.0, 35.0, 80.0, 60.0)
    );
    assert_eq!(
        (last.x, last.y, last.width, last.height),
        (140.0, 105.0, 100.0, 80.0)
    );
}

#[test]
fn container_units_use_the_nearest_container_supporting_each_axis() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        main { width: 280px; height: 120px; container-type: size }
        section { width: 100px; padding: 20px; container-type: inline-size }
        #target { width: 50cqw; height: 25cqb }
        </style>
        <main><section><div id=target></div></section></main>
    "#,
    );
    let page = calculate(&document, 500.0);
    let target = bounds(&page, &document, "target");
    assert_eq!((target.width, target.height), (50.0, 30.0));
}

#[test]
fn text_align_positions_text_physically_and_respects_direction_for_start_and_end() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        p { width: 100px; margin: 0; font-size: 10px }
        .left { text-align: left } .middle { text-align: center } .right { text-align: right }
        .rtl { direction: rtl; text-align: start } .rtl.end { text-align: end }
        </style>
        <p class=left>Left</p><p class=middle>Cent</p><p class=right>Rght</p>
        <p class=rtl>Strt</p><p class="rtl end">Ends</p>
    "#,
    );
    let page = calculate(&document, 180.0);
    let positions = page
        .fragments()
        .filter_map(|(rect, fragment)| {
            matches!(fragment.kind, FragmentKind::Text(_)).then_some(rect.x)
        })
        .collect::<Vec<_>>();
    assert_eq!(positions, [0.0, 40.0, 80.0, 80.0, 0.0]);
}

#[test]
fn logical_margin_and_padding_longhands_follow_the_writing_mode() {
    let document = parse(
        r#"
        <style>
        body{margin:0}
        .lead{width:10px;height:10px;display:inline-block}
        .start{margin-inline-start:20px;margin-block-start:7px;width:10px;height:10px}
        .pad{padding-inline-start:5px;padding-block-end:4px;width:10px;height:10px}
        </style>
        <div class="start" id="start"></div>
        <div class="pad" id="pad"></div>
    "#,
    );
    let page = calculate(&document, 200.0);
    let start = bounds(&page, &document, "start");
    assert_eq!(
        start.x, 20.0,
        "margin-inline-start is the left margin in LTR"
    );
    assert_eq!(start.y, 7.0, "margin-block-start is the top margin");
    let pad = bounds(&page, &document, "pad");
    assert_eq!(pad.width, 15.0, "padding-inline-start widens a content-box");
    assert_eq!(pad.height, 14.0, "padding-block-end adds to the height");
}

#[test]
fn percentage_heights_use_the_used_height_only_where_css_defines_a_basis() {
    // In standards mode, an absolutely positioned child resolves its percentage against the used
    // height of its containing block even when that height is `auto`; an
    // in-flow child does not, because CSS says such a percentage computes to
    // `auto`. Quirks mode crosses auto-height blocks and is tested separately.
    let document = parse(
        r#"<!doctype html>
        <style>
        body { margin: 0 }
        #cb { position: relative; width: 100px }
        #content { height: 20px }
        #abs { position: absolute; top: 0; left: 0; width: 10px; height: 100% }
        #block { height: 50% }
        #fixed-cb { position: relative; width: 100px; height: 30px; padding: 5px }
        #inner { height: 50% }
        </style>
        <div id=cb><div id=content></div><div id=abs></div><div id=block></div></div>
        <div id=fixed-cb><div id=inner></div></div>
    "#,
    );
    let page = calculate(&document, 200.0);
    let cb = bounds(&page, &document, "cb");
    assert_eq!(cb.height, 20.0);
    assert_eq!(bounds(&page, &document, "abs").height, 20.0);
    assert_eq!(bounds(&page, &document, "block").height, 0.0);
    // A percentage resolves against the containing block's content box.
    assert_eq!(bounds(&page, &document, "inner").height, 15.0);
}

#[test]
fn rtl_inline_boxes_are_ordered_from_the_right() {
    let document = parse(
        r#"
        <style>
        body { margin: 0 }
        .host { width: 300px }
        .b { display: inline-block; width: 50px; height: 20px }
        #rtl { direction: rtl }
        </style>
        <div id=ltr class=host><span id=la class=b></span><span id=lb class=b></span></div>
        <div id=rtl class=host><span id=ra class=b></span><span id=rb class=b></span></div>
    "#,
    );
    let page = calculate(&document, 400.0);
    // LTR: declaration order left to right.
    assert_eq!(bounds(&page, &document, "la").x, 0.0);
    assert_eq!(bounds(&page, &document, "lb").x, 50.0);
    // RTL: the first box sits at the right edge of the line box.
    let host = bounds(&page, &document, "rtl");
    assert_eq!(bounds(&page, &document, "ra").x, host.width - 50.0);
    assert_eq!(bounds(&page, &document, "rb").x, host.width - 100.0);
}

#[test]
fn css_color_functions_normalize_alpha_and_resolve_used_color_scheme() {
    let document = parse(
        r#"<!doctype html><style>
      #mix { color: color-mix(in srgb, red 25%, blue 25%) }
      #alpha { color: color-mix(in srgb, transparent, red) }
      #normal { color: light-dark(red, blue) }
      #dark { color: light-dark(red, blue); color-scheme: dark }
      #nested { --mixed: color-mix(in srgb, light-dark(white, black) 25%, red);
                color-scheme: only dark; background-color: var(--mixed) }
      #unsupported { color: green; color: color-mix(in --unknown-profile, red, blue) }
      #zero { color: green; color: color-mix(in srgb, red 0%, blue 0%) }
      #env { padding: env(safe-area-inset-top, 20px) env(titlebar-area-width, 12px);
             width: calc(100px - env(titlebar-area-width, 12px)); }
    </style><div id=mix></div><div id=alpha></div><div id=normal></div>
    <div id=dark></div><div id=nested></div><div id=unsupported></div><div id=zero></div><div id=env></div>"#,
    );
    let viewport = Viewport::default();
    let cascade = hayate::css::Cascade::for_viewport(&document, viewport);
    let style = |id| {
        cascade.computed(
            &document,
            document.element_by_id(id).unwrap(),
            &hayate::css::ComputedStyle::default(),
            16.0,
            viewport,
        )
    };
    assert_eq!(style("mix").color, Color(128, 0, 128, 128));
    assert_eq!(style("alpha").color, Color(255, 0, 0, 128));
    assert_eq!(style("normal").color, Color(255, 0, 0, 255));
    assert_eq!(style("dark").color, Color(0, 0, 255, 255));
    assert_eq!(style("nested").background, Color(191, 0, 0, 255));
    assert_eq!(style("unsupported").color, Color(0, 128, 0, 255));
    assert_eq!(style("zero").color, Color(128, 0, 128, 0));
    assert_eq!(
        style("env").padding.map(|length| length.resolve(500.0)),
        [Some(0.0), Some(12.0), Some(0.0), Some(12.0)]
    );
    assert_eq!(style("env").width.resolve(500.0), Some(88.0));
}

#[test]
fn text_overflow_ellipsis_trims_graphemes_and_does_not_change_dom_text() {
    let document = parse(
        r#"<!doctype html><style>
      body { margin:0; font:16px sans-serif }
      div { width:40px; white-space:nowrap; overflow:hidden; text-overflow:ellipsis }
    </style><div id=target>AéBCDEF</div><div id=rtl dir=rtl>ABCDEFG</div>"#,
    );
    let page = calculate(&document, 300.0);
    let texts = page
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(texts, ["AéB", "…", "ABCD", "…"]);
    assert_eq!(
        document.text_content(document.element_by_id("target").unwrap()),
        "AéBCDEF"
    );
    let rtl = bounds(&page, &document, "rtl");
    let rtl_marker = page
        .fragments()
        .find(|(rect, fragment)| {
            rect.y >= rtl.y
                && matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "…")
        })
        .unwrap()
        .0;
    assert_eq!(rtl_marker.x, rtl.x);
}

#[test]
fn line_clamp_counts_wrapped_lines_and_removes_hidden_fragment_hits() {
    let document = parse(
        r#"<!doctype html><style>
      body { margin:0; font:16px sans-serif }
      #clamped { display:-webkit-box; -webkit-box-orient:vertical; -webkit-line-clamp:2; width:40px }
      #plain { line-clamp:1; width:40px }
      #inactive { -webkit-line-clamp:1; width:40px }
    </style><div id=clamped>abcd efgh ijkl mnop</div><div id=plain>abcd efgh</div><div id=inactive>abcd efgh</div>"#,
    );
    let page = calculate(&document, 300.0);
    assert_eq!(bounds(&page, &document, "clamped").height, 32.0);
    assert_eq!(bounds(&page, &document, "plain").height, 16.0);
    assert_eq!(bounds(&page, &document, "inactive").height, 32.0);
    let texts = page
        .fragments()
        .filter_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(texts, ["abcd", "efgh", "…", "abcd", "…", "abcd", "efgh"]);
    assert!(
        !texts
            .iter()
            .any(|text| text.contains("ijkl") || text.contains("mnop"))
    );
}

#[test]
fn columns_split_a_nested_list_without_separating_its_markers_and_links() {
    let doc = parse(
        r##"<!doctype html><style>
          body { margin: 0 }
          main { width: 220px; columns: 2; column-gap: 20px }
          ol { margin: 0; padding: 0 0 0 20px }
          li { height: 24px; line-height: 24px }
        </style>
        <main id="columns"><ol>
          <li id="first"><a href="#first">One</a></li><li>Two</li>
          <li id="third"><a href="#third">Three</a></li><li>Four</li>
        </ol></main>"##,
    );
    let page = calculate(&doc, 320.0);
    let first = bounds(&page, &doc, "first");
    let third = bounds(&page, &doc, "third");
    assert_eq!(third.x - first.x, 120.0);
    assert_eq!(third.y, first.y);
    assert_eq!(bounds(&page, &doc, "columns").height, 48.0);
}

#[test]
fn table_width_includes_intrinsic_width_of_spanning_cells() {
    let doc = parse(
        r#"<!doctype html><style>
          body { margin: 0 }
          table { width: 100px; border-spacing: 0; }
          td { padding: 0 }
          #wide { width: 150px; height: 20px; }
        </style>
        <table id="table">
          <tr><td colspan="2"><div id="wide"></div></td></tr>
          <tr><td id="label">Left</td><td>Right much wider than the label</td></tr>
        </table>"#,
    );
    let page = calculate(&doc, 320.0);
    assert_eq!(bounds(&page, &doc, "table").width, 150.0);
    assert_eq!(bounds(&page, &doc, "wide").right(), 150.0);
    assert!(bounds(&page, &doc, "label").width < 50.0);
}

#[test]
fn inline_block_intrinsic_width_includes_space_at_inline_boundaries() {
    let doc = parse(
        r#"<!doctype html><style>
          body { margin: 0; line-height: 20px }
          li { display: inline-block }
          li::after { content: " -\a0"; }
        </style><ul><li id="item"><a href="/">Label</a></li></ul>"#,
    );
    let page = calculate(&doc, 320.0);
    assert_eq!(bounds(&page, &doc, "item").height, 20.0);
}

#[test]
fn empty_block_adjoining_margins_do_not_double_the_grid_row_height() {
    let doc = parse(
        "<style>body{margin:0} main{display:grid} .empty{margin:24px 0} #next{height:20px}</style>
        <main><div id=wrapper><div class=empty><div></div></div></div><div id=next></div></main>",
    );
    let page = calculate(&doc, 320.0);
    assert_eq!(bounds(&page, &doc, "wrapper").height, 24.0);
    assert_eq!(bounds(&page, &doc, "next").y, 24.0);
}

#[test]
fn table_row_groups_get_the_bounds_of_their_rows() {
    let doc = parse(
        "<style>table{border-spacing:3px} td{height:20px}</style>
        <table><tbody id=group><tr id=first><td>A</td></tr>
        <tr id=last><td>B</td></tr></tbody></table>",
    );
    let page = calculate(&doc, 320.0);
    let first = bounds(&page, &doc, "first");
    let last = bounds(&page, &doc, "last");
    let group = bounds(&page, &doc, "group");
    assert_eq!(group.y, first.y);
    assert_eq!(group.width, first.width);
    assert_eq!(group.bottom(), last.bottom());
}

#[test]
fn picture_dimensions_follow_the_selected_source_and_allow_css_overrides() {
    let doc = parse(
        r#"<!doctype html><style>
          body { margin: 0 }
          img { display: block; }
          .override { width: 60px }
        </style>
        <picture><source media="(min-width: 300px)" srcset="wide.svg" width="84" height="29">
          <img id="logo" src="fallback.svg" width="25" height="25"></picture>
        <picture><source media="(min-width: 300px)" srcset="wide.svg" width="84" height="29">
          <img id="change" class="override" src="fallback.svg" width="25" height="25"></picture>"#,
    );
    let wide = calculate(&doc, 400.0);
    assert_eq!(bounds(&wide, &doc, "logo").width, 84.0);
    assert_eq!(bounds(&wide, &doc, "logo").height, 29.0);
    assert_eq!(bounds(&wide, &doc, "change").width, 60.0);
    let narrow = calculate(&doc, 200.0);
    assert_eq!(bounds(&narrow, &doc, "logo").width, 25.0);
    assert_eq!(bounds(&narrow, &doc, "logo").height, 25.0);
}

#[test]
fn bidi_visual_positions_preserve_logical_text_order() {
    let document = parse("<div dir=rtl>one two אב גד</div>");
    let page = calculate(&document, 400.0);
    let words: Vec<_> = page
        .fragments()
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(t) if !t.text.trim().is_empty() => Some((t.text.as_str(), rect.x)),
            _ => None,
        })
        .collect();
    assert_eq!(
        words.iter().map(|w| w.0).collect::<Vec<_>>(),
        ["one", "two", "אב", "גד"]
    );
    assert!(
        words[3].1 < words[2].1 && words[2].1 < words[0].1 && words[0].1 < words[1].1,
        "{words:?}"
    );
}

#[test]
fn plaintext_restarts_at_forced_breaks_only() {
    let document =
        parse("<div style='width:80px; unicode-bidi:plaintext'>אבגדהוזח abc<br>def</div>");
    let page = calculate(&document, 400.0);
    let x = |word: &str| {
        page.fragments()
            .find_map(|(rect, fragment)| match &fragment.kind {
                FragmentKind::Text(t) if t.text == word => Some(rect.x),
                _ => None,
            })
            .unwrap()
    };
    assert!(x("abc") > x("def"));
}

#[test]
fn neutral_plaintext_paragraph_resets_the_paint_direction() {
    let document = parse("<pre dir=auto>א\n...!\nא</pre>");
    let page = calculate(&document, 400.0);
    let neutral = page
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Text(t) if t.text == "...!" => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(serde_json::to_value(neutral).unwrap()["rtl"], false);
}

#[test]
fn nested_flex_measurement_reuses_only_matching_constraints() {
    struct Count(usize);
    impl TextMeasurer for Count {
        fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
            self.0 += 1;
            Metrics.measure(font, text)
        }
    }
    let html = format!(
        "<style>body{{margin:0}}article{{display:flex;flex-direction:column}} \
         #box{{width:50%;line-height:16px}}</style>{}<div id=box>one two three</div>{}",
        "<article>".repeat(12),
        "</article>".repeat(12)
    );
    let doc = parse(&html);
    let mut count = Count(0);
    for (width, height) in [(400.0, 16.0), (100.0, 48.0)] {
        count.0 = 0;
        let page = layout(
            &doc,
            Viewport {
                width,
                height: 600.0,
            },
            &mut count,
        );
        let child = bounds(&page, &doc, "box");
        assert_eq!((child.width, child.height), (width / 2.0, height));
        assert!(count.0 < 300, "repeated text measurements: {}", count.0);
    }
}

#[test]
fn table_avoids_a_floated_figure_or_moves_below_it() {
    for side in ["left", "right"] {
        for width in [400.0, 850.0] {
            let document = parse(&format!(
                r#"<style>
                body {{ margin:0 }} figure {{ margin:0 10px; width:250px; height:170px; float:{side} }}
                table {{ min-width:320px; border-spacing:0 }} td {{ white-space:nowrap }}
                </style><section><figure id=photo></figure>
                <table id=seasons><caption>四季</caption>
                <tr><td>春</td><td>夏</td><td>秋</td><td>冬</td></tr></table></section>"#
            ));
            let page = calculate(&document, width);
            let photo = bounds(&page, &document, "photo");
            let table = bounds(&page, &document, "seasons");
            assert!(
                table.y >= photo.bottom() || table.x >= photo.right() || table.right() <= photo.x,
                "{side} {width}: {table:?} {photo:?}"
            );
            if width < 500.0 {
                assert!(table.y >= photo.bottom());
            } else {
                assert!(table.y < photo.bottom());
            }
        }
    }
}

#[test]
fn direct_table_cells_center_controls_in_the_full_table_height() {
    let doc = parse(
        r#"<style>body {margin:0}
      #box {display:table; height:74px; width:206px}
      .cell {display:table-cell; vertical-align:middle}
      #check {width:28px;height:28px;margin:0 12px}
      #label {width:152px}
    </style><div id=box><div class=cell><div id=check></div></div>
    <div class=cell id=label>check</div></div>"#,
    );
    let page = calculate(&doc, 302.0);
    let check = bounds(&page, &doc, "check");
    let label = bounds(&page, &doc, "label");
    assert!((check.y - 23.0).abs() < 0.1, "{check:?}");
    assert!(
        label.x >= check.right() && label.width >= 152.0,
        "{label:?}"
    );
}

#[test]
fn adjacent_inline_blocks_with_centered_tables_keep_their_top_edges() {
    let doc = parse(
        r#"<style>body {margin:0}
      section {display:inline-block;height:74px}
      .box {display:table;height:100%}
      .cell {display:table-cell;vertical-align:middle}
      #icon {width:28px;height:28px}
      #footer {vertical-align:top}
    </style><section id=first><div class=box><div class=cell><div id=icon></div></div></div></section><section id=second><div class=box><div class=cell>Some<br>text</div></div></section><section id=footer>Footer</section>"#,
    );
    let page = calculate(&doc, 302.0);
    for id in ["first", "second", "footer"] {
        assert_eq!(bounds(&page, &doc, id).y, 0.0, "{id}");
    }
}

#[test]
fn centered_oversized_inline_images_overflow_at_the_inline_end() {
    let doc = parse(
        r#"<style>
        body {margin:0;text-align:center}
        div {width:95px;overflow:hidden}
        canvas {width:400%;height:30px;position:relative}
        </style>
        <div><canvas id=start></canvas></div>
        <div><canvas id=end style="left:-300%"></canvas></div>
        <div style="direction:rtl"><canvas id=rtl></canvas></div>
        <div><canvas id=small style="width:55px"></canvas></div>"#,
    );
    let page = calculate(&doc, 400.0);
    for (id, expected) in [
        ("start", 0.0),
        ("end", -285.0),
        ("rtl", -285.0),
        ("small", 20.0),
    ] {
        let rect = bounds(&page, &doc, id);
        assert!((rect.x - expected).abs() < 0.1, "{id}: {rect:?}");
    }
}

#[test]
fn equal_level_positioned_siblings_use_tree_order_for_paint_and_hits() {
    for (first, last) in [
        ("fixed", "relative"),
        ("relative", "fixed"),
        ("absolute", "relative"),
        ("relative", "absolute"),
    ] {
        let doc = parse(&format!(
            r#"<style>
            body{{margin:0}}div{{inset:0;width:100px;height:80px}}
            #first{{position:{first};background:blue}}
            #last{{position:{last};background:red}}
        </style><div id=first></div><div id=last></div>"#
        ));
        let page = calculate(&doc, 200.0);
        assert_eq!(
            page.node_at(20.0, 20.0),
            doc.element_by_id("last"),
            "{first} before {last}"
        );
        let painted = page
            .fragments()
            .filter_map(|(_, f)| f.node)
            .filter(|&id| {
                Some(id) == doc.element_by_id("first") || Some(id) == doc.element_by_id("last")
            })
            .collect::<Vec<_>>();
        assert_eq!(
            painted,
            [
                doc.element_by_id("first").unwrap(),
                doc.element_by_id("last").unwrap()
            ]
        );
    }
}

#[test]
fn element_from_point_follows_paint_order_and_invalidates_on_mutation() {
    let mut script = ScriptPage::parse(
        r#"<style>
        body{margin:0} #base{position:fixed;inset:0}
        #panel{position:relative;width:150px;height:65px}
        #over{position:absolute;left:15px;top:5px;width:80px;height:30px;z-index:3}
        #veil{position:fixed;inset:0;z-index:4;pointer-events:none}
        </style>
        <div id=base></div><div id=panel></div><div id=over>text</div><div id=veil></div>"#,
        Limits::default(),
    );
    assert_eq!(
        script
            .evaluate(
                r#"
        const at=(x,y)=>document.elementFromPoint(x,y)?.id;
        const before=[at(30,10),at(10,40),at(180,80)];
        document.getElementById("over").style.pointerEvents="none";
        before.join()==="over,panel,base" && at(30,10)==="panel" &&
        document.elementFromPoint(-1,10)===null && document.elementFromPoint(1,100000)===null
    "#
            )
            .unwrap(),
        hayate::js::Value::Boolean(true)
    );
}

#[test]
fn absolute_fill_uses_the_padding_box_of_a_ratio_container() {
    let document = parse(
        r#"<style>
        body{margin:0} main{width:640px} article{position:relative;padding-top:56.25%}
        #surface{position:absolute;inset:0} #nested{width:100%;height:100%}
        #box{position:relative;padding:10px 20px;border:3px solid;width:100px;height:40px}
        #inset{position:absolute;inset:0}
    </style><main><article><div id=surface><div id=nested></div></div></article>
    <div id=box><div id=inset></div></div></main>"#,
    );
    let page = calculate(&document, 800.0);
    for name in ["surface", "nested"] {
        let r = bounds(&page, &document, name);
        assert_eq!(
            (r.x, r.y, r.width, r.height),
            (0., 0., 640., 360.),
            "{name}"
        );
    }
    let r = bounds(&page, &document, "inset");
    assert_eq!((r.x, r.y, r.width, r.height), (3., 363., 140., 60.));
}

#[test]
fn css_sized_image_reserves_space_before_source_assignment() {
    let doc = parse(
        r#"<style>body{margin:0}section{width:200px;height:110px}img{vertical-align:top;width:100%;height:100%}</style>
    <section><img id=placeholder></section>"#,
    );
    let page = calculate(&doc, 640.);
    let image = bounds(&page, &doc, "placeholder");
    assert_eq!(
        (image.x, image.y, image.width, image.height),
        (0., 0., 200., 110.)
    );
}

#[test]
fn absolute_overlay_uses_positioned_ancestor_across_static_wrappers() {
    let doc = parse(
        r#"<style>
        body{margin:0}
        main{position:relative;margin:20px;width:640px;height:360px;border:3px solid}
        section{width:240px;padding:12px;height:60px}
        #overlay{position:absolute;right:16px;bottom:10%;width:90px;height:32px}
    </style><main id=player><section><div><div id=overlay></div></div></section></main>"#,
    );
    let page = calculate(&doc, 800.);
    let overlay = bounds(&page, &doc, "overlay");
    let parent = bounds(&page, &doc, "player");
    assert_eq!(
        (overlay.right(), overlay.bottom()),
        (parent.right() - 19., parent.bottom() - 39.)
    );
}

#[test]
fn trailing_floats_share_the_current_line_when_their_margin_box_fits() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0}
        #field {display:inline-block; width:100%; height:44px; margin-right:-56px; vertical-align:top}
        #submit {float:right; width:56px; height:44px; position:relative}
        #wide {display:inline-block; width:170px; height:30px; vertical-align:top}
        #next {float:left; width:50px; height:20px}
        </style><div><span id=field></span> <a href=/ id=submit></a></div>
        <div><span id=wide></span><span id=next></span></div>"#,
    );
    for width in [200., 390., 768., 1280.] {
        let page = calculate(&doc, width);
        let field = bounds(&page, &doc, "field");
        let submit = bounds(&page, &doc, "submit");
        assert_eq!(submit.y, field.y);
        assert_eq!(submit.right(), width);
        assert_eq!(page.node_at(width - 1., 10.), doc.element_by_id("submit"));
        let wide = bounds(&page, &doc, "wide");
        let next = bounds(&page, &doc, "next");
        if width < 220. {
            assert_eq!(next.y, wide.bottom());
        } else {
            assert_eq!(next.y, wide.y);
            assert_eq!(wide.x, next.right());
        }
    }
}

#[test]
fn legacy_tables_use_their_own_spacing_padding_and_row_groups() {
    let doc = parse(
        r#"<!doctype html><style>
        #override {padding:0}
        #item {height:10px; width:20px}
        </style><body marginwidth=10 marginheight=0>
        <table id=outer width=100% cellpadding=6 cellspacing=4 border=2>
          <tbody valign=bottom>
            <tr height=48><td id=a rowspan=0><div id=item></div></td><td id=override>
               <table id=nested cellpadding=1 cellspacing=0><tr><td id=n></td></tr></table>
            </td></tr>
            <tr><td id=b>Two</td></tr>
          </tbody>
          <tbody><tr><td id=c>Three</td><td>Four</td></tr></tbody>
        </table>"#,
    );
    for width in [320., 800.] {
        let page = calculate(&doc, width);
        let rect = |id| bounds(&page, &doc, id);
        assert_eq!(rect("outer").width, width - 20.);
        assert_eq!(rect("outer").x, 10.);
        assert_eq!(rect("a").x, 16.);
        assert_eq!(rect("a").bottom(), rect("b").bottom());
        assert_eq!(rect("c").x, rect("a").x);
        assert_eq!(rect("c").y, rect("b").bottom() + 4.);
        assert_eq!(rect("a").bottom() - rect("item").bottom(), 7.);
        assert_eq!(rect("nested").x - rect("override").x, 1.);
        assert_eq!(rect("n").height, 2.);
    }
}

#[test]
fn percentage_image_hints_track_container_size_and_respect_the_cascade() {
    let doc = parse(
        r#"<!doctype html><style>body{margin:0}#override{width:42px}img{display:block}</style>
        <img id=hero width="87.5%extra" height="80.5px">
        <picture><source media="(width < 600px)" srcset="compact.png" width="100%" height="30">
        <img id=responsive width="120px" height="60"></picture>
        <img id=override width="100%" height="20" hspace="2.5%" vspace=4 border=2>"#,
    );
    for width in [320., 390., 768., 1280.] {
        let page = calculate(&doc, width);
        let hero = bounds(&page, &doc, "hero");
        assert_eq!((hero.width, hero.height), (width * 0.875, 80.5));
        let image = bounds(&page, &doc, "responsive");
        assert_eq!(
            (image.width, image.height),
            if width < 600. {
                (width, 30.)
            } else {
                (120., 60.)
            }
        );
        let fixed = bounds(&page, &doc, "override");
        assert_eq!(fixed.x, width * 0.025);
        assert_eq!((fixed.width, fixed.height), (46., 24.));
    }
}

#[test]
fn auto_grid_tracks_let_scrollable_items_shrink_without_moving_their_siblings_off_screen() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0}
        header {display:grid; grid-template-areas:"copy image" "search image"; column-gap:16px}
        #title {grid-area:copy;min-width:200px}
        #search {grid-area:search}
        #art {grid-area:image;overflow:hidden;max-height:100px}
        #art div {width:560px; height:560px}
        main {display:grid; height:200px;grid-template-rows:40px 1fr 32px}
        #list {overflow:auto}
        #list div {height:1000px}
        </style><header><div id=title></div><div id=art><div></div></div><div id=search></div></header>
        <main><div></div><div id=list><div></div></div><div id=footer></div></main>"#,
    );
    for width in [320., 390., 760., 1280.] {
        let page = calculate(&doc, width);
        let rect = |id| bounds(&page, &doc, id);
        assert_eq!(rect("art").right(), width);
        assert_eq!(rect("art").x, rect("title").right() + 16.);
        assert!(rect("title").width >= 200.);
        assert_eq!(rect("list").height, 128.);
        assert_eq!(rect("footer").y, rect("list").bottom());
    }
}

#[test]
fn legacy_tables_can_stack_small_graphics_without_a_baseline_gap() {
    for (doctype, gap) in [
        ("", false),
        (
            "<!doctype html public '-//W3C//DTD HTML 4.01 Transitional//EN' 'loose.dtd'>",
            false,
        ),
        (
            "<!doctype html public '-//W3C//DTD XHTML 1.0 Transitional//EN'>",
            false,
        ),
        ("<!doctype html>", true),
    ] {
        let doc = parse(&format!(
            r#"{doctype}
            <style>body {{margin:0;line-height:24px}} td {{padding:0}}</style>
            <div id=a><canvas width=12 height=7></canvas></div>
            <table><tr><td id=b><canvas width=12 height=7></canvas></td></tr></table>
            <div id=c>text</div>"#
        ));
        let page = calculate(&doc, 300.0);
        for id in ["a", "b"] {
            let height = bounds(&page, &doc, id).height;
            assert_eq!(height > 7.0, gap, "{doctype} {id} {height}");
            assert!(height >= 7.0);
        }
        assert_eq!(bounds(&page, &doc, "c").height, 24.0);
    }
}

#[test]
fn quirks_percentage_heights_cross_only_eligible_auto_blocks() {
    let doc = parse(
        r#"
        <style>
            html {margin:5px; padding:2px}
            body {margin:3px; border:2px solid}
            .out {height:80px}
            .pct {height:50%}
        </style>
        <div><div id=viewport class=pct></div></div>
        <div class=out><div style="padding-top:2px">
            <div class=pct id=half style="position:relative;top:100%"></div>
            <div id=zero style="height:0%;min-height:25%"></div>
            <div id=length style="height:0;min-height:25%"></div>
            <div id=calc style="height:calc(30% + 1px)"></div>
        </div></div>
        <div style="position:absolute"><div id=abs class=pct></div></div>
        <div style="display:flex"><div id=flex class=pct></div></div>
        <div style="display:grid"><div id=grid class=pct></div></div>"#,
    );
    let page = calculate(&doc, 280.0);
    assert_eq!(bounds(&page, &doc, "viewport").height, 88.0);
    assert_eq!(bounds(&page, &doc, "half").height, 40.0);
    assert_eq!(bounds(&page, &doc, "half").y, 102.0);
    assert_eq!(bounds(&page, &doc, "zero").height, 20.0);
    for id in ["length", "calc", "abs", "grid", "flex"] {
        assert_eq!(bounds(&page, &doc, id).height, 0.0, "{id}");
    }
    let doc =
        parse("<html id=root style='margin:2px'><body id=body style='margin:5px'><div></div>");
    let page = calculate(&doc, 280.0);
    assert_eq!(bounds(&page, &doc, "root").height, 196.0);
    assert_eq!(bounds(&page, &doc, "body").height, 186.0);
    let standard = parse("<!doctype html><div><div id=child style='height:100%'></div></div>");
    assert_eq!(
        bounds(&calculate(&standard, 280.0), &standard, "child").height,
        0.0
    );
}

#[test]
fn ratios_transfer_constraints_in_the_correct_box_and_preserve_natural_images() {
    let doc = parse(
        r#"<!doctype html><style>
        body {margin:0}
        .ratio {width:100px;aspect-ratio:2 / 1;border:20px solid}
        .border {box-sizing:border-box}
        .fallback {aspect-ratio:auto 2 / 1}
        .child {height:90px}
        .small {width:20px; aspect-ratio:1}
    </style>
    <div id=content class=ratio></div>
    <div id=border class="ratio border"></div>
    <div id=auto class="ratio border fallback"></div>
    <canvas id=canvas width=20 height=50 class="ratio border fallback"></canvas>
    <canvas id=override width=20 height=50 class="ratio border"></canvas>
    <div id=horizontal class="ratio border" style="width:auto;height:20px"></div>
    <div id=transfer class="ratio border" style="width:auto;max-height:20px"></div>
    <div id=abs style="position:absolute;height:60px;aspect-ratio:3/2;padding:10px"></div>
    <div id=long class=small><div class=child></div></div>
    <div id=clip class=small style="overflow:hidden"><div class=child></div></div>
    <div id=min class=small style="min-height:0"><div class=child></div></div>
    <iframe id=frame style="border:none; width:120px;aspect-ratio:4/3"></iframe>"#,
    );
    let page = calculate(&doc, 280.0);
    for (id, w, h) in [
        ("content", 140., 90.),
        ("border", 100., 50.),
        ("auto", 100., 70.),
        ("canvas", 100., 190.),
        ("override", 100., 50.),
        ("horizontal", 80., 40.),
        ("transfer", 80., 40.),
        ("abs", 110., 80.),
        ("long", 20., 90.),
        ("clip", 20., 20.),
        ("min", 20., 20.),
        ("frame", 120., 90.),
    ] {
        let rect = bounds(&page, &doc, id);
        assert_eq!((rect.width, rect.height), (w, h), "{id}");
    }
}

#[test]
fn long_tables_retain_late_rows_and_spans_without_a_grid_track_cutoff() {
    let doc = parse(&format!(
        "<!doctype html><style>table{{border-spacing:0;width:80px}}td{{padding:0;height:12px}}</style>
         <table id=data><tr><td id=first rowspan=0></td><td></td></tr>{}
         <tr><td id=last></td></tr></table><div id=below>After the table</div>",
        "<tr><td></td></tr>".repeat(498)
    ));
    let page = calculate(&doc, 320.0);
    let first = bounds(&page, &doc, "first");
    let last = bounds(&page, &doc, "last");
    assert_eq!(last.y - first.y, 499.0 * 12.0);
    assert_eq!(first.height, 500.0 * 12.0);
    assert_eq!(last.x, first.x + first.width);
    assert_eq!(bounds(&page, &doc, "below").y, last.y + last.height);
}

#[test]
fn ratios_use_the_dependent_axis_for_the_automatic_minimum() {
    let doc = parse(
        r#"
    <style>
      body { width:100px; aspect-ratio:1; min-height:0; margin:0 }
      .t { aspect-ratio:1; }
      .y { overflow:clip hidden }
      .x { overflow:hidden clip }
      .block {width:100px}
      .inline {display:inline-block; height:100px}
      .t > div {width:200px;height:200px}
    </style>
    <body id=ratio-body><div id=block-x class="t x block"><div></div></div>
    <div id=block-y class="t y block"><div></div></div>
    <div id=inline-x class="t x inline"><div></div></div>
    <div id=inline-y class="t y inline"><div></div></div>
    <div id=trailing style="width:100px;aspect-ratio:2"><div style="height:25px;margin-bottom:100px"></div></div>
    "#,
    );
    let page = calculate(&doc, 280.);
    for (id, w, h) in [
        ("block-x", 100., 200.),
        ("block-y", 100., 100.),
        ("inline-x", 100., 100.),
        ("inline-y", 200., 100.),
        ("trailing", 100., 50.),
    ] {
        let rect = bounds(&page, &doc, id);
        assert_eq!((rect.width, rect.height), (w, h), "{id}");
    }
    assert_eq!(bounds(&page, &doc, "ratio-body").height, 100.);
}

#[test]
fn content_based_flex_bases_ignore_preferred_width_and_stretch_sizes_use_margins() {
    let doc = parse(
        r#"<!doctype html><style>
      body {margin:0;font-size:20px}
      main {display:flex; width:500px}
      main > div {flex:0 0 content; width:200px; min-width:0}
      #min {flex-basis:min-content}
      #fit {flex-basis:fit-content(80px)}
      #stretched, #limit {padding:4px; border:2px solid; margin:5px; width:stretch;}
      #limit {width:stretch(50%);height:stretch(100px)}
      #flex-stretch {flex:0 0 stretch(50%); margin:10px; padding:5px}
      section {display:flex; flex-direction:column}
    </style>
    <main>
        <div id=content>1234 567890</div>
        <div id=min>1234 567890</div>
        <div id=fit>1234 567890</div>
        <div id=flex-stretch></div>
    </main>
    <div id=stretched></div>
    <div id=limit></div>
    <section><div id=column style="height:145px;flex:0 0 content;min-height:0"><div style="height:50px"></div></div></section>
    "#,
    );
    let page = calculate(&doc, 600.);
    for (id, w) in [
        ("content", 110.),
        ("min", 60.),
        ("fit", 80.),
        ("flex-stretch", 230.),
        ("stretched", 590.),
        ("limit", 290.),
    ] {
        assert_eq!(bounds(&page, &doc, id).width, w, "{id}");
    }
    assert_eq!(bounds(&page, &doc, "limit").height, 90.);
    assert_eq!(bounds(&page, &doc, "column").height, 50.);
}

#[test]
fn grid_track_sizes_do_not_resolve_cyclic_percentages_twice_or_clip_auto_rows() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0}
        .grid {display:grid;width:100px}
        #fixed {height:100px}
        #item {min-width:200%;min-height:300%}
        #limit {max-block-size:10px}
        #intrinsic {min-height:0;line-height:0}
        </style>
        <div class=grid id=fixed><div id=item></div></div>
        <div class=grid id=limit><div id=intrinsic><canvas width=100 height=100></canvas></div></div>"#,
    );
    let layout = calculate(&doc, 500.);
    let rect = |id| bounds(&layout, &doc, id);
    assert_eq!(rect("item").width, 200.);
    assert_eq!(rect("item").height, 300.);
    assert_eq!(rect("limit").height, 10.);
    assert_eq!(rect("intrinsic").height, 100.);
}

#[test]
fn collapsed_cells_share_borders_in_intrinsic_and_fixed_table_layout() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0}table{border-collapse:collapse;border:4px solid black;
            padding:20px;border-spacing:20px}
        #table{width:200px;table-layout:fixed}
        td{padding:0;height:20px;border:2px solid red}
        #b{border-left:6px solid steelblue}#d{border-left:hidden}
        div{height:10px}#auto div{width:40px}
        </style>
        <table id=table><tr><td id=a><div id=first></div><td id=b>
        <tr><td id=c><td id=d></table>
        <table id=auto><tr><td><div></div><td><div></div></table>"#,
    );
    let page = calculate(&doc, 320.);
    let r = |id| bounds(&page, &doc, id);
    assert_eq!(r("table").height, 50.);
    assert_eq!(
        [r("a").x, r("a").y, r("a").width, r("a").height],
        [2., 2., 98., 23.]
    );
    assert_eq!(r("a").right(), r("b").x);
    assert_eq!(r("b").bottom(), r("d").y);
    assert_eq!(
        [r("first").x, r("first").y, r("first").width],
        [4., 9., 93.]
    );
    assert_eq!(r("auto").width, 90.);
}

#[test]
fn rules_on_row_and_column_groups_and_rtl_tables_follow_the_grid() {
    let doc = parse(
        r#"<!doctype html><style>
        body{margin:0}table{width:200px;table-layout:fixed}td{height:20px;padding:0}
        #rtl{border-collapse:collapse}#rtl td:first-child{border-left:4px solid black}
        #rtl td:nth-child(2){border-right:4px solid green}
        </style>
        <table id=rows rules=rows><tr><td id=ra><td><tr><td><td></table>
        <table id=groups rules=groups><colgroup span=2></colgroup><colgroup></colgroup>
        <tbody><tr><td><td><td><tr><td><td><td><tbody><tr><td><td><td></table>
        <table id=rtl dir=rtl><tr><td id=x><td id=y></table>"#,
    );
    let page = calculate(&doc, 320.);
    let r = |id| bounds(&page, &doc, id);
    assert_eq!(r("rows").height, 41.);
    assert_eq!(r("ra").height, 20.5);
    assert_eq!(r("groups").height, 61.);
    assert_eq!([r("x").x, r("y").x], [100., 0.]);
}

#[test]
fn containment_controls_intrinsic_size_without_removing_visible_children() {
    let doc = parse(
        r#"<!doctype html><style>body{margin:0}
        section { display:inline-block;vertical-align:top; contain-intrinsic-size:120px 36px }
        div { width:200px;height:80px }
        #size { contain:size }
        #inline { contain:inline-size }
        #hidden { content-visibility:hidden }
        #query { container-type:size }
        #paint {width:72px;height:70px;contain:paint}
        #position {position:absolute;top:10px;left:12px;width:90px;height:90px}
        </style><section id=size><div id=overflow></div></section><section id=inline><div></div></section>
        <section id=hidden><div id=missing></div></section><section id=query><div></div></section>
        <section id=paint><div id=position></div></section>"#,
    );
    let page = calculate(&doc, 900.);
    let r = |id| bounds(&page, &doc, id);
    for id in ["size", "hidden", "query"] {
        assert_eq!([r(id).width, r(id).height], [120., 36.], "{id}");
    }
    assert_eq!([r("inline").width, r("inline").height], [120., 80.]);
    assert_eq!(r("overflow").height, 80.);
    assert!(
        page.box_rect(doc.element_by_id("missing").unwrap())
            .is_none()
    );
    assert_eq!(r("position").x, r("paint").x + 12.);
    assert_eq!(r("position").y, r("paint").y + 10.);
}

#[test]
fn auto_sizes_images_have_a_stable_placeholder_before_decode() {
    let doc = parse(
        r#"<!doctype html><style>body{margin:0}img{display:block}</style>
        <img id=a sizes=auto loading=lazy>
        <img id=b sizes="AUTO, 200px" loading=lazy width=100>
        <img id=c sizes=auto style="width:40%">
        <img id=d sizes=auto loading=lazy width=100 height=60>
        <img id=e sizes=auto style="max-width:120px;contain-intrinsic-size:320px 95px">"#,
    );
    let page = calculate(&doc, 390.);
    for (id, expected) in [
        ("a", [300., 150.]),
        ("b", [100., 150.]),
        ("c", [156., 150.]),
        ("d", [100., 60.]),
        ("e", [120., 95.]),
    ] {
        let rect = bounds(&page, &doc, id);
        assert_eq!([rect.width, rect.height], expected, "{id}");
    }
}

#[test]
fn custom_list_markers_and_overflow_strings_reach_text_fragments() {
    let document = parse(
        r#"<style>
        ol {list-style: inside symbols(alphabetic "A" "B")}
        div {font-size: 16px; width:40px; white-space:nowrap; overflow:hidden; text-overflow:"++"}
        </style><ol start=3><li>One</li><li>Two</li></ol><div>abcdefgh</div>"#,
    );
    let page = calculate(&document, 400.0);
    let text = page
        .fragments()
        .filter_map(|(_, f)| match &f.kind {
            FragmentKind::Text(p) => Some(p.text.trim()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for expected in ["AA", "AB", "abc", "++"] {
        assert!(text.contains(&expected), "{text:?}");
    }
}

#[test]
fn margins_collapse_through_parents_and_empty_blocks() {
    // CSS 2.1 section 8.3.1. Lines are 16px high with these metrics, and the
    // same structures were compared with Chrome.
    let document = parse(
        "<!doctype html><style>body{margin:8px}p{margin:16px 0}\
         .cf:before{content:'';display:table}</style>\
         <div id=a><p id=a1>x</p></div>\
         <div id=b style='padding:1px'><p id=b1>x</p></div>\
         <div id=c style='overflow:hidden'><p id=c1>x</p></div>\
         <div id=d><div style='margin:30px 0'></div><p id=d1>x</p></div>\
         <div id=e style='min-height:80px'><p>x</p></div><p id=e1>x</p>\
         <div id=f class=cf><p id=f1>x</p></div>\
         <div id=g style='margin-top:-10px'><p id=g1>x</p></div>",
    );
    let page = calculate(&document, 640.0);
    for (id, top, height) in [
        ("a", 16.0, 16.0),
        ("a1", 16.0, 16.0),
        ("b", 48.0, 50.0),
        ("b1", 65.0, 16.0),
        ("c", 98.0, 48.0),
        ("c1", 114.0, 16.0),
        ("d", 176.0, 16.0),
        ("d1", 176.0, 16.0),
        ("e", 208.0, 80.0),
        ("e1", 304.0, 16.0),
        ("f", 336.0, 32.0),
        ("f1", 352.0, 16.0),
        ("g", 374.0, 16.0),
        ("g1", 374.0, 16.0),
    ] {
        let rect = bounds(&page, &document, id);
        assert_eq!((rect.y, rect.height), (top, height), "{id}");
    }
}

#[test]
fn form_controls_have_natural_sizes_and_centered_labels() {
    fn texts(fragments: &[hayate::layout::Fragment], y: f64, out: &mut Vec<(String, f64)>) {
        for fragment in fragments {
            if let FragmentKind::Text(text) = &fragment.kind {
                out.push((text.text.clone(), y + fragment.rect.y));
            }
            texts(&fragment.children, y + fragment.rect.y, out);
        }
    }
    let document = parse(
        "<!doctype html><style>body{margin:0}input,button,select,textarea{font-size:16px;line-height:16px}</style>\
         <fieldset id=set><legend id=legend>Name</legend><div id=body style='height:20px'></div></fieldset>\
         <button id=tall style='height:40px;display:block'>Go</button>\
         <input id=label type=button value=Press style='display:block'>\
         <input id=reset type=reset style='display:block'>\
         <textarea id=area rows=4 cols=10 style='display:block'></textarea>\
         <select id=list style='display:block'><option>ab<option>abcd</select>\
         <input id=box type=checkbox checked style='display:block'>\
         <input id=plain type=checkbox checked style='display:block;appearance:none'>\
         <input id=field value=x style='display:block;height:40px;padding:0'>",
    );
    let page = calculate(&document, 640.0);
    // The legend covers the top border and the contents follow it.
    assert_eq!(bounds(&page, &document, "legend").y, 0.0);
    assert_eq!(bounds(&page, &document, "legend").width, 36.0);
    assert_eq!(bounds(&page, &document, "body").y, 21.6);
    let button = bounds(&page, &document, "tall");
    assert_eq!((button.width, button.height), (32.0, 40.0));
    let label = bounds(&page, &document, "label");
    assert_eq!((label.width, label.height), (56.0, 22.0));
    assert_eq!(bounds(&page, &document, "area").height, 70.0);
    // Four characters, the insets of a native list and its border.
    let list = bounds(&page, &document, "list");
    assert_eq!((list.width, list.height), (55.0, 20.0));
    let field = bounds(&page, &document, "field");
    assert_eq!(field.height, 44.0);
    let mut found = Vec::new();
    texts(&page.fragments, 0.0, &mut found);
    for (text, control, expected) in [
        ("Go", button, 12.0),
        ("Press", label, 3.0),
        ("x", field, 14.0),
    ] {
        let top = found.iter().find(|(value, _)| value == text).unwrap().1 - control.y;
        assert!((top - expected).abs() < 0.001, "{text}: {top}");
    }
    assert_eq!(found.iter().filter(|(text, _)| text == "✓").count(), 1);
}

#[test]
fn a_column_flex_container_applies_its_limits_before_sizing_items() {
    let document = parse(
        r#"<!doctype html><style>body { margin: 0 }
        section { display: flex; flex-direction: column; width: 100px }</style>
        <section id=menu style="max-height:300px"><div id=head style="height:40px;flex-shrink:0"></div>
            <div id=list style="overflow-y:auto;flex-grow:1"><div style="height:2000px"></div></div></section>
        <section id=page style="min-height:300px"><div id=main style="flex:1"></div>
            <div id=foot style="height:20px"></div></section>
        <section style="min-height:300px;justify-content:center"><div id=center style="height:40px"></div></section>
        <section id=wrap style="max-height:100px;flex-wrap:wrap"><div style="height:40px;width:50px"></div>
            <div style="height:40px;width:50px"></div><div id=next style="height:40px;width:50px"></div></section>"#,
    );
    let page = calculate(&document, 640.0);
    let vertical = |id| {
        let rect = bounds(&page, &document, id);
        (rect.y, rect.height)
    };
    assert_eq!(vertical("menu"), (0.0, 300.0));
    assert_eq!(vertical("list"), (40.0, 260.0));
    assert_eq!(vertical("main"), (300.0, 280.0));
    assert_eq!(vertical("foot"), (580.0, 20.0));
    assert_eq!(vertical("center"), (730.0, 40.0));
    assert_eq!(vertical("wrap"), (900.0, 80.0));
    assert_eq!(vertical("next"), (900.0, 40.0));
}
