//! The callback cap is shorter than the document watchdog. On a busy
//! machine the page thread may spend much of that interval off CPU.
use std::time::{Duration, Instant};

pub(super) struct CallbackClock {
    soft: Instant,
    hard: Instant,
    cpu_end: Duration,
}

impl CallbackClock {
    pub(super) fn start(soft: Instant, hard: Instant, budget: Duration) -> Option<Self> {
        Some(Self {
            soft,
            hard,
            cpu_end: thread_cpu_time()?.checked_add(budget)?,
        })
    }

    // Called at most once per task. Never move a deadline imposed by a
    // caller, or give back more than the callback's unused CPU allowance.
    fn remaining(&self, deadline: Instant, now: Instant, cpu: Duration) -> Option<Instant> {
        if deadline != self.soft || now >= self.hard || cpu >= self.cpu_end {
            return None;
        }
        let unused = (self.cpu_end - cpu).min(self.hard - now);
        Some(now + unused)
    }

    pub(super) fn resume_until(self, deadline: Instant, now: Instant) -> Option<Instant> {
        self.remaining(deadline, now, thread_cpu_time()?)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn thread_cpu_time() -> Option<Duration> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes one timespec to the supplied pointer.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) } != 0 {
        return None;
    }
    Some(Duration::new(
        time.tv_sec.try_into().ok()?,
        time.tv_nsec.try_into().ok()?,
    ))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn thread_cpu_time() -> Option<Duration> {
    None
}

#[test]
fn scheduler_delay_is_bounded_by_cpu_and_document_limits() {
    let start = Instant::now();
    let seconds = Duration::from_secs;
    let soft = start + seconds(6);
    let hard = start + seconds(10);
    let clock = CallbackClock {
        soft,
        hard,
        cpu_end: seconds(9),
    };
    assert_eq!(
        clock.remaining(soft, soft, seconds(7)),
        Some(start + seconds(8))
    );
    assert_eq!(clock.remaining(soft, soft, seconds(4)), Some(hard));
    assert_eq!(clock.remaining(soft, soft, seconds(9)), None);
    assert_eq!(clock.remaining(soft, hard, seconds(4)), None);
    assert_eq!(clock.remaining(start, soft, seconds(4)), None);
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
#[test]
fn callback_clock_never_overrides_a_shorter_deadline_or_leaks_to_another_job() {
    use super::{Limits, Realm};
    let mut realm = Realm::new(Limits::for_browsing());
    realm.reset_budget();
    let hard = realm.deadline.unwrap();
    realm.cap_task_budget();
    let soft = realm.deadline.unwrap();
    assert!(soft < hard);
    assert!(realm.callback_clock.is_some());
    realm.cap_task_budget();
    assert_eq!(realm.deadline, Some(soft));
    realm.deadline = Some(Instant::now());
    realm.charge_ticks = 4096;
    assert!(realm.check_time_budget().is_err());
    realm.reset_budget();
    realm.cap_task_budget();
    assert!(realm.callback_clock.is_some());
    realm.reset_budget();
    assert!(realm.callback_clock.is_none());
    assert!(realm.deadline.unwrap() >= hard);
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
#[test]
fn active_frame_credit_is_single_use_and_respects_shorter_budgets() {
    use super::{Limits, ScriptPage};
    let mut page = ScriptPage::parse("<p>frame</p>", Limits::for_browsing());
    page.set_callback_budget(Duration::from_secs(10));
    let realm = &mut page.realm;
    realm.reset_budget();
    let deadline = realm.deadline.unwrap();
    let clock = realm.callback_clock.as_ref().unwrap();
    assert_eq!(clock.hard - deadline, Duration::from_secs(5));
    assert_eq!(clock.remaining(deadline, deadline, clock.cpu_end), None);
    realm.limits.wall_clock = Some(Duration::from_secs(2));
    realm.reset_budget();
    assert!(realm.callback_clock.is_none());
}
