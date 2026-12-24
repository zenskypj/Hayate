//! Process boundary between the desktop and the page engine.

use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[cfg(windows)]
use crate::sandbox::PageProcess as Child;
#[cfg(not(windows))]
use std::process::{Child, Command as Process, Stdio};

use serde::{Serialize, de::DeserializeOwned};

use super::session::{self, Command, View};
use crate::{
    browser::{
        Network,
        download::{Download, StreamInfo},
        storage,
    },
    raster::{Frame, Tile},
};

mod damage;
pub(super) use damage::Damage;
const PROTOCOL: u32 = 21;
const PATCH: usize = u32::MAX as usize;

pub(super) fn tracing() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("HAYATE_PAINT_TRACE").is_some())
}

fn timestamp() -> i64 {
    if tracing() {
        unsafe { super::gtk::g_get_monotonic_time() }
    } else {
        0
    }
}

pub(super) fn trace(event: &str, pid: u32, sequence: u64, bytes: usize) {
    if tracing() {
        eprintln!("paint {} {pid} {sequence} {event} {bytes}", timestamp());
    }
}

const VIEW_LIMIT: usize = 256 * 1024 * 1024;
const COMMAND_LIMIT: usize = 24 * 1024 * 1024;
// Desktop-to-worker requests can carry one base64 document and JSON framing.
// Keep the smaller limit for messages from the sandbox.
const REQUEST_LIMIT: usize = crate::pdf::INPUT_LIMIT.div_ceil(3) * 4 + 64 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;
const MAX_DOWNLOADS: usize = 16;

#[derive(serde::Serialize, serde::Deserialize)]
enum Request {
    StopScript {
        tab: u64,
        serial: u64,
    },
    Open {
        tab: u64,
        zoom: u16,
        #[serde(default)]
        rtc_loopback_origin: Option<String>,
    },
    ReleasePaint {
        tab: u64,
    },
    Close {
        tab: u64,
    },
    Action {
        tab: u64,
        command: Command,
    },
    Cancel {
        tab: u64,
    },
    CancelAgent {
        tab: u64,
        request: u64,
    },
    Paint {
        tab: u64,
        request: PaintRequest,
    },
    ReadDownload {
        id: u64,
        bytes: usize,
    },
    DropDownload {
        id: u64,
    },
    CookieResult {
        id: u64,
        value: String,
    },
    StorageResult {
        id: u64,
        value: Result<storage::Answer, storage::Failure>,
    },
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Reply {
    SlowScript {
        tab: u64,
        serial: u64,
    },
    Storage {
        id: u64,
        origin: String,
        operation: storage::Operation,
    },
    Cookie {
        id: u64,
        operation: crate::browser::cookies::Operation,
    },
    Ready {
        protocol: u32,
        pid: u32,
    },
    View {
        tab: u64,
        view: Box<View>,
        download: Option<(u64, StreamInfo)>,
    },
    TabClosed {
        tab: u64,
    },
    PaintStale {
        tab: u64,
        sequence: u64,
    },
    PaintError {
        tab: u64,
        sequence: u64,
        error: String,
    },
    Download {
        id: u64,
        data: Result<Vec<u8>, String>,
    },
}

// Logical viewport sizes pass through JSON twice. Compare the original
// integer canvas dimensions so a one-ULP difference cannot suppress a paint.
pub(super) fn canvas_size(viewport: crate::css::Viewport, zoom: u16) -> (i32, i32) {
    let scale = crate::desktop::dpi::page(zoom);
    (
        (viewport.width * scale).round() as i32,
        (viewport.height * scale).round() as i32,
    )
}

type LayoutKey = (u64, u64, (i32, i32), u16, u64);

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy)]
pub(super) struct PaintRequest {
    pub base: u64,
    pub dpi: i32,
    pub sequence: u64,
    pub width: i32,
    pub height: i32,
    pub zoom: u16,
    pub left: f64,
    pub top: f64,
    pub expected_layout: Option<LayoutKey>,
}

pub(super) enum Update {
    SlowScript(u64),
    View(Box<View>),
    PaintStale(u64),
    Paint {
        sequence: u64,
        tile: Result<(Tile, Option<Damage>), String>,
    },
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn packet_size(input: &mut impl Read) -> io::Result<Option<usize>> {
    let mut header = [0; 4];
    if input.read(&mut header[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut header[1..])?;
    Ok(Some(u32::from_le_bytes(header) as usize))
}

fn read_packet<T: DeserializeOwned>(input: &mut impl Read, limit: usize) -> io::Result<Option<T>> {
    packet_size(input)?
        .map(|size| read_json(input, size, limit))
        .transpose()
}

fn read_json<T: DeserializeOwned>(
    input: &mut impl Read,
    bytes: usize,
    limit: usize,
) -> io::Result<T> {
    if bytes == 0 || bytes > limit {
        return Err(invalid("invalid engine message size"));
    }
    let mut packet = Vec::new();
    packet.try_reserve_exact(bytes).map_err(io::Error::other)?;
    (&mut *input).take(bytes as u64).read_to_end(&mut packet)?;
    if packet.len() != bytes {
        return Err(invalid("truncated engine message"));
    }
    serde_json::from_slice(&packet).map_err(io::Error::other)
}

fn write_packet<T: Serialize>(output: &mut impl Write, value: &T, limit: usize) -> io::Result<()> {
    let packet = serde_json::to_vec(value).map_err(io::Error::other)?;
    if packet.len() > limit {
        return Err(invalid("engine message exceeds its limit"));
    }
    output.write_all(&(packet.len() as u32).to_le_bytes())?;
    output.write_all(&packet)?;
    output.flush()
}

// Prefix 0 denotes a full frame and u32::MAX denotes a rectangle.
// Both carry a 48-byte header. Derive payload length only from bounded
// dimensions and reject bad coordinates before allocating pixels.
fn read_view(input: &mut impl Read) -> io::Result<Option<IncomingView>> {
    let Some(size) = packet_size(input)? else {
        return Ok(None);
    };
    if size != 0 && size != PATCH {
        return read_json(input, size, VIEW_LIMIT)
            .map(IncomingView::Json)
            .map(Some);
    }
    let mut header = [0u8; 48];
    input.read_exact(&mut header)?;
    let number = |index| u64::from_le_bytes(header[index..index + 8].try_into().unwrap());
    let tab = number(0);
    let sequence = number(8);
    let width = i32::from_le_bytes(header[16..20].try_into().unwrap());
    let height = i32::from_le_bytes(header[20..24].try_into().unwrap());
    let top = f64::from_bits(number(24));
    let full = tile_size(width, height, top)?;
    let damage = (size == PATCH)
        .then(|| Damage::read(input, sequence))
        .transpose()?;
    let size = match damage {
        Some(rect) => rect.size(width, height)?,
        None => full,
    };
    let mut pixels = Vec::new();
    // Read only this packet into spare capacity. A spare byte lets
    // read_to_end probe EOF without growing the full viewport buffer.
    pixels
        .try_reserve_exact(size + 1)
        .map_err(io::Error::other)?;
    input.take(size as u64).read_to_end(&mut pixels)?;
    if pixels.len() != size {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Some(IncomingView::Paint {
        tab,
        sequence,
        damage,
        times: [number(32), number(40)],
        tile: Tile {
            width,
            height,
            top,
            pixels,
        },
    }))
}

fn tile_size(width: i32, height: i32, top: f64) -> io::Result<usize> {
    if width <= 0 || height <= 0 || !top.is_finite() || top < 0.0 {
        return Err(invalid("invalid viewport tile geometry"));
    }
    let pixels = (width as usize).saturating_mul(height as usize);
    if pixels > crate::raster::MAX_TILE_PIXELS {
        return Err(invalid("viewport tile exceeds its limit"));
    }
    Ok(pixels * 4)
}

fn write_view_tile(
    output: &mut impl Write,
    tab: u64,
    sequence: u64,
    tile: &Tile,
    times: [i64; 2],
    damage: Option<Damage>,
) -> io::Result<()> {
    if tile_size(tile.width, tile.height, tile.top)? != tile.pixels.len() {
        return Err(invalid("invalid viewport tile byte count"));
    }
    let mut header = [0u8; 52];
    header[4..12].copy_from_slice(&tab.to_le_bytes());
    header[12..20].copy_from_slice(&sequence.to_le_bytes());
    header[20..24].copy_from_slice(&tile.width.to_le_bytes());
    header[24..28].copy_from_slice(&tile.height.to_le_bytes());
    header[28..36].copy_from_slice(&tile.top.to_le_bytes());
    header[36..44].copy_from_slice(&times[0].to_le_bytes());
    header[44..52].copy_from_slice(&times[1].to_le_bytes());
    if let Some(rect) = damage {
        header[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        output.write_all(&header)?;
        rect.write(output, tile)?;
    } else {
        output.write_all(&header)?;
        output.write_all(&tile.pixels)?;
    }
    output.flush()
}

enum IncomingView {
    Json(Reply),
    Paint {
        tab: u64,
        sequence: u64,
        tile: Tile,
        times: [u64; 2],
        damage: Option<Damage>,
    },
}

#[derive(Default)]
struct Mailboxes {
    tabs: HashMap<u64, mpsc::Sender<Update>>,
    downloads: HashMap<u64, mpsc::Sender<Result<Vec<u8>, String>>>,
    // Each connection is assigned to exactly one tab. Consume this permit
    // before enqueueing pixels, including for duplicate or late replies.
    pending: Option<(u64, PaintRequest)>,
    frame_ready: bool,
    closed: bool,
}

struct Connection {
    requests: mpsc::Sender<Request>,
    rtc_video_queued: AtomicBool,
    mail: Mutex<Mailboxes>,
    cookies: Arc<crate::browser::cookies::CookieJar>,
    private_storage: Option<Arc<storage::Store>>,
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        crate::ui!(
            "ページ処理プロセスとの接続が切れました。",
            "Lost connection to the page process."
        ),
    )
}

impl Connection {
    fn send(&self, request: Request) -> io::Result<()> {
        let is_video = matches!(
            &request,
            Request::Action {
                command: Command::RtcVideoFrame { .. },
                ..
            }
        );
        if is_video && self.rtc_video_queued.swap(true, Ordering::AcqRel) {
            return Ok(()); // Latest frames may be dropped under backpressure.
        }
        self.requests.send(request).map_err(|_| {
            if is_video {
                self.rtc_video_queued.store(false, Ordering::Release);
            }
            unavailable()
        })
    }

    fn close(&self) {
        if let Ok(mut mail) = self.mail.lock() {
            mail.closed = true;
            mail.pending = None;
            mail.tabs.clear();
            mail.downloads.clear();
        }
    }
}

pub(super) struct Client {
    pub(super) console: Arc<super::console::History>,
    connection: Arc<Connection>,
    process: Arc<ProcessLifetime>,
    opened: bool,
}

struct ProcessLifetime {
    child: Mutex<Child>,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    _temporary: tempfile::TempDir,
}

impl ProcessLifetime {
    fn id(&self) -> u32 {
        self.child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .id()
    }
    fn stop(&self) {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for ProcessLifetime {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Client {
    // Reaping the last process reference can block on OS cleanup. A download
    // may still own a reference and must remain usable after its tab closes.
    pub(super) fn retire(self) {
        let _ = thread::Builder::new()
            .name("hayate-engine-retire".into())
            .spawn(move || drop(self));
    }

    pub(super) fn pid(&self) -> u32 {
        self.process.id()
    }

    pub(super) fn is_closed(&self) -> bool {
        self.connection.mail.lock().map_or(true, |mail| mail.closed)
    }

    pub(super) fn start(profile: Option<&Path>) -> io::Result<Self> {
        Self::launch(
            std::env::current_exe()?.as_os_str(),
            profile,
            Arc::default(),
            profile.is_none().then(Arc::default),
            true,
        )
    }

    pub(super) fn start_with_cookies(
        profile: Option<&Path>,
        cookies: Arc<crate::browser::cookies::CookieJar>,
        private_storage: Arc<storage::Store>,
    ) -> io::Result<Self> {
        Self::launch(
            std::env::current_exe()?.as_os_str(),
            profile,
            cookies,
            profile.is_none().then_some(private_storage),
            false,
        )
    }

    fn launch(
        binary: &std::ffi::OsStr,
        profile: Option<&Path>,
        cookies: Arc<crate::browser::cookies::CookieJar>,
        private_storage: Option<Arc<storage::Store>>,
        wait_ready: bool,
    ) -> io::Result<Self> {
        #[cfg(windows)]
        let (child, stdout, stdin, stderr) =
            crate::sandbox::start_page_worker(Path::new(binary), profile)?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let temporary = tempfile::Builder::new()
            .prefix("hayate-engine-")
            .tempdir()?;
        #[cfg(not(windows))]
        let (child, stdout, stdin, stderr) = {
            let mut process = Process::new(binary);
            // Avoid retaining large transient layout and pixel buffers in
            // per-thread glibc arenas. Respect explicit allocator tuning.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            for (key, value) in [
                ("MALLOC_ARENA_MAX", "2"),
                ("MALLOC_MMAP_THRESHOLD_", "131072"),
                (
                    "_RJEM_MALLOC_CONF",
                    // Keep freed pages briefly: scripts that repeatedly
                    // resize large values otherwise spend most of their
                    // time returning and faulting in the same memory. The
                    // background thread releases them in idle tabs, and the
                    // small thread caches keep ten tabs within about 2%.
                    concat!(
                        "background_thread:true,narenas:1,",
                        "dirty_decay_ms:100,muzzy_decay_ms:0,",
                        "tcache_max:512,tcache_nslots_small_max:32",
                    ),
                ),
            ] {
                if std::env::var_os(key).is_none() {
                    process.env(key, value);
                }
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            process
                .env("TMPDIR", temporary.path())
                .env("KAZE_ENGINE_TEMP", temporary.path());
            process
                .arg("--engine-worker")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(profile) = profile {
                process.arg(profile);
            } else {
                process.env("KAZE_PRIVATE", "1");
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            let media = ["/usr/bin/ffmpeg", "/usr/bin/bwrap"]
                .iter()
                .all(|file| Path::new(file).is_file())
                .then(|| std::os::unix::net::UnixStream::pair().ok())
                .flatten();
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            if let Some((_, worker)) = &media {
                crate::browser::video_service::attach(&mut process, worker);
            }
            let mut child = process.spawn()?;
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            if let Some((desktop, worker)) = media {
                drop(worker);
                let media_dir = temporary.path().to_owned();
                let _ = thread::Builder::new()
                    .name("hayate-media-service".into())
                    .stack_size(128 * 1024)
                    .spawn(move || crate::browser::video_service::serve(desktop, &media_dir));
            }
            let stdout = child.stdout.take().expect("worker stdout is piped");
            let stdin = child.stdin.take().expect("worker stdin is piped");
            let stderr = child.stderr.take().expect("worker stderr is piped");
            (child, stdout, stdin, stderr)
        };
        let mut input = BufReader::new(stdout);
        let mut output = BufWriter::new(stdin);
        let (requests, outgoing) = mpsc::channel();
        let connection = Arc::new(Connection {
            requests,
            rtc_video_queued: AtomicBool::new(false),
            mail: Mutex::new(Mailboxes::default()),
            cookies,
            private_storage,
        });
        let client = Self {
            console: super::console::History::capture(stderr)?,
            connection,
            process: Arc::new(ProcessLifetime {
                child: Mutex::new(child),
                #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                _temporary: temporary,
            }),
            opened: false,
        };
        let pid = client.process.id();
        let receiver = Arc::clone(&client.connection);
        let process = Arc::downgrade(&client.process);
        let (ready, startup) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("hayate-engine-receive".into())
            .spawn(move || {
                let reply = read_packet(&mut input, COMMAND_LIMIT).ok().flatten();
                let online = matches!(
                    &reply,
                    Some(Reply::Ready {
                        protocol: PROTOCOL,
                        pid: announced,
                    }) if *announced == pid
                );
                let _ = ready.send(reply);
                if online {
                    while let Ok(Some(message)) = read_view(&mut input) {
                        match message {
                            IncomingView::Json(reply) => dispatch(&receiver, &process, reply),
                            IncomingView::Paint {
                                tab,
                                sequence,
                                tile,
                                times,
                                damage,
                            } => {
                                if tracing() {
                                    let size = tile.width as usize * tile.height as usize * 4;
                                    eprintln!("paint {} {pid} {sequence} raster {size}", times[0]);
                                    let ready = times[1] as i64;
                                    let allocated = if ready < 0 { 0 } else { size };
                                    eprintln!(
                                        "paint {} {pid} {sequence} ready {allocated}",
                                        ready.unsigned_abs()
                                    );
                                    let bytes = tile.pixels.len()
                                        + 52
                                        + damage.map_or(0, |_| damage::HEADER);
                                    trace("receive", pid, sequence, bytes);
                                }
                                deliver_paint(&receiver, tab, sequence, Ok((tile, damage)));
                            }
                        }
                    }
                }
                receiver.close();
            })?;
        let writer = Arc::downgrade(&client.connection);
        thread::Builder::new()
            .name("hayate-engine-send".into())
            .spawn(move || {
                while let Ok(request) = outgoing.recv() {
                    if write_packet(&mut output, &request, REQUEST_LIMIT).is_err() {
                        if let Some(writer) = writer.upgrade() {
                            writer.close();
                        }
                        return;
                    }
                    if matches!(
                        request,
                        Request::Action {
                            command: Command::RtcVideoFrame { .. },
                            ..
                        }
                    ) && let Some(writer) = writer.upgrade()
                    {
                        writer.rtc_video_queued.store(false, Ordering::Release);
                    }
                }
            })?;
        let expected_pid = client.process.id();
        if wait_ready {
            if !matches!(startup.recv_timeout(Duration::from_secs(8)), Ok(Some(Reply::Ready { protocol: PROTOCOL, pid })) if pid == expected_pid)
            {
                return Err(io::Error::other(crate::ui!(
                    "ページ処理プロセスを起動できません。",
                    "Could not start the page process."
                )));
            }
        } else {
            let process = Arc::downgrade(&client.process);
            let connection = Arc::downgrade(&client.connection);
            thread::Builder::new().name("hayate-engine-startup".into()).spawn(move || {
                if !matches!(startup.recv_timeout(Duration::from_secs(8)), Ok(Some(Reply::Ready { protocol: PROTOCOL, pid })) if pid == expected_pid) {
                    if let Some(connection) = connection.upgrade() { connection.close(); }
                    if let Some(process) = process.upgrade() { process.stop(); }
                }
            })?;
        }
        Ok(client)
    }

    pub(super) fn open(&mut self, zoom: u16) -> io::Result<(Tab, mpsc::Receiver<Update>)> {
        let (sender, receiver) = mpsc::channel();
        if self.opened {
            return Err(invalid("page engine already assigned to a tab"));
        }
        let tab = 1;
        {
            let mut mail = self.connection.mail.lock().map_err(|_| unavailable())?;
            if mail.closed {
                return Err(unavailable());
            }
            mail.tabs.insert(tab, sender);
        }
        let tab = Tab {
            tab,
            connection: Arc::clone(&self.connection),
        };
        tab.connection.send(Request::Open {
            tab: tab.tab,
            zoom,
            rtc_loopback_origin: crate::browser::rtc_document::configured_origin(),
        })?;
        self.opened = true;
        Ok((tab, receiver))
    }
}

pub(super) struct Tab {
    tab: u64,
    connection: Arc<Connection>,
}

#[derive(Clone)]
pub(super) struct CommandSender {
    tab: u64,
    connection: Arc<Connection>,
}

impl CommandSender {
    pub(super) fn send(&self, command: Command) -> io::Result<()> {
        self.connection.send(Request::Action {
            tab: self.tab,
            command,
        })
    }
}

impl Tab {
    // A restored background tab has no worker until it becomes visible.
    pub(super) fn dormant(cookies: Arc<crate::browser::cookies::CookieJar>) -> Self {
        Self {
            tab: 0,
            connection: Arc::new(Connection {
                requests: mpsc::channel().0,
                rtc_video_queued: AtomicBool::new(false),
                mail: Mutex::new(Mailboxes {
                    closed: true,
                    ..Default::default()
                }),
                cookies,
                private_storage: None,
            }),
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.connection.mail.lock().map_or(true, |m| m.closed)
    }

    pub(super) fn sender(&self) -> CommandSender {
        CommandSender {
            tab: self.tab,
            connection: Arc::clone(&self.connection),
        }
    }

    pub(super) fn send(&self, command: Command) -> io::Result<()> {
        self.connection.send(Request::Action {
            tab: self.tab,
            command,
        })
    }

    pub(super) fn paint(&self, request: PaintRequest) -> io::Result<()> {
        self.connection
            .mail
            .lock()
            .map_err(|_| unavailable())?
            .pending = Some((self.tab, request));
        self.connection.send(Request::Paint {
            tab: self.tab,
            request,
        })
    }

    pub(super) fn take_frame_ready(&self) -> bool {
        self.connection
            .mail
            .try_lock()
            .is_ok_and(|mut mail| std::mem::take(&mut mail.frame_ready))
    }

    pub(super) fn release_paint(&self) {
        if let Ok(mut mail) = self.connection.mail.lock() {
            mail.pending = None;
        }
        let _ = self
            .connection
            .send(Request::ReleasePaint { tab: self.tab });
    }

    pub(super) fn stop_script(&self, serial: u64) {
        let _ = self.connection.send(Request::StopScript {
            tab: self.tab,
            serial,
        });
    }

    pub(super) fn cancel(&self) {
        let _ = self.connection.send(Request::Cancel { tab: self.tab });
    }

    pub(super) fn cancel_agent(&self, request: u64) {
        let _ = self.connection.send(Request::CancelAgent {
            tab: self.tab,
            request,
        });
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        if let Ok(mut mail) = self.connection.mail.lock() {
            mail.pending = None;
            mail.tabs.remove(&self.tab);
        }
        let _ = self.connection.send(Request::Close { tab: self.tab });
    }
}

impl Mailboxes {
    fn take_paint(&mut self, tab: u64, sequence: u64) -> Option<PaintRequest> {
        let (owner, request) = self.pending?;
        if owner != tab || request.sequence != sequence || self.closed {
            return None;
        }
        self.pending = None;
        Some(request)
    }
}

fn deliver_paint(
    connection: &Connection,
    tab: u64,
    sequence: u64,
    tile: Result<(Tile, Option<Damage>), String>,
) {
    let Ok(mut mail) = connection.mail.lock() else {
        return;
    };
    let Some(request) = mail.take_paint(tab, sequence) else {
        return;
    };
    mail.frame_ready = true;
    let Some(sender) = mail.tabs.get(&tab) else {
        return;
    };
    if let Ok((tile, damage)) = &tile
        && (tile.width != request.width
            || tile.height != request.height
            || tile.top.to_bits() != request.top.to_bits()
            || damage.is_some_and(|rect| rect.base != request.base))
    {
        let _ = sender.send(Update::PaintStale(sequence));
        return;
    }
    let _ = sender.send(Update::Paint { sequence, tile });
}

fn dispatch(connection: &Arc<Connection>, process: &Weak<ProcessLifetime>, reply: Reply) {
    match reply {
        Reply::Storage {
            id,
            origin,
            operation,
        } => {
            let value = connection
                .private_storage
                .as_ref()
                .ok_or(storage::Failure::Unavailable)
                .and_then(|store| store.execute(&origin, operation));
            let _ = connection.send(Request::StorageResult { id, value });
        }
        Reply::Cookie { id, operation } => {
            let value = connection.cookies.execute(operation);
            let _ = connection.send(Request::CookieResult { id, value });
        }
        Reply::View {
            tab,
            mut view,
            download,
        } => {
            if let Err(error) = crate::diagnostics::append(&std::mem::take(&mut view.diagnostics)) {
                eprintln!("Hayate diagnostic log: {error}");
            }
            let sender = connection
                .mail
                .lock()
                .ok()
                .and_then(|mail| mail.tabs.get(&tab).cloned());
            if let Some(sender) = sender {
                if let Some((id, info)) = download
                    && let Some(process) = process.upgrade()
                {
                    view.download = Some(Download::from_stream(
                        info,
                        RemoteDownload {
                            id,
                            connection: Arc::clone(connection),
                            _process: Some(process),
                        },
                    ));
                }
                let frame = view.page_height.is_some();
                let _ = sender.send(Update::View(view));
                if frame && let Ok(mut mail) = connection.mail.lock() {
                    mail.frame_ready = true;
                }
            } else if let Some((id, _)) = download {
                let _ = connection.send(Request::DropDownload { id });
            }
        }
        Reply::SlowScript { tab, serial } => {
            if let Ok(mail) = connection.mail.lock()
                && let Some(sender) = mail.tabs.get(&tab)
            {
                let _ = sender.send(Update::SlowScript(serial));
            }
        }
        Reply::PaintStale { tab, sequence } => {
            if let Ok(mut mail) = connection.mail.lock()
                && mail.take_paint(tab, sequence).is_some()
                && let Some(sender) = mail.tabs.get(&tab)
            {
                let _ = sender.send(Update::PaintStale(sequence));
                mail.frame_ready = true;
            }
        }
        Reply::PaintError {
            tab,
            sequence,
            error,
        } => {
            deliver_paint(connection, tab, sequence, Err(error));
        }
        Reply::TabClosed { tab } => {
            if let Ok(mut mail) = connection.mail.lock() {
                mail.tabs.remove(&tab);
            }
        }
        Reply::Download { id, data } => {
            if let Some(sender) = connection
                .mail
                .lock()
                .ok()
                .and_then(|mut mail| mail.downloads.remove(&id))
            {
                let _ = sender.send(data);
            }
        }
        Reply::Ready { .. } => {}
    }
}

struct RemoteDownload {
    id: u64,
    connection: Arc<Connection>,
    _process: Option<Arc<ProcessLifetime>>,
}

impl Read for RemoteDownload {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let bytes = buffer.len().min(CHUNK_BYTES);
        if bytes == 0 {
            return Ok(0);
        }
        let (sender, reply) = mpsc::channel();
        {
            let mut mail = self.connection.mail.lock().map_err(|_| unavailable())?;
            if mail.closed {
                return Err(unavailable());
            }
            mail.downloads.insert(self.id, sender);
        }
        self.connection
            .send(Request::ReadDownload { id: self.id, bytes })?;
        let data = reply
            .recv_timeout(Duration::from_secs(20))
            .map_err(io::Error::other)?
            .map_err(io::Error::other)?;
        if data.len() > bytes {
            return Err(invalid("invalid download chunk"));
        }
        buffer[..data.len()].copy_from_slice(&data);
        Ok(data.len())
    }
}

impl Drop for RemoteDownload {
    fn drop(&mut self) {
        if let Ok(mut mail) = self.connection.mail.lock() {
            mail.downloads.remove(&self.id);
        }
        let _ = self.connection.send(Request::DropDownload { id: self.id });
    }
}

struct WorkerTab {
    actions: Arc<session::Actions>,
    rtc_video_pending: Arc<AtomicBool>,
    cancel: Option<Arc<AtomicBool>>,
    agent_cancel: Option<(u64, Arc<AtomicBool>)>,
    paint: mpsc::SyncSender<()>,
    requested: Arc<Mutex<Option<PaintRequest>>>,
}

impl WorkerTab {
    fn paint(&self, request: Option<PaintRequest>) {
        if let Ok(mut requested) = self.requested.lock() {
            *requested = request;
        }
        let _ = self.paint.try_send(());
    }

    fn cancel_agent(&mut self, request: u64) {
        if self
            .agent_cancel
            .as_ref()
            .is_some_and(|(id, _)| *id == request)
            && let Some((_, cancel)) = self.agent_cancel.take()
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn cancel(&mut self) {
        if let Some((_, cancel)) = self.agent_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn prepare(&mut self, command: &mut Command) {
        let cancel = match command {
            Command::AgentPage { request, cancel } => {
                // An observation can be queued while navigation is still running.
                // Only a later navigation or an explicit browser stop replaces that work.
                if let Some((_, previous)) =
                    self.agent_cancel.replace((request.id, Arc::clone(cancel)))
                {
                    previous.store(true, Ordering::Relaxed);
                }
                return;
            }
            Command::Navigate { cancel, .. } => cancel,
            Command::Choose { cancel, .. }
            | Command::Commit { cancel, .. }
            | Command::Click { cancel, .. } => {
                // Share cancellation across queued interactions. Replacing
                // this flag on every click silently dropped earlier clicks.
                *cancel = Arc::clone(self.cancel.get_or_insert_with(Arc::default));
                return;
            }
            _ => return,
        };
        self.cancel();
        self.cancel = Some(Arc::clone(cancel));
    }
}

impl Drop for WorkerTab {
    fn drop(&mut self) {
        self.cancel();
    }
}

type Body = Arc<Mutex<Box<dyn Read + Send>>>;
type Downloads = Arc<Mutex<HashMap<u64, Body>>>;
type Output = Arc<Mutex<BufWriter<io::Stdout>>>;

fn reply(output: &Output, message: Reply, limit: usize) -> io::Result<()> {
    let mut output = output.lock().map_err(|_| unavailable())?;
    write_packet(&mut *output, &message, limit)
}

#[cfg(windows)]
pub(super) fn check_installed_protocol() -> io::Result<()> {
    {
        let mut client = Client::start(None)?;
        let (tab, updates) = client.open(100)?;
        tab.send(Command::Navigate {
            action: session::Action::Address("hayate:home".into(), None),
            version: 1,
            scroll: 0.0,
            cancel: Arc::default(),
        })?;
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            let update = updates
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .map_err(io::Error::other)?;
            if let Update::View(view) = update
                && view.version == 1
                && view.home
                && view.done
                && view.page_height.is_some()
            {
                break;
            }
        }
    }

    let executable = std::env::current_exe()?;
    let (child, mut stdout, mut stdin, stderr) =
        crate::sandbox::start_page_worker(&executable, None)?;
    let _console = super::console::History::capture(stderr)?;
    let pid = child.id();
    let (finished, result) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let checked = (|| {
            if !matches!(read_packet(&mut stdout, COMMAND_LIMIT)?,
                Some(Reply::Ready { protocol: PROTOCOL, pid: worker }) if worker == pid)
            {
                return Err(invalid("page engine did not enter its protocol"));
            }
            stdin.write_all(&((REQUEST_LIMIT + 1) as u32).to_le_bytes())
        })();
        let _ = finished.send(checked);
    });
    result
        .recv_timeout(Duration::from_secs(8))
        .map_err(io::Error::other)??;
    if child.wait_timeout(8_000)?.success() {
        return Err(invalid("page engine accepted an oversized command"));
    }
    Ok(())
}

pub(super) fn run_worker(arguments: &[OsString]) -> io::Result<()> {
    crate::console_log::enable();
    #[cfg(windows)]
    let arguments = crate::sandbox::initialize_page_worker(arguments)?;
    #[cfg(windows)]
    crate::sandbox::set_page_worker_directory(arguments.first().map(Path::new))?;
    if arguments.is_empty() {
        super::PRIVATE_MODE.store(true, Ordering::Relaxed);
        crate::diagnostics::disable_for_private();
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        crate::browser::video_service::initialize_page();
        use std::os::unix::fs::DirBuilderExt;
        let profile = arguments.first().map(Path::new);
        if let Some(profile) = profile {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(profile)?;
        }
        crate::fonts::initialize();
        let temporary = std::env::var_os("KAZE_ENGINE_TEMP");
        crate::sandbox::page_engine::restrict(profile, temporary.as_deref().map(Path::new))?;
    }
    let output = Arc::new(Mutex::new(BufWriter::new(io::stdout())));
    let cookie_mail = Arc::new(Mutex::new(HashMap::<u64, mpsc::SyncSender<String>>::new()));
    let remote_mail = Arc::clone(&cookie_mail);
    let cookie_output = Arc::clone(&output);
    let next_cookie = AtomicU64::new(1);
    let cookies = crate::browser::cookies::CookieJar::remote(move |operation| {
        let id = next_cookie.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::sync_channel(1);
        if let Ok(mut mail) = remote_mail.lock() {
            mail.insert(id, sender);
        } else {
            return String::new();
        }
        let sent = reply(
            &cookie_output,
            Reply::Cookie { id, operation },
            COMMAND_LIMIT,
        );
        let result = if sent.is_ok() {
            receiver
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_default()
        } else {
            String::new()
        };
        if let Ok(mut mail) = remote_mail.lock() {
            mail.remove(&id);
        }
        result
    });
    let storage_mail = Arc::new(Mutex::new(HashMap::<
        u64,
        mpsc::SyncSender<Result<storage::Answer, storage::Failure>>,
    >::new()));
    let remote_mail = Arc::clone(&storage_mail);
    let storage_output = Arc::clone(&output);
    let next_storage = AtomicU64::new(1);
    let private_storage = storage::Store::remote(move |origin, operation| {
        let id = next_storage.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::sync_channel(1);
        remote_mail
            .lock()
            .map_err(|_| storage::Failure::Unavailable)?
            .insert(id, sender);
        let value = if reply(
            &storage_output,
            Reply::Storage {
                id,
                origin: origin.into(),
                operation,
            },
            COMMAND_LIMIT,
        )
        .is_ok()
        {
            receiver
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or(Err(storage::Failure::Unavailable))
        } else {
            Err(storage::Failure::Unavailable)
        };
        if let Ok(mut mail) = remote_mail.lock() {
            mail.remove(&id);
        }
        value
    });
    let mut network = match arguments {
        [] => Network::default().with_local_storage(Arc::new(private_storage)),
        [profile] => {
            let profile = Path::new(profile);
            let storage = Network::with_storage_profile(profile.join("webstorage/local.sqlite3"));
            if crate::browser::settings::Settings::load()
                .modules
                .extensions
            {
                storage.with_extension_profile(profile)
            } else {
                storage.with_disabled_extensions(profile)
            }
        }
        _ => return Err(invalid("invalid page engine arguments")),
    }
    .with_isolated_processing()
    .with_interactive_loading()
    .with_cookies(Arc::new(cookies));
    network.site_permissions = true;
    crate::fonts::initialize();
    reply(
        &output,
        Reply::Ready {
            protocol: PROTOCOL,
            pid: std::process::id(),
        },
        COMMAND_LIMIT,
    )?;
    let downloads = Downloads::default();
    let next_download = Arc::new(AtomicU64::new(1));
    let mut tabs = HashMap::<u64, WorkerTab>::new();
    let mut assigned = false;
    let mut input = BufReader::new(io::stdin().lock());
    while let Some(request) = read_packet(&mut input, REQUEST_LIMIT)? {
        match request {
            Request::StorageResult { id, value } => {
                if let Ok(mut mail) = storage_mail.lock()
                    && let Some(sender) = mail.remove(&id)
                {
                    let _ = sender.send(value);
                }
            }
            Request::CookieResult { id, value } => {
                if let Ok(mut mail) = cookie_mail.lock()
                    && let Some(sender) = mail.remove(&id)
                {
                    let _ = sender.send(value);
                }
            }
            Request::Open {
                tab,
                zoom,
                rtc_loopback_origin,
            } if !assigned => {
                crate::browser::rtc_document::configure_worker(rtc_loopback_origin);
                assigned = true;
                let (actions, views) = session::start(network.new_tab(), zoom)?;
                let notices = Arc::clone(&output);
                let _ = actions.input.notify.set(Box::new(move |serial| {
                    let _ = reply(&notices, Reply::SlowScript { tab, serial }, COMMAND_LIMIT);
                }));
                let frame = Arc::new(Mutex::new(None::<(LayoutKey, Arc<Frame>)>));
                let (paint, painting) = mpsc::sync_channel(1);
                let requested = Arc::new(Mutex::new(None::<PaintRequest>));
                let next_paint = Arc::clone(&requested);
                let paint_frame = Arc::clone(&frame);
                let paint_output = Arc::clone(&output);
                thread::Builder::new()
                    .name("hayate-view-paint".into())
                    .spawn(move || {
                        let mut cache = damage::PaintCache::default();
                        while painting.recv().is_ok() {
                            let Some(request) =
                                next_paint.lock().ok().and_then(|mut slot| slot.take())
                            else {
                                cache = damage::PaintCache::default();
                                #[cfg(target_os = "linux")]
                                crate::raster::release_thread_font_map();
                                continue;
                            };
                            let frame = paint_frame.lock().ok().and_then(|frame| frame.clone());
                            if let Some(expected) = request.expected_layout
                                && frame.as_ref().is_none_or(|(actual, _)| *actual != expected)
                            {
                                if reply(
                                    &paint_output,
                                    Reply::PaintStale {
                                        tab,
                                        sequence: request.sequence,
                                    },
                                    VIEW_LIMIT,
                                )
                                .is_err()
                                {
                                    break;
                                }
                                continue;
                            }
                            let reusable = cache.has_buffer(&request);
                            let started = timestamp();
                            let tile = frame
                                .map(|(_, frame)| frame)
                                .ok_or_else(|| {
                                    String::from(crate::ui!(
                                        "ページの描画を準備しています。",
                                        "Preparing to display the page."
                                    ))
                                })
                                .and_then(|frame| {
                                    let scale = crate::desktop::dpi::page(request.zoom);
                                    cache
                                        .paint(&request, &frame, scale)
                                        .map_err(|error| error.to_string())
                                });
                            // The sign of the trace-only completion timestamp
                            // distinguishes a recycled buffer from an allocation.
                            let ready = timestamp();
                            let times = [started, if reusable { -ready } else { ready }];
                            let sent = match tile {
                                Ok(tile) => {
                                    let damage = cache.compare(&request, &tile);
                                    let sent = paint_output
                                        .lock()
                                        .map_err(|_| unavailable())
                                        .and_then(|mut output| {
                                            write_view_tile(
                                                &mut *output,
                                                tab,
                                                request.sequence,
                                                &tile,
                                                times,
                                                damage,
                                            )
                                        });
                                    cache.publish(request, tile);
                                    sent
                                }
                                Err(error) => reply(
                                    &paint_output,
                                    Reply::PaintError {
                                        tab,
                                        sequence: request.sequence,
                                        error,
                                    },
                                    VIEW_LIMIT,
                                ),
                            };
                            if sent.is_err() {
                                break;
                            }
                        }
                    })?;
                let output = Arc::clone(&output);
                let downloads = Arc::clone(&downloads);
                let next_download = Arc::clone(&next_download);
                thread::Builder::new()
                    .name("hayate-tab-snapshots".into())
                    .spawn(move || {
                        for mut view in views {
                            if let Some(next) = view.frame.take() {
                                if let Ok(mut frame) = frame.lock() {
                                    *frame = Some((
                                        (
                                            view.version,
                                            view.document_id,
                                            canvas_size(view.viewport, view.zoom),
                                            view.zoom,
                                            view.layout_generation,
                                        ),
                                        Arc::new(next),
                                    ));
                                }
                            } else if !view.retains_layout {
                                let released = frame.lock().ok().and_then(|mut frame| frame.take());
                                if released.is_some() {
                                    drop(released);
                                    #[cfg(all(target_os = "linux", target_env = "gnu"))]
                                    // SAFETY: glibc releases only unused allocator pages.
                                    unsafe {
                                        libc::malloc_trim(0);
                                    }
                                }
                            }
                            let download = view.download.take().and_then(|download| {
                                let mut downloads = downloads.lock().ok()?;
                                if downloads.len() >= MAX_DOWNLOADS {
                                    return None;
                                }
                                let id = next_download.fetch_add(1, Ordering::Relaxed);
                                let (info, body) = download.into_stream();
                                downloads.insert(id, Arc::new(Mutex::new(body)));
                                Some((id, info))
                            });
                            if reply(
                                &output,
                                Reply::View {
                                    tab,
                                    view: Box::new(view),
                                    download,
                                },
                                VIEW_LIMIT,
                            )
                            .is_err()
                            {
                                // A broken transport must not leave this worker active.
                                std::process::exit(1);
                            }
                        }
                        let _ = reply(&output, Reply::TabClosed { tab }, COMMAND_LIMIT);
                    })?;
                tabs.insert(
                    tab,
                    WorkerTab {
                        actions,
                        rtc_video_pending: Arc::default(),
                        cancel: None,
                        agent_cancel: None,
                        paint,
                        requested,
                    },
                );
            }
            Request::Open { tab, .. } => reply(&output, Reply::TabClosed { tab }, COMMAND_LIMIT)?,
            Request::StopScript { tab, serial } => {
                if let Some(worker) = tabs.get(&tab) {
                    worker.actions.input.stop_script(serial);
                }
            }
            Request::Close { tab } => {
                tabs.remove(&tab);
            }
            Request::Cancel { tab } => {
                if let Some(tab) = tabs.get_mut(&tab) {
                    tab.cancel();
                }
            }
            Request::CancelAgent { tab, request } => {
                if let Some(tab) = tabs.get_mut(&tab) {
                    tab.cancel_agent(request);
                }
            }
            Request::Action { tab, mut command } => {
                if let Some(worker) = tabs.get_mut(&tab) {
                    if let Command::RtcVideoFrame { permit, .. } = &mut command {
                        if worker.rtc_video_pending.swap(true, Ordering::AcqRel) {
                            continue;
                        }
                        *permit = Some(session::RtcFramePermit(Arc::clone(
                            &worker.rtc_video_pending,
                        )));
                    }
                    worker.prepare(&mut command);
                    if worker.actions.send(command).is_err() {
                        tabs.remove(&tab);
                    }
                }
            }
            Request::Paint { tab, request } => {
                if let Some(tab) = tabs.get(&tab) {
                    tab.paint(Some(request));
                }
            }
            Request::ReleasePaint { tab } => {
                if let Some(tab) = tabs.get(&tab) {
                    tab.paint(None);
                }
            }
            Request::ReadDownload { id, bytes } => {
                if bytes == 0 || bytes > CHUNK_BYTES {
                    return Err(invalid("invalid download chunk size"));
                }
                let stream = downloads
                    .lock()
                    .map_err(|_| unavailable())?
                    .get(&id)
                    .cloned();
                let output = Arc::clone(&output);
                thread::Builder::new()
                    .name("hayate-download-chunk".into())
                    .spawn(move || {
                        let data = (|| {
                            let stream = stream.ok_or_else(|| {
                                String::from(crate::ui!(
                                    "ダウンロードは終了しました。",
                                    "Download finished."
                                ))
                            })?;
                            let mut stream = stream.lock().map_err(|err| err.to_string())?;
                            let mut buffer = vec![0; bytes];
                            let count = stream.read(&mut buffer).map_err(|err| err.to_string())?;
                            buffer.truncate(count);
                            Ok(buffer)
                        })();
                        let _ = reply(&output, Reply::Download { id, data }, COMMAND_LIMIT);
                    })?;
            }
            Request::DropDownload { id } => {
                downloads.lock().map_err(|_| unavailable())?.remove(&id);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_dimensions_survive_zoom_and_worker_transport() {
        for zoom in super::super::ZOOM_LEVELS {
            let scale = crate::desktop::dpi::page(zoom);
            for width in [252, 257, 271, 316, 811, 1366, 1920, 3840] {
                let viewport = crate::css::Viewport {
                    width: f64::from(width) / scale,
                    height: 901.0 / scale,
                };
                let message = serde_json::to_vec(&viewport).unwrap();
                let received = serde_json::from_slice(&message).unwrap();
                assert_eq!(canvas_size(received, zoom), (width, 901));
                assert_ne!(canvas_size(received, zoom), (width + 1, 901));
            }
        }
    }

    #[test]
    fn cookie_broker_shares_normal_tabs_and_keeps_private_tabs_separate() {
        use crate::browser::cookies::{CookieJar, Operation};
        let connection = |cookies: Arc<CookieJar>| {
            let (requests, replies) = mpsc::channel();
            (
                Arc::new(Connection {
                    requests,
                    rtc_video_queued: AtomicBool::new(false),
                    mail: Mutex::default(),
                    cookies,
                    private_storage: None,
                }),
                replies,
            )
        };
        let normal = Arc::new(CookieJar::default());
        let (first, first_replies) = connection(normal.clone());
        let (second, second_replies) = connection(normal);
        let (private, private_replies) = connection(Arc::default());
        let url = url::Url::parse("https://example.test/").unwrap();
        dispatch(
            &first,
            &Weak::new(),
            Reply::Cookie {
                id: 1,
                operation: Operation::Set {
                    url: url.clone(),
                    values: vec!["session=normal; Secure; HttpOnly; Path=/".into()],
                    script: false,
                    first_party: true,
                },
            },
        );
        assert!(matches!(
            first_replies.try_recv().unwrap(),
            Request::CookieResult { id: 1, .. }
        ));
        for (client, replies, script, expected) in [
            (&second, &second_replies, false, "session=normal"),
            (&second, &second_replies, true, ""),
            (&private, &private_replies, false, ""),
        ] {
            dispatch(
                client,
                &Weak::new(),
                Reply::Cookie {
                    id: 2,
                    operation: Operation::Get {
                        url: url.clone(),
                        script,
                        same_site: true,
                        safe_navigation: true,
                    },
                },
            );
            let Request::CookieResult { id: 2, value } = replies.try_recv().unwrap() else {
                panic!("cookie response")
            };
            assert_eq!(value, expected);
        }
    }

    #[test]
    fn private_local_storage_is_shared_between_workers_and_isolated_between_windows() {
        let connection = |private_storage| {
            let (requests, replies) = mpsc::channel();
            (
                Arc::new(Connection {
                    requests,
                    rtc_video_queued: AtomicBool::new(false),
                    mail: Mutex::default(),
                    cookies: Arc::default(),
                    private_storage,
                }),
                replies,
            )
        };
        let store = Arc::new(storage::Store::default());
        let (writer, write_replies) = connection(Some(Arc::clone(&store)));
        let (reader, read_replies) = connection(Some(Arc::clone(&store)));
        let (other, other_replies) = connection(Some(Arc::default()));
        let origin = "https://example.test";
        let send = |connection: &Arc<Connection>, origin: &str, operation| {
            dispatch(
                connection,
                &Weak::new(),
                Reply::Storage {
                    id: 1,
                    origin: origin.into(),
                    operation,
                },
            );
        };
        send(&writer, origin, storage::Operation::Set(vec![65], vec![66]));
        assert!(matches!(
            write_replies.try_recv().unwrap(),
            Request::StorageResult {
                value: Ok(storage::Answer::Done),
                ..
            }
        ));
        send(&reader, origin, storage::Operation::Get(vec![65]));
        assert!(matches!(read_replies.try_recv().unwrap(),
            Request::StorageResult { value: Ok(storage::Answer::Item(Some(value))), .. }
            if value == [66]));
        send(&other, origin, storage::Operation::Get(vec![65]));
        assert!(matches!(
            other_replies.try_recv().unwrap(),
            Request::StorageResult {
                value: Ok(storage::Answer::Item(None)),
                ..
            }
        ));
        send(
            &reader,
            "https://other.test",
            storage::Operation::Get(vec![65]),
        );
        assert!(matches!(
            read_replies.try_recv().unwrap(),
            Request::StorageResult {
                value: Ok(storage::Answer::Item(None)),
                ..
            }
        ));
        store.clear_since(0).unwrap();
        send(&reader, origin, storage::Operation::Len);
        assert!(matches!(
            read_replies.try_recv().unwrap(),
            Request::StorageResult {
                value: Ok(storage::Answer::Count(0)),
                ..
            }
        ));
    }

    #[test]
    #[cfg(unix)]
    fn asynchronous_start_returns_before_ready_and_queues_the_first_tab() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let release = directory.path().join("release");
        let received = directory.path().join("received.json");
        let worker = directory.path().join("worker.py");
        let source = format!(
            r#"#!/usr/bin/env python3
import json, os, struct, sys, time
release = {release}
received = {received}
while not os.path.exists(release):
    time.sleep(0.01)
packet = json.dumps({{'Ready':{{'protocol':{protocol},'pid':os.getpid()}}}}).encode()
sys.stdout.buffer.write(struct.pack('<I',len(packet)) + packet)
sys.stdout.buffer.flush()
size = struct.unpack('<I',sys.stdin.buffer.read(4))[0]
packet = sys.stdin.buffer.read(size)
with open(received,'wb') as output:
    output.write(packet)
"#,
            release = serde_json::to_string(&release).unwrap(),
            received = serde_json::to_string(&received).unwrap(),
            protocol = PROTOCOL,
        );
        std::fs::write(&worker, source).unwrap();
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut client =
            Client::launch(worker.as_os_str(), None, Arc::default(), None, false).unwrap();
        let (_tab, _views) = client.open(125).unwrap();
        assert!(!received.exists(), "the worker has not sent Ready yet");
        std::fs::write(&release, b"ready").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !client.is_closed() && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let packet = std::fs::read(received).unwrap();
        assert!(matches!(
            serde_json::from_slice::<Request>(&packet).unwrap(),
            Request::Open {
                tab: 1,
                zoom: 125,
                ..
            }
        ));
    }

    #[test]
    fn streams_download_to_the_ui_without_copying_the_whole_body_at_once() {
        let (requests, incoming) = mpsc::channel();
        let connection = Arc::new(Connection {
            requests,
            rtc_video_queued: AtomicBool::new(false),
            mail: Mutex::new(Mailboxes::default()),
            cookies: Arc::default(),
            private_storage: None,
        });
        let receiver = Arc::clone(&connection);
        let transport = thread::spawn(move || {
            let mut file = io::Cursor::new(vec![0x5a; CHUNK_BYTES * 3 + 91]);
            while let Ok(request) = incoming.recv() {
                match request {
                    Request::ReadDownload { id, bytes } => {
                        assert_eq!(id, 5);
                        assert!(bytes <= CHUNK_BYTES);
                        let mut data = vec![0; bytes];
                        let count = file.read(&mut data).unwrap();
                        data.truncate(count);
                        dispatch(
                            &receiver,
                            &Weak::new(),
                            Reply::Download { id, data: Ok(data) },
                        );
                    }
                    Request::DropDownload { id: 5 } => break,
                    _ => panic!("unexpected request"),
                }
            }
        });
        let mut stream = RemoteDownload {
            id: 5,
            connection,
            _process: None,
        };
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, vec![0x5a; CHUNK_BYTES * 3 + 91]);
        drop(stream);
        transport.join().unwrap();
    }

    #[test]
    fn cancellable_actions_do_not_share_a_cancel_flag() {
        let (actions, _) = mpsc::channel();
        let (paint, _) = mpsc::sync_channel(1);
        let mut tab = WorkerTab {
            actions: Arc::new(session::Actions::new(actions)),
            rtc_video_pending: Arc::default(),
            cancel: None,
            agent_cancel: None,
            paint,
            requested: Arc::new(Mutex::new(None)),
        };
        let previous = Arc::new(AtomicBool::new(false));
        let next = Arc::new(AtomicBool::new(false));
        for (version, flag) in [&previous, &next].into_iter().enumerate() {
            tab.prepare(&mut Command::Navigate {
                action: session::Action::Reload,
                version: version as u64,
                scroll: 0.0,
                cancel: Arc::clone(flag),
            });
        }
        assert!(previous.load(Ordering::Relaxed));
        assert!(!next.load(Ordering::Relaxed));

        let mut click = Command::Click {
            document: 1,
            version: 3,
            x: 0.0,
            y: 0.0,
            input: Default::default(),
            scroll: 0.0,
            cancel: Arc::default(),
        };
        tab.prepare(&mut click);
        let Command::Click { cancel, .. } = click else {
            unreachable!()
        };
        assert!(!next.load(Ordering::Relaxed));
        tab.cancel();
        assert!(next.load(Ordering::Relaxed));
        assert!(cancel.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod viewport_wire_tests {
    use super::*;

    #[test]
    fn paint_permit_rejects_reverse_duplicate_closed_and_restarted_replies() {
        let mut mail = Mailboxes::default();
        let request = PaintRequest {
            base: 0,
            dpi: 1,
            sequence: 9,
            width: 100,
            height: 80,
            left: 0.0,
            top: 0.0,
            zoom: 100,
            expected_layout: None,
        };
        mail.pending = Some((1, request));
        assert!(mail.take_paint(2, 9).is_none());
        assert!(mail.take_paint(1, 8).is_none());
        assert!(mail.take_paint(1, 10).is_none());
        assert!(mail.take_paint(1, 9).is_some());
        assert!(mail.take_paint(1, 9).is_none());
        mail.pending = Some((1, request));
        mail.closed = true;
        assert!(mail.take_paint(1, 9).is_none());
        let mut restarted = Mailboxes::default();
        restarted.pending = Some((
            1,
            PaintRequest {
                sequence: 10,
                ..request
            },
        ));
        assert!(restarted.take_paint(1, 9).is_none());
        assert!(restarted.take_paint(1, 10).is_some());
    }

    #[test]
    fn damage_round_trip_checks_edges_alpha_stride_and_truncation() {
        let blank = || Tile {
            width: 101,
            height: 53,
            top: 1.5,
            pixels: vec![0; 101 * 53 * 4],
        };
        let mut old = blank();
        let mut new = blank();
        for index in [0, 403, 404, 15003, new.pixels.len() - 1] {
            new.pixels[index] = 127;
            let rect = Damage::between(8, &old, &new).unwrap();
            let mut bytes = Vec::new();
            write_view_tile(&mut bytes, 1, 9, &new, [0; 2], Some(rect)).unwrap();
            for end in 1..bytes.len() {
                assert!(read_view(&mut &bytes[..end]).is_err());
            }
            let Some(IncomingView::Paint {
                tile,
                damage: Some(decoded),
                ..
            }) = read_view(&mut bytes.as_slice()).unwrap()
            else {
                panic!()
            };
            assert_eq!(decoded, rect);
            assert!(decoded.apply(7, &mut old, &tile).is_err());
            assert_ne!(old.pixels, new.pixels);
            decoded.apply(8, &mut old, &tile).unwrap();
            assert_eq!(old.pixels, new.pixels);
            for offset in [60, 64, 68, 72] {
                let mut bad = bytes.clone();
                bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
                assert!(read_view(&mut bad.as_slice()).is_err());
            }
            bytes[52..60].copy_from_slice(&9u64.to_le_bytes());
            assert!(read_view(&mut bytes.as_slice()).is_err());
        }
        let same = Damage::between(8, &old, &new).unwrap();
        assert_eq!(same.size(101, 53).unwrap(), 0);
        new.pixels.fill(1);
        assert!(Damage::between(8, &old, &new).is_none());
        new.width = 100;
        assert!(Damage::between(8, &old, &new).is_none());
        assert!(same.apply(8, &mut old, &new).is_err());
    }

    #[test]
    fn binary_viewport_preserves_pixels_and_packet_boundaries() {
        let tile = Tile {
            width: 2,
            height: 1,
            top: 31.5,
            pixels: vec![0, 1, 2, 255, 0, 255, 2, 253],
        };
        let mut bytes = Vec::new();
        write_view_tile(&mut bytes, 8, 17, &tile, [0; 2], None).unwrap();
        assert_eq!(bytes.len(), 52 + tile.pixels.len());
        write_packet(&mut bytes, &Reply::TabClosed { tab: 8 }, VIEW_LIMIT).unwrap();
        let mut input = bytes.as_slice();
        let Some(IncomingView::Paint {
            tab: 8,
            sequence: 17,
            tile: decoded,
            ..
        }) = read_view(&mut input).unwrap()
        else {
            panic!("missing viewport packet")
        };
        assert_eq!((decoded.width, decoded.height, decoded.top), (2, 1, 31.5));
        assert_eq!(decoded.pixels, tile.pixels);
        assert!(matches!(
            read_view(&mut input).unwrap(),
            Some(IncomingView::Json(Reply::TabClosed { tab: 8 }))
        ));
        assert!(read_view(&mut input).unwrap().is_none());
        assert!(read_view(&mut &bytes[..40]).is_err());
        bytes[20..24].copy_from_slice(&i32::MAX.to_le_bytes());
        assert_eq!(
            read_view(&mut bytes.as_slice()).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
