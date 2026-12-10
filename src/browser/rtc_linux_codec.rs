//! Bounded x86_64 Linux H.264 adapter. No personal media inputs, no network,
//! and NO unsandboxed fallback. Separate short-lived bwrap workers encode an
//! independent IDR or replay a bounded baseline GOP to produce one RGB frame.
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::{Command, Stdio},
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
// Bwrap installs this filter immediately before running FFmpeg. A native
// x86-64 allowlist is fail-closed (compat ABIs and x32 numbers cannot match).
fn seccomp() -> io::Result<File> {
    let fd = unsafe { libc::memfd_create(c"hayate-codec-seccomp".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    let mut f = Vec::new();
    let mut op = |code: u16, jt: u8, jf: u8, k: u32| {
        f.extend_from_slice(&code.to_ne_bytes());
        f.extend([jt, jf]);
        f.extend_from_slice(&k.to_ne_bytes());
    };
    op(0x20, 0, 0, 4);
    op(0x15, 1, 0, 0xc000003e);
    op(0x06, 0, 0, libc::SECCOMP_RET_KILL_PROCESS);
    op(0x20, 0, 0, 0);
    // fork/vfork, socket/io_uring, mount, ptrace, process_vm, namespace ops,
    // and device ioctls are not available. Allow thread-style clone only.
    op(0x15, 0, 6, libc::SYS_clone as u32);
    op(0x20, 0, 0, 16);
    let flagmask = libc::CLONE_VM | libc::CLONE_THREAD | libc::CLONE_SIGHAND;
    let allowed = flagmask
        | libc::CLONE_FS
        | libc::CLONE_FILES
        | libc::CLONE_SYSVSEM
        | libc::CLONE_SETTLS
        | libc::CLONE_PARENT_SETTID
        | libc::CLONE_CHILD_CLEARTID
        | libc::CLONE_CHILD_SETTID;
    op(0x45, 3, 0, !allowed as u32);
    op(0x54, 0, 0, flagmask as u32);
    op(0x15, 0, 1, flagmask as u32);
    op(0x06, 0, 0, libc::SECCOMP_RET_ALLOW);
    op(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32);
    op(0x20, 0, 0, 0);
    // libc retries legacy clone when clone3 reports ENOSYS. Its pointed-to
    // flags cannot be safely filtered by classic BPF.
    op(0x15, 0, 1, libc::SYS_clone3 as u32);
    op(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32);
    for n in [
        libc::SYS_execve,
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_readv,
        libc::SYS_pread64,
        libc::SYS_close,
        libc::SYS_dup,
        libc::SYS_dup2,
        libc::SYS_dup3,
        libc::SYS_lseek,
        libc::SYS_openat,
        libc::SYS_access,
        libc::SYS_faccessat,
        libc::SYS_newfstatat,
        libc::SYS_fstat,
        libc::SYS_statx,
        libc::SYS_readlink,
        libc::SYS_readlinkat,
        libc::SYS_getdents64,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_brk,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_arch_prctl,
        libc::SYS_set_tid_address,
        libc::SYS_set_robust_list,
        libc::SYS_rseq,
        libc::SYS_getrandom,
        libc::SYS_prlimit64,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_futex,
        libc::SYS_sched_getaffinity,
        libc::SYS_sched_yield,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_getuid,
        libc::SYS_geteuid,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_getcwd,
        libc::SYS_uname,
        libc::SYS_sysinfo,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_poll,
        libc::SYS_ppoll,
        libc::SYS_fcntl,
        libc::SYS_getrusage,
        libc::SYS_wait4,
        libc::SYS_waitid,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ] {
        op(0x15, 0, 1, n as u32);
        op(0x06, 0, 0, libc::SECCOMP_RET_ALLOW);
    }
    op(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32);
    use std::io::Seek;
    file.write_all(&f)?;
    file.rewind()?;
    Ok(file)
}
fn isolated(args: &[&str], bytes: &[u8], max: usize, stop: &AtomicBool) -> io::Result<Vec<u8>> {
    let filter = seccomp()?;
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.env_clear()
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--dir",
            "/usr",
            "--dir",
            "/usr/bin",
            "--dir",
            "/usr/lib",
            "--dir",
            "/usr/lib64",
            "--ro-bind",
            "/usr/bin/ffmpeg",
            "/usr/bin/ffmpeg",
            "--ro-bind",
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/x86_64-linux-gnu",
            "--symlink",
            "/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
            "/usr/lib64/ld-linux-x86-64.so.2",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--dir",
            "/dev",
            "--ro-bind",
            "/dev/null",
            "/dev/null",
            "--remount-ro",
            "/",
            "--clearenv",
            "--setenv",
            "LC_ALL",
            "C",
            "--setenv",
            "LD_LIBRARY_PATH",
            "/usr/lib/x86_64-linux-gnu/blas:/usr/lib/x86_64-linux-gnu/lapack",
            "--seccomp",
        ])
        .arg(filter.as_raw_fd().to_string())
        .args([
            "--",
            "/usr/bin/ffmpeg",
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-cpucount",
            "1",
            "-max_alloc",
            "16777216",
            "-filter_threads",
            "1",
            "-filter_complex_threads",
            "1",
            "-protocol_whitelist",
            "pipe",
        ])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let fd = filter.as_raw_fd();
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            for (r, n) in [
                (libc::RLIMIT_AS, 1024 * 1024 * 1024),
                (libc::RLIMIT_CPU, 2),
                (libc::RLIMIT_FSIZE, 0),
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_NOFILE, 64),
            ] {
                let lim = libc::rlimit {
                    rlim_cur: n,
                    rlim_max: n,
                };
                if libc::setrlimit(r, &lim) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    drop(filter);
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
    // Evaluate the emitted classic-BPF instructions without changing the test
    // process. Catch accidental allow branches in the syscall/clone filters.
    #[test]
    fn sandbox_filter_denies_network_devices_new_processes_and_namespaces() {
        let mut policy = Vec::new();
        seccomp().unwrap().read_to_end(&mut policy).unwrap();
        let check = |arch: u32, n: i64, flags: u32| {
            let mut pc = 0usize;
            let mut acc = 0u32;
            loop {
                let p = &policy[pc * 8..pc * 8 + 8];
                let op = u16::from_ne_bytes(p[..2].try_into().unwrap());
                let k = u32::from_ne_bytes(p[4..].try_into().unwrap());
                pc += 1;
                match op {
                    0x20 => {
                        acc = match k {
                            0 => n as u32,
                            4 => arch,
                            16 => flags,
                            _ => panic!("unknown load"),
                        };
                    }
                    0x15 | 0x45 => {
                        let yes = if op == 0x15 { acc == k } else { acc & k != 0 };
                        pc += usize::from(p[if yes { 2 } else { 3 }]);
                    }
                    0x54 => acc &= k,
                    0x06 => break k,
                    _ => panic!("unknown opcode"),
                }
            }
        };
        let native = 0xc000003e;
        assert_eq!(check(native, libc::SYS_read, 0), libc::SECCOMP_RET_ALLOW);
        assert_eq!(
            check(0x40000003, libc::SYS_read, 0),
            libc::SECCOMP_RET_KILL_PROCESS
        );
        for n in [
            libc::SYS_socket,
            libc::SYS_connect,
            libc::SYS_ioctl,
            libc::SYS_mount,
            libc::SYS_fork,
            libc::SYS_unshare,
            libc::SYS_setns,
            libc::SYS_bpf,
            libc::SYS_ptrace,
            libc::SYS_io_uring_setup,
            libc::SYS_read | 0x40000000,
        ] {
            assert_eq!(
                check(native, n, 0),
                libc::SECCOMP_RET_ERRNO | libc::EPERM as u32
            );
        }
        let thread = (libc::CLONE_VM | libc::CLONE_THREAD | libc::CLONE_SIGHAND) as u32;
        assert_eq!(
            check(native, libc::SYS_clone, thread),
            libc::SECCOMP_RET_ALLOW
        );
        for flags in [
            0,
            thread | libc::CLONE_NEWUSER as u32,
            thread | libc::CLONE_NEWNET as u32,
        ] {
            assert_eq!(
                check(native, libc::SYS_clone, flags),
                libc::SECCOMP_RET_ERRNO | libc::EPERM as u32
            );
        }
    }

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
