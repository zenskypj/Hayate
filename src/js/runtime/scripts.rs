//! Only immutable syntax crosses threads. Realms, bindings, DOM access and
//! microtask checkpoints remain on the page thread.
use super::{Error, Stmt, parser};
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
pub(super) static STREAMS: Builtin = Builtin::new(include_str!("streams_extras.js"));
pub(super) static DOM: Builtin = Builtin::new(include_str!("dom_extras.js"));
pub(super) static CHARACTER_DATA: Builtin = Builtin::new(include_str!("dom_character_data.js"));
pub(super) static XHR: Builtin = Builtin::new(include_str!("xml_http_request.js"));
pub(super) static WORKER_XHR: Builtin = Builtin::new(include_str!("worker_xhr.js"));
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

pub(super) struct ParseTask<T = Arc<[Stmt]>>(std::thread::JoinHandle<(Slot, Result<T, Error>)>);

impl ParseTask {
    pub fn start(source: &Arc<String>, limit: usize) -> Option<Self> {
        Self::with_parser(Arc::clone(source), limit, parser::parse)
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
