//! Fixed-format local Pulse/PipeWire sink; no shell, no remote Pulse server,
//! no page-provided command or environment. Linux x86_64 is the packaged target.
use super::{PCMU_FRAME_SAMPLES, PcmSink};
use std::{
    env, fs,
    io::{self, Write},
    os::{fd::AsRawFd, unix::fs::FileTypeExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
};
pub(super) struct PulseSink {
    child: Child,
    pipe: ChildStdin,
}
fn command(runtime: &Path) -> io::Result<Command> {
    let socket = runtime.join("pulse/native");
    if !runtime.is_absolute() || !fs::metadata(&socket)?.file_type().is_socket() {
        return Err(io::Error::other("local Pulse socket unavailable"));
    }
    let mut server = std::ffi::OsString::from("--server=unix:");
    server.push(socket);
    let mut cmd = Command::new("/usr/bin/paplay");
    cmd.env_clear()
        .env("XDG_RUNTIME_DIR", runtime)
        .arg(server)
        .args([
            "--raw",
            "--rate=8000",
            "--channels=1",
            "--format=s16le",
            "--latency-msec=40",
            "--client-name=Hayate",
            "--stream-name=Hayate call",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}
impl PulseSink {
    pub(super) fn open() -> io::Result<Self> {
        let runtime = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("missing runtime directory"))?;
        let mut child = command(&runtime)?.spawn()?;
        let pipe = child.stdin.take().expect("piped stdin");
        let fd = pipe.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(Self { child, pipe })
    }
}
impl PcmSink for PulseSink {
    fn play(&mut self, block: [i16; PCMU_FRAME_SAMPLES]) -> bool {
        // Linux reports unread pipe bytes even at its write endpoint. Atomic
        // writes <= PIPE_BUF either fit entirely or return WouldBlock.
        let mut pending = 0i32;
        if unsafe { libc::ioctl(self.pipe.as_raw_fd(), libc::FIONREAD, &mut pending) } < 0
            || !(0..=(2 * PCMU_FRAME_SAMPLES * 2) as i32).contains(&pending)
        {
            return false;
        }
        let mut bytes = [0; PCMU_FRAME_SAMPLES * 2];
        for (dst, v) in bytes.chunks_exact_mut(2).zip(block) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        self.pipe.write(&bytes).is_ok_and(|n| n == bytes.len())
    }
}
impl Drop for PulseSink {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_targets_only_valid_local_unix_socket_and_never_spawns() {
        use std::os::unix::net::UnixListener;
        let root =
            std::env::temp_dir().join(format!("hayate-pulse-fixture-{}", std::process::id()));
        std::fs::create_dir_all(root.join("pulse")).unwrap();
        let local = UnixListener::bind(root.join("pulse/native")).unwrap();
        let cmd = command(&root).unwrap();
        assert_eq!(cmd.get_program(), "/usr/bin/paplay");
        assert!(
            cmd.get_args()
                .any(|s| s.to_str().unwrap().starts_with("--server=unix:/"))
        );
        drop(local);
        std::fs::remove_file(root.join("pulse/native")).unwrap();
        std::fs::remove_dir(root.join("pulse")).unwrap();
        std::fs::remove_dir(&root).unwrap();
        assert!(command(&root).is_err());
    }
}
