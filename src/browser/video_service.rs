//! Shared media clock and bounded decoder output.
#[cfg(target_os = "linux")]
#[path = "video_linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "video_windows.rs"]
mod platform;
pub(crate) use platform::*;

pub(super) const MAX_SOURCE_BYTES: usize = 256 * 1024 * 1024;
// Keep inline URLs, subtitles and individual HLS segments independently bounded.
pub(super) const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
pub(super) const FRAME_RATE: u32 = 60;
pub(super) const RATES: [u32; 9] = [12, 15, 20, 24, 25, 30, 48, 50, FRAME_RATE];

pub(super) fn playback_rate(fps: f64) -> u32 {
    if !fps.is_finite() || fps <= 0.0 {
        return FRAME_RATE;
    }
    RATES
        .into_iter()
        .find(|&rate| fps <= f64::from(rate) + 0.01)
        .unwrap_or(FRAME_RATE)
}

pub(super) fn samples(fps: u32) -> usize {
    48_000 * 2 / fps as usize
}

#[derive(Clone, Copy)]
pub(crate) enum Input<'a> {
    Bytes(&'a [u8]),
    Tracks(&'a [u8], &'a [u8]),
    File(&'a tempfile::NamedTempFile),
}

#[derive(Clone, Copy)]
pub(crate) struct PlaybackOptions {
    pub audio_only: bool,
    pub accelerate: bool,
}

#[test]
fn frame_clock_matches_audio() {
    for (source, rate) in [
        (23.976, 24),
        (25.0, 25),
        (29.97, 30),
        (50.0, 50),
        (59.94, 60),
        (120.0, 60),
        (f64::NAN, 60),
    ] {
        assert_eq!(playback_rate(source), rate);
    }
    for fps in RATES {
        assert_eq!(samples(fps) * fps as usize, 96_000);
    }
}

#[derive(Default)]
pub(crate) struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub pcm: Vec<i16>,
    pub duration: f64,
    pub fps: u32,
}

pub(crate) fn can_play_type(value: &str) -> &'static str {
    if !available() {
        return "";
    }
    supported_type(value)
}

pub(crate) fn supported_type(value: &str) -> &'static str {
    let lower = value.to_ascii_lowercase();
    let mut parts = lower.split(';').map(str::trim);
    let compatible: &[&str] = match parts.next() {
        Some(
            "application/vnd.apple.mpegurl"
            | "application/x-mpegurl"
            | "audio/mpegurl"
            | "audio/x-mpegurl"
            | "video/mp2t",
        ) => return "maybe",
        Some("audio/mpeg" | "audio/mp3") => &["mp3", "mp4a"],
        Some("audio/wav" | "audio/wave" | "audio/x-wav") => &["1", "pcm"],
        Some("audio/mp4" | "audio/aac" | "audio/x-m4a") => &["mp4a", "aac", "alac"],
        Some("audio/ogg" | "audio/webm") => &["opus", "vorbis", "flac"],
        Some("audio/flac") => &["flac"],
        Some("video/mp4" | "video/quicktime") => &["avc1", "avc3", "hev1", "hvc1", "av01", "vp09"],
        Some("video/webm") => &["vp8", "vp08", "vp9", "vp09", "av01"],
        Some("video/ogg" | "application/ogg") => &["theora"],
        Some("video/x-matroska") => &[
            "avc1", "avc3", "hev1", "hvc1", "vp8", "vp08", "vp9", "vp09", "av01",
        ],
        _ => return "",
    };
    let Some(codecs) = parts.find_map(|part| part.strip_prefix("codecs=")) else {
        return "maybe";
    };
    if codecs.trim().trim_matches('"').split(',').all(|codec| {
        let name = codec.trim().split('.').next().unwrap_or_default();
        compatible.contains(&name)
            || match lower.split(';').next().unwrap_or_default().trim() {
                "video/mp4" | "video/quicktime" => matches!(name, "mp4a" | "aac"),
                "video/webm" | "video/ogg" | "application/ogg" => matches!(name, "opus" | "vorbis"),
                _ => false,
            }
    }) {
        if cfg!(windows) && !matches!(lower.split(';').next(), Some("audio/mpeg" | "audio/wav")) {
            // Native codec availability depends on the installed transforms.
            "maybe"
        } else {
            "probably"
        }
    } else {
        ""
    }
}
