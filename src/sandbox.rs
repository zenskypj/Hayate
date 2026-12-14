use std::ffi::OsString;
use std::{
    io::{self, Write},
    process::ExitStatus,
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod ffmpeg;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod page_engine;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use std::process::{Command, Stdio};

pub fn run(arguments: &[OsString], input: &str) -> io::Result<ExitStatus> {
    launch(arguments, input.as_bytes(), None)
}

pub(crate) fn capture(arguments: &[OsString], input: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    #[cfg(windows)]
    if let Some(result) = windows::capture_page_helper(arguments, input, limit) {
        return result;
    }
    struct Output(Vec<u8>, usize);
    impl Write for Output {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > self.1 - self.0.len() {
                return Err(io::Error::other("worker exceeded its output limit"));
            }
            self.0.try_reserve(bytes.len()).map_err(io::Error::other)?;
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = Output(Vec::new(), limit);
    let status = launch(arguments, input, Some(&mut output))?;
    if !status.success() {
        return Err(io::Error::other(format!("worker returned {status}")));
    }
    Ok(output.0)
}

#[cfg(windows)]
use windows::launch;

#[cfg(windows)]
pub(crate) use windows::{
    PageProcess, initialize_page_worker, page_directory, set_page_worker_directory,
    start_page_worker,
};
#[cfg(windows)]
pub use windows::{
    WindowsCodec, WindowsCodecFrame, WindowsCodecMode, check_installed_page_worker,
    prepare_installed_worker, run_page_probe,
};

#[cfg(windows)]
pub fn restrict() -> io::Result<()> {
    windows::restrict()
}

#[cfg(not(windows))]
fn launch(
    arguments: &[OsString],
    input: &[u8],
    output: Option<&mut (dyn Write + Send)>,
) -> io::Result<ExitStatus> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("--sandbox-worker")
        .args(arguments)
        .env_clear()
        .stdin(Stdio::piped());
    if let Some(path) = std::env::var_os("LD_LIBRARY_PATH") {
        command.env("LD_LIBRARY_PATH", path);
    }
    if output.is_some() {
        command.stdout(Stdio::piped());
    }
    let mut worker = command.spawn()?;
    let stdout = worker.stdout.take();
    let mut stdin = worker.stdin.take().expect("worker pipe is open");
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(input));
        let reader = output
            .zip(stdout)
            .map(|(output, mut stdout)| scope.spawn(move || io::copy(&mut stdout, output)));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let result = loop {
            match worker.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                outcome => {
                    let _ = worker.kill();
                    let _ = worker.wait();
                    break Err(outcome.err().unwrap_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::TimedOut,
                            "worker exceeded its wall-clock limit",
                        )
                    }));
                }
            }
        };
        let write_result = writer.join().expect("worker input writer did not panic");
        let read_result =
            reader.map(|reader| reader.join().expect("worker output reader did not panic"));
        let status = result?;
        if status.success() {
            write_result?;
            if let Some(result) = read_result {
                result?;
            }
        }
        Ok(status)
    })
}

#[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
pub fn restrict() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the processing sandbox requires Windows or x86-64 Linux",
    ))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn restrict() -> io::Result<()> {
    use libc::{
        BPF_ABS, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W, SECCOMP_RET_ALLOW,
        SECCOMP_RET_ERRNO, SECCOMP_RET_KILL_PROCESS, sock_filter, sock_fprog,
    };
    const ARCH_X86_64: u32 = 0xc000_003e;
    const ALLOWED: &[libc::c_long] = &[
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_getrandom,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];
    let statement = |code, k| sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let equal = |k, jt, jf| sock_filter {
        code: (BPF_JMP | BPF_JEQ | BPF_K) as u16,
        jt,
        jf,
        k,
    };
    let mut filters = vec![
        statement(BPF_LD | BPF_W | BPF_ABS, 4),
        equal(ARCH_X86_64, 1, 0),
        statement(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        statement(BPF_LD | BPF_W | BPF_ABS, 0),
    ];
    for &number in ALLOWED {
        filters.push(equal(number as u32, 0, 1));
        filters.push(statement(BPF_RET | BPF_K, SECCOMP_RET_ALLOW));
    }
    filters.push(statement(
        BPF_RET | BPF_K,
        SECCOMP_RET_ERRNO | libc::EPERM as u32,
    ));
    let mut program = sock_fprog {
        len: filters.len() as u16,
        filter: filters.as_mut_ptr(),
    };

    // Limits and the syscall filter apply only to the freshly spawned worker.
    // The kernel copies the BPF instructions before prctl returns.
    unsafe {
        for (resource, value) in [
            (libc::RLIMIT_CPU, 3),
            (libc::RLIMIT_AS, 512 * 1024 * 1024),
            (libc::RLIMIT_CORE, 0),
        ] {
            let limits = libc::rlimit {
                rlim_cur: value,
                rlim_max: value,
            };
            if libc::setrlimit(resource, &limits) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        if libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            libc::CLOSE_RANGE_UNSHARE,
        ) != 0
            || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &mut program,
            ) != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
#[test]
fn worker_cannot_open_files_or_network_sockets() {
    const CHILD: &str = "KAZE_TEST_SANDBOX_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sandbox::worker_cannot_open_files_or_network_sockets",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    restrict().unwrap();
    let file = std::fs::File::open("/proc/self/status").unwrap_err();
    assert_eq!(file.raw_os_error(), Some(libc::EPERM));
    // No socket is created, since the worker's filter rejects the system call.
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    assert_eq!(socket, -1);
    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
    std::process::exit(0);
}
