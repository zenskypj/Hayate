//! Run one Web Platform Test document without using the user's browser profile.
use std::{
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use hayate::{
    browser::{Network, Page, address},
    css::Viewport,
    html::Document,
    raster::{RasterMeasurer, write_png},
};
use serde_json::{Value, json};

const REPORT: &str = "__KAZE_WPT_RESULT__";

fn pending_marker(page: &Page) -> bool {
    page.document()
        .walk(Document::ROOT)
        .filter(|(_, node)| matches!(node.name(), Some("html" | "svg")))
        .any(|(_, node)| {
            node.attribute("class").is_some_and(|classes| {
                classes
                    .split_ascii_whitespace()
                    .any(|class| matches!(class, "reftest-wait" | "test-wait"))
            })
        })
}

fn probe(
    kind: &str,
    url: &str,
    timeout: Duration,
    output: &Path,
    ca: &Path,
    viewport: Viewport,
) -> Result<Value, Box<dyn std::error::Error>> {
    let harness = matches!(kind, "testharness" | "test262");
    let network = Network::default()
        .with_viewport(viewport)
        .with_conformance_timeout(timeout)
        .with_conformance_test_ca(&std::fs::read(ca)?)?;
    let network = match kind {
        "testharness" | "reftest" | "crashtest" => network.with_wpt_allocations(),
        _ => network,
    };
    let cancel = AtomicBool::new(false);
    let mut page = network.load(address(url)?, &cancel)?;
    if page.status().is_some_and(|status| status >= 400) {
        return Ok(json!({"status": "load_error", "reason": format!("HTTP {:?}", page.status())}));
    }
    let mut measure = RasterMeasurer::new()?;
    let deadline = Instant::now() + timeout;
    let mut quiet_since = Instant::now();
    loop {
        for line in page.scripts().take_output() {
            if kind == "testharness"
                && let Some(command) = line.strip_prefix("__HAYATE_WPT_CLICK__")
            {
                let (serial, x, y, sx, sy): (u32, f64, f64, f64, f64) =
                    serde_json::from_str(command)?;
                if !(0.0..viewport.width).contains(&x) || !(0.0..viewport.height).contains(&y) {
                    return Err("Click outside viewport".into());
                }
                page.click_at(&network, viewport, (x + sx, y + sy), &cancel, &mut measure)?;
                page.scripts()
                    .evaluate(&format!("window.__hayateFinishClick({serial})"))?;
            }
            if harness && let Some(report) = line.strip_prefix(REPORT) {
                let report = serde_json::from_str::<Value>(report)?;
                if kind == "test262"
                    && report["status"] == 0
                    && report["subtests"]
                        .as_array()
                        .is_some_and(|tests| tests.iter().all(|test| test["status"] == 0))
                {
                    let errors: Vec<_> = page
                        .embedded_script_errors()
                        .take(5)
                        .map(|error| error.to_string())
                        .collect();
                    if !errors.is_empty() {
                        return Ok(
                            json!({"status": "harness_error", "report": report, "errors": errors,
                            "reason": "the Test262 wrapper reported success after an unreported frame error"}),
                        );
                    }
                }
                return Ok(json!({"status": "report", "report": report}));
            }
        }
        let work = page.scripts().poll_fetch()
            | page.scripts().poll_timer()
            | page.scripts().poll_storage();
        if work {
            page.sync_script_url();
            network.refresh_assets(&mut page, &cancel);
            quiet_since = Instant::now();
        }
        if page.poll_embedded_tasks(&cancel) {
            quiet_since = Instant::now();
        }
        if let Some(location) = page.scripts().take_navigation()
            && let Ok(destination) = page.url().join(&location)
            && destination != *page.url()
        {
            page = network.load(destination, &cancel)?;
            quiet_since = Instant::now();
        }
        let (mut layout, retry) = page.render_layout(viewport, &mut measure, 1.0);
        if retry {
            network.refresh_assets(&mut page, &cancel);
            quiet_since = Instant::now();
        }
        let idle = !retry
            && !page.has_pending_fetch()
            && !page.has_pending_embedded_loads()
            && !page.has_pending_embedded_work()
            && page.next_timer_delay() != Some(Duration::ZERO)
            && !pending_marker(&page);
        if !harness && idle && quiet_since.elapsed() >= Duration::from_millis(40) {
            if kind == "reftest" {
                // WPT compares viewport screenshots. Hayate's usual PNG mode
                // captures the whole document, including content below the fold.
                layout.container.width = viewport.width;
                layout.container.height = viewport.height;
                write_png(&layout, output)?;
            }
            return Ok(json!({"status": "complete"}));
        }
        if Instant::now() >= deadline {
            let errors = page
                .scripts()
                .errors()
                .iter()
                .take(5)
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            return Ok(json!({"status": "timeout", "errors": errors,
                "reason": if harness { "testharness did not report completion" } else { "document did not settle" }}));
        }
        let delay = page
            .next_timer_delay()
            .into_iter()
            .chain(page.next_embedded_task_delay())
            .min()
            .unwrap_or(Duration::from_millis(10));
        std::thread::sleep(delay.clamp(Duration::from_millis(1), Duration::from_millis(10)));
    }
}

fn main() {
    hayate::fonts::initialize();
    let mut arguments = std::env::args().skip(1);
    let (Some(kind), Some(url), Some(timeout), Some(output), Some(ca)) = (
        arguments.next(),
        arguments.next(),
        arguments.next(),
        arguments.next(),
        arguments.next(),
    ) else {
        eprintln!("usage: wpt_probe KIND URL TIMEOUT_SECONDS OUTPUT.png CA.pem [WIDTH HEIGHT]");
        std::process::exit(2);
    };
    let timeout: u64 = match timeout.parse() {
        Ok(seconds @ 1..=120) => seconds,
        _ => {
            eprintln!("timeout must be between 1 and 120 seconds");
            std::process::exit(2);
        }
    };
    let dimensions: Vec<_> = arguments.map(|s| s.parse::<u32>().ok()).collect();
    let (width, height) = match dimensions.as_slice() {
        [] => (800, 600),
        [Some(width @ 1..=8192), Some(height @ 1..=8192)] if width * height <= 16_777_216 => {
            (*width, *height)
        }
        _ => {
            eprintln!("expected a viewport of at most 8192 per side and 16777216 pixels");
            std::process::exit(2);
        }
    };
    let result = probe(
        &kind,
        &url,
        Duration::from_secs(timeout),
        Path::new(&output),
        Path::new(&ca),
        Viewport {
            width: f64::from(width),
            height: f64::from(height),
        },
    )
    .unwrap_or_else(|error| json!({"status": "load_error", "reason": error.to_string()}));
    println!("{result}");
}
