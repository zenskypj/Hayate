//! Relay-only socket boundary. The WebRTC engine can send to exactly one
//! browser-selected UDP TURN listener. No DNS, TCP, alternate relay or direct
//! UDP remote target is authorized by signaling data.
use std::{
    future::Future,
    io::{self, IoSliceMut},
    net::{SocketAddr, TcpListener, UdpSocket},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};

use webrtc::runtime::{
    AsyncInterval, AsyncTcpListener, AsyncTcpStream, AsyncUdpSocket, JoinHandle, RecvMeta, Runtime,
    Transmit,
};

#[derive(Debug)]
pub(crate) struct RelayRuntime {
    relay: SocketAddr,
    base: Arc<dyn Runtime>,
}

impl RelayRuntime {
    pub(crate) fn new(relay: SocketAddr, base: Arc<dyn Runtime>) -> Self {
        Self { relay, base }
    }
}

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "RTC network policy denied")
}

#[derive(Debug)]
struct RelaySocket {
    relay: SocketAddr,
    socket: Arc<dyn AsyncUdpSocket>,
}

impl AsyncUdpSocket for RelaySocket {
    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    fn poll_send(&self, cx: &mut Context<'_>, data: &Transmit<'_>) -> Poll<io::Result<usize>> {
        if data.destination != self.relay || data.segment_size.is_some() {
            return Poll::Ready(Err(denied()));
        }
        self.socket.poll_send(cx, data)
    }

    fn poll_recv(
        &self,
        cx: &mut Context<'_>,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        if bufs.is_empty() || meta.is_empty() {
            return Poll::Ready(Ok(0));
        }
        match self.socket.poll_recv(cx, &mut bufs[..1], &mut meta[..1]) {
            Poll::Ready(Ok(1)) if meta[0].addr != self.relay => {
                // Discard one unrelated datagram per poll. Never return an
                // unauthorized source to ICE or busy-loop on this task.
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            result => result,
        }
    }
}

impl Runtime for RelayRuntime {
    fn spawn(&self, f: Pin<Box<dyn Future<Output = ()> + Send>>) -> Box<dyn JoinHandle> {
        self.base.spawn(f)
    }

    fn wrap_udp_socket(&self, socket: UdpSocket) -> io::Result<Arc<dyn AsyncUdpSocket>> {
        Ok(Arc::new(RelaySocket {
            relay: self.relay,
            socket: self.base.wrap_udp_socket(socket)?,
        }))
    }

    fn wrap_tcp_listener(&self, _: TcpListener) -> io::Result<Arc<dyn AsyncTcpListener>> {
        Err(denied())
    }

    fn connect_tcp<'a>(
        &'a self,
        _: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = io::Result<Arc<dyn AsyncTcpStream>>> + Send + 'a>> {
        Box::pin(async { Err(denied()) })
    }

    fn resolve_host<'a>(
        &'a self,
        host: &'a str,
    ) -> Pin<Box<dyn Future<Output = io::Result<Vec<SocketAddr>>> + Send + 'a>> {
        Box::pin(async move {
            host.parse::<SocketAddr>()
                .map(|address| vec![address])
                .map_err(|_| denied())
        })
    }

    fn now(&self) -> Instant {
        self.base.now()
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.base.sleep(duration)
    }

    fn interval(&self, period: Duration) -> Box<dyn AsyncInterval> {
        self.base.interval(period)
    }

    fn block_on(&self, f: Pin<Box<dyn Future<Output = ()> + '_>>) {
        self.base.block_on(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn policy_retains_only_pinned_udp_listener_without_dns_or_tcp() {
        // Loopback-only unit test: production admission also requires a public
        // numeric address and site grant. No traffic leaves this machine.
        let allowed = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let refused = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay = allowed.local_addr().unwrap();
        let policy = RelayRuntime::new(relay, webrtc::runtime::default_runtime().unwrap());
        assert!(policy.resolve_host("example.com:3478").await.is_err());
        assert!(policy.connect_tcp(relay).await.is_err());
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let wrapped = policy.wrap_udp_socket(socket).unwrap();
        let address = wrapped.local_addr().unwrap();
        assert_eq!(wrapped.send_to(b"ok", relay).await.unwrap(), 2);
        assert!(
            wrapped
                .send_to(b"do not send", refused.local_addr().unwrap())
                .await
                .is_err()
        );
        let mut buf = [0; 20];
        let (n, _) = allowed.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"ok");
        assert!(refused.try_recv_from(&mut buf).is_err());
        refused.send_to(b"discard", address).await.unwrap();
        allowed.send_to(b"accept", address).await.unwrap();
        let (n, sender) = tokio::time::timeout(Duration::from_secs(2), wrapped.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sender, relay);
        assert_eq!(&buf[..n], b"accept");
    }
}
