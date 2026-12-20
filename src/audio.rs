use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Suspended,
    Running,
    Closed,
}

#[derive(Debug)]
pub(crate) struct Clock {
    elapsed: f64,
    running: Option<Instant>,
    pub state: State,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            elapsed: 0.0,
            running: None,
            state: State::Suspended,
        }
    }
}

impl Clock {
    pub(crate) fn now(&self) -> f64 {
        self.elapsed
            + self
                .running
                .map_or(0.0, |start| start.elapsed().as_secs_f64())
    }

    pub(crate) fn change(&mut self, state: State) {
        if state != self.state {
            self.elapsed = self.now();
            self.running = (state == State::Running).then(Instant::now);
            self.state = state;
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Voice {
    pub ended: AtomicBool,
    pub stop_at: Mutex<Option<f64>>,
}

pub(crate) struct Sound {
    pub samples: Vec<i16>,
    pub channels: u16,
    pub rate: u32,
}

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Acquire) != 0
}

pub(crate) fn play(
    sound: Sound,
    clock: Arc<Mutex<Clock>>,
    voice: Arc<Voice>,
    when: f64,
    repeat: bool,
) -> bool {
    struct Active;
    impl Drop for Active {
        fn drop(&mut self) {
            ACTIVE.fetch_sub(1, Ordering::AcqRel);
        }
    }
    if ACTIVE
        .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |count| {
            (count < 32).then_some(count + 1)
        })
        .is_err()
    {
        return false;
    }
    let permit = Active;
    thread::Builder::new()
        .name("hayate-audio-output".into())
        .spawn(move || {
            let _permit = permit;
            let playing = || loop {
                let (state, now) = {
                    let clock = clock.lock().unwrap();
                    (clock.state, clock.now())
                };
                if state == State::Closed
                    || voice.stop_at.lock().unwrap().is_some_and(|end| now >= end)
                {
                    return false;
                }
                if state == State::Running && now >= when {
                    return true;
                }
                thread::sleep(Duration::from_secs_f64(if state == State::Running {
                    (when - now).clamp(0.001, 0.020)
                } else {
                    0.020
                }));
            };
            if playing() {
                output::play(&sound, repeat, playing);
            }
            voice.ended.store(true, Ordering::Release);
        })
        .is_ok()
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
mod output {
    use std::ffi::{c_int, c_void};

    use super::Sound;

    #[repr(C)]
    struct SampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[link(name = "libpulse-simple.so.0", kind = "dylib", modifiers = "+verbatim")]
    unsafe extern "C" {
        fn pa_simple_new(
            server: *const u8,
            name: *const u8,
            direction: c_int,
            device: *const u8,
            stream: *const u8,
            sample: *const SampleSpec,
            map: *const c_void,
            attributes: *const c_void,
            error: *mut c_int,
        ) -> *mut c_void;
        fn pa_simple_write(
            stream: *mut c_void,
            data: *const c_void,
            bytes: usize,
            error: *mut c_int,
        ) -> c_int;
        fn pa_simple_drain(stream: *mut c_void, error: *mut c_int) -> c_int;
        fn pa_simple_free(stream: *mut c_void);
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn media(rx: std::sync::mpsc::Receiver<Vec<i16>>) {
        let spec = SampleSpec {
            format: 3,
            rate: 48000,
            channels: 2,
        };
        // Pulse buffer attributes in bytes: 80 ms target, 20 ms minimum request.
        let attrs = [u32::MAX, 15360, 7680, 3840, u32::MAX];
        unsafe {
            let stream = pa_simple_new(
                std::ptr::null(),
                c"Hayate".as_ptr().cast(),
                1,
                std::ptr::null(),
                c"Media".as_ptr().cast(),
                &spec,
                std::ptr::null(),
                attrs.as_ptr().cast(),
                std::ptr::null_mut(),
            );
            if stream.is_null() {
                return;
            }
            for block in rx {
                if pa_simple_write(
                    stream,
                    block.as_ptr().cast(),
                    std::mem::size_of_val(block.as_slice()),
                    std::ptr::null_mut(),
                ) < 0
                {
                    break;
                }
            }
            pa_simple_drain(stream, std::ptr::null_mut());
            pa_simple_free(stream);
        }
    }

    pub(super) fn play(sound: &Sound, repeat: bool, playing: impl Fn() -> bool) {
        let spec = SampleSpec {
            format: if cfg!(target_endian = "little") { 3 } else { 4 }, // PA_SAMPLE_S16NE
            rate: sound.rate,
            channels: sound.channels as u8,
        };
        let stream = unsafe {
            pa_simple_new(
                std::ptr::null(),
                c"Hayate".as_ptr().cast(),
                1,
                std::ptr::null(),
                c"Web Audio".as_ptr().cast(),
                &spec,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        if stream.is_null() {
            return;
        }
        if sound.samples.is_empty() {
            unsafe { pa_simple_free(stream) };
            return;
        }
        let chunk = (sound.rate / 100).max(1) as usize * sound.channels as usize;
        'playback: loop {
            for samples in sound.samples.chunks(chunk) {
                if !playing()
                    || unsafe {
                        pa_simple_write(
                            stream,
                            samples.as_ptr().cast(),
                            std::mem::size_of_val(samples),
                            std::ptr::null_mut(),
                        )
                    } < 0
                {
                    break 'playback;
                }
            }
            if !repeat {
                unsafe { pa_simple_drain(stream, std::ptr::null_mut()) };
                break;
            }
        }
        unsafe { pa_simple_free(stream) };
    }
}

#[cfg(windows)]
mod output {
    use std::ffi::c_void;

    use super::Sound;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut c_void, flags: u32) -> i32;
    }

    pub(super) fn play(sound: &Sound, repeat: bool, playing: impl Fn() -> bool) {
        let size = (sound.samples.len() * 2) as u32;
        let mut wave = Vec::with_capacity(44 + size as usize);
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(36 + size).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16_u32.to_le_bytes());
        wave.extend_from_slice(&1_u16.to_le_bytes());
        wave.extend_from_slice(&sound.channels.to_le_bytes());
        wave.extend_from_slice(&sound.rate.to_le_bytes());
        wave.extend_from_slice(&(sound.rate * u32::from(sound.channels) * 2).to_le_bytes());
        wave.extend_from_slice(&(sound.channels * 2).to_le_bytes());
        wave.extend_from_slice(&16_u16.to_le_bytes());
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&size.to_le_bytes());
        for sample in &sound.samples {
            wave.extend_from_slice(&sample.to_le_bytes());
        }
        while size != 0 && playing() {
            let result = unsafe { PlaySoundW(wave.as_ptr().cast(), std::ptr::null_mut(), 0x0006) };
            if result == 0 || !repeat {
                break;
            }
        }
    }
}

#[cfg(target_os = "android")]
#[path = "android/audio.rs"]
mod output;

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod output {
    pub(super) fn play(_: &super::Sound, _: bool, _: impl Fn() -> bool) {}
}

pub(crate) fn wav(bytes: &[u8]) -> Option<(u16, u32, Vec<f32>)> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let u16_at =
        |bytes: &[u8], at| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let u32_at =
        |bytes: &[u8], at| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let end = (u32_at(bytes, 4)? as usize).checked_add(8)?;
    let mut bytes = bytes.get(12..end)?;
    let mut format = None;
    let mut data = None;
    while bytes.len() >= 8 {
        let len = u32_at(bytes, 4)? as usize;
        let chunk = bytes.get(8..8 + len)?;
        match &bytes[..4] {
            b"fmt " => format = Some(chunk),
            b"data" => data = Some(chunk),
            _ => {}
        }
        let next = 8 + len + (len % 2);
        if next > bytes.len() && 8 + len == bytes.len() {
            break;
        }
        bytes = bytes.get(next..)?;
    }
    let format = format?;
    let mut code = u16_at(format, 0)?;
    if code == 0xfffe {
        code = u16_at(format, 24)?;
    }
    let channels = u16_at(format, 2)?;
    let rate = u32_at(format, 4)?;
    let bits = u16_at(format, 14)?;
    if !(1..=8).contains(&channels) || !(8000..=192000).contains(&rate) {
        return None;
    }
    let width = match (code, bits) {
        (1, 8 | 16 | 24 | 32) | (3, 32) => usize::from(bits / 8),
        _ => return None,
    };
    let stride = width * channels as usize;
    if u16_at(format, 12)? as usize != stride {
        return None;
    }
    let data = data?;
    if data.is_empty() || !data.len().is_multiple_of(stride) || data.len() / width > 8_000_000 {
        return None;
    }
    let samples = data
        .chunks_exact(width)
        .map(|sample| match (code, bits) {
            (1, 8) => (f32::from(sample[0]) - 128.0) / 128.0,
            (1, 16) => f32::from(i16::from_le_bytes(sample.try_into().unwrap())) / 32768.0,
            (1, 24) => {
                (i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) as f32) / 2147483648.0
            }
            (1, 32) => (i32::from_le_bytes(sample.try_into().unwrap()) as f32) / 2147483648.0,
            (3, 32) => f32::from_le_bytes(sample.try_into().unwrap()),
            _ => unreachable!(),
        })
        .collect();
    Some((channels, rate, samples))
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn media_output() -> std::sync::mpsc::SyncSender<Vec<i16>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<i16>>(3);
    let _ = thread::Builder::new()
        .name("hayate-media-output".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            output::media(rx);
            #[cfg(windows)]
            if let Ok(mut sink) = crate::browser::rtc_audio_io::WindowsPcmSink::media() {
                for block in rx {
                    for _ in 0..50 {
                        if sink.try_samples(&block) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
    tx
}
