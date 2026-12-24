//! Cross-thread notification only. DOM events are always dispatched on the
//! owning tab after the current JavaScript stack has unwound.
use std::{
    cell::{Cell, OnceCell},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

#[derive(Default)]
pub(crate) struct PendingInput {
    pub navigation: AtomicUsize,
    pub interaction: AtomicUsize,
    pub notify: OnceLock<Box<dyn Fn(u64) + Send + Sync>>,
    slow: AtomicU64,
}

thread_local! {
    static FIRST_CHECK: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
    static PENDING: OnceCell<Arc<PendingInput>> = const { OnceCell::new() };
}

pub(crate) fn install(input: Arc<PendingInput>) {
    PENDING.with(|slot| assert!(slot.set(input).is_ok()));
}

pub(crate) fn pending() -> bool {
    PENDING.with(|slot| {
        slot.get().is_some_and(|input| {
            input.navigation.load(Ordering::Relaxed) != 0
                || input.interaction.load(Ordering::Relaxed) != 0
        })
    })
}

// Only explicit cancellation may unwind a running JavaScript job.
// Ordinary interaction is observed by the scheduler between jobs.
pub(crate) fn cancelled() -> bool {
    PENDING.with(|slot| {
        slot.get()
            .is_some_and(|input| input.navigation.load(Ordering::Relaxed) != 0)
    })
}

// An Esc arriving after a callback returns must never abort the next job.
const STOP: u64 = u64::MAX;

impl PendingInput {
    pub(crate) fn stop_script(&self, serial: u64) {
        if serial != 0 {
            let _ = self
                .slow
                .compare_exchange(serial, STOP, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

pub(super) fn interrupt(now: std::time::Instant) -> bool {
    PENDING.with(|slot| {
        let Some(input) = slot.get() else {
            return false;
        };
        if input.navigation.load(Ordering::Relaxed) != 0 {
            return true;
        }
        let Some(notify) = input.notify.get() else {
            return false;
        };
        let Some(start) = FIRST_CHECK.get() else {
            FIRST_CHECK.set(Some(now));
            return false;
        };
        if now.duration_since(start) < std::time::Duration::from_millis(1500) {
            return false;
        }
        match input.slow.load(Ordering::Relaxed) {
            STOP => true,
            0 => {
                let serial = SERIAL.get() + 1;
                SERIAL.set(serial);
                input.slow.store(serial, Ordering::Relaxed);
                notify(serial);
                false
            }
            _ => false,
        }
    })
}

/// A job the person was told about, and can stop, may outlive its time budget.
/// The ceiling still ends a runaway script nobody is watching.
const REPORTED_JOB_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

pub(super) fn stoppable(now: std::time::Instant) -> bool {
    let recent = FIRST_CHECK
        .get()
        .is_some_and(|start| now.duration_since(start) < REPORTED_JOB_LIMIT);
    recent
        && PENDING.with(|slot| {
            slot.get().is_some_and(|input| {
                input.notify.get().is_some()
                    && !matches!(input.slow.load(Ordering::Relaxed), 0 | STOP)
            })
        })
}

pub(crate) fn end_job() {
    if FIRST_CHECK.take().is_some() {
        PENDING.with(|slot| {
            if let Some(input) = slot.get()
                && input.slow.swap(0, Ordering::Relaxed) != 0
                && let Some(notify) = input.notify.get()
            {
                notify(0);
            }
        });
    }
}

#[test]
fn slow_script_stop_only_applies_to_the_reported_job() {
    std::thread::spawn(|| {
        let input = Arc::new(PendingInput::default());
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(
            input
                .notify
                .set(Box::new(move |id| tx.send(id).unwrap()))
                .is_ok()
        );
        install(input.clone());
        input.interaction.store(1, Ordering::Relaxed);
        for serial in 1..=2 {
            let now = std::time::Instant::now();
            assert!(!interrupt(now));
            let later = now + std::time::Duration::from_secs(2);
            assert!(!interrupt(later));
            assert_eq!(rx.try_recv(), Ok(serial));
            input.stop_script(serial - 1);
            assert!(!interrupt(later));
            input.stop_script(serial);
            assert!(interrupt(later));
            end_job();
            assert_eq!(rx.try_recv(), Ok(0));
        }
        input.navigation.store(1, Ordering::Relaxed);
        assert!(interrupt(std::time::Instant::now()));
    })
    .join()
    .unwrap();
}

#[test]
fn reported_jobs_outlive_the_time_budget_until_stopped_or_too_old() {
    std::thread::spawn(|| {
        let input = Arc::new(PendingInput::default());
        install(input.clone());
        let start = std::time::Instant::now();
        let after = |seconds| start + std::time::Duration::from_secs(seconds);
        assert!(!interrupt(start));
        assert!(!stoppable(after(10)), "nobody can stop this job");
        assert!(input.notify.set(Box::new(|_| {})).is_ok());
        assert!(!interrupt(start));
        assert!(!stoppable(after(1)), "not reported yet");
        assert!(!interrupt(after(2)));
        assert!(stoppable(after(10)));
        assert!(!stoppable(after(60)));
        input.stop_script(1);
        assert!(!stoppable(after(10)));
        end_job();
        assert!(!stoppable(after(10)));
    })
    .join()
    .unwrap();
}
