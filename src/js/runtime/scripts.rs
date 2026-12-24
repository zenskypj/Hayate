//! Only immutable syntax crosses threads. Realms, bindings, DOM access and
//! microtask checkpoints remain on the page thread.
use super::{Error, Expr, Function, Stmt, execution_plan::FunctionPlan, parser};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicUsize, Ordering},
};

pub(super) type Parsed = Result<Arc<[Stmt]>, Error>;

pub(super) struct Builtin {
    pub source: &'static str,
    tree: OnceLock<Parsed>,
}

impl Builtin {
    const fn new(source: &'static str) -> Self {
        Self {
            source,
            tree: OnceLock::new(),
        }
    }

    pub fn parse(&self) -> Parsed {
        self.tree.get_or_init(|| parser::parse(self.source)).clone()
    }
}

pub(super) static ARRAY_FROM_ASYNC: Builtin = Builtin::new(include_str!("array_from_async.js"));
pub(super) static PLATFORM: Builtin = Builtin::new(include_str!("platform.js"));
pub(super) static CACHE_STORAGE: Builtin = Builtin::new(include_str!("cache_storage.js"));
pub(super) static INDEXED_DB: Builtin = Builtin::new(include_str!("indexed_db.js"));
pub(super) static FONT_LOADING: Builtin = Builtin::new(include_str!("font_loading.js"));
pub(super) static TYPED_OM: Builtin = Builtin::new(include_str!("css_typed_om.js"));
pub(super) static GEOMETRY: Builtin = Builtin::new(include_str!("geometry.js"));
pub(super) static SVG: Builtin = Builtin::new(include_str!("dom/svg.js"));
pub(super) static HTML_APIS: Builtin = Builtin::new(include_str!("dom/html_apis.js"));
pub(super) static STREAM_TEE: Builtin = Builtin::new(include_str!("streams_tee.js"));
pub(super) static STREAM_STANDARD: Builtin = Builtin::new(include_str!("streams/standard.js"));
pub(super) static STREAMS: Builtin = Builtin::new(include_str!("streams_extras.js"));
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) static CLEAR_KEY: Builtin = Builtin::new(include_str!("clear_key.js"));
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) static MEDIA_SOURCE: Builtin = Builtin::new(include_str!("media_source.js"));
pub(super) static EDITING: Builtin = Builtin::new(include_str!("editing.js"));
pub(super) static DOM: Builtin = Builtin::new(include_str!("dom_extras.js"));
pub(super) static CHARACTER_DATA: Builtin = Builtin::new(include_str!("dom_character_data.js"));
pub(super) static XHR: Builtin = Builtin::new(concat!(
    "(() => {\n",
    include_str!("xhr_decode.js"),
    "\n",
    include_str!("xml_http_request.js"),
    include_str!("event_source.js"),
    "\n})();"
));
pub(super) static WORKER_XHR: Builtin = Builtin::new(concat!(
    "(() => {\n",
    include_str!("xhr_decode.js"),
    "\n",
    include_str!("worker_xhr.js"),
    "\n})();"
));
pub(super) static SIGNALING: Builtin = Builtin::new(include_str!("rtc_signaling.js"));
#[cfg(any(target_os = "linux", windows))]
pub(super) static RTC: Builtin = Builtin::new(include_str!("rtc_data_bridge.js"));

// Bound both running parsers and trees waiting for their turn to execute.
// Very large scripts can expand substantially and stay on the main parser.
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) struct PreparedScript {
    pub statements: Arc<[Stmt]>,
    pub plans: Vec<(Arc<Function>, FunctionPlan)>,
}

impl PreparedScript {
    fn parse(source: &str) -> Result<Self, Error> {
        let statements = parser::parse(source)?;
        // Compile only declarations called directly at the top level. The
        // actual lookup and call still happen at run time (including rebinding).
        let called: crate::hash::HashSet<_> = statements
            .iter()
            .filter_map(|stmt| {
                let Stmt::Expression(Expr::Call(target, ..)) = stmt else {
                    return None;
                };
                let Expr::Name(name) = target.as_ref() else {
                    return None;
                };
                Some(name.as_str())
            })
            .take(32)
            .collect();
        let mut plans = Vec::new();
        let mut remaining = 256 * 1024usize;
        for stmt in statements.iter() {
            let Stmt::Function(function) = stmt else {
                continue;
            };
            if !function
                .name
                .as_deref()
                .is_some_and(|name| called.contains(name))
            {
                continue;
            }
            let plan = FunctionPlan::new(function);
            let Some(bytes) = remaining.checked_sub(plan.retained_bytes()) else {
                break;
            };
            remaining = bytes;
            plans.push((Arc::clone(function), plan));
            if plans.len() == 16 {
                break;
            }
        }
        Ok(Self { statements, plans })
    }
}

pub(super) struct ParseTask<T = PreparedScript>(std::thread::JoinHandle<(Slot, Result<T, Error>)>);

impl ParseTask {
    pub fn start(source: &Arc<String>, limit: usize) -> Option<Self> {
        Self::with_parser(Arc::clone(source), limit, PreparedScript::parse)
    }
}

impl<T: Send + 'static> ParseTask<T> {
    pub fn with_parser(
        source: Arc<String>,
        limit: usize,
        parse: fn(&str) -> Result<T, Error>,
    ) -> Option<Self> {
        if !(32 * 1024..=2 * 1024 * 1024).contains(&source.len())
            || source.len() > limit
            // Syntax diagnostics use thread-local page context.
            || crate::diagnostics::enabled()
        {
            return None;
        }
        IN_FLIGHT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < 2).then_some(n + 1)
            })
            .ok()?;
        let slot = Slot;
        std::thread::Builder::new()
            .name("hayate-js-parse".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || (slot, parse(&source)))
            .ok()
            .map(Self)
    }

    pub fn finish(self) -> Option<Result<T, Error>> {
        self.0.join().ok().map(|(_, result)| result)
    }
}

// Keep at most two deferred downloads (including completed sources waiting
// for their turn). Parse slots are separately shared with module scripts.
static DOWNLOADS: AtomicUsize = AtomicUsize::new(0);
struct DownloadSlot;
impl Drop for DownloadSlot {
    fn drop(&mut self) {
        DOWNLOADS.fetch_sub(1, Ordering::Relaxed);
    }
}

type Downloaded = (Arc<String>, url::Url, Option<ParseTask>);
pub(crate) struct ScriptDownload {
    stop: Arc<std::sync::atomic::AtomicBool>,
    worker: std::thread::JoinHandle<()>,
    result: std::sync::mpsc::Receiver<(DownloadSlot, Option<Downloaded>)>,
}

impl ScriptDownload {
    pub(crate) fn start(
        limit: usize,
        fetch: impl FnOnce(&std::sync::atomic::AtomicBool) -> Option<(String, url::Url)>
        + Send
        + 'static,
    ) -> Option<Self> {
        DOWNLOADS
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < 2).then_some(n + 1)
            })
            .ok()?;
        let slot = DownloadSlot;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel = Arc::clone(&stop);
        let (sender, result) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("hayate-script".into())
            .spawn(move || {
                let source = fetch(&cancel).map(|(text, url)| {
                    let source = Arc::new(text);
                    let task = ParseTask::start(&source, limit);
                    (source, url, task)
                });
                let _ = sender.send((slot, source));
            })
            .ok()?;
        Some(Self {
            stop,
            result,
            worker,
        })
    }

    pub(super) fn ready(&self) -> bool {
        self.worker.is_finished()
    }

    pub(super) fn finish(self, cancelled: impl Fn() -> bool) -> Option<Downloaded> {
        use std::sync::mpsc::RecvTimeoutError;
        while !cancelled() {
            match self
                .result
                .recv_timeout(std::time::Duration::from_millis(10))
            {
                Ok((_, source)) => return source,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        None
    }
}

impl Drop for ScriptDownload {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[test]
fn prepare_only_directly_called_top_level_declarations() {
    let script =
        PreparedScript::parse("function cold() {} function hot(x) { return x + 1 } hot(1);")
            .unwrap();
    assert_eq!(script.plans.len(), 1);
    assert_eq!(script.plans[0].0.name.as_deref(), Some("hot"));
    assert!(script.plans[0].1.slot_program().is_some());
}
