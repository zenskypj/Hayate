//! Blocking PCM sink on the Web Audio output thread (Android API 26+).
use super::Sound;
use std::{ffi::c_void, ptr};

#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(out: *mut *mut c_void) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut c_void) -> i32;
    fn AAudioStreamBuilder_setSampleRate(builder: *mut c_void, rate: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut c_void, channels: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut c_void, format: i32);
    fn AAudioStreamBuilder_openStream(builder: *mut c_void, out: *mut *mut c_void) -> i32;
    fn AAudioStream_requestStart(stream: *mut c_void) -> i32;
    fn AAudioStream_write(
        stream: *mut c_void,
        data: *const c_void,
        frames: i32,
        timeout_ns: i64,
    ) -> i32;
    fn AAudioStream_requestStop(stream: *mut c_void) -> i32;
    fn AAudioStream_close(stream: *mut c_void) -> i32;
}

struct Stream(*mut c_void);

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: only the owning output thread has access to this open stream.
        unsafe {
            AAudioStream_requestStop(self.0);
            AAudioStream_close(self.0);
        }
    }
}

pub(super) fn play(sound: &Sound, repeat: bool, playing: impl Fn() -> bool) {
    let channels = usize::from(sound.channels);
    if !(1..=2).contains(&channels) || sound.samples.len() < channels || sound.rate == 0 {
        return;
    }
    let (mut builder, mut raw) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: Android initializes each handle on success. The builder is
    // deleted after opening and the stream is kept alive until the last write.
    let stream = unsafe {
        if AAudio_createStreamBuilder(&mut builder) != 0 {
            return;
        }
        AAudioStreamBuilder_setSampleRate(builder, sound.rate as i32);
        AAudioStreamBuilder_setChannelCount(builder, channels as i32);
        AAudioStreamBuilder_setFormat(builder, 1); // AAUDIO_FORMAT_PCM_I16
        let result = AAudioStreamBuilder_openStream(builder, &mut raw);
        AAudioStreamBuilder_delete(builder);
        if result != 0 {
            return;
        }
        let stream = Stream(raw);
        if AAudioStream_requestStart(raw) != 0 {
            return;
        }
        stream
    };
    loop {
        let mut samples = sound.samples.as_slice();
        while samples.len() >= channels && playing() {
            let frames = (samples.len() / channels).min(512) as i32;
            // SAFETY: the slice contains at least frames * channels i16s.
            // A blocking write does not retain the pointer.
            let written = unsafe {
                AAudioStream_write(stream.0, samples.as_ptr().cast(), frames, 250_000_000)
            };
            if written <= 0 || written > frames {
                return;
            }
            samples = &samples[written as usize * channels..];
        }
        if !repeat || !playing() {
            break;
        }
    }
}
