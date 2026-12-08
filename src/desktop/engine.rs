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
    },
    raster::{Frame, Tile},
};

const PROTOCOL: u32 = 4;
const VIEW_LIMIT: usize = 256 * 1024 * 1024;
const COMMAND_LIMIT: usize = 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;
const MAX_DOWNLOADS: usize = 16;

#[derive(serde::Serialize, serde::Deserialize)]
enum Request {
    Open { tab: u64, zoom: u16 },
    Close { tab: u64 },
    Action { tab: u64, command: Command },
    Cancel { tab: u64 },
    CancelAgent { tab: u64, request: u64 },
    Paint { tab: u64, request: PaintRequest },
    ReadDownload { id: u64, bytes: usize },
    DropDownload { id: u64 },
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Reply {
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
    Paint {
        tab: u64,
        sequence: u64,
        tile: Result<Tile, String>,
    },
    Download {
        id: u64,
        data: Result<Vec<u8>, String>,
    },
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct PaintRequest {
    pub sequence: u64,
    pub width: i32,
    pub height: i32,
    pub zoom: u16,
    pub top: f64,
}

pub(super) enum Update {
    View(Box<View>),
    Paint {
        sequence: u64,
        tile: Result<Tile, String>,
    },
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_packet<T: DeserializeOwned>(input: &mut impl Read, limit: usize) -> io::Result<Option<T>> {
    let mut header = [0; 4];
    if input.read(&mut header[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut header[1..])?;
    let bytes = u32::from_le_bytes(header) as usize;
    if bytes == 0 || bytes > limit {
        return Err(invalid("invalid engine message size"));
    }
    let mut packet = Vec::new();
    packet.try_reserve_exact(bytes).map_err(io::Error::other)?;
    (&mut *input).take(bytes as u64).read_to_end(&mut packet)?;
    if packet.len() != bytes {
        return Err(invalid("truncated engine message"));
    }
    serde_json::from_slice(&packet)
        .map(Some)
        .map_err(io::Error::other)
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

#[derive(Default)]
struct Mailboxes {
    tabs: HashMap<u64, mpsc::Sender<Update>>,
    downloads: HashMap<u64, mpsc::Sender<Result<Vec<u8>, String>>>,
    closed: bool,
}

struct Connection {
    requests: mpsc::Sender<Request>,
    mail: Mutex<Mailboxes>,
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "ページ処理プロセスとの接続が切れました。",
    )
}

impl Connection {
    fn send(&self, request: Request) -> io::Result<()> {
        self.requests.send(request).map_err(|_| unavailable())
    }

    fn close(&self) {
        if let Ok(mut mail) = self.mail.lock() {
            mail.closed = true;
            mail.tabs.clear();
            mail.downloads.clear();
        }
    }
}

pub(super) struct Client {
    connection: Arc<Connection>,
    process: Arc<ProcessLifetime>,
    opened: bool,
}

struct ProcessLifetime {
    child: Child,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    _temporary: tempfile::TempDir,
}

impl Drop for ProcessLifetime {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Client {
    pub(super) fn is_closed(&self) -> bool {
        self.connection.mail.lock().map_or(true, |mail| mail.closed)
    }

    pub(super) fn start(profile: Option<&Path>) -> io::Result<Self> {
        Self::launch(std::env::current_exe()?.as_os_str(), profile)
    }

    fn launch(binary: &std::ffi::OsStr, profile: Option<&Path>) -> io::Result<Self> {
        #[cfg(windows)]
        let (child, stdout, stdin) = crate::sandbox::start_page_worker(Path::new(binary), profile)?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let temporary = tempfile::Builder::new().prefix("kaze-engine-").tempdir()?;
        #[cfg(not(windows))]
        let (child, stdout, stdin) = {
            let mut process = Process::new(binary);
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            process
                .env("TMPDIR", temporary.path())
                .env("KAZE_ENGINE_TEMP", temporary.path());
            process
                .arg("--engine-worker")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            if let Some(profile) = profile {
                process.arg(profile);
            }
            let mut child = process.spawn()?;
            let stdout = child.stdout.take().expect("worker stdout is piped");
            let stdin = child.stdin.take().expect("worker stdin is piped");
            (child, stdout, stdin)
        };
        let mut input = BufReader::new(stdout);
        let mut output = BufWriter::new(stdin);
        let (requests, outgoing) = mpsc::channel();
        let connection = Arc::new(Connection {
            requests,
            mail: Mutex::new(Mailboxes::default()),
        });
        let client = Self {
            connection,
            process: Arc::new(ProcessLifetime {
                child,
                #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                _temporary: temporary,
            }),
            opened: false,
        };
        let receiver = Arc::clone(&client.connection);
        let process = Arc::downgrade(&client.process);
        let (ready, startup) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("kaze-engine-receive".into())
            .spawn(move || {
                let reply = read_packet(&mut input, COMMAND_LIMIT).ok().flatten();
                let online = matches!(
                    &reply,
                    Some(Reply::Ready {
                        protocol: PROTOCOL,
                        ..
                    })
                );
                let _ = ready.send(reply);
                if online {
                    while let Ok(Some(message)) = read_packet(&mut input, VIEW_LIMIT) {
                        dispatch(&receiver, &process, message);
                    }
                }
                receiver.close();
            })?;
        let writer = Arc::downgrade(&client.connection);
        thread::Builder::new()
            .name("kaze-engine-send".into())
            .spawn(move || {
                while let Ok(request) = outgoing.recv() {
                    if write_packet(&mut output, &request, COMMAND_LIMIT).is_err() {
                        if let Some(writer) = writer.upgrade() {
                            writer.close();
                        }
                        return;
                    }
                }
            })?;
        if !matches!(startup.recv_timeout(Duration::from_secs(8)), Ok(Some(Reply::Ready { protocol: PROTOCOL, pid })) if pid == client.process.child.id())
        {
            return Err(io::Error::other("ページ処理プロセスを起動できません。"));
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
        tab.connection.send(Request::Open { tab: tab.tab, zoom })?;
        self.opened = true;
        Ok((tab, receiver))
    }
}

pub(super) struct Tab {
    tab: u64,
    connection: Arc<Connection>,
}

impl Tab {
    pub(super) fn send(&self, command: Command) -> io::Result<()> {
        self.connection.send(Request::Action {
            tab: self.tab,
            command,
        })
    }

    pub(super) fn paint(&self, request: PaintRequest) -> io::Result<()> {
        self.connection.send(Request::Paint {
            tab: self.tab,
            request,
        })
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
            mail.tabs.remove(&self.tab);
        }
        let _ = self.connection.send(Request::Close { tab: self.tab });
    }
}

fn dispatch(connection: &Arc<Connection>, process: &Weak<ProcessLifetime>, reply: Reply) {
    match reply {
        Reply::View {
            tab,
            mut view,
            download,
        } => {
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
                let _ = sender.send(Update::View(view));
            } else if let Some((id, _)) = download {
                let _ = connection.send(Request::DropDownload { id });
            }
        }
        Reply::Paint {
            tab,
            sequence,
            tile,
        } => {
            let sender = connection
                .mail
                .lock()
                .ok()
                .and_then(|mail| mail.tabs.get(&tab).cloned());
            if let Some(sender) = sender {
                let _ = sender.send(Update::Paint { sequence, tile });
            }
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
    actions: Arc<mpsc::Sender<Command>>,
    cancel: Option<Arc<AtomicBool>>,
    agent_cancel: Option<(u64, Arc<AtomicBool>)>,
    paint: mpsc::SyncSender<()>,
    requested: Arc<Mutex<Option<PaintRequest>>>,
}

impl WorkerTab {
    fn paint(&self, request: PaintRequest) {
        if let Ok(mut requested) = self.requested.lock() {
            *requested = Some(request);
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
            Command::Navigate { cancel, .. }
            | Command::Choose { cancel, .. }
            | Command::Commit { cancel, .. }
            | Command::Click { cancel, .. }
            | Command::ActivateFocus { cancel, .. } => cancel,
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
            action: session::Action::Address("kaze:home".into(), None),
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
    let (child, mut stdout, mut stdin) = crate::sandbox::start_page_worker(&executable, None)?;
    let pid = child.id();
    let (finished, result) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let checked = (|| {
            if !matches!(read_packet(&mut stdout, COMMAND_LIMIT)?,
                Some(Reply::Ready { protocol: PROTOCOL, pid: worker }) if worker == pid)
            {
                return Err(invalid("page engine did not enter its protocol"));
            }
            stdin.write_all(&((COMMAND_LIMIT + 1) as u32).to_le_bytes())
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
    #[cfg(windows)]
    let arguments = crate::sandbox::initialize_page_worker(arguments)?;
    #[cfg(windows)]
    crate::sandbox::set_page_worker_directory(arguments.first().map(Path::new))?;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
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
    let network = match arguments {
        [] => Network::default(),
        [profile] => {
            let profile = Path::new(profile);
            Network::with_storage_profile(profile.join("webstorage/local.sqlite3"))
                .with_extension_profile(profile)
        }
        _ => return Err(invalid("invalid page engine arguments")),
    }
    .with_isolated_processing()
    .with_progressive_images();
    crate::fonts::initialize();
    let output = Arc::new(Mutex::new(BufWriter::new(io::stdout())));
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
    while let Some(request) = read_packet(&mut input, COMMAND_LIMIT)? {
        match request {
            Request::Open { tab, zoom } if !assigned => {
                assigned = true;
                let (actions, views) = session::start(network.new_tab(), zoom)?;
                let frame = Arc::new(Mutex::new(None::<Arc<Frame>>));
                let (paint, painting) = mpsc::sync_channel(1);
                let requested = Arc::new(Mutex::new(None::<PaintRequest>));
                let next_paint = Arc::clone(&requested);
                let paint_frame = Arc::clone(&frame);
                let paint_output = Arc::clone(&output);
                thread::Builder::new()
                    .name("kaze-view-paint".into())
                    .spawn(move || {
                        while painting.recv().is_ok() {
                            let Some(request) =
                                next_paint.lock().ok().and_then(|mut slot| slot.take())
                            else {
                                continue;
                            };
                            let frame = paint_frame.lock().ok().and_then(|frame| frame.clone());
                            let tile = frame
                                .ok_or_else(|| String::from("ページの描画を準備しています。"))
                                .and_then(|frame| {
                                    frame
                                        .tile(
                                            request.width,
                                            request.height,
                                            f64::from(request.zoom) / 100.0,
                                            request.top,
                                        )
                                        .map_err(|error| error.to_string())
                                });
                            if reply(
                                &paint_output,
                                Reply::Paint {
                                    tab,
                                    sequence: request.sequence,
                                    tile,
                                },
                                VIEW_LIMIT,
                            )
                            .is_err()
                            {
                                break;
                            }
                        }
                    })?;
                let output = Arc::clone(&output);
                let downloads = Arc::clone(&downloads);
                let next_download = Arc::clone(&next_download);
                thread::Builder::new()
                    .name("kaze-tab-snapshots".into())
                    .spawn(move || {
                        for mut view in views {
                            if let Some(next) = view.frame.take() {
                                if let Ok(mut frame) = frame.lock() {
                                    *frame = Some(Arc::new(next));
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
                        cancel: None,
                        agent_cancel: None,
                        paint,
                        requested,
                    },
                );
            }
            Request::Open { tab, .. } => reply(&output, Reply::TabClosed { tab }, COMMAND_LIMIT)?,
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
                    worker.prepare(&mut command);
                    if worker.actions.send(command).is_err() {
                        tabs.remove(&tab);
                    }
                }
            }
            Request::Paint { tab, request } => {
                if let Some(tab) = tabs.get(&tab) {
                    tab.paint(request);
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
                    .name("kaze-download-chunk".into())
                    .spawn(move || {
                        let data = (|| {
                            let stream = stream
                                .ok_or_else(|| String::from("ダウンロードは終了しました。"))?;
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
    fn streams_download_to_the_ui_without_copying_the_whole_body_at_once() {
        let (requests, incoming) = mpsc::channel();
        let connection = Arc::new(Connection {
            requests,
            mail: Mutex::new(Mailboxes::default()),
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
            actions: Arc::new(actions),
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

        tab.cancel();
        assert!(next.load(Ordering::Relaxed));
    }
}
