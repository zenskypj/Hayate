//! Bounded x86_64 Linux H.264 adapter. No personal media inputs, no network,
//! and NO unsandboxed fallback. Separate short-lived bwrap workers encode an
//! independent IDR or replay a bounded baseline GOP to produce one RGB frame.
use std::{
    io::{self, Read, Write},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    time::{Duration, Instant},
};
const RGB: usize = 320 * 240 * 3;
const AU: usize = 512 * 1024;
const MAX_GOP: usize = 32;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const WALL: Duration = Duration::from_secs(3);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinuxCodecMode {
    Encode,
    Decode,
}
pub(crate) struct LinuxCodecFrame {
    pub time_100ns: i64,
    pub bytes: Vec<u8>,
}
pub(crate) struct LinuxCodec {
    cancel: Arc<AtomicBool>,
    input: SyncSender<LinuxCodecFrame>,
    output: Receiver<io::Result<LinuxCodecFrame>>,
    mode: LinuxCodecMode,
}
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}
fn bad(s: &'static str) -> io::Error {
    io::Error::other(s)
}
fn isolated(args: &[&str], bytes: &[u8], max: usize, stop: &AtomicBool) -> io::Result<Vec<u8>> {
    let mut child = crate::sandbox::ffmpeg::spawn(args, Stdio::piped(), "pipe", 2)?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(bytes));
        let reader = scope.spawn(move || {
            let mut out = Vec::new();
            stdout
                .take((max + 1) as u64)
                .read_to_end(&mut out)
                .map(|_| out)
        });
        let start = Instant::now();
        let status = loop {
            if stop.load(Ordering::Acquire) || start.elapsed() > WALL {
                let _ = child.kill();
                let _ = child.wait();
                break Err(bad("isolated codec timed out or stopped"));
            }
            match child.try_wait() {
                Ok(Some(s)) => break Ok(s),
                Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(e);
                }
            }
        };
        let out = reader.join().map_err(|_| bad("codec pipe failed"))??;
        let written = writer.join().map_err(|_| bad("codec pipe failed"))?;
        if !status?.success() || out.len() > max {
            return Err(bad("isolated FFmpeg unavailable or rejected input"));
        }
        written?;
        Ok(out)
    })
}
fn encode(frame: &[u8], stop: &AtomicBool) -> io::Result<Vec<u8>> {
    isolated(
        &[
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            "320x240",
            "-r",
            "8",
            "-threads",
            "1",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-an",
            "-c:v",
            "libx264",
            "-threads",
            "1",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-pix_fmt",
            "yuv420p",
            "-profile:v",
            "baseline",
            "-level:v",
            "3.1",
            "-x264-params",
            "keyint=1:repeat-headers=1:annexb=1",
            "-f",
            "h264",
            "pipe:1",
        ],
        frame,
        AU,
        stop,
    )
}
#[derive(Default)]
struct Gop {
    bytes: Vec<u8>,
    count: usize,
}
impl Gop {
    fn append(&mut self, input: &[u8]) -> bool {
        let mut starts = false;
        let mut idr = false;
        let mut vcl = false;
        for (i, s) in input.windows(4).enumerate() {
            if s[..3] == [0, 0, 1] {
                if i == 0 || (i == 1 && input[0] == 0) {
                    starts = true;
                }
                let k = s[3] & 31;
                idr |= k == 5;
                vcl |= (1..=5).contains(&k);
            }
        }
        if !starts || !vcl {
            return false;
        }
        if idr {
            self.bytes.clear();
            self.count = 0;
        }
        if (!idr && self.count == 0)
            || self.count >= MAX_GOP
            || self.bytes.len() + input.len() > MAX_BYTES
        {
            self.bytes.clear();
            self.count = 0;
            return false;
        }
        self.bytes.extend(input);
        self.count += 1;
        true
    }
    fn decode(&self, stop: &AtomicBool) -> io::Result<Vec<u8>> {
        let select = format!("select=eq(n\\,{}),scale=320:240", self.count - 1);
        let out = isolated(
            &[
                "-f",
                "h264",
                "-max_pixels",
                "76800",
                "-threads",
                "1",
                "-i",
                "pipe:0",
                "-map",
                "0:v:0",
                "-an",
                "-vf",
                &select,
                "-frames:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-c:v",
                "rawvideo",
                "-threads",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ],
            &self.bytes,
            RGB,
            stop,
        )?;
        if out.len() != RGB {
            return Err(bad("codec did not return one complete RGB frame"));
        }
        Ok(out)
    }
}
impl LinuxCodec {
    pub(crate) fn start(mode: LinuxCodecMode) -> io::Result<Self> {
        if ACTIVE
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 4).then_some(n + 1)
            })
            .is_err()
        {
            return Err(bad("codec pool full"));
        }
        let lease = Lease;
        let cancel = Arc::new(AtomicBool::new(false));
        // A sandbox availability check runs before any untrusted bytes enter.
        // The caller starts a codec off the UI thread. Never fall back to plain FFmpeg.
        isolated(&["-version"], &[], 16 * 1024, &cancel)?;
        let c = Arc::clone(&cancel);
        let (tx, rx) = mpsc::sync_channel::<LinuxCodecFrame>(1);
        let (put, get) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("hayate-linux-codec".into())
            .spawn(move || {
                let _lease = lease;
                let mut gop = Gop::default();
                while let Ok(f) = rx.recv() {
                    if c.load(Ordering::Acquire) {
                        break;
                    }
                    let result = match mode {
                        LinuxCodecMode::Encode => encode(&f.bytes, &c),
                        LinuxCodecMode::Decode => {
                            if !gop.append(&f.bytes) {
                                continue;
                            }
                            gop.decode(&c)
                        }
                    };
                    let failed = result.is_err();
                    if put
                        .send(result.map(|bytes| LinuxCodecFrame {
                            time_100ns: f.time_100ns,
                            bytes,
                        }))
                        .is_err()
                        || failed
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            input: tx,
            output: get,
            cancel,
            mode,
        })
    }
    pub(crate) fn try_write(&self, f: LinuxCodecFrame) -> io::Result<()> {
        if f.time_100ns < 0
            || match self.mode {
                LinuxCodecMode::Encode => f.bytes.len() != RGB,
                LinuxCodecMode::Decode => f.bytes.is_empty() || f.bytes.len() > AU,
            }
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid codec frame",
            ));
        }
        self.input.try_send(f).map_err(|e| match e {
            TrySendError::Full(_) => io::ErrorKind::WouldBlock.into(),
            TrySendError::Disconnected(_) => io::ErrorKind::BrokenPipe.into(),
        })
    }
    pub(crate) fn try_read(&self) -> io::Result<Option<LinuxCodecFrame>> {
        match self.output.try_recv() {
            Ok(r) => r.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
impl Drop for LinuxCodec {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gop_limits_require_independent_restart() {
        let mut g = Gop::default();
        assert!(!g.append(&[0, 0, 1, 0x41, 7]));
        assert!(g.append(&[0, 0, 1, 0x65, 8]));
        for _ in 1..MAX_GOP {
            assert!(g.append(&[0, 0, 1, 0x41, 7]));
        }
        assert!(!g.append(&[0, 0, 1, 0x41, 7]));
        assert_eq!(g.count, 0);
        assert!(g.append(&[0, 0, 1, 0x65, 8]));
    }
    #[test]
    #[ignore = "requires working user/PID/network namespaces and system FFmpeg/libx264"]
    fn isolated_synthetic_roundtrip() {
        let get = |codec: &LinuxCodec| {
            let start = Instant::now();
            loop {
                if let Some(f) = codec.try_read().unwrap() {
                    break f;
                }
                assert!(start.elapsed() < WALL * 2);
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        let enc = LinuxCodec::start(LinuxCodecMode::Encode).unwrap();
        let dec = LinuxCodec::start(LinuxCodecMode::Decode).unwrap();
        for n in 0..3 {
            let color = [64 + n * 20, 96, 160];
            enc.try_write(LinuxCodecFrame {
                time_100ns: n as i64 * 1250000,
                bytes: color.repeat(320 * 240),
            })
            .unwrap();
            let au = get(&enc);
            assert!(au.bytes.len() > 16 && au.bytes.len() < AU);
            dec.try_write(au).unwrap();
            let rgb = get(&dec);
            assert_eq!(rgb.time_100ns, n as i64 * 1250000);
            assert_eq!(rgb.bytes.len(), RGB);
            assert!(
                rgb.bytes
                    .chunks_exact(3)
                    .all(|p| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 12))
            );
        }
    }
}
