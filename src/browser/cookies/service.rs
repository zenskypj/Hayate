//! One cookie authority per normal profile. Desktop connections keep the
//! service alive. Page workers only use their existing desktop cookie channel.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use ring::hmac;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{CookieJar, Operation};

const IO_TIMEOUT: Duration = Duration::from_secs(3);
const START_TIMEOUT: Duration = Duration::from_secs(8);
const IDLE_TIMEOUT: Duration = Duration::from_secs(2);
const FLUSH_INTERVAL: Duration = Duration::from_secs(2);
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const MAX_CLIENTS: usize = 64;

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Cookie(Operation),
    ClearSite(url::Url),
    ClearSince(i64),
    Flush,
}

type Reply = Result<String, String>;

#[derive(Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    secret: [u8; 32],
}

pub(super) struct Client {
    profile: PathBuf,
    stream: Mutex<Option<TcpStream>>,
}

impl Client {
    pub(super) fn open(profile: &Path) -> io::Result<Self> {
        Ok(Self {
            profile: profile.to_owned(),
            stream: Mutex::new(Some(connect_or_launch(profile)?)),
        })
    }

    pub(super) fn request(&self, request: Request) -> io::Result<String> {
        let mut connection = self
            .stream
            .lock()
            .map_err(|_| io::Error::other("Cookie connection lock failed"))?;
        if connection.is_none() {
            *connection = Some(connect_or_launch(&self.profile)?);
        }
        let stream = connection.as_mut().unwrap();
        let response = write_message(stream, &request).and_then(|()| read_message::<Reply>(stream));
        match response {
            Ok(reply) => reply.map_err(io::Error::other),
            Err(error) => {
                // Do not replay a write that may already have reached the service.
                *connection = None;
                Err(error)
            }
        }
    }
}

fn connect_or_launch(profile: &Path) -> io::Result<TcpStream> {
    let deadline = Instant::now() + START_TIMEOUT;
    let mut child: Option<Child> = None;
    let result = loop {
        match connect(profile) {
            Ok(stream) => break Ok(stream),
            Err(error) if Instant::now() >= deadline => break Err(error),
            Err(_) => {}
        }
        if let Some(candidate) = child.as_mut()
            && let Some(status) = candidate.try_wait()?
        {
            // A successful exit can mean a concurrent service held the lock.
            // Try again if that service was shutting down and cannot accept us.
            if !status.success() {
                return Err(io::Error::other(format!("Cookie service exited: {status}")));
            }
            child = None;
            thread::sleep(Duration::from_millis(150));
        }
        if child.is_none() {
            child = Some(
                Command::new(std::env::current_exe()?)
                    .arg("--cookie-service")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .spawn()?,
            );
        }
        thread::sleep(Duration::from_millis(40));
    };
    if let Some(mut child) = child {
        // The service can stay up after this window closes.
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
    result
}

fn connect(profile: &Path) -> io::Result<TcpStream> {
    let descriptor = File::open(profile.join(".cookie-service/endpoint"))?;
    let endpoint: Endpoint = serde_json::from_reader(descriptor.take(512))?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
    configure_stream(&stream)?;
    let nonce = random_bytes()?;
    stream.write_all(&nonce)?;
    let mut proof = [0; 64];
    stream.read_exact(&mut proof)?;
    let (server_nonce, tag) = proof.split_at(32);
    let key = hmac::Key::new(hmac::HMAC_SHA256, &endpoint.secret);
    authenticate(&key, b'S', &nonce, server_nonce, tag)?;
    stream.write_all(hmac::sign(&key, &challenge(b'C', &nonce, server_nonce)).as_ref())?;
    let mut acknowledged = [0];
    stream.read_exact(&mut acknowledged)?;
    if acknowledged != [1] {
        return Err(io::Error::other("Cookie service rejected the connection"));
    }
    Ok(stream)
}

pub(crate) fn serve(profile: &Path) -> io::Result<()> {
    let directory = profile.join(".cookie-service");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(error) => return Err(error.into()),
    }

    let jar = CookieJar::persistent(&profile.join("cookies.sqlite3"))?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let secret = random_bytes()?;
    let endpoint = Endpoint {
        port: listener.local_addr()?.port(),
        secret,
    };
    let mut descriptor = tempfile::NamedTempFile::new_in(&directory)?;
    serde_json::to_writer(descriptor.as_file_mut(), &endpoint)?;
    let endpoint_path = directory.join("endpoint");
    descriptor.persist(&endpoint_path)?;
    let key = Arc::new(hmac::Key::new(hmac::HMAC_SHA256, &secret));
    let clients = Arc::new(AtomicUsize::new(0));
    let mut last_active = Instant::now();
    let mut last_flush = Instant::now();
    let result = loop {
        if last_flush.elapsed() >= FLUSH_INTERVAL {
            if let Err(error) = jar.flush() {
                eprintln!("Hayate Cookie save: {error}");
            }
            last_flush = Instant::now();
        }
        match listener.accept() {
            Ok((stream, _)) if clients.load(Ordering::Acquire) < MAX_CLIENTS => {
                let lease = Lease::new(Arc::clone(&clients));
                let jar = Arc::clone(&jar);
                let key = Arc::clone(&key);
                let spawned = thread::Builder::new()
                    .name("hayate-cookie-client".into())
                    .spawn(move || {
                        let _lease = lease;
                        let _ = serve_client(stream, &key, &jar);
                    });
                if let Err(error) = spawned {
                    break Err(error);
                }
                last_active = Instant::now();
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if clients.load(Ordering::Acquire) != 0 {
                    last_active = Instant::now();
                } else if last_active.elapsed() >= IDLE_TIMEOUT {
                    break Ok(());
                }
                thread::sleep(Duration::from_millis(30));
            }
            Err(error) => break Err(error),
        }
    };
    let _ = fs::remove_file(endpoint_path);
    result.and_then(|()| jar.flush())
}

struct Lease(Arc<AtomicUsize>);

impl Lease {
    fn new(clients: Arc<AtomicUsize>) -> Self {
        clients.fetch_add(1, Ordering::AcqRel);
        Self(clients)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn serve_client(mut stream: TcpStream, key: &hmac::Key, jar: &CookieJar) -> io::Result<()> {
    configure_stream(&stream)?;
    let mut client_nonce = [0; 32];
    stream.read_exact(&mut client_nonce)?;
    let nonce = random_bytes()?;
    stream.write_all(&nonce)?;
    stream.write_all(hmac::sign(key, &challenge(b'S', &client_nonce, &nonce)).as_ref())?;
    let mut tag = [0; 32];
    stream.read_exact(&mut tag)?;
    authenticate(key, b'C', &client_nonce, &nonce, &tag)?;
    stream.write_all(&[1])?;
    stream.set_read_timeout(None)?;
    loop {
        let request = read_message(&mut stream)?;
        let response = match request {
            Request::Cookie(operation) => Ok(jar.execute(operation)),
            Request::ClearSite(url) => jar.clear_site(&url).map(|()| String::new()),
            Request::ClearSince(since) => jar.clear_since(since).map(|()| String::new()),
            Request::Flush => jar.flush().map(|()| String::new()),
        }
        .map_err(|error| error.to_string());
        write_message(&mut stream, &response)?;
    }
}

fn configure_stream(stream: &TcpStream) -> io::Result<()> {
    // Winsock passes the listener's nonblocking mode to accepted sockets.
    // Only accept is polled. The handshake and subsequent framed reads must
    // wait for the peer, including between two requests on an idle connection.
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))
}

fn random_bytes() -> io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes)
}

fn challenge(role: u8, client: &[u8], server: &[u8]) -> [u8; 65] {
    let mut challenge = [0; 65];
    challenge[0] = role;
    challenge[1..33].copy_from_slice(client);
    challenge[33..].copy_from_slice(server);
    challenge
}

fn authenticate(
    key: &hmac::Key,
    role: u8,
    client: &[u8],
    server: &[u8],
    tag: &[u8],
) -> io::Result<()> {
    hmac::verify(key, &challenge(role, client, server), tag).map_err(|_| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Cookie service authentication failed",
        )
    })
}

fn read_message<T: DeserializeOwned>(stream: &mut TcpStream) -> io::Result<T> {
    let mut bytes = [0; 4];
    stream.read_exact(&mut bytes)?;
    let length = u32::from_le_bytes(bytes) as usize;
    if length == 0 || length > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid cookie message length",
        ));
    }
    let mut message = vec![0; length];
    stream.read_exact(&mut message)?;
    Ok(serde_json::from_slice(&message)?)
}

fn write_message(stream: &mut TcpStream, message: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    if bytes.len() > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Cookie message exceeds the limit",
        ));
    }
    stream.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stream.write_all(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_nonblocking_socket_waits_for_the_next_cookie_request() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut accepted, _) = listener.accept().unwrap();
        // Model Winsock inheritance on hosts where accept resets the flag.
        accepted.set_nonblocking(true).unwrap();
        configure_stream(&accepted).unwrap();
        accepted.set_read_timeout(None).unwrap();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            write_message(&mut client, &Request::Flush).unwrap();
        });
        let received = read_message::<Request>(&mut accepted);
        sender.join().unwrap();
        assert!(matches!(received.unwrap(), Request::Flush));
    }

    #[test]
    fn desktop_clients_share_sessions_without_saving_them_to_disk() {
        const PROFILE: &str = "HAYATE_TEST_COOKIE_SERVICE_PROFILE";
        if let Some(profile) = std::env::var_os(PROFILE) {
            serve(Path::new(&profile)).unwrap();
            return;
        }

        let profile = tempfile::tempdir().unwrap();
        let mut service = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("browser::cookies::service::tests::desktop_clients_share_sessions_without_saving_them_to_disk")
            .env(PROFILE, profile.path())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + START_TIMEOUT;
        let first_connection = loop {
            match connect(profile.path()) {
                Ok(connection) => break connection,
                Err(error) if Instant::now() >= deadline => panic!("Cookie service: {error}"),
                Err(_) => thread::sleep(Duration::from_millis(30)),
            }
        };
        let first = CookieJar::shared_profile(profile.path()).unwrap();
        let second = CookieJar::shared_profile(profile.path()).unwrap();
        drop(first_connection);

        let account = url::Url::parse("https://login.example.test/account").unwrap();
        let other_host = url::Url::parse("https://shop.example.test/account").unwrap();
        let other_path = url::Url::parse("https://shop.example.test/cart").unwrap();
        first.receive(
            &account,
            [
                "login=active; Domain=example.test; Path=/account; Secure; HttpOnly",
                "host=private; Secure",
                "saved=durable; Max-Age=3600; Secure",
                "memory=temporary; Secure",
            ]
            .into_iter(),
            true,
            true,
        );
        assert_eq!(
            second.request_header(&other_host, true, false),
            "login=active"
        );
        assert_eq!(second.request_header(&other_path, true, false), "");
        assert_eq!(
            CookieJar::default().request_header(&account, true, false),
            ""
        );

        drop(first);
        let third = CookieJar::shared_profile(profile.path()).unwrap();
        assert_eq!(
            third.request_header(&other_host, true, false),
            "login=active"
        );
        third.receive(
            &other_host,
            ["login=; Domain=example.test; Path=/account; Max-Age=0; Secure; HttpOnly"].into_iter(),
            true,
            true,
        );
        assert_eq!(second.request_header(&other_host, true, false), "");
        second.receive(&account, ["wipe=present"].into_iter(), true, true);
        third.clear_since(0).unwrap();
        assert_eq!(second.request_header(&account, true, false), "");
        second.receive(
            &account,
            [
                "saved=durable; Max-Age=3600; Secure",
                "memory=temporary; Secure",
            ]
            .into_iter(),
            true,
            true,
        );
        drop(third);
        drop(second);
        assert!(service.wait().unwrap().success());

        let restored = CookieJar::persistent(&profile.path().join("cookies.sqlite3")).unwrap();
        assert_eq!(
            restored.request_header(&account, true, false),
            "saved=durable"
        );
    }
}
