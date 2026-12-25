#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

// Keep short-lived resource workers from retaining a private arena each.
// jemalloc reads this pointer before main. Explicit _RJEM_MALLOC_CONF
// settings (including those supplied by the desktop launcher) take priority.
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
// SAFETY: this executable owns the prefixed configuration symbol. Its
// pointer refers to an immutable, NUL-terminated string for the process lifetime.
#[unsafe(export_name = "_rjem_malloc_conf")]
static ALLOCATOR_DEFAULTS: &std::ffi::c_char =
    unsafe { &*c"narenas:2,dirty_decay_ms:100,muzzy_decay_ms:0,tcache_max:4096".as_ptr() };

use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Read},
    process::ExitCode,
};

use hayate::{
    css::Viewport,
    html::{Document, FragmentContext, Namespace, NodeKind},
    js::{Limits, Realm, ScriptPage},
    raster::{RasterMeasurer, write_png},
    sandbox,
};

fn dump(document: &Document) {
    let mut pending = Vec::new();
    pending.extend(
        document
            .node(Document::ROOT)
            .children
            .iter()
            .rev()
            .map(|&id| (0, id)),
    );
    while let Some((depth, id)) = pending.pop() {
        let node = document.node(id);
        let padding = "  ".repeat(depth);
        match &node.kind {
            NodeKind::Document => {}
            NodeKind::Fragment => println!("| {padding}content"),
            NodeKind::ProcessingInstruction { target, data } => {
                println!("| {padding}<?{target} {data}?>")
            }
            NodeKind::Doctype {
                name,
                public_id,
                system_id,
            } => {
                if public_id.is_some() || system_id.is_some() {
                    println!(
                        "| {padding}<!DOCTYPE {name} \"{}\" \"{}\">",
                        public_id.as_deref().unwrap_or(""),
                        system_id.as_deref().unwrap_or("")
                    );
                } else {
                    println!("| {padding}<!DOCTYPE {name}>");
                }
            }
            NodeKind::Element {
                namespace,
                name,
                attributes,
            } => {
                let prefix = match namespace {
                    Namespace::Html => "",
                    Namespace::Svg => "svg ",
                    Namespace::MathMl => "math ",
                    Namespace::Other => "xml ",
                };
                println!("| {padding}<{prefix}{name}>");
                let mut attributes = attributes
                    .iter()
                    .map(|attr| {
                        let name = match attr.namespace.as_ref() {
                            Some(hayate::html::AttributeNamespace::Xmlns)
                                if attr.name == "xmlns" =>
                            {
                                "xmlns xmlns".into()
                            }
                            Some(_) => attr.name.replacen(':', " ", 1),
                            None => attr.name.clone(),
                        };
                        (name, &attr.value)
                    })
                    .collect::<Vec<_>>();
                attributes.sort_by(|a, b| a.0.cmp(&b.0));
                for (name, value) in attributes {
                    println!("| {padding}  {name}=\"{value}\"");
                }
            }
            NodeKind::Text(text) => println!("| {padding}\"{text}\""),
            NodeKind::Comment(text) => println!("| {padding}<!-- {text} -->"),
        }
        pending.extend(node.children.iter().rev().map(|&id| (depth + 1, id)));
    }
}

fn context(raw: &str) -> FragmentContext<'_> {
    let (namespace, name) = if let Some(name) = raw.strip_prefix("svg ") {
        (Namespace::Svg, name)
    } else if let Some(name) = raw.strip_prefix("math ") {
        (Namespace::MathMl, name)
    } else {
        (Namespace::Html, raw)
    };
    FragmentContext { namespace, name }
}

fn read_input(path: &OsStr) -> io::Result<String> {
    if path == "-" {
        let mut input = String::new();
        io::stdin().read_to_string(&mut input)?;
        Ok(input)
    } else {
        fs::read_to_string(path)
    }
}

fn viewport(dimensions: &[std::ffi::OsString]) -> Result<Viewport, Box<dyn std::error::Error>> {
    let mut pixels = [1000.0, 720.0];
    for (axis, value) in pixels.iter_mut().zip(dimensions) {
        *axis = value
            .to_str()
            .ok_or("invalid viewport dimension")?
            .parse::<u32>()?
            .into();
        if !(1.0..=16384.0).contains(axis) {
            return Err("viewport dimensions must be from 1 through 16384 pixels".into());
        }
    }
    Ok(Viewport {
        width: pixels[0],
        height: pixels[1],
    })
}

fn probe_url(
    url: &str,
    seconds: u64,
    clicks: &[(f64, f64)],
    shot: Option<&OsStr>,
    pre_script: Option<&OsStr>,
    script: Option<&OsStr>,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let _media_directory = if ["/usr/bin/ffmpeg", "/usr/bin/bwrap"]
        .iter()
        .all(|path| std::path::Path::new(path).is_file())
    {
        // A probe runs once per process. File-backed media must stay inside
        // the private directory passed to the decoding service.
        let directory = tempfile::tempdir()?;
        tempfile::env::override_temp_dir(directory.path())
            .map_err(|_| std::io::Error::other("probe temporary directory already configured"))?;
        hayate::browser::start_probe_media(&directory)?;
        Some(directory)
    } else {
        None
    };
    hayate::fonts::initialize();
    let viewport = Viewport {
        width: 1000.0,
        height: 800.0,
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let network = hayate::browser::Network::default()
        .with_default_extension_profile()
        .with_viewport(viewport)
        .with_isolated_processing();
    let mut page = network.load(hayate::browser::address(url)?, &cancel)?;
    page.enable_css_animations();
    println!("Probed {}", page.url());
    pump_page(
        &network,
        &mut page,
        viewport,
        std::time::Duration::from_secs(seconds),
    );
    report_page(page.scripts());
    if let Some(path) = pre_script {
        let source = read_input(path)?;
        match page.scripts().evaluate(&source) {
            Ok(value) => println!("Pre-evaluated to {value:?}"),
            Err(error) => println!("Pre-evaluation failed: {error}"),
        }
        pump_page(
            &network,
            &mut page,
            viewport,
            std::time::Duration::from_millis(600),
        );
        report_page(page.scripts());
    }
    for (index, &point) in clicks.iter().enumerate() {
        let mut measure = RasterMeasurer::new()?;
        page.click_at(&network, viewport, point, &cancel, &mut measure)?;
        println!("Clicked {index} at {} × {}", point.0, point.1);
        pump_page(
            &network,
            &mut page,
            viewport,
            std::time::Duration::from_secs(seconds),
        );
        report_page(page.scripts());
    }
    if let Some(path) = script {
        let source = read_input(path)?;
        match page.scripts().evaluate(&source) {
            Ok(value) => println!("Evaluated to {value:?}"),
            Err(error) => println!("Evaluation failed: {error}"),
        }
        pump_page(
            &network,
            &mut page,
            viewport,
            std::time::Duration::from_secs(seconds),
        );
        report_page(page.scripts());
    }
    for error in page.scripts().errors() {
        println!("script error: {error}");
    }
    for line in page.take_embedded_output() {
        println!("frame console: {line}");
    }
    for error in page.embedded_script_errors() {
        println!("frame script error: {error}");
    }
    if let Some(path) = shot {
        let mut measure = RasterMeasurer::new()?;
        let (layout, _) = page.render_layout(viewport, &mut measure, 1.0);
        let (width, height) = write_png(&layout, std::path::Path::new(path))?;
        println!("Wrote {width} × {height} PNG from {}", page.url());
    }
    Ok(())
}

fn report_page(scripts: &mut ScriptPage) {
    for line in scripts.take_output() {
        println!("console: {line}");
    }
}

fn pump_page(
    network: &hayate::browser::Network,
    page: &mut hayate::browser::Page,
    viewport: Viewport,
    budget: std::time::Duration,
) {
    use std::time::{Duration, Instant};

    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut measure = match RasterMeasurer::new() {
        Ok(measure) => measure,
        Err(error) => {
            eprintln!("Hayate: {error}");
            return;
        }
    };
    let deadline = Instant::now() + budget;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        report_page(page.scripts());
        let delay = [
            page.has_pending_fetch().then_some(Duration::from_millis(5)),
            page.next_timer_delay(),
            page.next_embedded_task_delay(),
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            page.file_video_delay(),
        ]
        .into_iter()
        .flatten()
        .min();
        match delay {
            Some(delay) if delay <= remaining => {
                std::thread::sleep(delay);
                // Live probes need the same media service as the desktop to
                // consume play requests and deliver decoded frames and events.
                #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                page.poll_file_video(network);
                let mut changed = page.scripts().poll_fetch();
                changed |= page.scripts().poll_timer_batch(Instant::now(), false);
                page.sync_script_url();
                if changed {
                    network.refresh_assets(page, &cancel);
                }
            }
            Some(_) => std::thread::sleep(Duration::from_millis(10)),
            None => std::thread::sleep(remaining.min(Duration::from_millis(20))),
        }
        if page.next_embedded_task_delay().is_some() {
            page.poll_embedded_tasks(&cancel);
        }
        let _ = page.render_layout(viewport, &mut measure, 1.0);
    }
}

fn render_url(
    url: &str,
    output: &OsStr,
    dimensions: &[std::ffi::OsString],
    script: Option<&OsStr>,
) -> Result<(), Box<dyn std::error::Error>> {
    let viewport = viewport(dimensions)?;
    hayate::fonts::initialize();
    let url = hayate::browser::address(url)?;
    let network = hayate::browser::Network::default()
        .with_default_extension_profile()
        .with_viewport(viewport)
        .with_isolated_processing();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut page = network.load(url, &cancel)?;
    let mut measure = RasterMeasurer::new()?;
    let mut settled = None;
    for _ in 0..5 {
        // A navigation can replace the document between passes.
        page.enable_css_animations();
        // An import() needs the loader. Return to the same wait afterwards, so
        // timers that were already due soon still run before the capture.
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let remaining = limit.saturating_duration_since(std::time::Instant::now());
            let changed = run_page_tasks(page.scripts(), remaining);
            let importing = page.scripts().has_pending_module_imports();
            if changed || importing {
                page.sync_script_url();
                network.refresh_assets(&mut page, &cancel);
            }
            // Resource refreshes interrupt the task pump. Resume an active
            // response within this pass instead of spending a layout pass on
            // every image or stylesheet inserted by a streamed answer.
            if std::time::Instant::now() >= limit
                || !(importing || changed && page.scripts().receiving_response_body())
            {
                break;
            }
        }
        let stop = std::time::Instant::now() + std::time::Duration::from_millis(350);
        while let Some(remaining) = stop.checked_duration_since(std::time::Instant::now()) {
            let Some(delay) = page
                .next_embedded_task_delay()
                .filter(|delay| *delay <= remaining)
            else {
                break;
            };
            std::thread::sleep(delay);
            page.poll_embedded_tasks(&cancel);
        }
        page.sync_script_url();
        let pending_before = page.has_pending_fetch() || page.next_timer_delay().is_some();
        let (mut layout, mut retry) = page.render_layout(viewport, &mut measure, 1.0);
        // A streamed section can depend on animationend to reveal its content
        // or request the next part. Sample short reveals as the window does,
        // without waiting indefinitely for a looping loading indicator.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while let Some(delay) = page.animation_frame_delay().filter(|delay| {
            until
                .checked_duration_since(std::time::Instant::now())
                .is_some_and(|left| *delay <= left)
        }) {
            std::thread::sleep(delay);
            if page.scripts().poll_fetch() | page.scripts().poll_timer() {
                page.sync_script_url();
                network.refresh_assets(&mut page, &cancel);
            }
            let (frame, again) = page.render_layout(viewport, &mut measure, 1.0);
            layout = frame;
            retry |= again;
        }
        let work_started =
            !pending_before && (page.has_pending_fetch() || page.next_timer_delay().is_some());
        if let Some(target) = page.scripts().take_navigation()
            && let Ok(next) = page.url().join(&target)
            && next != *page.url()
        {
            page = network.load(next, &cancel)?;
            continue;
        }
        if retry {
            network.refresh_assets(&mut page, &cancel);
        }
        if !retry
            && !work_started
            && !page.has_pending_fetch()
            && page.next_timer_delay() != Some(std::time::Duration::ZERO)
        {
            settled = Some(layout);
            break;
        }
    }
    // A stable parent layout does not imply that its embedded documents have loaded.
    if let Some(path) = script {
        let source = read_input(path)?;
        match page.scripts().evaluate(&source) {
            Ok(value) => println!("Evaluated to {value:?}"),
            Err(error) => eprintln!("Evaluation failed: {error}"),
        }
        // The script usually starts asynchronous work (open a menu, load a
        // frame), so pump the page for a few seconds before capturing.
        settled = None;
        let stop = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while let Some(remaining) = stop.checked_duration_since(std::time::Instant::now()) {
            if run_page_tasks(
                page.scripts(),
                remaining.min(std::time::Duration::from_millis(300)),
            ) {
                page.sync_script_url();
                network.refresh_assets(&mut page, &cancel);
            }
            match page
                .next_embedded_task_delay()
                .filter(|delay| *delay <= remaining)
            {
                Some(delay) => {
                    std::thread::sleep(delay);
                    page.poll_embedded_tasks(&cancel);
                }
                None => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        let _ = page.render_layout(viewport, &mut measure, 1.0);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while page.has_pending_embedded_loads() || page.has_pending_embedded_work() {
        if page.scripts().has_pending_window_tasks()
            && let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now())
        {
            if run_page_tasks(
                page.scripts(),
                remaining.min(std::time::Duration::from_secs(5)),
            ) {
                page.sync_script_url();
                network.refresh_assets(&mut page, &cancel);
                settled = None;
            }
            continue;
        }
        let Some(delay) = page
            .next_embedded_task_delay()
            .filter(|delay| std::time::Instant::now() + *delay < deadline)
        else {
            eprintln!("Capture reached the time limit while loading embedded documents.");
            break;
        };
        std::thread::sleep(delay);
        if page.poll_embedded_tasks(&cancel) {
            settled = Some(page.render_layout(viewport, &mut measure, 1.0).0);
        }
    }
    if page.load_deferred_images_for_print(&network, &cancel) {
        settled = None;
    }
    let layout = settled.unwrap_or_else(|| page.render_layout(viewport, &mut measure, 1.0).0);
    for line in page.scripts().take_output() {
        println!("console: {line}");
    }
    for message in page.scripts().errors() {
        eprintln!("{message}");
    }
    let (width, height) = write_png(&layout, std::path::Path::new(output))?;
    println!("Wrote {width} × {height} PNG from {}", page.url());
    Ok(())
}

fn run_page_tasks(page: &mut ScriptPage, limit: std::time::Duration) -> bool {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + limit;
    let mut changed = false;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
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
        std::thread::sleep(delay);
        changed |= page.poll_fetch();
        changed |= page.poll_timer();
        if page.needs_script_resources() || page.has_pending_module_imports() {
            break;
        }
    }
    changed
}

fn render_html(
    path: &OsStr,
    output: &OsStr,
    dimensions: &[std::ffi::OsString],
) -> Result<(), Box<dyn std::error::Error>> {
    let viewport = viewport(dimensions)?;
    hayate::fonts::initialize();
    let source = read_input(path)?;
    let mut page = ScriptPage::parse_at_viewport(&source, Limits::default(), viewport);
    run_page_tasks(&mut page, std::time::Duration::from_secs(1));
    let mut measure = RasterMeasurer::new()?;
    let mut layout = page.render_layout(viewport, &mut measure);
    for _ in 0..4 {
        if !page.poll_timer() {
            break;
        }
        layout = page.render_layout(viewport, &mut measure);
    }
    for error in page.errors() {
        eprintln!("{error}");
    }
    let (width, height) = write_png(&layout, std::path::Path::new(output))?;
    println!("Wrote {width} × {height} PNG");
    Ok(())
}

// This runs before main creates any worker threads. Children inherit the
// opt-in configuration; sandboxed children never open the diagnostic file.
fn configure_diagnostic_options(arguments: &mut Vec<std::ffi::OsString>) -> Result<(), String> {
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--log-unsupported" {
            if index + 1 == arguments.len() {
                return Err("--log-unsupported requires a JSONL output path".into());
            }
            let path = arguments.remove(index + 1);
            arguments.remove(index);
            let mut modes = env::var("KAZE_LOG").unwrap_or_default();
            if !modes.split(',').any(|mode| mode.trim() == "unsupported") {
                if !modes.is_empty() {
                    modes.push(',');
                }
                modes.push_str("unsupported");
            }
            // SAFETY: main has not started threads or called host libraries.
            unsafe {
                env::set_var("KAZE_LOG", modes);
                env::set_var("KAZE_UNSUPPORTED_LOG", path);
            }
        } else if arguments[index] == "--log-unsupported-full-urls" {
            arguments.remove(index);
            // SAFETY: same single-threaded initialization as above.
            unsafe {
                env::set_var("KAZE_LOG_URLS", "full");
            }
        } else {
            index += 1;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1).collect::<Vec<_>>();
    if arguments == ["--cookie-service"] {
        return match hayate::desktop::run_cookie_service() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate Cookie service: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let Err(error) = configure_diagnostic_options(&mut arguments) {
        eprintln!("Hayate: {error}");
        return ExitCode::FAILURE;
    }
    let worker = arguments
        .first()
        .is_some_and(|arg| arg == "--engine-worker" || arg == "--sandbox-worker");
    let private =
        arguments.iter().any(|arg| arg == "--private") || env::var_os("KAZE_PRIVATE").is_some();
    hayate::diagnostics::initialize(worker, private);
    hayate::diagnostics::set_page_url(&url::Url::parse("about:blank").unwrap());
    let _diagnostic_flush = hayate::diagnostics::FlushOnExit;
    #[cfg(windows)]
    if arguments == ["--prepare-installed-worker"] {
        let result = sandbox::prepare_installed_worker();
        let report = match &result {
            Ok(()) => String::from("CSS and page AppContainer workers passed isolation checks."),
            Err(error) => format!("Hayate Windows sandbox: {error}"),
        };
        if let Ok(executable) = env::current_exe()
            && let Some(directory) = executable.parent().and_then(std::path::Path::parent)
        {
            let encoded: Vec<u8> = std::iter::once(0xfeffu16)
                .chain(report.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect();
            let _ = fs::write(directory.join("css-sandbox-install.log"), encoded);
        }
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => {
                eprintln!("{report}");
                ExitCode::FAILURE
            }
        };
    }
    #[cfg(windows)]
    if let Some((flag, args)) = arguments.split_first() {
        let result = match flag.to_str() {
            Some("--page-sandbox-probe") => Some(sandbox::run_page_probe(args)),
            Some("--check-page-sandbox") if args.is_empty() => {
                Some(sandbox::check_installed_page_worker())
            }
            _ => None,
        };
        if let Some(result) = result {
            return match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Hayate page sandbox: {error}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    match arguments.split_first() {
        Some((flag, args)) if flag == "--engine-worker" => {
            return match hayate::desktop::run_engine_worker(args) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Hayate page engine: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some((flag, args)) if flag == "--sandbox" => return sandboxed(args, false),
        Some((flag, args)) if flag == "--sandbox-worker" => return sandboxed(args, true),
        _ => {}
    }
    run(&arguments)
}

fn sandboxed(arguments: &[std::ffi::OsString], worker: bool) -> ExitCode {
    let report = |error| {
        eprintln!("Hayate sandbox: {error}");
        ExitCode::FAILURE
    };
    let flags = match arguments {
        [switch, remaining @ ..] if switch == "--script-off" => remaining,
        _ => arguments,
    };
    if worker && arguments == ["--decode-image", "-"] {
        if let Err(error) = sandbox::restrict() {
            return report(error.to_string());
        }
        return match hayate::resources::run_image_worker(io::stdin().lock(), io::stdout().lock()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if worker && arguments == ["--render-pdf", "-"] {
        if let Err(error) = sandbox::restrict() {
            return report(error.to_string());
        }
        return match hayate::pdf::run_pdf_worker(io::stdin().lock(), io::stdout().lock()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if worker && arguments == ["--tokenize-css", "-"] {
        if let Err(error) = sandbox::restrict() {
            return report(error.to_string());
        }
        return match hayate::css::run_stylesheet_worker(io::stdin().lock(), io::stdout().lock()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => report(error.to_string()),
        };
    }
    if worker && arguments == ["--extension-packet", "-"] {
        if let Err(error) = sandbox::restrict() {
            return report(error.to_string());
        }
        return match run_extension_worker() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => report(error.to_string()),
        };
    }
    let path = match flags {
        [mode, path]
            if ["--run-js", "--check-js", "--run-html", "--parse-html"]
                .iter()
                .any(|item| mode == *item) =>
        {
            path
        }
        [mode, _, path] if mode == "--parse-fragment" => path,
        _ => return report("expected an HTML or JavaScript parser or runner".to_owned()),
    };
    if worker {
        if path != "-" {
            return report("the worker accepts input on stdin".to_owned());
        }
        if let Err(error) = sandbox::restrict() {
            return report(error.to_string());
        }
        return run(arguments);
    }
    const MAX_INPUT: u64 = 2 * 1024 * 1024;
    let read = |reader: &mut dyn Read| -> io::Result<String> {
        let mut source = String::new();
        reader.take(MAX_INPUT + 1).read_to_string(&mut source)?;
        if source.len() as u64 > MAX_INPUT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "input exceeds 2 MiB",
            ));
        }
        Ok(source)
    };
    let result = if path == "-" {
        read(&mut io::stdin().lock())
    } else {
        fs::File::open(path).and_then(|mut input| read(&mut input))
    };
    let source = match result {
        Ok(source) => source,
        Err(error) => return report(error.to_string()),
    };
    let mut args = arguments.to_vec();
    *args.last_mut().unwrap() = "-".into();
    match sandbox::run(&args, &source) {
        Ok(status) => match status.code().and_then(|code| u8::try_from(code).ok()) {
            Some(code) => ExitCode::from(code),
            None => report(format!("worker terminated with {status}")),
        },
        Err(error) => report(error.to_string()),
    }
}

fn run_extension_worker() -> Result<(), Box<dyn std::error::Error>> {
    let limit = Limits::default().source_bytes as u64;
    let mut input = String::new();
    io::stdin().take(limit + 1).read_to_string(&mut input)?;
    if input.len() as u64 > limit {
        return Err("extension packet exceeds the input limit".into());
    }
    let packet: serde_json::Value = serde_json::from_str(&input)?;
    let id = packet["id"]
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("invalid extension ID")?;
    let mut realm = Realm::default();
    realm.extension_context(id, &packet["manifest"].to_string());
    for script in packet["scripts"]
        .as_array()
        .ok_or("missing background scripts")?
    {
        let result = realm.evaluate(script.as_str().ok_or("invalid background script")?);
        for line in realm.take_output() {
            println!("{line}");
        }
        result?;
    }
    Ok(())
}

fn manage_extensions(arguments: &[std::ffi::OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let _ = hayate::browser::settings::Settings::load();
    use hayate::extensions::registry::{InstallOutcome, Registry};
    use serde_json::json;

    match arguments {
        [flag, listing] | [flag, listing, _] if flag == "--install-extension" => {
            use std::io::{IsTerminal, Write};
            let yes = arguments.get(2).is_some_and(|flag| flag == "--yes");
            if arguments.len() == 3 && !yes {
                return Err(hayate::ui!(
                    "確認を省略するには --yes を指定してください。",
                    "Use --yes to skip confirmation."
                )
                .into());
            }
            let listing = url::Url::parse(&listing.to_string_lossy())?;
            let mut registry = Registry::open_default()?;
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let prepared = hayate::browser::Network::default().prepare_extension_install(
                &listing,
                &mut registry,
                &cancel,
            )?;
            eprintln!("{}", prepared.request.disclosure());
            let mut approved = yes;
            if prepared.request.confirmation_required && !yes {
                if !std::io::stdin().is_terminal() {
                    return Err(hayate::ui!(
                        "権限の許可が必要です。対話端末で確認するか --yes を明示してください。",
                        "Permission required. Confirm in a terminal or explicitly pass --yes."
                    )
                    .into());
                }
                let confirm = |question: &str| -> std::io::Result<bool> {
                    eprint!("{question} [yes/no]: ");
                    std::io::stderr().flush()?;
                    let mut answer = String::new();
                    std::io::stdin().read_line(&mut answer)?;
                    Ok(answer.trim().eq_ignore_ascii_case("yes"))
                };
                approved = confirm(hayate::ui!(
                    "これらの権限を許可してインストールしますか？",
                    "Grant these permissions and install?"
                ))?;
                if approved && prepared.request.permissions.powerful() {
                    approved = confirm(hayate::ui!(
                        "強い権限を要求しています。本当にインストールしますか？",
                        "Powerful permissions requested. Install anyway?"
                    ))?;
                }
            }
            let outcome = registry.confirm_install(prepared, approved, &cancel)?;
            let (status, entry) = match outcome {
                InstallOutcome::Installed(entry) => ("installed", entry),
                InstallOutcome::Updated(entry) => ("updated", entry),
                InstallOutcome::Unchanged(entry) => ("unchanged", entry),
            };
            println!(
                "{}",
                json!({"status": status, "store": entry.store, "id": entry.id, "name": entry.name, "version": entry.version, "enabled": entry.enabled})
            );
        }
        [flag] if flag == "--list-extensions" => {
            let entries = Registry::open_default()?.entries()?.into_iter()
                .map(|entry| json!({"store": entry.store, "id": entry.id, "name": entry.name, "version": entry.version, "source": entry.source, "enabled": entry.enabled}))
                .collect::<Vec<_>>();
            println!("{}", json!(entries));
        }
        [flag, store, id]
            if (flag == "--enable-extension" || flag == "--disable-extension")
                && (store == "chrome" || store == "firefox") =>
        {
            let mut registry = Registry::open_default()?;
            if !registry.set_enabled(
                &store.to_string_lossy(),
                &id.to_string_lossy(),
                flag == "--enable-extension",
            )? {
                return Err(hayate::ui!(
                    "拡張機能が登録されていません。",
                    "Extension not installed."
                )
                .into());
            }
        }
        [flag, store, id]
            if flag == "--remove-extension" && (store == "chrome" || store == "firefox") =>
        {
            let mut registry = Registry::open_default()?;
            if !registry.remove(&store.to_string_lossy(), &id.to_string_lossy())? {
                return Err(hayate::ui!(
                    "拡張機能が登録されていません。",
                    "Extension not installed."
                )
                .into());
            }
        }
        _ => {
            return Err(hayate::ui!(
                "拡張機能の操作に必要な引数を指定してください。",
                "Specify the arguments for the extension action."
            )
            .into());
        }
    }
    Ok(())
}

fn run(arguments: &[std::ffi::OsString]) -> ExitCode {
    if arguments.first().is_some_and(|flag| flag == "--private") {
        let rest = &arguments[1..];
        let skip = usize::from(rest.first().is_some_and(|flag| flag == "--browse"));
        let addresses = rest[skip..]
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        return match hayate::desktop::run_private(addresses) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().is_some_and(|flag| {
        flag == "--install-extension"
            || flag == "--list-extensions"
            || flag == "--enable-extension"
            || flag == "--disable-extension"
            || flag == "--remove-extension"
    }) {
        return match manage_extensions(arguments) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let [flag, listing, path] = arguments
        && flag == "--download-extension"
    {
        let result = (|| {
            let url = url::Url::parse(&listing.to_string_lossy())?;
            let output = std::path::absolute(path)?;
            hayate::browser::Network::default().download_extension(
                &url,
                &output,
                &std::sync::atomic::AtomicBool::new(false),
            )
        })();
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let [flag, path] = arguments
        && flag == "--run-extension"
    {
        return match hayate::extensions::background_packet(std::path::Path::new(path))
            .and_then(|packet| sandbox::run(&["--extension-packet".into(), "-".into()], &packet))
        {
            Ok(status) if status.success() => ExitCode::SUCCESS,
            Ok(status) => {
                eprintln!("Hayate: extension worker returned {status}");
                ExitCode::FAILURE
            }
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let [flag, path] = arguments
        && flag == "--inspect-extension"
    {
        return match hayate::extensions::manifest(std::path::Path::new(path)) {
            Ok(manifest) => {
                println!("{manifest:#}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }

    if arguments.is_empty()
        || arguments.first().is_some_and(|flag| flag == "--browse")
        || arguments
            .first()
            .is_some_and(|value| !value.to_string_lossy().starts_with('-'))
    {
        let skip = usize::from(arguments.first().is_some_and(|flag| flag == "--browse"));
        let addresses = arguments
            .iter()
            .skip(skip)
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        return match hayate::desktop::run(addresses) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments
        .first()
        .is_some_and(|flag| flag == "--bench-navigation")
    {
        let [_, source, destination] = arguments else {
            eprintln!("Usage: hayate --bench-navigation SOURCE_URL ARTICLE_URL");
            return ExitCode::FAILURE;
        };
        return match hayate::desktop::benchmark_navigation(
            &source.to_string_lossy(),
            &destination.to_string_lossy(),
        ) {
            Ok(result) => {
                println!("{result}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Hayate navigation benchmark: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().is_some_and(|flag| flag == "--probe-url") {
        let mut url = None;
        let mut seconds = 5;
        let mut clicks = Vec::new();
        let mut shot = None;
        let mut pre_script = None;
        let mut script = None;
        let mut rest = arguments[1..].iter();
        while let Some(argument) = rest.next() {
            match argument.to_str() {
                Some("--seconds") => {
                    seconds = rest
                        .next()
                        .and_then(|value| value.to_str())
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(seconds);
                }
                Some("--click") => {
                    if let Some((x, y)) = rest
                        .next()
                        .and_then(|value| value.to_str())
                        .and_then(|value| value.split_once(','))
                    {
                        if let (Ok(x), Ok(y)) = (x.trim().parse(), y.trim().parse()) {
                            clicks.push((x, y));
                        }
                    }
                }
                Some("--eval-before") => pre_script = rest.next(),
                Some("--eval") => script = rest.next(),
                Some("--shot") => shot = rest.next(),
                _ => url = argument.to_str(),
            }
        }
        let Some(url) = url else {
            eprintln!("Hayate: expected an address for --probe-url");
            return ExitCode::FAILURE;
        };
        return match probe_url(
            url,
            seconds,
            &clicks,
            shot.map(|path| path.as_os_str()),
            pre_script.map(|path| path.as_os_str()),
            script.map(|path| path.as_os_str()),
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let [flag, url, output, dimensions @ ..] = arguments
        && flag == "--render-url"
        && dimensions.len() <= 2
    {
        return match render_url(&url.to_string_lossy(), output, dimensions, None) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }

    // `--render-eval` keeps the probe's script hook for interactive states
    // (open a menu, submit a form) and then captures the settled layout.
    if let [flag, url, script, output, dimensions @ ..] = arguments
        && flag == "--render-eval"
        && dimensions.len() <= 2
    {
        return match render_url(
            &url.to_string_lossy(),
            output,
            dimensions,
            Some(script.as_os_str()),
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }

    if let [flag, path, output, dimensions @ ..] = arguments
        && flag == "--render-html"
        && dimensions.len() <= 2
    {
        return match render_html(path, output, dimensions) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let [flag, path] = arguments {
        if flag == "--run-js" || flag == "--run-html" || flag == "--check-js" {
            let input = match read_input(path) {
                Ok(input) => input,
                Err(error) => {
                    eprintln!("Hayate: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if flag == "--check-js" {
                return match hayate::js::check_script(&input) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                };
            }
            if flag == "--run-js" {
                let mut realm = Realm::default();
                let result = realm.evaluate(&input);
                for line in realm.take_output() {
                    println!("{line}");
                }
                return match result {
                    Ok(value) => {
                        if value != hayate::js::Value::Undefined {
                            println!("{}", realm.describe(&value));
                        }
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                };
            }
            let mut page = ScriptPage::parse(&input, Limits::default());
            run_page_tasks(&mut page, std::time::Duration::from_secs(1));
            for line in page.take_output() {
                eprintln!("console.log: {line}");
            }
            dump(page.document());
            for error in page.errors() {
                eprintln!("{error}");
            }
            return if page.errors().is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
    }
    let (scripting, flags) = match arguments.split_first() {
        Some((flag, flags)) if flag == "--script-off" => (false, flags),
        _ => (true, arguments),
    };
    let input = match flags {
        [flag, path] if flag == "--parse-html" => Some((None, path)),
        [flag, raw_context, path] if flag == "--parse-fragment" => raw_context
            .to_str()
            .map(|value| (Some(context(value)), path)),
        _ => None,
    };
    if let Some((fragment, path)) = input {
        let source = read_input(path);
        match source {
            Ok(source) => {
                dump(&hayate::html::parse_input(&source, fragment, scripting));
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Hayate: {error}");
                ExitCode::FAILURE
            }
        }
    } else {
        println!(
            "Hayate engine {}\nGlobal options: --log-unsupported <output.jsonl> [--log-unsupported-full-urls]\nUsage: hayate [--private] [--browse] [address ...]\n       hayate [--script-off] (--parse-html <path|-> | --parse-fragment <context> <path|->)\n       hayate [--sandbox] (--run-js | --check-js | --run-html) <path|->\n       hayate --render-html <path|-> <output.png> [width [height]]\n       hayate --render-url <url> <output.png> [width [height]]\n       hayate (--inspect-extension | --run-extension) <directory|xpi|crx>\n       hayate --download-extension <store-listing-url> <output-file>\n       hayate --install-extension <store-listing-url> [--yes]\n       hayate --list-extensions\n       hayate (--enable-extension | --disable-extension | --remove-extension) <chrome|firefox> <id>",
            env!("CARGO_PKG_VERSION")
        );
        if arguments.is_empty() || arguments == ["--help"] {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}
