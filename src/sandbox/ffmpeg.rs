//! Launches FFmpeg with a read-only runtime, no network, and bounded resources.

use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::{Child, Command, Stdio},
};

// Bwrap installs this filter immediately before running FFmpeg. A native
// x86-64 allowlist is fail-closed (compat ABIs and x32 numbers cannot match).
fn seccomp(accelerate: bool) -> io::Result<File> {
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
    // and general device ioctls are not available. The VA-API process alone
    // needs DRM requests (type 'd') on its isolated render node.
    if accelerate {
        op(0x15, 0, 5, libc::SYS_ioctl as u32);
        op(0x20, 0, 0, 24); // low word of args[1]
        op(0x54, 0, 0, 0xff00);
        op(0x15, 0, 1, u32::from(b'd') << 8);
        op(0x06, 0, 0, libc::SECCOMP_RET_ALLOW);
        op(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32);
    }
    // Allow thread-style clone only.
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
pub(crate) fn spawn(
    args: &[&str],
    input: Stdio,
    protocols: &str,
    cpu_seconds: libc::rlim_t,
) -> io::Result<Child> {
    spawn_with_log(args, input, protocols, cpu_seconds, false)
}

pub(crate) fn spawn_with_log(
    args: &[&str],
    input: Stdio,
    protocols: &str,
    cpu_seconds: libc::rlim_t,
    metadata: bool,
) -> io::Result<Child> {
    spawn_codec(args, input, protocols, cpu_seconds, metadata, false)
}

const RENDER_NODE: &str = "/dev/dri/renderD128";

pub(crate) fn render_node_available() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(RENDER_NODE)
        .is_ok()
}

pub(crate) fn spawn_video(
    accelerate: bool,
    args: &[&str],
    input: Stdio,
    protocols: &str,
    cpu_seconds: libc::rlim_t,
) -> io::Result<Child> {
    spawn_codec(args, input, protocols, cpu_seconds, false, accelerate)
}

fn spawn_codec(
    args: &[&str],
    input: Stdio,
    protocols: &str,
    cpu_seconds: libc::rlim_t,
    metadata: bool,
    accelerate: bool,
) -> io::Result<Child> {
    let filter = seccomp(accelerate)?;
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.env_clear().args([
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
    ]);
    if accelerate {
        cmd.args(["--dir", "/dev/dri", "--dev-bind", RENDER_NODE, RENDER_NODE]);
    }
    cmd.args([
        "--remount-ro",
        "/",
        "--clearenv",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "LD_LIBRARY_PATH",
        "/usr/lib/x86_64-linux-gnu/blas:/usr/lib/x86_64-linux-gnu/lapack",
    ]);
    if accelerate {
        // The sandbox has no host sysfs. Select an installed VA driver from
        // the render node vendor without exposing host hardware enumeration.
        let vendor =
            std::fs::read_to_string("/sys/class/drm/renderD128/device/vendor").unwrap_or_default();
        let driver = match vendor.trim() {
            "0x8086" => Some("iHD"),
            "0x1002" => Some("radeonsi"),
            "0x10de" => Some("nvidia"),
            _ => None,
        };
        if let Some(driver) = driver {
            cmd.args(["--setenv", "LIBVA_DRIVER_NAME", driver]);
        }
    }
    cmd.arg("--seccomp")
        .arg(filter.as_raw_fd().to_string())
        .args([
            "--",
            "/usr/bin/ffmpeg",
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            if metadata { "info" } else { "error" },
            "-cpucount",
            "1",
            "-max_alloc",
            if protocols == "fd,pipe" {
                "134217728"
            } else {
                "16777216"
            },
            "-filter_threads",
            "1",
            "-filter_complex_threads",
            "1",
            "-protocol_whitelist",
            protocols,
        ]);
    if accelerate {
        cmd.args(["-hwaccel", "vaapi", "-hwaccel_device", RENDER_NODE]);
    }
    cmd.args(args)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(if metadata {
            Stdio::piped()
        } else {
            Stdio::null()
        });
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
                (
                    libc::RLIMIT_AS,
                    if accelerate {
                        3 * 1024 * 1024 * 1024
                    } else {
                        1024 * 1024 * 1024
                    },
                ),
                (libc::RLIMIT_CPU, cpu_seconds),
                (libc::RLIMIT_FSIZE, 0),
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_NOFILE, 64),
            ] {
                // Long playback uses the per-read watchdog and inherits the host CPU limit.
                if r == libc::RLIMIT_CPU && n == libc::RLIM_INFINITY {
                    continue;
                }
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
    cmd.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    // Evaluate the emitted classic-BPF instructions without changing the test
    // process. Catch accidental allow branches in the syscall/clone filters.
    #[test]
    fn sandbox_filter_denies_network_devices_new_processes_and_namespaces() {
        for hardware in [false, true] {
            check_policy(hardware);
        }
    }
    fn check_policy(hardware: bool) {
        let mut policy = Vec::new();
        seccomp(hardware).unwrap().read_to_end(&mut policy).unwrap();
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
                            16 | 24 => flags,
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
        assert_eq!(
            check(native, libc::SYS_ioctl, 0x6400),
            if hardware {
                libc::SECCOMP_RET_ALLOW
            } else {
                libc::SECCOMP_RET_ERRNO | libc::EPERM as u32
            }
        );
        assert_ne!(
            check(native, libc::SYS_ioctl, 0x5401),
            libc::SECCOMP_RET_ALLOW
        );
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
}
