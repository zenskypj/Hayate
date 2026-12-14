//! Bounded Windows PCM playout. No device is opened by default. A trusted
//! host explicitly constructs the sink for a live playback session. Incoming
//! RTP never supplies device names, volume, format or native buffer lengths.
use std::{ffi::c_void, io, mem::size_of, ptr::null_mut};

const FRAMES: usize = 160; // 20 ms at 8 kHz, mono i16
const SLOTS: usize = 3; // maximum queued native audio: 60 ms
const WAVERR_STILLPLAYING: u32 = 33;

#[repr(C, packed(1))]
struct WaveFormat {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_sec: u32,
    align: u16,
    bits: u16,
    extra: u16,
}
#[repr(C)]
struct Header {
    data: *mut i8,
    length: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut Header,
    reserved: usize,
}
#[link(name = "winmm")]
unsafe extern "system" {
    fn waveOutOpen(
        out: *mut *mut c_void,
        device: u32,
        format: *const WaveFormat,
        callback: usize,
        instance: usize,
        flags: u32,
    ) -> u32;
    fn waveOutPrepareHeader(out: *mut c_void, h: *mut Header, n: u32) -> u32;
    fn waveOutUnprepareHeader(out: *mut c_void, h: *mut Header, n: u32) -> u32;
    fn waveOutWrite(out: *mut c_void, h: *mut Header, n: u32) -> u32;
    fn waveOutReset(out: *mut c_void) -> u32;
    fn waveOutClose(out: *mut c_void) -> u32;
}
type HeaderFn = unsafe extern "system" fn(*mut c_void, *mut Header, u32) -> u32;
type DeviceFn = unsafe extern "system" fn(*mut c_void) -> u32;
struct Driver {
    prepare: HeaderFn,
    unprepare: HeaderFn,
    write: HeaderFn,
    reset: DeviceFn,
    close: DeviceFn,
}
static WINMM: Driver = Driver {
    prepare: waveOutPrepareHeader,
    unprepare: waveOutUnprepareHeader,
    write: waveOutWrite,
    reset: waveOutReset,
    close: waveOutClose,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
static OPEN: AtomicUsize = AtomicUsize::new(0);
static UNHEALTHY: AtomicBool = AtomicBool::new(false);
const MAX_SINKS: usize = 4;
struct Slot {
    header: Header,
    pcm: Box<[i16]>,
    prepared: bool,
}
impl Slot {
    fn new() -> Box<Self> {
        let mut slot = Box::new(Self {
            header: Header {
                data: null_mut(),
                length: (FRAMES * 2) as u32,
                recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            },
            pcm: vec![0; FRAMES].into_boxed_slice(),
            prepared: false,
        });
        slot.header.data = slot.pcm.as_mut_ptr().cast();
        slot
    }
}
pub(crate) struct WindowsPcmSink {
    driver: &'static Driver,
    out: *mut c_void,
    // Each allocation stays at a stable address for the whole queued lifetime.
    slots: [Option<Box<Slot>>; SLOTS],
    broken: bool,
}
// No callback is installed. The unique owner may move the sink between
// threads; all calls require &mut self and never move the native buffers.
unsafe impl Send for WindowsPcmSink {}
impl WindowsPcmSink {
    pub(crate) fn open() -> io::Result<Self> {
        Self::open_format(8000, 1)
    }

    pub(crate) fn media() -> io::Result<Self> {
        Self::open_format(48000, 2)
    }

    fn open_format(rate: u32, channels: u16) -> io::Result<Self> {
        let fmt = WaveFormat {
            tag: 1,
            channels,
            rate,
            bytes_per_sec: rate * u32::from(channels) * 2,
            align: channels * 2,
            bits: 16,
            extra: 0,
        };
        if UNHEALTHY.load(Ordering::Acquire)
            || OPEN
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < MAX_SINKS).then_some(n + 1)
                })
                .is_err()
        {
            return Err(io::Error::other("Windows audio output unavailable or busy"));
        }
        let mut out = null_mut();
        let result = unsafe { waveOutOpen(&mut out, u32::MAX, &fmt, 0, 0, 0) };
        if result != 0 || out.is_null() {
            OPEN.fetch_sub(1, Ordering::AcqRel);
            return Err(io::Error::other(format!("waveOutOpen returned {result}")));
        }
        Ok(Self {
            driver: &WINMM,
            out,
            slots: std::array::from_fn(|_| Some(Slot::new())),
            broken: false,
        })
    }

    /// Returns false if all three slots are in use or if output is unavailable.
    /// No retries/queue expansion, no blocking wait and no page-controlled volume.
    pub(crate) fn try_play(&mut self, block: [i16; FRAMES]) -> bool {
        self.try_samples(&block)
    }

    pub(crate) fn try_samples(&mut self, block: &[i16]) -> bool {
        if block.is_empty() || block.len() > 16000 || self.broken {
            return false;
        }
        let n = size_of::<Header>() as u32;
        for slot in self.slots.iter_mut().flatten() {
            if slot.prepared {
                // Ask the driver whether it released the header; never directly
                // inspect a header flag concurrently updated by the driver.
                match unsafe { (self.driver.unprepare)(self.out, &raw mut slot.header, n) } {
                    WAVERR_STILLPLAYING => continue,
                    0 => slot.prepared = false,
                    _ => {
                        self.broken = true;
                        return false;
                    }
                }
            }
            if slot.pcm.len() != block.len() {
                slot.pcm = vec![0; block.len()].into_boxed_slice();
                slot.header.data = slot.pcm.as_mut_ptr().cast();
                slot.header.length = (block.len() * 2) as u32;
            }
            slot.pcm.copy_from_slice(block);
            slot.header.flags = 0;
            if unsafe { (self.driver.prepare)(self.out, &raw mut slot.header, n) } != 0 {
                self.broken = true;
                return false;
            }
            slot.prepared = true;
            if unsafe { (self.driver.write)(self.out, &raw mut slot.header, n) } != 0 {
                self.broken = true;
                return false;
            }
            return true;
        }
        false
    }
}
impl Drop for WindowsPcmSink {
    fn drop(&mut self) {
        unsafe {
            (self.driver.reset)(self.out);
        }
        for storage in &mut self.slots {
            if let Some(mut slot) = storage.take()
                && slot.prepared
                && unsafe {
                    (self.driver.unprepare)(
                        self.out,
                        &raw mut slot.header,
                        size_of::<Header>() as u32,
                    )
                } != 0
            {
                // A faulty driver may still own this pointer. Never release or
                // reuse the memory unless the device has acknowledged removal.
                UNHEALTHY.store(true, Ordering::Release);
                let _ = Box::leak(slot);
            }
        }
        unsafe {
            if (self.driver.close)(self.out) != 0 {
                UNHEALTHY.store(true, Ordering::Release);
            }
        }
        OPEN.fetch_sub(1, Ordering::AcqRel);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_sdk_buffers_are_stable_and_fit_20ms() {
        assert_eq!(size_of::<WaveFormat>(), 18);
        assert_eq!(size_of::<Header>(), if usize::BITS == 64 { 48 } else { 32 });
        let a = Slot::new();
        let p = a.header.data;
        let moved = a;
        assert_eq!(p, moved.pcm.as_ptr().cast_mut().cast());
        assert_eq!(moved.header.length, 320);
        assert_eq!(SLOTS * 20, 60);
    }
    #[test]
    fn simulated_driver_backs_off_at_three_buffers_and_resets_on_drop() {
        static WRITES: AtomicUsize = AtomicUsize::new(0);
        static RESET: AtomicBool = AtomicBool::new(false);
        static CLOSED: AtomicBool = AtomicBool::new(false);
        unsafe extern "system" fn prepare(_: *mut c_void, _: *mut Header, _: u32) -> u32 {
            0
        }
        unsafe extern "system" fn unprepare(_: *mut c_void, _: *mut Header, _: u32) -> u32 {
            if RESET.load(Ordering::SeqCst) {
                0
            } else {
                WAVERR_STILLPLAYING
            }
        }
        unsafe extern "system" fn write(_: *mut c_void, h: *mut Header, _: u32) -> u32 {
            assert_eq!(unsafe { (*h).length }, 320);
            WRITES.fetch_add(1, Ordering::SeqCst);
            0
        }
        unsafe extern "system" fn reset(_: *mut c_void) -> u32 {
            RESET.store(true, Ordering::SeqCst);
            0
        }
        unsafe extern "system" fn close(_: *mut c_void) -> u32 {
            CLOSED.store(true, Ordering::SeqCst);
            0
        }
        static FAKE: Driver = Driver {
            prepare,
            unprepare,
            write,
            reset,
            close,
        };
        OPEN.fetch_add(1, Ordering::SeqCst);
        let mut sink = WindowsPcmSink {
            driver: &FAKE,
            out: null_mut(),
            slots: std::array::from_fn(|_| Some(Slot::new())),
            broken: false,
        };
        for _ in 0..SLOTS {
            assert!(sink.try_play([5; FRAMES]));
        }
        assert!(!sink.try_play([7; FRAMES]));
        assert_eq!(WRITES.load(Ordering::SeqCst), 3);
        drop(sink);
        assert!(RESET.load(Ordering::SeqCst) && CLOSED.load(Ordering::SeqCst));
    }
}
