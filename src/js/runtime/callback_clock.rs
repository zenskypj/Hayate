//! The callback cap is shorter than the document watchdog. On a busy
//! machine the page thread may spend much of that interval off CPU.
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct CallbackClock {
    soft: Instant,
    hard: Instant,
    cpu_end: Duration,
}

pub(super) struct DispatchTime {
    wall: Instant,
    cpu: Option<Duration>,
}

impl DispatchTime {
    pub(super) fn now() -> Self {
        Self {
            wall: Instant::now(),
            cpu: thread_cpu_time(),
        }
    }
}

impl CallbackClock {
    pub(super) fn start(soft: Instant, hard: Instant, budget: Duration) -> Option<Self> {
        Some(Self {
            soft,
            hard,
            cpu_end: thread_cpu_time()?.checked_add(budget)?,
        })
    }

    pub(super) fn clamp(&mut self, limit: Instant) {
        self.hard = self.hard.min(limit);
    }

    // A synchronous event forwarded to a different realm runs its own
    // handlers on this thread. Count that time against the document, but
    // not twice against the dispatcher's callback. Never move a caller's
    // shorter limit, replenish an expired job, or change the hard deadline.
    pub(super) fn finish_dispatch(
        &mut self,
        deadline: &mut Instant,
        start: DispatchTime,
        end: DispatchTime,
    ) {
        if *deadline != self.soft || end.wall >= self.soft || self.soft >= self.hard {
            return;
        }
        let credit = end
            .wall
            .saturating_duration_since(start.wall)
            .min(self.hard - self.soft);
        self.soft += credit;
        if let (Some(before), Some(after)) = (start.cpu, end.cpu) {
            self.cpu_end += after.saturating_sub(before).min(credit);
        }
        *deadline = self.soft;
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

#[cfg(windows)]
fn thread_cpu_time() -> Option<Duration> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentThread, GetThreadTimes},
    };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the current-thread pseudo-handle is valid for this call and
    // the four non-overlapping FILETIME values are writable.
    if unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return None;
    }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    let total = ticks(kernel).checked_add(ticks(user))?;
    Some(Duration::new(
        total / 10_000_000,
        (total % 10_000_000) as u32 * 100,
    ))
}

#[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
fn thread_cpu_time() -> Option<Duration> {
    None
}

#[test]
fn completed_dispatches_cannot_extend_the_document_or_revive_a_timeout() {
    let start = Instant::now();
    let at = |s| start + Duration::from_secs(s);
    let sample = |s| DispatchTime {
        wall: at(s),
        cpu: Some(Duration::from_secs(s)),
    };
    let mut clock = CallbackClock {
        soft: at(6),
        hard: at(10),
        cpu_end: Duration::from_secs(6),
    };
    let mut deadline = at(2);
    clock.finish_dispatch(&mut deadline, sample(0), sample(1));
    assert_eq!(deadline, at(2));
    deadline = at(6);
    clock.finish_dispatch(&mut deadline, sample(0), sample(6));
    assert_eq!(deadline, at(6));
    clock.finish_dispatch(&mut deadline, sample(0), sample(3));
    assert_eq!(deadline, at(9));
    clock.finish_dispatch(&mut deadline, sample(3), sample(7));
    assert_eq!(deadline, at(10));
    assert_eq!(clock.remaining(deadline, at(10), Duration::ZERO), None);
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
    let mut borrowed = clock;
    borrowed.clamp(soft + seconds(1));
    assert_eq!(
        borrowed.remaining(soft, soft, seconds(4)),
        Some(soft + seconds(1))
    );
    assert_eq!(clock.hard, hard);
}

#[cfg(all(test, any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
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

#[cfg(all(test, any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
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
