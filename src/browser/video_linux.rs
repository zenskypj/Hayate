//! A dedicated pipe between a page worker and the desktop's media sandbox.

use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::Command,
    sync::{Arc, Mutex, OnceLock, atomic::AtomicBool, mpsc::SyncSender},
    time::Duration,
};

use super::{MAX_SOURCE_BYTES, SAMPLES, VideoFrame};
use crate::browser::video_decode::{AudioDecoder, MAX_HEIGHT, MAX_WIDTH, VideoDecoder};

const VIDEO_FD: &str = "HAYATE_MEDIA_FD";
static PAGE_MEDIA: OnceLock<Mutex<UnixStream>> = OnceLock::new();

pub(crate) fn attach(command: &mut Command, socket: &UnixStream) {
    let fd = socket.as_raw_fd();
    command.env(VIDEO_FD, fd.to_string());
    // SAFETY: Clearing CLOEXEC in the child passes one explicitly owned socket.
    // The callback only invokes the async-signal-safe fcntl syscall.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

pub(crate) fn initialize_page() {
    let Some(fd) = std::env::var(VIDEO_FD)
        .ok()
        .and_then(|fd| fd.parse::<i32>().ok())
        .filter(|&fd| fd >= 3)
    else {
        return;
    };
    // SAFETY: fcntl returns a new descriptor owned by this invocation.
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if duplicate < 0 {
        return;
    }
    // SAFETY: The desktop passes an otherwise unowned socket across exec.
    // Use the duplicate and close the inherited descriptor before launching helpers.
    unsafe { libc::close(fd) };
    // SAFETY: The duplicated descriptor is uniquely owned here.
    let socket = unsafe { UnixStream::from_raw_fd(duplicate) };
    let _ = PAGE_MEDIA.set(Mutex::new(socket));
}

pub(crate) fn serve(mut socket: UnixStream) {
    let _ = receive_requests(&mut socket);
}

fn receive_requests(socket: &mut UnixStream) -> io::Result<()> {
    loop {
        let audio_only = match read_array::<1>(socket)?[0] {
            b'S' => false,
            b'A' => true,
            b'C' => continue,
            _ => return Err(invalid_stream()),
        };
        let length = u64::from_le_bytes(read_array(socket)?);
        let offset = u64::from_le_bytes(read_array(socket)?);
        if length == 0 || length > MAX_SOURCE_BYTES as u64 {
            return Err(invalid_stream());
        }
        let mut input = tempfile::tempfile()?;
        if io::copy(&mut (&mut *socket).take(length), &mut input)? != length {
            return Err(invalid_stream());
        }
        use std::io::Seek;
        input.rewind()?;
        socket.set_read_timeout(Some(Duration::from_millis(1)))?;
        let result = send_frames(socket, input, Duration::from_millis(offset), audio_only);
        socket.set_read_timeout(None)?;
        socket.write_all(&[if result.is_ok() { 0 } else { 2 }])?;
    }
}

fn send_frames(
    socket: &mut UnixStream,
    input: std::fs::File,
    offset: Duration,
    audio_only: bool,
) -> io::Result<()> {
    // Separate open file descriptions so seeking either stream cannot move the other.
    let audio_input = std::fs::File::open(format!("/proc/self/fd/{}", input.as_raw_fd()))?;
    let mut audio = AudioDecoder::open(audio_input, offset)?;
    let mut decoder = (!audio_only)
        .then(|| VideoDecoder::open(input, offset, Arc::new(AtomicBool::new(false))))
        .transpose()?;
    let mut sent = false;
    loop {
        let mut control = [0];
        match Read::read(socket, &mut control) {
            Ok(0) => return Ok(()),
            Ok(_) if control[0] == b'C' => return Ok(()),
            Ok(_) => return Err(invalid_stream()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error),
        }
        let mut frame = match &mut decoder {
            Some(decoder) => decoder.next_frame()?.unwrap_or_default(),
            None => VideoFrame::default(),
        };
        audio.read(&mut frame)?;
        if frame.rgba.is_empty() && frame.pcm.is_empty() {
            return if sent { Ok(()) } else { Err(invalid_stream()) };
        }
        sent = true;
        socket.write_all(&[1])?;
        socket.write_all(&frame.width.to_le_bytes())?;
        socket.write_all(&frame.height.to_le_bytes())?;
        socket.write_all(&frame.duration.to_le_bytes())?;
        socket.write_all(&(frame.pcm.len() as u32).to_le_bytes())?;
        let bytes = frame
            .pcm
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>();
        socket.write_all(&bytes)?;
        socket.write_all(&frame.rgba)?;
    }
}

pub(crate) fn available() -> bool {
    PAGE_MEDIA.get().is_some()
}

pub(crate) fn stream(
    source: &[u8],
    audio_only: bool,
    offset: Duration,
    sender: &SyncSender<io::Result<VideoFrame>>,
) -> io::Result<()> {
    let transport = PAGE_MEDIA
        .get()
        .ok_or_else(|| io::Error::other("media decoder is unavailable"))?;
    let mut socket = transport.lock().map_err(|_| invalid_stream())?;
    receive_frames(&mut socket, source, audio_only, offset, sender)
}

fn receive_frames(
    socket: &mut UnixStream,
    source: &[u8],
    audio_only: bool,
    offset: Duration,
    sender: &SyncSender<io::Result<VideoFrame>>,
) -> io::Result<()> {
    if source.is_empty() || source.len() > MAX_SOURCE_BYTES {
        return Err(invalid_stream());
    }
    socket.write_all(if audio_only { b"A" } else { b"S" })?;
    socket.write_all(&(source.len() as u64).to_le_bytes())?;
    socket.write_all(&(offset.as_millis() as u64).to_le_bytes())?;
    socket.write_all(source)?;
    let mut cancelled = false;
    loop {
        match read_array::<1>(socket)?[0] {
            0 => return Ok(()),
            1 => {
                let width = u32::from_le_bytes(read_array(socket)?);
                let height = u32::from_le_bytes(read_array(socket)?);
                let duration = f64::from_le_bytes(read_array(socket)?);
                let count = u32::from_le_bytes(read_array(socket)?) as usize;
                if width > MAX_WIDTH
                    || height > MAX_HEIGHT
                    || (width == 0) != (height == 0)
                    || count > SAMPLES
                    || !count.is_multiple_of(2)
                    || (width == 0 && count == 0)
                    || !duration.is_finite()
                {
                    return Err(invalid_stream());
                }
                let mut bytes = vec![0; count * 2];
                socket.read_exact(&mut bytes)?;
                let pcm = bytes
                    .chunks_exact(2)
                    .map(|v| i16::from_le_bytes([v[0], v[1]]))
                    .collect();
                let mut rgba = vec![0; (width * height * 4) as usize];
                socket.read_exact(&mut rgba)?;
                if !cancelled
                    && sender
                        .send(Ok(VideoFrame {
                            width,
                            height,
                            rgba,
                            pcm,
                            duration,
                        }))
                        .is_err()
                {
                    cancelled = true;
                    socket.write_all(b"C")?;
                }
            }
            2 => return Err(io::Error::other("no supported video stream")),
            _ => return Err(invalid_stream()),
        }
    }
}

fn read_array<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn invalid_stream() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid video service packet")
}
