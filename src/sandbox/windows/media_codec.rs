//! One fixed-format, capability-free Windows codec instance per track/direction.
use super::{
    FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_TRAVERSE, Profile, Spawned, WorkerProcess, check,
    grant_worker_access, own, spawn,
};
use std::{
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
};

use windows_sys::Win32::System::JobObjects::*;

const MAX_SESSION_SECS: u64 = 2 * 60 * 60;
const MEMORY_LIMIT: usize = 256 * 1024 * 1024;
const CPU_RATE: u32 = 1500; // 15% of the host CPU capacity per codec instance.

fn codec_job() -> io::Result<OwnedHandle> {
    let job = own(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = MEMORY_LIMIT;
    let rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
        ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
        Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: CPU_RATE },
    };
    check(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    })?;
    check(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectCpuRateControlInformation,
            (&rate as *const JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
            size_of_val(&rate) as u32,
        )
    })?;
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_codec_job_enforces_limits() {
        let job = codec_job().unwrap();
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let mut rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
        check(unsafe {
            QueryInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
                std::ptr::null_mut(),
            )
        })
        .unwrap();
        check(unsafe {
            QueryInformationJobObject(
                job.as_raw_handle(),
                JobObjectCpuRateControlInformation,
                (&mut rate as *mut JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
                size_of_val(&rate) as u32,
                std::ptr::null_mut(),
            )
        })
        .unwrap();
        assert_eq!(limits.BasicLimitInformation.ActiveProcessLimit, 1);
        assert_eq!(limits.ProcessMemoryLimit, MEMORY_LIMIT);
        assert_ne!(
            limits.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            0
        );
        assert_ne!(rate.ControlFlags & JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, 0);
        assert_eq!(unsafe { rate.Anonymous.CpuRate }, CPU_RATE);
    }
}

const CODEC: &str = "hayate-media-codec.exe";
const PROFILE_NAME: &str = "KazeBrowser.MediaCodec.1";
const RGB: usize = 320 * 240 * 3;
const MAX_AU: usize = 512 * 1024;
const MAX_CODECS: usize = 4;
static ACTIVE_CODECS: AtomicUsize = AtomicUsize::new(0);
struct CodecLease;
impl Drop for CodecLease {
    fn drop(&mut self) {
        ACTIVE_CODECS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// No cameras, microphones, sockets, or inherited application handles in either mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowsCodecMode {
    Encode,
    Decode,
}

/// RGB24 or one Annex-B access unit, with a 100-nanosecond presentation timestamp.
pub struct WindowsCodecFrame {
    pub time_100ns: i64,
    pub bytes: Vec<u8>,
}

pub struct WindowsCodec {
    // First field drops/kills the job before the pipe endpoints are released.
    _process: WorkerProcess,
    _until_dropped: mpsc::Sender<()>,
    input: SyncSender<WindowsCodecFrame>,
    output: Receiver<io::Result<WindowsCodecFrame>>,
    mode: WindowsCodecMode,
    _lease: CodecLease,
}

impl WindowsCodecMode {
    fn valid_len(self, n: usize, input: bool) -> bool {
        if (self == Self::Encode) == input {
            n == RGB
        } else {
            (1..=MAX_AU).contains(&n)
        }
    }
}

pub(super) fn prepare(bin: &Path, root: &Path) -> io::Result<()> {
    let profile = Profile::open(PROFILE_NAME)?;
    // Traverse only the enclosing directories. Grant execution specifically to
    // this file, never to the media-capture helper or other browser binaries.
    grant_worker_access(root, &profile, FILE_TRAVERSE)?;
    grant_worker_access(bin, &profile, FILE_TRAVERSE)?;
    grant_worker_access(
        &bin.join(CODEC),
        &profile,
        FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
    )
}

impl WindowsCodec {
    /// Starts suspended; spawn() assigns the restricted job and verifies the
    /// exact AppContainer SID before allowing any helper code to execute.
    /// A failed sandbox or codec setup has no unrestricted fallback.
    pub fn start(mode: WindowsCodecMode) -> io::Result<Self> {
        ACTIVE_CODECS
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_CODECS).then_some(n + 1)
            })
            .map_err(|_| io::Error::other("Windows RTC codec limit reached"))?;
        let lease = CodecLease;
        let path = std::env::current_exe()?.with_file_name(CODEC);
        let profile = Profile::open(PROFILE_NAME)?;
        let flag = match mode {
            WindowsCodecMode::Encode => "encode",
            WindowsCodecMode::Decode => "decode",
        };
        let Spawned {
            child,
            mut stdin,
            mut stdout,
            stderr,
        } = spawn(&path, &[flag.into()], &profile, &mut [], codec_job()?, &[])?;
        let timer_handle = child._job.try_clone()?;
        let (cancel, stopped) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("hayate-codec-deadline".into())
            .spawn(move || {
                if ready_rx.recv_timeout(std::time::Duration::from_secs(5)) != Ok(true)
                    || matches!(
                        stopped.recv_timeout(std::time::Duration::from_secs(MAX_SESSION_SECS)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    )
                {
                    unsafe {
                        TerminateJobObject(timer_handle.as_raw_handle(), 1);
                    }
                }
            })?;
        // The helper emits only binary records, no diagnostic payloads.
        drop(stderr);
        let (tx, rx) = mpsc::sync_channel::<WindowsCodecFrame>(3);
        let (out, got) = mpsc::sync_channel(3);
        std::thread::Builder::new()
            .name("hayate-codec-input".into())
            .spawn(move || {
                while let Ok(f) = rx.recv() {
                    if stdin
                        .write_all(&(f.bytes.len() as u32).to_le_bytes())
                        .and_then(|_| stdin.write_all(&f.time_100ns.to_le_bytes()))
                        .and_then(|_| stdin.write_all(&f.bytes))
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("hayate-codec-output".into())
            .spawn(move || {
                let mut magic = [0; 4];
                let ok = stdout.read_exact(&mut magic).is_ok() && &magic == b"KMC1";
                if ready_tx.send(ok).is_err() || !ok {
                    let _ = out.try_send(Err(io::Error::other(
                        "Windows codec failed to start in AppContainer",
                    )));
                    return;
                }
                loop {
                    let read = (|| {
                        let mut hdr = [0u8; 12];
                        stdout.read_exact(&mut hdr)?;
                        let len = u32::from_le_bytes(hdr[..4].try_into().unwrap()) as usize;
                        let time_100ns = i64::from_le_bytes(hdr[4..].try_into().unwrap());
                        if time_100ns < 0 || !mode.valid_len(len, false) {
                            return Err(io::Error::other("invalid codec output header"));
                        }
                        let mut bytes = vec![0; len];
                        stdout.read_exact(&mut bytes)?;
                        Ok(WindowsCodecFrame { time_100ns, bytes })
                    })();
                    let stop = read.is_err();
                    if out.send(read).is_err() || stop {
                        break;
                    }
                }
            })?;
        Ok(Self {
            _process: child,
            _until_dropped: cancel,
            input: tx,
            output: got,
            mode,
            _lease: lease,
        })
    }

    /// Backpressure never blocks the browser thread. WouldBlock means that
    /// no frame was submitted. Stop/revoke by dropping the instance.
    pub fn try_write(&self, f: WindowsCodecFrame) -> io::Result<()> {
        if f.time_100ns < 0 || !self.mode.valid_len(f.bytes.len(), true) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid codec input",
            ));
        }
        self.input.try_send(f).map_err(|e| match e {
            TrySendError::Full(_) => io::ErrorKind::WouldBlock.into(),
            TrySendError::Disconnected(_) => io::ErrorKind::BrokenPipe.into(),
        })
    }

    pub fn try_read(&self) -> io::Result<Option<WindowsCodecFrame>> {
        match self.output.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
