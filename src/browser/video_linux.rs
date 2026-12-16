//! A dedicated pipe between a page worker and the desktop's media sandbox.

use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::Command,
    sync::{Arc, Mutex, OnceLock, atomic::AtomicBool},
    time::Duration,
};

use super::{Input, MAX_FILE_BYTES, MAX_SOURCE_BYTES, PlaybackOptions, RATES, VideoFrame, samples};
use crate::browser::video_decode::{AudioDecoder, MAX_HEIGHT, MAX_WIDTH, VideoDecoder};
use std::{os::unix::fs::OpenOptionsExt, path::Path};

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

// A headless probe has no desktop parent to supply the media socket.
// Keep the same bounded transport and sandboxed decoder as desktop playback.
pub(crate) fn start_probe_service(directory: std::path::PathBuf) -> io::Result<()> {
    let (service, page) = UnixStream::pair()?;
    std::thread::Builder::new()
        .name("hayate-probe-media".into())
        .spawn(move || serve(service, &directory))?;
    PAGE_MEDIA
        .set(Mutex::new(page))
        .map_err(|_| io::Error::other("media service is already initialized"))
}

pub(crate) fn serve(mut socket: UnixStream, directory: &Path) {
    let _ = receive_requests(&mut socket, directory);
}

// A page can only select a single randomly named regular file in its private
// temporary directory. Never resolve a URL or a page-supplied path in the desktop.
fn open_media_file(directory: &Path, key: &[u8; 24]) -> io::Result<std::fs::File> {
    if !key.iter().all(u8::is_ascii_alphanumeric) {
        return Err(invalid_stream());
    }
    let path = directory.join(format!(
        "hayate-media-{}",
        std::str::from_utf8(key).map_err(|_| invalid_stream())?
    ));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || !(1..=MAX_FILE_BYTES).contains(&meta.len()) {
        return Err(invalid_stream());
    }
    Ok(file)
}

fn receive_requests(socket: &mut UnixStream, directory: &Path) -> io::Result<()> {
    loop {
        let options = match read_array::<1>(socket)?[0] {
            kind @ (b'S' | b'A' | b'H') => PlaybackOptions {
                audio_only: kind == b'A',
                accelerate: kind == b'H' && crate::browser::Settings::load().video_acceleration,
            },
            b'C' => continue,
            _ => return Err(invalid_stream()),
        };
        let length = u64::from_le_bytes(read_array(socket)?);
        let offset = u64::from_le_bytes(read_array(socket)?);
        let audio_length = u64::from_le_bytes(read_array(socket)?);
        if length > MAX_SOURCE_BYTES as u64 || audio_length > MAX_SOURCE_BYTES as u64 {
            return Err(invalid_stream());
        }
        let input = if length == 0 {
            open_media_file(directory, &read_array(socket)?)?
        } else {
            let mut input = tempfile::tempfile()?;
            if io::copy(&mut (&mut *socket).take(length), &mut input)? != length {
                return Err(invalid_stream());
            }
            use std::io::Seek;
            input.rewind()?;
            input
        };
        let audio = if audio_length > 0 {
            let mut file = tempfile::tempfile()?;
            if io::copy(&mut (&mut *socket).take(audio_length), &mut file)? != audio_length {
                return Err(invalid_stream());
            }
            std::io::Seek::rewind(&mut file)?;
            Some(file)
        } else {
            None
        };
        let result = send_frames(socket, input, audio, Duration::from_millis(offset), options);
        socket.write_all(&[if result.is_ok() { 0 } else { 2 }])?;
    }
}

fn send_frames(
    socket: &mut UnixStream,
    input: std::fs::File,
    audio_input: Option<std::fs::File>,
    offset: Duration,
    options: PlaybackOptions,
) -> io::Result<()> {
    // Separate open file descriptions so seeking either stream cannot move the other.
    let separate = audio_input.is_some();
    let audio_input = match audio_input {
        Some(file) => file,
        None => std::fs::File::open(format!("/proc/self/fd/{}", input.as_raw_fd()))?,
    };
    let mut audio = AudioDecoder::open(audio_input, offset)?;
    let fps = if options.audio_only {
        25
    } else {
        if separate {
            super::FRAME_RATE
        } else {
            audio.video_fps()
        }
    };
    let open_video = |accelerate| {
        let file = std::fs::File::open(format!("/proc/self/fd/{}", input.as_raw_fd()))?;
        VideoDecoder::open(
            file,
            offset,
            Arc::new(AtomicBool::new(false)),
            fps,
            accelerate,
        )
    };
    let mut decoder = None;
    let mut first = None;
    if !options.audio_only {
        if options.accelerate
            && crate::sandbox::ffmpeg::render_node_available()
            && let Ok(mut hw) = open_video(true)
            && let Ok(Some(frame)) = hw.next_frame()
        {
            first = Some(frame);
            decoder = Some(hw);
        } else {
            decoder = Some(open_video(false)?);
        }
    }
    let mut sent = false;
    loop {
        // Peek for cancellation without sleeping on every frame.
        let mut control = [0u8];
        // SAFETY: socket remains open and control is a writable one-byte buffer.
        let count = unsafe {
            libc::recv(
                socket.as_raw_fd(),
                control.as_mut_ptr().cast(),
                1,
                libc::MSG_DONTWAIT,
            )
        };
        if count == 0 || count == 1 && control[0] == b'C' {
            return Ok(());
        }
        if count > 0 {
            return Err(invalid_stream());
        }
        let error = io::Error::last_os_error();
        if !matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
        ) {
            return Err(error);
        }
        let mut frame = match &mut decoder {
            Some(decoder) => match first.take() {
                Some(frame) => frame,
                None => decoder.next_frame()?.unwrap_or_default(),
            },
            None => VideoFrame::default(),
        };
        audio.read(&mut frame, fps)?;
        if frame.rgba.is_empty() && frame.pcm.is_empty() {
            return if sent { Ok(()) } else { Err(invalid_stream()) };
        }
        sent = true;
        socket.write_all(&[1, fps as u8])?;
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
    source: Input<'_>,
    options: PlaybackOptions,
    offset: Duration,
    sender: &mut dyn FnMut(VideoFrame) -> bool,
) -> io::Result<()> {
    let transport = PAGE_MEDIA
        .get()
        .ok_or_else(|| io::Error::other("media decoder is unavailable"))?;
    let mut socket = transport.lock().map_err(|_| invalid_stream())?;
    receive_frames(&mut socket, source, options, offset, sender)
}

fn receive_frames(
    socket: &mut UnixStream,
    source: Input<'_>,
    options: PlaybackOptions,
    offset: Duration,
    sender: &mut dyn FnMut(VideoFrame) -> bool,
) -> io::Result<()> {
    let audio = if let Input::Tracks(_, a) = source {
        a
    } else {
        &[][..]
    };
    if audio.len() > MAX_SOURCE_BYTES {
        return Err(invalid_stream());
    }
    let (length, payload) = match source {
        Input::Bytes(data) | Input::Tracks(data, _)
            if (1..=MAX_SOURCE_BYTES).contains(&data.len()) =>
        {
            (data.len() as u64, data)
        }
        Input::File(file) => {
            let key = file
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("hayate-media-"))
                .filter(|s| s.len() == 24)
                .ok_or_else(invalid_stream)?;
            (0, key.as_bytes())
        }
        _ => return Err(invalid_stream()),
    };
    socket.write_all(if options.audio_only {
        b"A"
    } else if options.accelerate {
        b"H"
    } else {
        b"S"
    })?;
    socket.write_all(&length.to_le_bytes())?;
    socket.write_all(&(offset.as_millis() as u64).to_le_bytes())?;
    socket.write_all(&(audio.len() as u64).to_le_bytes())?;
    socket.write_all(payload)?;
    socket.write_all(audio)?;
    let mut cancelled = false;
    loop {
        match read_array::<1>(socket)?[0] {
            0 => return Ok(()),
            1 => {
                let fps = u32::from(read_array::<1>(socket)?[0]);
                if !RATES.contains(&fps) {
                    return Err(invalid_stream());
                }
                let width = u32::from_le_bytes(read_array(socket)?);
                let height = u32::from_le_bytes(read_array(socket)?);
                let duration = f64::from_le_bytes(read_array(socket)?);
                let count = u32::from_le_bytes(read_array(socket)?) as usize;
                if width > MAX_WIDTH
                    || height > MAX_HEIGHT
                    || width * height > 16_777_216
                    || (width == 0) != (height == 0)
                    || count > samples(fps)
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
                if !cancelled {
                    // Convert on the receiver thread, outside the page's paint loop.
                    for pixel in rgba.chunks_exact_mut(4) {
                        if pixel[3] == 255 {
                            pixel.swap(0, 2);
                        } else {
                            pixel.copy_from_slice(&crate::resources::argb(
                                pixel[0], pixel[1], pixel[2], pixel[3],
                            ));
                        }
                    }
                }
                if !cancelled
                    && !sender(VideoFrame {
                        fps,
                        width,
                        height,
                        rgba,
                        pcm,
                        duration,
                    })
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

#[test]
fn video_file_keys_are_confined_to_regular_files() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hayate-media-abcdefghijklmnopqrstuvwx");
    let key = b"abcdefghijklmnopqrstuvwx";
    assert!(open_media_file(dir.path(), &[b'/'; 24]).is_err());
    std::fs::write(&path, [1]).unwrap();
    assert!(open_media_file(dir.path(), key).is_ok());
    std::fs::remove_file(&path).unwrap();
    symlink("/etc/hosts", path).unwrap();
    assert!(open_media_file(dir.path(), key).is_err());
}

#[test]
#[ignore = "requires system ffmpeg and bubblewrap"]
fn video_decoder_preserves_source_cadence_and_audio_clock() {
    for fps in [24, 30, 60] {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mp4");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c=blue:s=160x90:r={fps}:d=1"),
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=duration=1",
                    "-threads",
                    "1"
                ])
                .arg(&media)
                .status()
                .unwrap()
                .success()
        );
        let (mut client, server) = UnixStream::pair().unwrap();
        let thread = std::thread::spawn(move || serve(server, dir.path()));
        let mut frames = 0;
        let mut count = 0;
        receive_frames(
            &mut client,
            Input::Bytes(&std::fs::read(media).unwrap()),
            PlaybackOptions {
                audio_only: false,
                accelerate: false,
            },
            Duration::ZERO,
            &mut |frame| {
                assert_eq!(frame.fps, fps);
                if !frame.rgba.is_empty() {
                    frames += 1;
                    assert!(frame.rgba[0] > 200 && frame.rgba[2] < 50);
                }
                count += frame.pcm.len();
                true
            },
        )
        .unwrap();
        assert_eq!(frames, fps);
        assert!((96_000..=99_000).contains(&count), "{count}");
        drop(client);
        thread.join().unwrap();
    }
}
