//! Browser-managed capture: Linux FFmpeg or the installed Windows Media Foundation helper.

use std::{
    io::{self, Read},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::browser::permissions::{
    AUDIO_CHUNK, CaptureRequest, CaptureSample, Kind, VIDEO_HEIGHT, VIDEO_WIDTH,
};

#[cfg(target_os = "linux")]
use crate::browser::permissions::{AUDIO_RATE, VIDEO_RATE};
#[cfg(target_os = "linux")]
const FFMPEG: &str = "/usr/bin/ffmpeg";
const VIDEO_BYTES: usize = (VIDEO_WIDTH * VIDEO_HEIGHT * 3) as usize;

pub(super) enum Failure {
    NotFound,
    #[cfg(windows)]
    Denied,
    Busy,
}

pub(super) struct Capture {
    pub request: CaptureRequest,
    pub monitor: Option<super::display::Monitor>,
    pub id: u64,
    pub ready: bool,
    pub deadline: Instant,
    sources: Vec<Source>,
}

struct Source {
    kind: Kind,
    child: Child,
    samples: Receiver<Vec<u8>>,
    first: Option<Vec<u8>>,
}

impl Capture {
    pub(super) fn start(id: u64, request: CaptureRequest) -> Result<Self, Failure> {
        let mut sources = Vec::new();
        #[cfg(target_os = "linux")]
        if request.video {
            let device = std::fs::read_dir("/dev")
                .map_err(|_| Failure::NotFound)?
                .flatten()
                .find(|entry| {
                    use std::os::unix::fs::FileTypeExt;
                    entry.file_type().is_ok_and(|kind| kind.is_char_device())
                        && entry
                            .file_name()
                            .to_str()
                            .and_then(|name| name.strip_prefix("video"))
                            .is_some_and(|suffix| {
                                !suffix.is_empty()
                                    && suffix.bytes().all(|byte| byte.is_ascii_digit())
                            })
                })
                .ok_or(Failure::NotFound)?;
            let mut command = input_command();
            command.args(["-f", "v4l2", "-i"]).arg(device.path());
            sources.push(Source::start(Kind::Camera, command).map_err(|_| Failure::Busy)?);
        }
        #[cfg(target_os = "linux")]
        if request.audio {
            let mut command = input_command();
            command.args(["-f", "pulse", "-i", "default"]);
            sources.push(Source::start(Kind::Microphone, command).map_err(|_| Failure::Busy)?);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let exe = std::env::current_exe().map_err(|_| Failure::NotFound)?;
            let helper = exe.with_file_name("hayate-media-capture.exe");
            if !helper.is_file() {
                return Err(Failure::NotFound);
            }
            for (enabled, kind, arg, size, capacity) in [
                (request.video, Kind::Camera, "camera", VIDEO_BYTES, 1),
                (
                    request.audio,
                    Kind::Microphone,
                    "microphone",
                    AUDIO_CHUNK,
                    8,
                ),
            ] {
                if enabled {
                    let mut cmd = Command::new(&helper);
                    cmd.arg(arg)
                        .arg(std::process::id().to_string())
                        .creation_flags(0x08000000); // CREATE_NO_WINDOW
                    sources
                        .push(Source::spawn(kind, cmd, size, capacity).map_err(|_| Failure::Busy)?);
                }
            }
        }
        Ok(Self {
            monitor: None,
            request,
            id,
            ready: false,
            deadline: Instant::now() + Duration::from_secs(6),
            sources,
        })
    }

    pub(super) fn screen(id: u64, monitor: super::display::Monitor) -> Result<Self, Failure> {
        // Use the same bounded RGB pipe and RTC video transport as camera
        // frames. The browser holds the independent, one-shot display grant.
        #[cfg(target_os = "linux")]
        let source = {
            let mut cmd = input_command();
            let filter = format!(
                "scale={VIDEO_WIDTH}:{VIDEO_HEIGHT}:force_original_aspect_ratio=decrease,pad={VIDEO_WIDTH}:{VIDEO_HEIGHT}:(ow-iw)/2:(oh-ih)/2"
            );
            cmd.args([
                "-f",
                "x11grab",
                "-framerate",
                &VIDEO_RATE.to_string(),
                "-video_size",
                &monitor.size,
                "-i",
                &monitor.input,
                "-an",
                "-vf",
                &filter,
                "-c:v",
                "rawvideo",
                "-threads:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "pipe:1",
            ]);
            Source::spawn(Kind::Camera, cmd, VIDEO_BYTES, 1)
        };
        #[cfg(windows)]
        let source = {
            use std::os::windows::process::CommandExt;
            let exe = std::env::current_exe().map_err(|_| Failure::NotFound)?;
            let mut cmd = Command::new(exe.with_file_name("hayate-media-capture.exe"));
            cmd.arg("display")
                .arg(std::process::id().to_string())
                .creation_flags(0x08000000);
            Source::spawn(Kind::Camera, cmd, VIDEO_BYTES, 1)
        };
        Ok(Self {
            monitor: Some(monitor),
            id,
            ready: false,
            deadline: Instant::now() + Duration::from_secs(6),
            request: CaptureRequest {
                video: true,
                audio: false,
            },
            sources: vec![source.map_err(|_| Failure::Busy)?],
        })
    }

    pub(super) fn poll_start(&mut self) -> Result<bool, Failure> {
        for source in &mut self.sources {
            if source.first.is_none() {
                match source.samples.try_recv() {
                    Ok(sample) => source.first = Some(sample),
                    Err(TryRecvError::Empty) if Instant::now() < self.deadline => {}
                    Err(_) => {
                        #[cfg(windows)]
                        if let Ok(Some(status)) = source.child.try_wait() {
                            match status.code() {
                                Some(3) => return Err(Failure::NotFound),
                                Some(4) => return Err(Failure::Denied),
                                _ => {}
                            }
                        }
                        return Err(Failure::Busy);
                    }
                }
            }
        }
        self.ready = self.sources.iter().all(|source| source.first.is_some());
        Ok(self.ready)
    }

    pub(super) fn poll(&mut self) -> (Vec<CaptureSample>, Vec<Kind>) {
        let mut packets = Vec::new();
        let mut ended = Vec::new();
        self.sources.retain_mut(|source| {
            let max = if source.kind == Kind::Camera { 1 } else { 4 };
            for _ in 0..max {
                let sample = source
                    .first
                    .take()
                    .map_or_else(|| source.samples.try_recv(), Ok);
                match sample {
                    Ok(sample) => packets.push(CaptureSample {
                        track: self.id,
                        kind: source.kind,
                        data: STANDARD.encode(sample),
                    }),
                    Err(TryRecvError::Empty) => return true,
                    Err(TryRecvError::Disconnected) => {
                        ended.push(source.kind);
                        return false;
                    }
                }
            }
            true
        });
        (packets, ended)
    }

    pub(super) fn stop(&mut self, kind: Kind) {
        self.sources.retain(|source| source.kind != kind);
    }
    pub(super) fn live(&self) -> impl Iterator<Item = Kind> + '_ {
        self.sources.iter().map(|source| source.kind)
    }
}

#[cfg(target_os = "linux")]
fn input_command() -> Command {
    let mut command = Command::new(FFMPEG);
    command.env_remove("LD_LIBRARY_PATH");
    command.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-threads",
        "1",
        "-filter_threads",
        "1",
    ]);
    command
}

impl Source {
    #[cfg(target_os = "linux")]
    fn start(kind: Kind, mut command: Command) -> io::Result<Self> {
        let (size, capacity) = if kind == Kind::Camera {
            command.args([
                "-an",
                "-vf",
                &format!("fps={VIDEO_RATE},scale={VIDEO_WIDTH}:{VIDEO_HEIGHT}"),
                "-c:v",
                "rawvideo",
                "-threads:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "pipe:1",
            ]);
            (VIDEO_BYTES, 1)
        } else {
            command.args([
                "-vn",
                "-ac",
                "1",
                "-ar",
                &AUDIO_RATE.to_string(),
                "-f",
                "s16le",
                "pipe:1",
            ]);
            (AUDIO_CHUNK, 8)
        };
        Self::spawn(kind, command, size, capacity)
    }

    fn spawn(kind: Kind, mut command: Command, size: usize, capacity: usize) -> io::Result<Self> {
        let mut child = command
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdout = child.stdout.take().expect("capture stdout is piped");
        let (send, samples) = mpsc::sync_channel(capacity);
        if let Err(error) = std::thread::Builder::new()
            .name("hayate-media-capture".into())
            .spawn(move || {
                let mut buffer = vec![0; size];
                while stdout.read_exact(&mut buffer).is_ok() {
                    if matches!(
                        send.try_send(buffer.clone()),
                        Err(mpsc::TrySendError::Disconnected(_))
                    ) {
                        break;
                    }
                }
            })
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(Self {
            kind,
            child,
            samples,
            first: None,
        })
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires FFmpeg with the lavfi input"]
    fn ffmpeg_produces_real_video_and_audio_packets() {
        let mut video = input_command();
        video.args(["-f", "lavfi", "-i", "color=c=red:s=320x240:r=8:d=0.5"]);
        let video = Source::start(Kind::Camera, video).unwrap();
        let frame = video.samples.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(frame.len(), VIDEO_BYTES);
        assert!(
            frame
                .chunks_exact(3)
                .all(|rgb| rgb[0] > 240 && rgb[1] < 8 && rgb[2] < 8)
        );

        let mut audio = input_command();
        audio.args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=16000:duration=0.5",
        ]);
        let audio = Source::start(Kind::Microphone, audio).unwrap();
        let packet = audio.samples.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(packet.len(), AUDIO_CHUNK);
        assert!(packet.iter().any(|&byte| byte != 0));
    }
}
