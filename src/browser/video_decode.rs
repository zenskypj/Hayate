//! Frame decoding for file-backed HTML video on x86-64 Linux.

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
    os::fd::AsRawFd,
    process::{Child, ChildStdout, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::video_service::{FRAME_RATE, SAMPLES, VideoFrame};
pub(super) const MAX_WIDTH: u32 = 8192;
pub(super) const MAX_HEIGHT: u32 = 8192;

pub(crate) struct VideoDecoder {
    child: Child,
    output: BufReader<DecoderOutput>,
}

struct DecoderOutput {
    stdout: ChildStdout,
    cancel: Arc<AtomicBool>,
}

impl Read for DecoderOutput {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut descriptor = libc::pollfd {
            fd: self.stdout.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(io::Error::other("video decoding cancelled"));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "video decoder timed out",
                ));
            }
            // SAFETY: descriptor is a live pollfd for an owned pipe.
            let ready = unsafe { libc::poll(&mut descriptor, 1, 50) };
            if ready > 0 {
                return self.stdout.read(output);
            }
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
}

impl VideoDecoder {
    pub(crate) fn open(input: File, start: Duration, cancel: Arc<AtomicBool>) -> io::Result<Self> {
        let offset = start.as_secs_f64().to_string();
        let scale = format!("fps={FRAME_RATE}");
        let mut child = crate::sandbox::ffmpeg::spawn(
            &[
                "-threads",
                "1",
                "-max_pixels",
                "16777216",
                "-format_whitelist",
                "mov,matroska,webm,ogg,mpegts",
                "-max_streams",
                "32",
                "-ss",
                &offset,
                "-fd",
                "0",
                "-i",
                "fd:",
                "-map",
                "0:V:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &scale,
                "-pix_fmt",
                "rgba",
                "-c:v",
                "pam",
                "-threads",
                "1",
                "-f",
                "image2pipe",
                "pipe:1",
            ],
            Stdio::from(input),
            "fd,pipe",
            libc::RLIM_INFINITY,
        )?;
        let stdout = child.stdout.take().expect("video decoder stdout pipe");
        Ok(Self {
            child,
            output: BufReader::new(DecoderOutput { stdout, cancel }),
        })
    }

    pub(crate) fn next_frame(&mut self) -> io::Result<Option<VideoFrame>> {
        let mut line = Vec::with_capacity(64);
        if self.header_line(&mut line)? == 0 {
            if self.child.wait()?.success() {
                return Ok(None);
            }
            return Err(io::Error::other("video decoder rejected the source"));
        }
        if line != b"P7\n" {
            return Err(invalid_frame());
        }
        let (mut width, mut height) = (None, None);
        for _ in 0..6 {
            self.header_line(&mut line)?;
            if line == b"ENDHDR\n" {
                let width = width
                    .filter(|width| (1..=MAX_WIDTH).contains(width))
                    .ok_or_else(invalid_frame)?;
                let height = height
                    .filter(|height| (1..=MAX_HEIGHT).contains(height))
                    .ok_or_else(invalid_frame)?;
                if width * height > 16_777_216 {
                    return Err(invalid_frame());
                }
                let mut rgba = vec![0; (width * height * 4) as usize];
                self.output.read_exact(&mut rgba)?;
                return Ok(Some(VideoFrame {
                    width,
                    height,
                    rgba,
                    ..Default::default()
                }));
            }
            if let Some(value) = line.strip_prefix(b"WIDTH ") {
                width = dimension(value);
            } else if let Some(value) = line.strip_prefix(b"HEIGHT ") {
                height = dimension(value);
            } else if !matches!(
                line.as_slice(),
                b"DEPTH 4\n" | b"MAXVAL 255\n" | b"TUPLTYPE RGB_ALPHA\n"
            ) {
                return Err(invalid_frame());
            }
        }
        Err(invalid_frame())
    }

    fn header_line(&mut self, line: &mut Vec<u8>) -> io::Result<usize> {
        line.clear();
        let count = self.output.by_ref().take(64).read_until(b'\n', line)?;
        if count > 0 && line.last() != Some(&b'\n') {
            return Err(invalid_frame());
        }
        Ok(count)
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn dimension(bytes: &[u8]) -> Option<u32> {
    std::str::from_utf8(bytes).ok()?.trim_end().parse().ok()
}

fn invalid_frame() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid decoded video frame")
}

pub(super) struct AudioDecoder {
    decoder: VideoDecoder,
    duration: Arc<std::sync::OnceLock<f64>>,
}

impl AudioDecoder {
    pub(super) fn open(input: File, start: Duration) -> io::Result<Self> {
        let mut child = crate::sandbox::ffmpeg::spawn_with_log(
            &[
                "-nostats",
                "-threads",
                "1",
                "-format_whitelist",
                "mov,matroska,webm,ogg,mpegts,mp3,wav,flac,aac",
                "-max_streams",
                "32",
                "-ss",
                &start.as_secs_f64().to_string(),
                "-fd",
                "0",
                "-i",
                "fd:",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-f",
                "s16le",
                "pipe:1",
            ],
            Stdio::from(input),
            "fd,pipe",
            libc::RLIM_INFINITY,
            true,
        )?;
        let stdout = child.stdout.take().unwrap();
        let log = child.stderr.take().unwrap();
        let decoder = VideoDecoder {
            child,
            output: BufReader::new(DecoderOutput {
                stdout,
                cancel: Arc::default(),
            }),
        };
        let duration = Arc::new(std::sync::OnceLock::new());
        let metadata = Arc::clone(&duration);
        std::thread::Builder::new()
            .name("hayate-media-metadata".into())
            .spawn(move || {
                let mut log = BufReader::new(log);
                let mut line = Vec::new();
                while let Ok(1..) = log.by_ref().take(1024).read_until(b'\n', &mut line) {
                    if let Some(seconds) =
                        std::str::from_utf8(&line).ok().and_then(duration_seconds)
                    {
                        let _ = metadata.set(seconds);
                        break;
                    }
                    line.clear();
                }
                let _ = io::copy(&mut log, &mut io::sink());
            })?;
        Ok(Self { decoder, duration })
    }

    pub(super) fn read(&mut self, frame: &mut VideoFrame) -> io::Result<()> {
        let mut bytes = [0; SAMPLES * 2];
        let mut used = 0;
        while used < bytes.len() {
            let count = self.decoder.output.read(&mut bytes[used..])?;
            if count == 0 {
                break;
            }
            used += count;
        }
        frame.duration = self.duration.get().copied().unwrap_or(0.0);
        frame.pcm = bytes[..used]
            .chunks_exact(2)
            .map(|v| i16::from_le_bytes([v[0], v[1]]))
            .collect();
        Ok(())
    }
}

fn duration_seconds(line: &str) -> Option<f64> {
    let mut parts = line
        .trim_start()
        .strip_prefix("Duration: ")?
        .split(',')
        .next()?
        .split(':');
    let h = parts.next()?.parse::<u32>().ok()?;
    let m = parts.next()?.parse::<u32>().ok()?;
    let s = parts.next()?.parse::<f64>().ok()?;
    (m < 60 && (0.0..60.0).contains(&s)).then_some(f64::from(h) * 3600.0 + f64::from(m * 60) + s)
}
