//! Smoke-test an unmodified Speedometer 3.1 deployment using Hayate's page
//! loader, scripts, event loop and layout. This is a headless diagnostic. It
//! does not present frames to a display and is not a comparative score.
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use hayate::{
    browser::{Network, Page, address},
    css::Viewport,
    raster::RasterMeasurer,
};

fn text(page: &Page, id: &str) -> String {
    let document = page.document();
    document
        .element_by_id(id)
        .map(|node| document.text_content(node))
        .unwrap_or_default()
}

fn run(url: &str, timeout: Duration, callback: Duration) -> Result<(), Box<dyn std::error::Error>> {
    let viewport = Viewport {
        width: 1280.0,
        height: 800.0,
    };
    let network = Network::default().with_viewport(viewport);
    let cancel = AtomicBool::new(false);
    let mut measure = RasterMeasurer::new()?;
    let start = Instant::now();
    let mut page = network.load(address(url)?, &cancel)?;
    page.scripts().set_callback_budget(callback);
    if page.status().is_some_and(|status| status >= 400) {
        return Err(format!("HTTP {:?}", page.status()).into());
    }
    let mut progress = String::new();
    let mut layout = true;
    let mut frames = 0;
    loop {
        for line in page.scripts().take_output() {
            eprintln!("console {line}");
        }
        for line in page.take_embedded_output() {
            eprintln!("frame console {line}");
        }
        let mut errors: Vec<_> = page
            .scripts()
            .errors()
            .iter()
            .map(ToString::to_string)
            .collect();
        errors.extend(page.embedded_script_errors().map(|error| error.to_string()));
        if !errors.is_empty() {
            return Err(errors.join("\n").into());
        }
        let state = format!(
            "{} {}",
            text(&page, "info-label"),
            text(&page, "info-progress")
        );
        if state != progress {
            eprintln!("{:?} {state} (frames={frames})", start.elapsed());
            progress = state;
        }
        let result = text(&page, "result-number");
        if !result.trim().is_empty() {
            if result
                .parse::<f64>()
                .is_ok_and(|v| v.is_finite() && v > 0.0)
            {
                println!(
                    "Completed in {:?}, {frames} layouts, reported value {result}",
                    start.elapsed()
                );
                return Ok(());
            }
            return Err(format!("Invalid Speedometer result {result:?}").into());
        }
        if start.elapsed() >= timeout {
            return Err(format!(
                "Timeout after {:?} at {progress} (frames={frames})",
                start.elapsed()
            )
            .into());
        }
        if page.scripts().poll_fetch() | page.scripts().poll_timer() | page.scripts().poll_storage()
        {
            page.sync_script_url();
            network.refresh_assets(&mut page, &cancel);
            layout = true;
        }
        layout |= page.poll_embedded_tasks(&cancel);
        if layout {
            let (_, retry) = page.render_layout(viewport, &mut measure, 1.0);
            frames += 1;
            if retry {
                network.refresh_assets(&mut page, &cancel);
            }
            layout = retry;
        }
        let delay = page
            .next_timer_delay()
            .into_iter()
            .chain(page.next_embedded_task_delay())
            .min()
            .unwrap_or(Duration::from_millis(8));
        if !delay.is_zero() {
            std::thread::sleep(delay.min(Duration::from_millis(8)));
        }
    }
}

fn main() {
    hayate::fonts::initialize();
    let mut args = std::env::args().skip(1);
    let Some(url) = args.next() else {
        eprintln!(
            "Usage: speedometer 'URL?startAutomatically&iterationCount=1' [timeout_seconds] [callback_seconds]"
        );
        std::process::exit(2);
    };
    let seconds = args
        .next()
        .map_or(Ok(300), |s| s.parse::<u64>())
        .expect("timeout in seconds");
    let callback = args.next().map_or(Ok(2), |s| s.parse::<u64>()).unwrap_or(0);
    if !(1..=10).contains(&callback) || args.next().is_some() {
        eprintln!("callback_seconds must be between 1 and 10");
        std::process::exit(2);
    }
    let result = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            run(
                &url,
                Duration::from_secs(seconds),
                Duration::from_secs(callback),
            )
            .map_err(|err| err.to_string())
        })
        .unwrap()
        .join()
        .unwrap();
    if let Err(err) = result {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
