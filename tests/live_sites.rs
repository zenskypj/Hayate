//! Read-only smoke tests for public website entry points. These require internet access.

use std::{
    io::Read,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

use hayate::{
    browser::{Network, Page, address},
    css::Viewport,
    layout::FragmentKind,
    raster::RasterMeasurer,
};

struct Site {
    name: &'static str,
    url: &'static str,
    title: &'static str,
    content: &'static str,
}

const SITES: &[Site] = &[
    Site {
        name: "Wikipedia 日本語",
        url: "https://ja.wikipedia.org/wiki/Wayland",
        title: "Wikipedia",
        content: "ディスプレイサーバ",
    },
    Site {
        name: "Wikipedia English",
        url: "https://en.wikipedia.org/wiki/Rust_(programming_language)",
        title: "Wikipedia",
        content: "programming language",
    },
    Site {
        name: "YouTube",
        url: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
        title: "YouTube",
        content: "Me at the zoo",
    },
    Site {
        name: "Yahoo! JAPAN",
        url: "https://www.yahoo.co.jp/",
        title: "Yahoo!",
        content: "検索",
    },
    Site {
        name: "GitHub",
        url: "https://github.com/rust-lang/rust",
        title: "GitHub",
        content: "Empowering everyone to build reliable and efficient software",
    },
    Site {
        name: "Amazon Japan",
        url: "https://www.amazon.co.jp/",
        title: "Amazon",
        content: "カート",
    },
    Site {
        name: "NHK NEWS WEB",
        url: "https://news.web.nhk/newsweb",
        title: "NHK",
        content: "ニュース",
    },
    Site {
        name: "Reddit",
        url: "https://www.reddit.com/r/rust/",
        title: "Rust",
        content: "r/rust",
    },
];

const GOOGLE: Site = Site {
    name: "Google Search",
    url: "https://www.google.com/search?q=WebAssembly&hl=en",
    title: "Google",
    content: "webassembly.org",
};

const DUCKDUCKGO: Site = Site {
    name: "DuckDuckGo Search",
    url: "https://duckduckgo.com/?q=WebAssembly",
    title: "DuckDuckGo",
    content: "webassembly.org",
};

const WIKIPEDIA_SEARCH: Site = Site {
    name: "Wikipedia Search",
    url: "https://en.wikipedia.org/w/index.php?search=WebAssembly&title=Special%3ASearch",
    title: "WebAssembly - Wikipedia",
    content: "WebAssembly",
};

const BING_SEARCH: Site = Site {
    name: "Bing Search",
    url: "https://www.bing.com/search?q=WebAssembly",
    title: "WebAssembly - 検索",
    content: "WebAssembly",
};

const DUCKDUCKGO_HTML_SEARCH: Site = Site {
    name: "DuckDuckGo HTML Search",
    url: "https://html.duckduckgo.com/html/?q=WebAssembly",
    title: "WebAssembly at DuckDuckGo",
    content: "webassembly.org",
};

const DUCKDUCKGO_LITE_SEARCH: Site = Site {
    name: "DuckDuckGo Lite Search",
    url: "https://lite.duckduckgo.com/lite/?q=WebAssembly",
    title: "WebAssembly at DuckDuckGo",
    content: "webassembly.org",
};

fn compact(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn external_block_reason(
    status: Option<u16>,
    response_text: &str,
    has_google_verification_link: bool,
) -> Option<&'static str> {
    if status == Some(429) {
        Some("HTTP 429 rate limiting")
    } else if has_google_verification_link {
        Some("Google JavaScript verification response")
    } else if response_text
        .to_ascii_lowercase()
        .contains("anomalydetectionblock")
    {
        Some("DuckDuckGo anomalyDetectionBlock response")
    } else {
        None
    }
}

fn page_external_block_reason(page: &Page) -> Option<&'static str> {
    let verification_page = page
        .document()
        .walk(kaze::html::Document::ROOT)
        .any(|(_, node)| {
            node.attribute("href")
                .is_some_and(|href| href.contains("/httpservice/retry/enablejs"))
                || matches!(&node.kind, kaze::html::NodeKind::Text(text)
                if text.contains("/httpservice/retry/enablejs"))
        });
    let response_text = page
        .document()
        .walk(kaze::html::Document::ROOT)
        .filter_map(|(_, node)| match &node.kind {
            kaze::html::NodeKind::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>()
        .to_ascii_lowercase();
    external_block_reason(page.status(), &response_text, verification_page)
}

fn settle(page: &mut Page, network: &Network, cancel: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut updated = false;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let delay = [
            page.has_pending_fetch()
                .then_some(Duration::from_millis(10)),
            page.next_timer_delay(),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(delay) = delay.filter(|delay| *delay <= remaining) else {
            break;
        };
        thread::sleep(delay);
        updated |= page.scripts().poll_fetch();
        updated |= page.scripts().poll_timer();
    }
    if updated {
        network.refresh_assets(page, cancel);
    }
}

fn probe(site: &Site, width: f64, measure: &mut RasterMeasurer) -> Result<(), String> {
    let viewport = Viewport {
        width,
        height: 800.0,
    };
    // Asset workers re-exec the browser binary. This test runs inside Cargo's test executable.
    let network = Network::default().with_viewport(viewport);
    let cancel = AtomicBool::new(false);
    let url = address(site.url).map_err(|error| error.to_string())?;
    let mut page = network
        .load(url, &cancel)
        .map_err(|error| error.to_string())?;
    settle(&mut page, &network, &cancel);
    page.sync_script_url();
    let title = page.title();
    let status = page.status();
    let final_url = page.url().to_string();
    let script_errors = page.scripts().errors();
    let details = format!(
        "{final_url} [{status:?}] {title:?}, {} script errors",
        script_errors.len(),
    );
    let first_errors = script_errors
        .iter()
        .take(4)
        .map(|error| {
            error
                .to_string()
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect::<Vec<_>>();
    let details = if first_errors.is_empty() {
        details
    } else {
        format!("{details}; first script errors: {first_errors:?}")
    };
    if let Some(reason) = page_external_block_reason(&page) {
        return Err(format!("[external response] {reason}; {details}"));
    }
    if !status.is_some_and(|value| (200..300).contains(&value))
        || !compact(&title).contains(&compact(site.title))
    {
        return Err(details);
    }
    let layout = page.layout(viewport, measure);
    let first_viewports = layout
        .fragments()
        .filter_map(|(rect, fragment)| match &fragment.kind {
            FragmentKind::Text(text)
                if text.color.3 > 0
                    && text.font.size > 0.0
                    && rect.x >= 0.0
                    && rect.right() <= width + 1.0
                    && rect.y >= 0.0
                    && rect.bottom() <= 2.0 * viewport.height =>
            {
                Some(text.text.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    if !compact(&first_viewports).contains(&compact(site.content)) {
        let verification_page =
            page.document()
                .walk(hayate::html::Document::ROOT)
                .any(|(_, node)| {
                    node.attribute("href")
                        .is_some_and(|href| href.contains("/httpservice/retry/enablejs"))
                        || matches!(&node.kind, hayate::html::NodeKind::Text(text)
                    if text.contains("/httpservice/retry/enablejs"))
                });
        let response_text = page
            .document()
            .walk(hayate::html::Document::ROOT)
            .filter_map(|(_, node)| match &node.kind {
                hayate::html::NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>()
            .to_ascii_lowercase();
        let response_hint = external_block_reason(&response_text, verification_page)
            .map(|reason| format!("; external response classified as {reason}"))
            .unwrap_or_default();
        return Err(format!(
            "{details}; missing rendered content {:?} near the top",
            site.content,
        ));
    }
    eprintln!("{} @ {width}px: {details}", site.name);
    Ok(())
}

#[test]
fn challenge_responses_are_classified_separately_from_browser_failures() {
    assert_eq!(
        external_block_reason(Some(200), "JavaScript required", true),
        Some("Google JavaScript verification response")
    );
    assert_eq!(
        external_block_reason(Some(403), "anomalyDetectionBlock", false),
        Some("DuckDuckGo anomalyDetectionBlock response")
    );
    assert_eq!(
        external_block_reason(Some(429), "", false),
        Some("HTTP 429 rate limiting")
    );
    assert_eq!(external_block_reason(Some(200), "", false), None);
    assert_eq!(
        external_block_reason(Some(200), "webassembly.org", false),
        None
    );
}

fn assert_sites_render(sites: &[Site]) {
    hayate::fonts::initialize();
    let mut measure = RasterMeasurer::new().expect("initialize browser fonts");
    let mut failures = Vec::new();
    for site in sites {
        for width in [1280.0, 390.0] {
            if let Err(error) = probe(site, width, &mut measure) {
                failures.push(format!("{} @ {width}px: {error}", site.name));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn abe_legacy_frames_render_menu_and_content() {
    hayate::fonts::initialize();
    let width = 1100.0;
    let viewport = Viewport {
        width,
        height: 780.0,
    };
    let network = Network::default().with_viewport(viewport);
    let url = address("https://abehiroshi.la.coocan.jp/").unwrap();
    let page = network.load(url, &AtomicBool::new(false)).unwrap();
    let layout = page.layout(viewport, &mut RasterMeasurer::new().unwrap());
    assert_eq!(page.status(), Some(200));
    let text_at = |left| {
        layout
            .fragments()
            .filter_map(|(rect, fragment)| match &fragment.kind {
                FragmentKind::Text(text) if (rect.x < width * 0.18) == left => {
                    Some(text.text.as_str())
                }
                _ => None,
            })
            .collect::<String>()
    };
    assert!(text_at(true).contains("映画出演"));
    assert!(compact(&text_at(false)).contains("阿部寛のホームページ"));
    assert!(
        layout
            .fragments()
            .any(|(_, fragment)| matches!(fragment.kind, FragmentKind::TiledBackground(_)))
    );
    assert!(
        layout
            .fragments()
            .any(|(_, fragment)| matches!(fragment.kind, FragmentKind::Image(_)))
    );
    eprintln!(
        "{} [HTTP 200]: menu, heading, portrait and tiled background rendered",
        page.url()
    );
}

#[test]
fn main_content_renders_on_major_public_sites() {
    assert_sites_render(SITES);
}

#[test]
fn google_search_renders_results() {
    assert_sites_render(&[GOOGLE]);
}

#[test]
fn duckduckgo_search_renders_results() {
    assert_sites_render(&[DUCKDUCKGO]);
}

#[test]
fn wikipedia_search_renders_real_results() {
    assert_sites_render(&[WIKIPEDIA_SEARCH]);
}

#[test]
fn japanese_wikipedia_search_form_reaches_the_requested_article() {
    let network = Network::default();
    let cancel = AtomicBool::new(false);
    let mut page = network
        .load(address(SITES[0].url).unwrap(), &cancel)
        .unwrap_or_else(|error| panic!("[transport] Wikipedia search entry: {error}"));
    if let Some(reason) = page_external_block_reason(&page) {
        panic!("[external response] {reason}");
    }
    assert_eq!(page.status(), Some(200));
    let form = page
        .document()
        .element_by_id("searchform")
        .expect("Wikipedia search form");
    page.scripts()
        .evaluate(
            "document.querySelector('#searchform input[name=search]').value = 'ウェブブラウザ';",
        )
        .unwrap();
    let submission = page
        .form_submission(form, None)
        .unwrap()
        .expect("search submission");
    assert!(
        submission
            .url()
            .query_pairs()
            .any(|(key, value)| { key == "search" && value == "ウェブブラウザ" })
    );
    let result = network
        .submit(submission, &cancel)
        .unwrap_or_else(|error| panic!("[transport] Wikipedia search results: {error}"));
    if let Some(reason) = page_external_block_reason(&result) {
        panic!("[external response] {reason}");
    }
    assert_eq!(result.status(), Some(200));
    assert_eq!(result.url().host_str(), Some("ja.wikipedia.org"));
    assert!(
        result.title().contains("ウェブブラウザ"),
        "{}",
        result.title()
    );
}

#[test]
fn wikipedia_language_menu_links_receive_clicks_at_desktop_and_narrow_widths() {
    use hayate::{css::compile_selectors, html::Document, js::Value};

    fn find(page: &Page, selector: &str) -> hayate::html::NodeId {
        let selectors = compile_selectors(selector).unwrap();
        page.document()
            .walk(Document::ROOT)
            .find_map(|(id, _)| selectors[0].matches(page.document(), id).then_some(id))
            .unwrap_or_else(|| panic!("{selector} missing"))
    }

    hayate::fonts::initialize();
    let mut measure = RasterMeasurer::new().unwrap();
    let cancel = AtomicBool::new(false);
    for width in [1366.0, 412.0] {
        let viewport = Viewport {
            width,
            height: 800.0,
        };
        let network = Network::default().with_viewport(viewport);
        let mut page = network
            .load(address(SITES[0].url).unwrap(), &cancel)
            .unwrap();
        settle(&mut page, &network, &cancel);
        let trigger = find(&page, "#p-lang-btn-checkbox");
        let link = find(&page, "#p-lang-btn a[hreflang=en]");
        let layout = page.layout(viewport, &mut measure);
        let trigger_rect = layout.box_rect(trigger).unwrap();
        assert_eq!(
            layout.node_at(
                trigger_rect.x + trigger_rect.width / 2.0,
                trigger_rect.y + 4.0
            ),
            Some(trigger)
        );
        assert!(layout.box_rect(link).is_none());
        assert_eq!(
            page.scripts()
                .evaluate(
                    r#"const trigger = document.querySelector('#p-lang-btn-checkbox');
                   trigger.click();
                   trigger.checked"#
                )
                .unwrap(),
            Value::Boolean(true)
        );
        settle(&mut page, &network, &cancel);
        let layout = page.layout(viewport, &mut measure);
        let bounds = layout.box_rect(link).unwrap_or_else(|| {
            let display = page.scripts().evaluate(
                r#"const link = document.querySelector('#p-lang-btn a[hreflang=en]');
                const displays = [];
                for (let node = link; node && node.id !== 'p-lang-btn'; node = node.parentElement) {
                    displays.push(node.tagName + ':' + getComputedStyle(node).display);
                }
                displays.join(' > ')"#,
            );
            panic!(
                "{width}px: no layout box after enabling the language menu; ancestor display: {display:?}; script errors: {:?}",
                page.scripts().errors()
            )
        });
        assert!(
            bounds.x >= 0.0 && bounds.right() <= width,
            "{width}: {bounds:?}"
        );
        let hit = layout
            .node_at(bounds.x + 8.0, bounds.y + bounds.height / 2.0)
            .unwrap();
        let anchor = std::iter::successors(Some(hit), |&id| page.document().node(id).parent)
            .find(|&id| page.document().node(id).name() == Some("a"));
        assert_eq!(
            anchor,
            Some(link),
            "{width}: link was covered by another element"
        );
        let destination = page
            .link(hit)
            .expect("language menu hit must resolve to a link");
        assert_eq!(destination.host_str(), Some("en.wikipedia.org"));
        assert!(destination.path().starts_with("/wiki/Wayland"));
        assert!(
            page.scripts().click(hit).unwrap(),
            "{width}px: link click was canceled"
        );
        let article = network.load(destination, &cancel).unwrap();
        assert_eq!(article.status(), Some(200));
        assert_eq!(article.url().host_str(), Some("en.wikipedia.org"));
        assert!(article.url().path().starts_with("/wiki/Wayland"));
        assert!(article.title().contains("Wayland"));
        eprintln!("{width}px: {bounds:?} → {}", article.url());
    }
}

#[test]
fn bing_search_renders_real_results() {
    assert_sites_render(&[BING_SEARCH]);
}

#[test]
fn duckduckgo_html_search_renders_real_results() {
    assert_sites_render(&[DUCKDUCKGO_HTML_SEARCH]);
}

#[test]
fn duckduckgo_lite_search_renders_real_results() {
    assert_sites_render(&[DUCKDUCKGO_LITE_SEARCH]);
}

#[test]
fn google_official_custom_search_api_returns_result_data() {
    let api_key = std::env::var("GOOGLE_API_KEY")
        .expect("set GOOGLE_API_KEY to run the official Google Search API gate");
    let search_engine_id = std::env::var("GOOGLE_CSE_ID")
        .expect("set GOOGLE_CSE_ID to run the official Google Search API gate");
    let url = format!(
        "https://www.googleapis.com/customsearch/v1?key={api_key}&cx={search_engine_id}&q=WebAssembly"
    );
    let response = ureq::get(&url)
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .call()
        .expect("official Google Search API request failed");
    assert_eq!(response.status().as_u16(), 200);
    let mut body = String::new();
    response
        .into_body()
        .into_reader()
        .read_to_string(&mut body)
        .expect("could not read official Google Search API response");
    let payload: serde_json::Value =
        serde_json::from_str(&body).expect("official Google Search API returned invalid JSON");
    let items = payload
        .get("items")
        .and_then(serde_json::Value::as_array)
        .expect("official Google Search API response has no result items");
    assert!(
        !items.is_empty(),
        "official Google Search API returned no results"
    );
    assert!(
        items.iter().any(|item| {
            item.get("link")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|link| link.contains("webassembly"))
        }),
        "official Google Search API results did not contain a WebAssembly link"
    );
}

#[test]
fn configured_sitemap_pages_render_and_the_search_form_submits() {
    let Ok(site) = std::env::var("KAZE_TEST_SITEMAP_ORIGIN") else {
        eprintln!("Set KAZE_TEST_SITEMAP_ORIGIN to run the sitemap test.");
        return;
    };
    thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || check_sitemap_and_search(&site))
        .unwrap()
        .join()
        .unwrap();
}

fn check_sitemap_and_search(site: &str) {
    use hayate::{css::compile_selectors, html::Document};

    fn find(page: &Page, selector: &str) -> hayate::html::NodeId {
        let selectors = compile_selectors(selector).unwrap();
        page.document()
            .walk(Document::ROOT)
            .find_map(|(id, _)| selectors[0].matches(page.document(), id).then_some(id))
            .unwrap_or_else(|| panic!("{}: {selector} missing", page.url()))
    }

    let origin = address(site).expect("valid KAZE_TEST_SITEMAP_ORIGIN URL");
    let xml_url = origin.join("sitemap.xml").unwrap();
    let xml = ureq::get(xml_url.as_str())
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    let sitemap = roxmltree::Document::parse(&xml).unwrap();
    let mut urls = sitemap
        .descendants()
        .filter(|node| node.has_tag_name("loc"))
        .filter_map(|node| node.text())
        .map(|url| address(url).unwrap())
        .collect::<Vec<_>>();
    assert!(!urls.is_empty(), "XML sitemap has no page URLs");
    assert!(urls.iter().all(|url| url.origin() == origin.origin()));
    let xml_count = urls.len();
    let mut seen = urls
        .iter()
        .cloned()
        .collect::<std::collections::HashSet<_>>();

    let html_url = origin.join("sitemap").unwrap();
    let html = ureq::get(html_url.as_str())
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    let document = hayate::html::parse(&html);
    let (main, _) = document
        .walk(Document::ROOT)
        .find(|(_, node)| node.name() == Some("main"))
        .expect("HTML sitemap has no main content");
    for (_, node) in document.walk(main) {
        if node.name() == Some("a")
            && let Some(href) = node.attribute("href")
            && let Ok(mut url) = html_url.join(href)
            && url.origin() == origin.origin()
            && url != xml_url
        {
            url.set_fragment(None);
            if seen.insert(url.clone()) {
                urls.push(url);
            }
        }
    }
    assert!(urls.len() > xml_count, "HTML sitemap added no page URLs");
    eprintln!(
        "Sitemap coverage: {xml_count} XML entries, {} additional HTML pages",
        urls.len() - xml_count
    );
    hayate::fonts::initialize();
    let cancel = AtomicBool::new(false);
    let mut measure = RasterMeasurer::new().unwrap();
    for width in [1366.0, 390.0] {
        let viewport = Viewport {
            width,
            height: 800.0,
        };
        let network = Network::default().with_viewport(viewport);
        for url in &urls {
            let mut page = network.load(url.clone(), &cancel).unwrap();
            settle(&mut page, &network, &cancel);
            assert_eq!(page.status(), Some(200), "{url}");
            let layout = page.layout(viewport, &mut measure);
            let visible_text = layout.fragments().any(|(rect, fragment)| {
                rect.y >= 0.0
                    && rect.y < viewport.height
                    && rect.right() <= width + 1.0
                    && matches!(&fragment.kind, FragmentKind::Text(text)
                        if text.color.3 > 0 && !text.text.trim().is_empty())
            });
            assert!(visible_text, "{width} {url}: empty initial viewport");
            assert!(
                !layout.fragments().any(|(_, fragment)| {
                    matches!(&fragment.kind, FragmentKind::Text(text)
                        if text.text.contains("Application error:"))
                }),
                "{width} {url}: application error replaced the page"
            );
            eprintln!(
                "{width:.0}px {url} [{}] {}",
                page.status().unwrap(),
                page.title()
            );
        }

        let mut home = network.load(origin.clone(), &cancel).unwrap();
        settle(&mut home, &network, &cancel);
        let input = find(&home, "form[role=search] input[name=q]");
        let form = find(&home, "form[role=search]");
        let submitter = find(&home, "form[role=search] button[type=submit]");
        let layout = home.layout(viewport, &mut measure);
        let bounds = layout.box_rect(input).unwrap();
        assert_eq!(
            layout.node_at(bounds.x + 8.0, bounds.y + bounds.height / 2.0),
            Some(input)
        );
        home.scripts().edit_control(input, "Rust".into()).unwrap();
        assert!(
            home.scripts().click(submitter).unwrap(),
            "submit button click was canceled"
        );
        let mut results =
            if let Some(submission) = home.form_submission(form, Some(submitter)).unwrap() {
                assert!(
                    submission
                        .url()
                        .query_pairs()
                        .any(|(key, value)| key == "q" && value == "Rust")
                );
                network.submit(submission, &cancel).unwrap()
            } else {
                settle(&mut home, &network, &cancel);
                let destination = home
                    .scripts()
                    .take_navigation()
                    .and_then(|target| home.url().join(&target).ok())
                    .unwrap_or_else(|| {
                        home.sync_script_url();
                        home.url().clone()
                    });
                assert!(
                    destination
                        .query_pairs()
                        .any(|(key, value)| key == "q" && value == "Rust"),
                    "Search did not navigate: {destination}; script errors: {:?}",
                    home.scripts().errors()
                );
                network.load(destination, &cancel).unwrap()
            };
        settle(&mut results, &network, &cancel);
        assert_eq!(results.status(), Some(200));
        assert!(results.title().contains("Rust"), "{}", results.title());
        assert!(
            results
                .layout(viewport, &mut measure)
                .fragments()
                .any(|(rect, fragment)| {
                    rect.y < viewport.height
                        && matches!(&fragment.kind, FragmentKind::Text(text)
                            if text.color.3 > 0 && text.text.contains("検索結果"))
                })
        );
    }
}
