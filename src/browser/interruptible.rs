//! Keep blocking transport waits off the interactive document thread.
use super::{AtomicBool, AtomicUsize, Duration, Instant, Kind, Load, LoadError, Ordering};
use std::sync::{Arc, mpsc};

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Load<'_> {
    pub(super) fn io<T: Send + 'static>(
        &self,
        kind: Kind,
        run: impl FnOnce(&AtomicBool) -> T + Send + 'static,
    ) -> Result<T, LoadError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(LoadError::Cancelled);
        }
        // Images and fonts already run on workers. Bound outstanding sockets
        // when a user repeatedly replaces a navigation to an unresponsive host.
        if !self.network.interactive
            || !matches!(
                kind,
                Kind::Document | Kind::Frame | Kind::Script | Kind::Module | Kind::Stylesheet
            )
            || ACTIVE
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < 16).then_some(n + 1)
                })
                .is_err()
        {
            return Ok(run(self.cancel));
        }
        let slot = Slot;
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("hayate-http".into())
            .spawn(move || {
                let _slot = slot;
                if !cancelled.load(Ordering::Relaxed) {
                    let _ = tx.send(run(&cancelled));
                }
            })
            .map_err(ureq::Error::Io)?;
        loop {
            let result = rx.recv_timeout(Duration::from_millis(10));
            if self.cancel.load(Ordering::Relaxed) {
                stop.store(true, Ordering::Relaxed);
                return Err(LoadError::Cancelled);
            }
            if Instant::now() >= self.deadline {
                stop.store(true, Ordering::Relaxed);
                return Err(LoadError::Budget);
            }
            match result {
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(LoadError::Cancelled),
            }
        }
    }
}
