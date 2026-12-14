//! Shared media clock and bounded decoder output.
#[cfg(target_os = "linux")]
#[path = "video_linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "video_windows.rs"]
mod platform;
pub(crate) use platform::*;

pub(super) const MAX_SOURCE_BYTES: usize = 256 * 1024 * 1024;
pub(super) const FRAME_RATE: u32 = 24;
pub(super) const SAMPLES: usize = 48_000 * 2 / FRAME_RATE as usize;

#[derive(Default)]
pub(crate) struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub pcm: Vec<i16>,
    pub duration: f64,
}

pub(crate) fn can_play_type(value: &str) -> &'static str {
    if !available() {
        return "";
    }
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
