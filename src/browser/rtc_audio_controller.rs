//! Bounded, document-owned audio routes. The host authorizes capture and
//! playback separately; network packets alone cannot create routes or sinks.
use super::BoundCapturePcm;
use crate::browser::{
    audio_g711::{PCMU_FRAME_SAMPLES, decode_payload},
    permissions::CaptureSample,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    time::{Duration, Instant},
};

const PLAYOUT_WINDOW: usize = 6;
const PLAYOUT_STEP: u32 = PCMU_FRAME_SAMPLES as u32;

/// Small 20-ms playout window for the negotiated fixed-duration PCMU track.
/// This is driven by a playback clock, not by the network callback. Packets
/// arriving late, duplicated, misaligned or too far ahead consume no storage.
pub(crate) struct PcmuPlayout {
    next: Option<u32>,
    blocks: [Option<[i16; PCMU_FRAME_SAMPLES]>; PLAYOUT_WINDOW],
}

impl Default for PcmuPlayout {
    fn default() -> Self {
        Self {
            next: None,
            blocks: [None; PLAYOUT_WINDOW],
        }
    }
}

impl PcmuPlayout {
    pub(crate) fn push(&mut self, timestamp: u32, payload: &[u8]) -> bool {
        if payload.len() != PCMU_FRAME_SAMPLES {
            return false;
        }
        let next = *self.next.get_or_insert(timestamp);
        let delta = timestamp.wrapping_sub(next);
        if !delta.is_multiple_of(PLAYOUT_STEP) {
            return false;
        }
        let index = (delta / PLAYOUT_STEP) as usize;
        let Some(slot) = self.blocks.get_mut(index) else {
            return false;
        };
        if slot.is_some() {
            return false;
        }
        *slot = decode_payload(payload).try_into().ok();
        true
    }

    /// Read one frame, inserting silence for a packet that missed its deadline.
    /// Before the first packet arrives, the stream clock does not advance.
    pub(crate) fn tick(&mut self) -> [i16; PCMU_FRAME_SAMPLES] {
        let Some(next) = self.next.as_mut() else {
            return [0; PCMU_FRAME_SAMPLES];
        };
        *next = next.wrapping_add(PLAYOUT_STEP);
        let result = self.blocks[0].take().unwrap_or([0; PCMU_FRAME_SAMPLES]);
        self.blocks.rotate_left(1);
        result
    }
}

const MAX_ROUTES: usize = 4;
const CAPTURE_QUEUE: usize = 2;
const STEP: Duration = Duration::from_millis(20);
type Route = u64;
type DocumentId = (u64, u64, u64);

pub(crate) trait PcmSink: Send {
    fn play(&mut self, block: [i16; PCMU_FRAME_SAMPLES]) -> bool;
}
#[cfg(windows)]
impl PcmSink for super::WindowsPcmSink {
    fn play(&mut self, block: [i16; PCMU_FRAME_SAMPLES]) -> bool {
        self.try_play(block)
    }
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "rtc_linux_playout.rs"]
mod linux;

fn platform_sink() -> io::Result<Box<dyn PcmSink>> {
    #[cfg(windows)]
    {
        return Ok(Box::new(super::WindowsPcmSink::open()?));
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        return Ok(Box::new(linux::PulseSink::open()?));
    }
    #[allow(unreachable_code)]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no supported audio output backend",
    ))
}

struct TxRoute {
    binding: BoundCapturePcm,
    blocks: VecDeque<Vec<u8>>,
}
#[derive(Default)]
struct RxRoute {
    buffer: PcmuPlayout,
    idle_ticks: u8,
}

/// Construct per live document; dropping it clears capture, cues, and device.
/// Route IDs are host-local handles, not values chosen by a remote peer.
pub(crate) struct AudioController {
    document: DocumentId,
    tx: BTreeMap<Route, TxRoute>,
    rx: BTreeMap<Route, RxRoute>,
    sink: Option<Box<dyn PcmSink>>,
    next_tick: Option<Instant>,
    open_sink: fn() -> io::Result<Box<dyn PcmSink>>,
}
impl AudioController {
    pub(crate) fn new(tab: u64, version: u64, document: u64) -> Self {
        Self {
            document: (tab, version, document),
            tx: BTreeMap::new(),
            rx: BTreeMap::new(),
            sink: None,
            next_tick: None,
            open_sink: platform_sink,
        }
    }
    /// Only after successful getUserMedia authorization + attachment. Replace
    /// by removing the old route first: never inherit buffered samples on rebind.
    pub(crate) fn bind_capture(&mut self, route: Route, track: u64) -> bool {
        if route == 0 || self.tx.len() >= MAX_ROUTES || self.tx.contains_key(&route) {
            return false;
        }
        let (tab, ver, doc) = self.document;
        self.tx.insert(
            route,
            TxRoute {
                binding: BoundCapturePcm::new(tab, ver, doc, track),
                blocks: VecDeque::with_capacity(CAPTURE_QUEUE),
            },
        );
        true
    }
    /// Parent-originated only; caller rechecks live ownership/permission before
    /// handing over each sample. Oldest unsent block drops rather than building delay.
    pub(crate) fn capture(
        &mut self,
        tab: u64,
        version: u64,
        doc: u64,
        sample: &CaptureSample,
    ) -> usize {
        let mut accepted = 0;
        for slot in self.tx.values_mut() {
            if let Some(bytes) = slot.binding.take_if_matches(tab, version, doc, sample) {
                if slot.blocks.len() == CAPTURE_QUEUE {
                    slot.blocks.pop_front();
                }
                slot.blocks.push_back(bytes);
                accepted += 1;
            }
        }
        accepted
    }
    pub(crate) fn take_capture(&mut self, route: Route) -> Option<Vec<u8>> {
        self.tx.get_mut(&route)?.blocks.pop_front()
    }
    pub(crate) fn revoke_capture(&mut self, route: Route) {
        self.tx.remove(&route);
    }

    /// Explicit local playback permission/gesture and a negotiated PCMU stream
    /// must both be checked by the host. Network callbacks must call packet(),
    /// never allow_playout(). Sink creation failure leaves the route unbound.
    pub(crate) fn allow_playout(&mut self, route: Route) -> io::Result<()> {
        if route == 0 || self.rx.len() >= MAX_ROUTES || self.rx.contains_key(&route) {
            return Err(io::Error::other("invalid or busy audio route"));
        }
        if self.sink.is_none() {
            self.sink = Some((self.open_sink)()?);
        }
        self.rx.insert(route, RxRoute::default());
        Ok(())
    }
    pub(crate) fn packet(&mut self, route: Route, ts: u32, pcmu: &[u8], now: Instant) -> bool {
        let Some(slot) = self.rx.get_mut(&route) else {
            return false;
        };
        if !slot.buffer.push(ts, pcmu) {
            return false;
        }
        slot.idle_ticks = 0;
        // 40 ms initial headroom, then clock-paced 20 ms output.
        self.next_tick.get_or_insert(now + STEP * 2);
        true
    }
    pub(crate) fn stop_playout(&mut self, route: Route) {
        let existed = self.rx.remove(&route).is_some();
        if existed {
            // Queued native blocks may contain this route's audio mixed with
            // others; reset immediately instead of leaking the remaining 60ms.
            self.sink.take();
            self.next_tick = None;
            for r in self.rx.values_mut() {
                *r = RxRoute::default();
            }
            if !self.rx.is_empty() {
                self.sink = (self.open_sink)().ok();
                if self.sink.is_none() {
                    self.rx.clear();
                }
            }
        }
    }
    /// Call from a trusted steady desktop timer, not from incoming RTP. Never
    /// burst-play delayed blocks after suspend/resume or a stalled UI thread.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let Some(mut due) = self.next_tick else {
            return false;
        };
        if now < due {
            return false;
        }
        let behind = now.duration_since(due).as_millis() / 20;
        if behind >= PLAYOUT_WINDOW as u128 {
            for slot in self.rx.values_mut() {
                *slot = RxRoute::default();
            }
            self.next_tick = None;
            return false;
        }
        let mut mix = [0i32; PCMU_FRAME_SAMPLES];
        let mut contributing = 0;
        for slot in self.rx.values_mut() {
            if slot.buffer.next.is_none() {
                continue;
            }
            for _ in 0..behind {
                slot.buffer.tick();
            }
            let frame = slot.buffer.tick();
            for (out, x) in mix.iter_mut().zip(frame) {
                *out += i32::from(x);
            }
            contributing += 1;
            slot.idle_ticks = slot.idle_ticks.saturating_add(1 + behind as u8);
            if slot.idle_ticks as usize >= PLAYOUT_WINDOW {
                *slot = RxRoute::default();
            }
        }
        due += STEP * (1 + behind as u32);
        self.next_tick = self
            .rx
            .values()
            .any(|r| r.buffer.next.is_some())
            .then_some(due);
        if contributing == 0 {
            return false;
        }
        let block = mix.map(|x| (x / contributing) as i16);
        self.sink.as_mut().is_some_and(|sink| sink.play(block))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::permissions::{AUDIO_CHUNK, Kind};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    #[test]
    fn capture_queue_is_bounded_isolated_and_erased_on_revoke() {
        let mut c = AudioController::new(1, 2, 3);
        assert!(c.bind_capture(11, 7));
        assert!(!c.bind_capture(11, 8));
        for route in [12, 13, 14] {
            assert!(c.bind_capture(route, 8));
        }
        assert!(!c.bind_capture(15, 8));
        for n in 0..3 {
            let sample = CaptureSample {
                track: 7,
                kind: Kind::Microphone,
                data: STANDARD.encode(vec![n; AUDIO_CHUNK]),
            };
            assert_eq!(c.capture(1, 2, 4, &sample), 0);
            assert_eq!(c.capture(1, 2, 3, &sample), 1);
        }
        assert!(c.take_capture(12).is_none());
        assert_eq!(c.take_capture(11).unwrap()[0], 1);
        c.revoke_capture(11);
        assert!(c.take_capture(11).is_none());
        assert!(c.bind_capture(11, 7));
        assert!(c.take_capture(11).is_none());
    }
    #[test]
    fn remote_packets_need_local_authorization_and_play_only_on_clock() {
        static PLAY: Mutex<Vec<i16>> = Mutex::new(Vec::new());
        static OPENS: AtomicUsize = AtomicUsize::new(0);
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        struct Fake;
        impl PcmSink for Fake {
            fn play(&mut self, s: [i16; PCMU_FRAME_SAMPLES]) -> bool {
                PLAY.lock().unwrap().push(s[0]);
                true
            }
        }
        impl Drop for Fake {
            fn drop(&mut self) {
                DROPS.fetch_add(1, Ordering::SeqCst);
            }
        }
        fn open() -> io::Result<Box<dyn PcmSink>> {
            OPENS.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Fake))
        }
        let now = Instant::now();
        let mut c = AudioController::new(1, 2, 3);
        c.open_sink = open;
        let pos = [0x80; PCMU_FRAME_SAMPLES];
        let neg = [0; PCMU_FRAME_SAMPLES];
        assert!(!c.packet(1, 0, &pos, now));
        assert!(!c.tick(now));
        assert_eq!(OPENS.load(Ordering::SeqCst), 0);
        c.allow_playout(1).unwrap();
        c.allow_playout(2).unwrap();
        assert_eq!(OPENS.load(Ordering::SeqCst), 1);
        assert!(!c.packet(1, 0, &pos[..159], now));
        assert!(c.packet(1, 0, &pos, now));
        assert!(!c.packet(1, 0, &pos, now));
        assert!(c.packet(2, 0, &neg, now));
        assert!(!c.tick(now));
        assert!(!c.tick(now + STEP));
        assert!(c.tick(now + STEP * 2));
        assert_eq!(PLAY.lock().unwrap().as_slice(), &[0]); // symmetric mix
        assert!(!c.tick(now + STEP * 2));
        assert!(c.tick(now + STEP * 3)); // missing → silence
        assert!(!c.tick(now + STEP * 40)); // suspended: discard, never catch-up burst
        let later = now + STEP * 41;
        assert!(c.packet(1, 9000, &pos, later));
        assert!(c.tick(later + STEP * 2));
        assert!(PLAY.lock().unwrap().last().unwrap() > &10000);
        c.stop_playout(1);
        assert_eq!(DROPS.load(Ordering::SeqCst), 1);
        assert!(!c.packet(1, 9000, &pos, later));
        c.stop_playout(2);
        assert_eq!(DROPS.load(Ordering::SeqCst), 2);
        assert!(!c.tick(later + STEP * 3));
    }
}
