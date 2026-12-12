use super::*;
use crate::browser::address;
use serde_json::{Value, json};

const VIEWPORT_WIDTH: i32 = 1280;
const VIEWPORT_HEIGHT: i32 = 800;
const SETTLE_TIMEOUT: Duration = Duration::from_secs(30);

pub fn benchmark_navigation(start_url: &str, destination: &str) -> Result<Value, String> {
    crate::fonts::initialize();
    let destination = address(destination).map_err(|error| error.to_string())?;
    let (sender, views) = mpsc::channel();
    let network = Network::default()
        .with_isolated_processing()
        .with_interactive_loading();
    let mut session = Session::new(sender, network, 100);
    session.viewport = Viewport {
        width: f64::from(VIEWPORT_WIDTH),
        height: f64::from(VIEWPORT_HEIGHT),
    };
    session.handle(Command::Navigate {
        action: Action::Address(start_url.to_owned(), None),
        version: 1,
        scroll: 0.0,
        cancel: Arc::default(),
    });
    let ready = views
        .try_iter()
        .any(|view| view.committed && view.frame.is_some());
    if !ready {
        return Err(format!(
            "could not display the starting page: {}",
            session.status
        ));
    }
    if !settle(&mut session, &views, Instant::now() + SETTLE_TIMEOUT) {
        return Err("starting page did not finish loading within 30 seconds".into());
    }
    let source = session.page.as_ref().unwrap().url().clone();
    let (x, y, scroll) = link_point(&session, &destination)
        .ok_or_else(|| format!("no clickable link to {destination} on {source}"))?;
    let clicked = Instant::now();
    session.handle(Command::Click {
        document: session.document,
        version: 2,
        x,
        y,
        input: PointerClick::default(),
        scroll,
        cancel: Arc::default(),
    });
    let view = views
        .try_iter()
        .find(|view| view.committed && view.frame.is_some())
        .ok_or_else(|| format!("click did not commit a new page: {}", session.status))?;
    let committed = clicked.elapsed();
    let status = session.page.as_ref().and_then(Page::status);
    if !status.is_some_and(|code| (200..300).contains(&code)) {
        return Err(format!("destination returned {status:?}: {}", view.url));
    }
    paint(view.frame.as_ref().unwrap())?;
    let first_paint = clicked.elapsed();
    let complete = settle(&mut session, &views, clicked + SETTLE_TIMEOUT);
    paint(&Frame::new(
        session
            .layout
            .as_ref()
            .ok_or("missing final layout")?
            .clone(),
    ))?;
    let elapsed = clicked.elapsed();

    let page = session.page.as_mut().unwrap();
    let landed = page.url().to_string();
    let counts = page.resources();
    let (images, failed_images) = (counts.images.len(), counts.failed_images.len());
    let scripts = page.scripts();
    let timing = scripts.evaluate("JSON.stringify(performance.getEntriesByType('navigation')[0])");
    let timing: Option<Value> = match timing {
        Ok(crate::js::Value::String(text)) => serde_json::from_str(&text.to_string_lossy()).ok(),
        _ => None,
    };
    Ok(json!({
        "source": source.as_str(),
        "link": destination.as_str(),
        "destination": landed,
        "viewport": [VIEWPORT_WIDTH, VIEWPORT_HEIGHT],
        "click": [x, y - scroll],
        "scroll": scroll,
        "commit_ms": committed.as_secs_f64() * 1000.0,
        "first_paint_ms": first_paint.as_secs_f64() * 1000.0,
        "complete_ms": complete.then(|| elapsed.as_secs_f64() * 1000.0),
        "observed_ms": elapsed.as_secs_f64() * 1000.0,
        "images": images,
        "failed_images": failed_images,
        "script_errors": scripts.errors().len(),
        "navigation_timing": timing,
    }))
}

fn link_point(session: &Session, url: &Url) -> Option<(f64, f64, f64)> {
    let page = session.page.as_ref()?;
    let layout = session.layout.as_ref()?;
    let document = page.document();
    let matching_links: std::collections::HashSet<_> = document
        .walk(crate::html::Document::ROOT)
        .filter(|(id, node)| node.name() == Some("a") && page.link(*id).as_ref() == Some(url))
        .map(|(id, _)| id)
        .collect();
    let matches = |node| {
        std::iter::once(node)
            .chain(forms::ancestors(document, node))
            .any(|id| matching_links.contains(&id))
    };
    let mut below_viewport = None;
    for (rect, fragment) in layout.fragments() {
        if fragment.node.is_none_or(|node| !matches(node)) {
            continue;
        }
        let x = (rect.x.max(0.0) + rect.right().min(session.viewport.width)) / 2.0;
        let y = rect.y + rect.height / 2.0;
        if x < 0.0
            || x >= session.viewport.width
            || y < 0.0
            || layout.node_at(x, y).is_none_or(|node| !matches(node))
        {
            continue;
        }
        if y < session.viewport.height {
            return Some((x, y, 0.0));
        }
        below_viewport.get_or_insert((x, y, y - session.viewport.height / 2.0));
    }
    below_viewport
}

fn settle(session: &mut Session, views: &mpsc::Receiver<View>, deadline: Instant) -> bool {
    // An idle window includes timers that enqueue additional resources just
    // after the previous load finishes. Recurring timers alone do not hold it.
    const IDLE: Duration = Duration::from_millis(150);
    let mut quiet_since = Instant::now();
    loop {
        session.poll_scripts();
        let updated = views
            .try_iter()
            .fold(false, |updated, view| updated | view.frame.is_some());
        let pending = session.page.as_ref().is_some_and(|page| {
            page.has_pending_images()
                || page.has_pending_fetch()
                || page.has_pending_embedded_loads()
                || page.has_pending_embedded_work()
        }) || session.script_redraw.is_some();
        if pending || updated {
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= IDLE {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn paint(frame: &Frame) -> Result<(), String> {
    frame
        .tile(VIEWPORT_WIDTH, VIEWPORT_HEIGHT, 1.0, 0.0)
        .map(drop)
        .map_err(|error| error.to_string())
}
