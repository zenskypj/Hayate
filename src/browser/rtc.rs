//! Parent-side bounded local peer transport. Own one handle per document, dropping it on navigation.
//! Remote descriptions are opaque: callers cannot supply arbitrary SDP or target third-party hosts.
//! This internal building block opens no devices and is not the web RTCPeerConnection interface.
use super::{
    permissions::Kind,
    rtc_managed::ManagedRelay,
    rtc_relay_runtime::RelayRuntime,
    rtc_tracks::{MediaFrame, OutgoingTracks, TrackGrant},
};
use rtc::{
    rtp::Packet,
    rtp_transceiver::rtp_sender::{RTCRtpCodec, RTCRtpCodecParameters, RtpCodecKind},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    media_stream::track_remote::{TrackRemote, TrackRemoteEvent},
    peer_connection::{
        MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
        RTCIceGatheringState, RTCSessionDescription,
    },
    runtime::default_runtime,
};

const MAX_DOCUMENTS: usize = 8;
const MAX_MESSAGE: usize = 16 * 1024;
const MAX_REMOTE_READERS: usize = 4;

enum MediaCommand {
    Attach(
        u64,
        Kind,
        Arc<TrackGrant>,
        oneshot::Sender<Result<(), String>>,
    ),
    Frame(u64, MediaFrame),
    End(u64, Kind),
}

pub(crate) enum ReceivedMedia {
    Packet { kind: Kind, packet: Packet },
    Ended { kind: Kind, ssrc: u32 },
}
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Only successfully gathered SDP minted by this loopback transport can be passed to another peer.
#[derive(Debug, Clone)]
pub struct LocalDescription(RTCSessionDescription);
impl LocalDescription {
    pub fn sdp(&self) -> &str {
        &self.0.sdp
    }
    pub fn kind(&self) -> String {
        self.0.sdp_type.to_string()
    }
}
#[derive(Debug)]
pub enum Command {
    OpenChannel,
    NamedChannel(String),
    CloseChannel,
    Text(String),
    DraftOffer,
    DraftAnswer,
    SetOwnDraft,
    Offer,
    Answer,
    Accept(LocalDescription),
    ManagedAccept { kind: String, sdp: String },
    Send(Vec<u8>),
}
#[derive(Debug)]
pub enum Event {
    Ready,
    Draft { kind: String, sdp: String },
    Description(LocalDescription),
    Accepted,
    RemoteChannel(String),
    Text(String),
    ChannelClosed,
    Gathering(String),
    Connection(String),
    Open,
    Message(Vec<u8>),
    Failed(String),
    OperationFailed(u32, String),
}
#[derive(Debug, PartialEq)]
pub enum SubmitError {
    TooLarge,
    Busy,
    Closed,
}

/// Non-cloneable ownership capability. No process-global lookup of document or peer IDs.
pub struct DocumentPeer {
    commands: mpsc::Sender<(Option<u32>, Command)>,
    media: mpsc::Sender<MediaCommand>,
    packets: mpsc::Receiver<ReceivedMedia>,
    events: mpsc::Receiver<Event>,
    stop: Option<oneshot::Sender<()>>,
}
impl DocumentPeer {
    pub fn new_loopback() -> Result<Self, String> {
        Self::new(None)
    }

    pub(crate) fn new_managed(relay: Arc<ManagedRelay>) -> Result<Self, String> {
        Self::new(Some(relay))
    }

    fn new(relay: Option<Arc<ManagedRelay>>) -> Result<Self, String> {
        ACTIVE
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_DOCUMENTS).then_some(n + 1)
            })
            .map_err(|_| "peer limit")?;
        let lease = Lease;
        let (commands, rx) = mpsc::channel(16);
        let (tx, events) = mpsc::channel(32);
        let (media, media_commands) = mpsc::channel(4);
        let (packet_tx, packets) = mpsc::channel(32);
        let (stop, done) = oneshot::channel();
        std::thread::Builder::new()
            .name("hayate-rtc-local".into())
            .spawn(move || {
                let _lease = lease;
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = tx.try_send(Event::Failed(e.to_string()));
                        return;
                    }
                };
                rt.block_on(actor(rx, tx, media_commands, packet_tx, done, relay));
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            commands,
            media,
            packets,
            events,
            stop: Some(stop),
        })
    }
    pub fn submit(&self, c: Command) -> Result<(), SubmitError> {
        self.submit_with_id(None, c)
    }
    pub fn submit_with_id(&self, id: Option<u32>, c: Command) -> Result<(), SubmitError> {
        if self.stop.is_none() {
            return Err(SubmitError::Closed);
        }
        if matches!(&c,Command::Send(v) if v.len()>MAX_MESSAGE)
            || matches!(&c, Command::Text(t) if t.len()>MAX_MESSAGE)
            || matches!(&c,Command::NamedChannel(label) if label.len()>256)
            || matches!(&c, Command::ManagedAccept { kind, sdp } if kind.len() > 6 || sdp.len() > 65536)
        {
            return Err(SubmitError::TooLarge);
        }
        self.commands.try_send((id, c)).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => SubmitError::Busy,
            _ => SubmitError::Closed,
        })
    }
    fn send_media(&self, command: MediaCommand) -> Result<(), SubmitError> {
        if self.stop.is_none() {
            return Err(SubmitError::Closed);
        }
        self.media.try_send(command).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => SubmitError::Busy,
            _ => SubmitError::Closed,
        })
    }

    pub(crate) fn attach_media(
        &self,
        token: u64,
        kind: Kind,
        grant: Arc<TrackGrant>,
    ) -> Result<oneshot::Receiver<Result<(), String>>, SubmitError> {
        let (tx, rx) = oneshot::channel();
        self.send_media(MediaCommand::Attach(token, kind, grant, tx))?;
        Ok(rx)
    }

    pub(crate) fn push_media(&self, token: u64, frame: MediaFrame) -> Result<(), SubmitError> {
        if !frame.bounded() {
            return Err(SubmitError::TooLarge);
        }
        self.send_media(MediaCommand::Frame(token, frame))
    }

    pub(crate) fn end_media(&self, token: u64, kind: Kind, grant: &TrackGrant) {
        grant.revoke();
        let _ = self.send_media(MediaCommand::End(token, kind));
    }

    pub(crate) fn poll_media(&mut self) -> Option<ReceivedMedia> {
        self.packets.try_recv().ok()
    }

    pub fn poll(&mut self) -> Result<Option<Event>, SubmitError> {
        match self.events.try_recv() {
            Ok(e) => Ok(Some(e)),
            Err(mpsc::error::TryRecvError::Empty) => Ok(None),
            Err(_) => Err(SubmitError::Closed),
        }
    }
    pub fn close(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
    }
}
impl Drop for DocumentPeer {
    fn drop(&mut self) {
        self.close();
    }
}

struct Handler {
    lifecycle: mpsc::Sender<Event>,
    gather: watch::Sender<bool>,
    incoming: mpsc::Sender<Arc<dyn DataChannel>>,
    packets: mpsc::Sender<ReceivedMedia>,
    subscribers: Arc<tokio::sync::Semaphore>,
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, s: RTCIceGatheringState) {
        self.gather
            .send_replace(s == RTCIceGatheringState::Complete);
    }
    async fn on_connection_state_change(&self, s: webrtc::peer_connection::RTCPeerConnectionState) {
        let _ = self.lifecycle.send(Event::Connection(s.to_string())).await;
    }
    async fn on_data_channel(&self, dc: Arc<dyn DataChannel>) {
        if let Err(e) = self.incoming.try_send(dc) {
            let _ = e.into_inner().close().await;
        }
    }
    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        let Ok(lease) = self.subscribers.clone().try_acquire_owned() else {
            return;
        };
        let tx = self.packets.clone();
        tokio::spawn(async move {
            let _lease = lease;
            let mut first_stream = None;
            while let Some(event) = track.poll().await {
                match event {
                    TrackRemoteEvent::OnRtpPacket(packet) if packet.payload.len() <= 1500 => {
                        let Some(codec) = track.codec(packet.header.ssrc).await else {
                            continue;
                        };
                        let kind = if codec.mime_type.eq_ignore_ascii_case("audio/PCMU")
                            && packet.payload.len() == 160
                        {
                            Kind::Microphone
                        } else if codec.mime_type.eq_ignore_ascii_case("video/H264") {
                            Kind::Camera
                        } else {
                            continue;
                        };
                        if tx.is_closed() {
                            break;
                        }
                        let stream = (kind, packet.header.ssrc);
                        if *first_stream.get_or_insert(stream) != stream {
                            continue;
                        }
                        let _ = tx.try_send(ReceivedMedia::Packet { kind, packet });
                    }
                    TrackRemoteEvent::OnEnded | TrackRemoteEvent::OnError => break,
                    _ => {}
                }
            }
            if let Some((kind, ssrc)) = first_stream {
                let _ = tokio::time::timeout(
                    Duration::from_millis(100),
                    tx.send(ReceivedMedia::Ended { kind, ssrc }),
                )
                .await;
            }
        });
    }
}
fn monitor(dc: Arc<dyn DataChannel>, tx: mpsc::Sender<Event>) {
    tokio::spawn(async move {
        while let Some(e) = dc.poll().await {
            let event = match e {
                DataChannelEvent::OnOpen => Event::Open,
                DataChannelEvent::OnMessage(m) if m.data.len() <= MAX_MESSAGE => {
                    if m.is_string {
                        match std::str::from_utf8(&m.data) {
                            Ok(t) => Event::Text(t.to_owned()),
                            Err(_) => continue,
                        }
                    } else {
                        Event::Message(m.data.to_vec())
                    }
                }
                DataChannelEvent::OnClose => {
                    let _ = tx.send(Event::ChannelClosed).await;
                    break;
                }
                _ => continue,
            };
            if tx.send(event).await.is_err() {
                break;
            }
        }
    });
}
fn register_managed_codecs(codecs: &mut MediaEngine) -> rtc::shared::error::Result<()> {
    for (kind, mime, clock, pt, fmtp) in [
        (RtpCodecKind::Audio, "audio/PCMU", 8000, 0, ""),
        (
            RtpCodecKind::Video,
            "video/H264",
            90_000,
            102,
            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f",
        ),
    ] {
        codecs.register_codec(
            RTCRtpCodecParameters {
                rtp_codec: RTCRtpCodec {
                    mime_type: mime.into(),
                    clock_rate: clock,
                    channels: 0,
                    sdp_fmtp_line: fmtp.into(),
                    rtcp_feedback: Vec::new(),
                },
                payload_type: pt,
                ..Default::default()
            },
            kind,
        )?;
    }
    Ok(())
}

async fn actor(
    mut commands: mpsc::Receiver<(Option<u32>, Command)>,
    tx: mpsc::Sender<Event>,
    mut media: mpsc::Receiver<MediaCommand>,
    packets: mpsc::Sender<ReceivedMedia>,
    mut stop: oneshot::Receiver<()>,
    relay: Option<Arc<ManagedRelay>>,
) {
    let (g, gather) = watch::channel(false);
    let (incoming, mut remote) = mpsc::channel(1);
    let Some(rt) = default_runtime() else {
        let _ = tx.try_send(Event::Failed("No RTC runtime".into()));
        return;
    };
    let mut codecs = MediaEngine::default();
    let registered = if relay.is_some() {
        register_managed_codecs(&mut codecs)
    } else {
        codecs.register_default_codecs()
    };
    if let Err(error) = registered {
        let _ = tx.try_send(Event::Failed(error.to_string()));
        return;
    }
    let builder = PeerConnectionBuilder::new()
        .with_handler(Arc::new(Handler {
            gather: g,
            lifecycle: tx.clone(),
            incoming,
            packets,
            subscribers: Arc::new(tokio::sync::Semaphore::new(MAX_REMOTE_READERS)),
        }))
        .with_media_engine(codecs)
        .with_setting_engine(
            webrtc::peer_connection::SettingEngineBuilder::new()
                .with_multicast_dns_mode(rtc::ice::mdns::MulticastDnsMode::Disabled)
                .build(),
        )
        .with_data_channel_send_buffer_limit(256 * 1024);
    let builder = if let Some(policy) = relay.as_ref() {
        builder
            .with_configuration(policy.config())
            .with_runtime(Arc::new(RelayRuntime::new(policy.listener().into(), rt)))
            .with_udp_addrs(vec!["0.0.0.0:0".to_owned()])
    } else {
        builder
            .with_runtime(rt)
            .with_udp_addrs(vec!["127.0.0.1:0".to_owned()])
    };
    let pc = tokio::select! { _=&mut stop=>return, built=builder.build()=>match built{Ok(pc)=>pc,Err(e)=>{let _=tx.try_send(Event::Failed(e.to_string()));return}}};
    let _ = tx.try_send(Event::Ready);
    let mut channel = None;
    let mut draft = None;
    let mut published_gather = false;
    let mut tracks = OutgoingTracks::default();
    let work = async {
        loop {
            let (operation_id, c) = tokio::select! {
                msg=commands.recv()=> match msg{Some(c)=>c,None=>break},
                Some(command)=media.recv()=> {
                    match command {
                        MediaCommand::Attach(token, kind, grant, ack) => {
                            let result = tokio::time::timeout(Duration::from_secs(3),
                                tracks.attach(&pc, token, kind, grant.clone())).await
                                .unwrap_or_else(|_| Err("attach timed out".into()));
                            let failed = result.is_err();
                            let abandoned = ack.send(result).is_err();
                            if failed || abandoned {
                                grant.revoke();
                            }
                        }
                        MediaCommand::Frame(token, frame) => {
                            let _ = tokio::time::timeout(Duration::from_millis(150),
                                tracks.write(token, frame)).await;
                        }
                        MediaCommand::End(token, kind) => {
                            let _ = tokio::time::timeout(Duration::from_secs(2),
                                tracks.revoke(&pc, token, kind)).await;
                        }
                    }
                    continue;
                }
                Some(dc)=remote.recv()=>{if channel.is_some(){let _=dc.close().await;}else{let label=dc.label().await.unwrap_or_default(); if tx.send(Event::RemoteChannel(label)).await.is_err(){break}channel=Some(dc.clone()); monitor(dc,tx.clone());} continue;}
            };
            let process = async {
                match c {
                    Command::OpenChannel | Command::NamedChannel(_) => {
                        if relay.is_some() {
                            return Err("managed TURN supports audio and video only".into());
                        }
                        let label = match c {
                            Command::NamedChannel(s) => s,
                            _ => "hayate".into(),
                        };
                        if channel.is_some() {
                            return Err("channel already exists".into());
                        }
                        let dc = pc
                            .create_data_channel(&label, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        channel = Some(dc.clone());
                        monitor(dc, tx.clone());
                        Ok(None)
                    }
                    Command::DraftOffer | Command::DraftAnswer => {
                        let d = if matches!(c, Command::DraftOffer) {
                            pc.create_offer(None).await
                        } else {
                            pc.create_answer(None).await
                        }
                        .map_err(|e| e.to_string())?;
                        let evt = Event::Draft {
                            kind: d.sdp_type.to_string(),
                            sdp: d.sdp.clone(),
                        };
                        draft = Some(d);
                        Ok(Some(evt))
                    }
                    Command::Offer | Command::Answer | Command::SetOwnDraft => {
                        let d = if matches!(c, Command::SetOwnDraft) {
                            Ok(draft.take().ok_or("no outstanding description")?)
                        } else if matches!(c, Command::Offer) {
                            pc.create_offer(None).await
                        } else {
                            pc.create_answer(None).await
                        }
                        .map_err(|e| e.to_string())?;
                        pc.set_local_description(d)
                            .await
                            .map_err(|e| e.to_string())?;
                        // rtc's successful set_local_description enters Gathering but does
                        // not deliver the Gathering callback (only Complete). Publish the
                        // actual operation boundary, then await the backend completion below.
                        if !published_gather {
                            tx.send(Event::Gathering(
                                RTCIceGatheringState::Gathering.to_string(),
                            ))
                            .await
                            .map_err(|_| "event receiver closed")?;
                        }
                        let mut ready = gather.clone();
                        ready
                            .wait_for(|v| *v)
                            .await
                            .map_err(|_| "gathering closed")?;
                        if !published_gather {
                            tx.send(Event::Gathering(RTCIceGatheringState::Complete.to_string()))
                                .await
                                .map_err(|_| "event receiver closed")?;
                            published_gather = true;
                        }
                        let d = pc
                            .local_description()
                            .await
                            .ok_or("missing local description")?;
                        let sanitized = if let Some(relay) = relay.as_ref() {
                            let kind = d.sdp_type.to_string();
                            let sdp = relay
                                .policy()
                                .export_gathered_sdp(relay.origin(), &kind, &d.sdp)
                                .ok_or_else(|| {
                                    #[cfg(all(test, target_os = "linux"))]
                                    if std::env::var("KAZE_TEST_PRIVATE_TURN").as_deref()
                                        == Ok("yes")
                                    {
                                        eprintln!(
                                            "Isolated fixture generated a rejected {kind}:\n{}",
                                            d.sdp
                                        );
                                    }
                                    "no local SDP allowed by managed relay policy"
                                })?;
                            match kind.as_str() {
                                "offer" => RTCSessionDescription::offer(sdp),
                                "answer" => RTCSessionDescription::answer(sdp),
                                _ => return Err("unsupported managed description type".into()),
                            }
                            .map_err(|err| err.to_string())?
                        } else {
                            d
                        };
                        Ok(Some(Event::Description(LocalDescription(sanitized))))
                    }
                    Command::ManagedAccept { kind, sdp } => {
                        let relay = relay.as_ref().ok_or("no managed relay permission")?;
                        let desc = relay
                            .policy()
                            .import_call_sdp(relay.origin(), &kind, &sdp)
                            .filter(|d| {
                                !d.sdp.lines().any(|line| line.starts_with("m=application "))
                            })
                            .ok_or("remote SDP is outside the managed audio/video relay policy")?;
                        pc.set_remote_description(desc)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(Some(Event::Accepted))
                    }
                    Command::Accept(d) => {
                        if relay.is_some() {
                            return Err(
                                "local document descriptions cannot be used for managed relay"
                                    .into(),
                            );
                        }
                        pc.set_remote_description(d.0)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(Some(Event::Accepted))
                    }
                    Command::Text(t) => {
                        let dc = channel.as_ref().ok_or("channel not open")?;
                        dc.send_text(&t).await.map_err(|e| e.to_string())?;
                        Ok(None)
                    }
                    Command::CloseChannel => {
                        if let Some(dc) = channel.as_ref() {
                            dc.close().await.map_err(|e| e.to_string())?;
                        }
                        Ok(None)
                    }
                    Command::Send(v) => {
                        let dc = channel.as_ref().ok_or("channel not open")?;
                        dc.send(v.as_slice().into())
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(None)
                    }
                }
            };
            match tokio::time::timeout(Duration::from_secs(8), process).await {
                Ok(Ok(Some(e))) => {
                    if tx.send(e).await.is_err() {
                        break;
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => {
                    let event = match operation_id {
                        Some(id) => Event::OperationFailed(id, e),
                        None => Event::Failed(e),
                    };
                    if tx.send(event).await.is_err() {
                        break;
                    }
                }
                Err(_) => {
                    let _ = tx.try_send(Event::Failed("RTC operation timed out".into()));
                    break;
                }
            }
        }
    };
    tokio::select! {_=&mut stop=>{}, _=work=>{}}
    let _ = tokio::time::timeout(Duration::from_secs(2), pc.close()).await;
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    fn next(p: &mut DocumentPeer) -> Event {
        let trace = std::env::var("KAZE_TEST_PRIVATE_TURN").as_deref() == Ok("yes");
        let start = Instant::now();
        loop {
            if let Some(e) = p.poll().unwrap() {
                if trace {
                    match &e {
                        Event::Connection(s) | Event::Gathering(s) => {
                            eprintln!("fixture state={s}")
                        }
                        _ => eprintln!("fixture event={:?}", std::mem::discriminant(&e)),
                    }
                }
                if matches!(&e, Event::Connection(_) | Event::Gathering(_)) {
                    continue;
                }
                if let Event::Failed(ref err) = e {
                    panic!("{err}");
                }
                return e;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "peer did not produce event"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn two_documents_exchange_one_binary_message_then_close() {
        let mut a = DocumentPeer::new_loopback().unwrap();
        let mut b = DocumentPeer::new_loopback().unwrap();
        assert!(matches!(next(&mut a), Event::Ready));
        assert!(matches!(next(&mut b), Event::Ready));
        a.submit(Command::OpenChannel).unwrap();
        a.submit(Command::Offer).unwrap();
        let Event::Description(offer) = next(&mut a) else {
            panic!("expected offer")
        };
        b.submit(Command::Accept(offer)).unwrap();
        assert!(matches!(next(&mut b), Event::Accepted));
        b.submit(Command::Answer).unwrap();
        let Event::Description(answer) = next(&mut b) else {
            panic!("expected answer")
        };
        a.submit(Command::Accept(answer)).unwrap();
        let mut accepted = false;
        let mut open = false;
        while !(accepted && open) {
            match next(&mut a) {
                Event::Accepted => accepted = true,
                Event::Open => open = true,
                e => panic!("unexpected {e:?}"),
            }
        }
        assert_eq!(
            a.submit(Command::Send(vec![0; MAX_MESSAGE + 1])),
            Err(SubmitError::TooLarge)
        );
        a.submit(Command::Send(vec![0, 37, 255])).unwrap();
        loop {
            match next(&mut b) {
                Event::Open | Event::RemoteChannel(_) => continue,
                Event::Message(msg) => {
                    assert_eq!(msg, [0, 37, 255]);
                    break;
                }
                e => panic!("unexpected {e:?}"),
            }
        }
        a.close();
        assert_eq!(a.submit(Command::Offer), Err(SubmitError::Closed));
        drop(b);
    }

    #[test]
    fn host_bound_microphone_traverses_srtp_and_revocation_blocks_further_capture() {
        let mut caller = DocumentPeer::new_loopback().unwrap();
        let mut answerer = DocumentPeer::new_loopback().unwrap();
        assert!(matches!(next(&mut caller), Event::Ready));
        assert!(matches!(next(&mut answerer), Event::Ready));
        let grant = TrackGrant::new();
        let mut ack = caller
            .attach_media(10, Kind::Microphone, grant.clone())
            .unwrap();
        let start = Instant::now();
        loop {
            match ack.try_recv() {
                Ok(result) => {
                    result.unwrap();
                    break;
                }
                Err(oneshot::error::TryRecvError::Empty)
                    if start.elapsed() < Duration::from_secs(3) =>
                {
                    std::thread::sleep(Duration::from_millis(2))
                }
                other => panic!("attach acknowledgment: {other:?}"),
            }
        }
        caller.submit(Command::OpenChannel).unwrap();
        caller.submit(Command::Offer).unwrap();
        let Event::Description(offer) = next(&mut caller) else {
            panic!("offer")
        };
        answerer.submit(Command::Accept(offer)).unwrap();
        assert!(matches!(next(&mut answerer), Event::Accepted));
        answerer.submit(Command::Answer).unwrap();
        let Event::Description(answer) = next(&mut answerer) else {
            panic!("answer")
        };
        caller.submit(Command::Accept(answer)).unwrap();
        while !matches!(next(&mut caller), Event::Open) {}
        let pcm = (0..1600)
            .flat_map(|_| 1250i16.to_le_bytes())
            .collect::<Vec<_>>();
        caller.push_media(99, MediaFrame::Mic(pcm.clone())).unwrap();
        caller.push_media(10, MediaFrame::Mic(pcm.clone())).unwrap();
        let start = Instant::now();
        let mut received = Vec::new();
        while received.len() < 5 && start.elapsed() < Duration::from_secs(3) {
            if let Some(ReceivedMedia::Packet { kind, packet }) = answerer.poll_media() {
                assert_eq!(kind, Kind::Microphone);
                received.push(packet);
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        assert_eq!(received.len(), 5);
        let expected = super::super::audio_g711::packetize_capture_block(&pcm).unwrap();
        for (packet, payload) in received.iter().zip(expected) {
            assert_eq!(packet.payload.as_ref(), &payload);
        }
        caller.end_media(10, Kind::Microphone, &grant);
        caller.push_media(10, MediaFrame::Mic(pcm)).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert!(!matches!(
            answerer.poll_media(),
            Some(ReceivedMedia::Packet { .. })
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a separately created private network namespace and local TURN fixture"]
    fn managed_relay_round_trip_inside_private_namespace() {
        use std::fs;
        // Explicit guards before any socket is opened: no interface except lo,
        // no default route, and isolated namespace setup says the fixture is present.
        let devices = fs::read_to_string("/proc/net/dev").unwrap();
        assert_eq!(
            devices
                .lines()
                .skip(2)
                .filter_map(|line| line.split_once(':'))
                .map(|(iface, _)| iface.trim())
                .collect::<Vec<_>>(),
            ["lo"]
        );
        let routes = fs::read_to_string("/proc/net/route").unwrap();
        assert!(
            !routes
                .lines()
                .skip(1)
                .any(|line| line.split_whitespace().nth(1) == Some("00000000"))
        );
        assert_eq!(
            std::env::var("KAZE_TEST_PRIVATE_TURN").as_deref(),
            Ok("yes")
        );

        let policy = ManagedRelay::private_namespace_fixture();
        let mut a = DocumentPeer::new_managed(policy.clone()).unwrap();
        let mut b = DocumentPeer::new_managed(policy).unwrap();
        assert!(matches!(next(&mut a), Event::Ready));
        assert!(matches!(next(&mut b), Event::Ready));

        let mut attached = a
            .attach_media(1, Kind::Microphone, TrackGrant::new())
            .unwrap();
        let start = Instant::now();
        loop {
            match attached.try_recv() {
                Ok(result) => {
                    result.unwrap();
                    break;
                }
                Err(oneshot::error::TryRecvError::Empty)
                    if start.elapsed() < Duration::from_secs(3) =>
                {
                    std::thread::sleep(Duration::from_millis(2))
                }
                other => panic!("attach acknowledgment: {other:?}"),
            }
        }
        let mut video = a.attach_media(2, Kind::Camera, TrackGrant::new()).unwrap();
        let start = Instant::now();
        loop {
            match video.try_recv() {
                Ok(result) => {
                    result.unwrap();
                    break;
                }
                Err(oneshot::error::TryRecvError::Empty)
                    if start.elapsed() < Duration::from_secs(3) =>
                {
                    std::thread::sleep(Duration::from_millis(2))
                }
                other => panic!("camera attach acknowledgment: {other:?}"),
            }
        }
        a.submit(Command::Offer).unwrap();
        let Event::Description(offer) = next(&mut a) else {
            panic!("offer")
        };
        assert!(
            offer.sdp().contains("typ relay"),
            "no relay candidate: {}",
            offer.sdp()
        );
        let relay = ManagedRelay::private_namespace_fixture();
        assert!(
            relay
                .policy()
                .import_call_sdp(relay.origin(), "offer", offer.sdp())
                .is_some(),
            "fixture offer did not match managed profile:\n{}",
            offer.sdp()
        );
        b.submit(Command::ManagedAccept {
            kind: offer.kind(),
            sdp: offer.sdp().into(),
        })
        .unwrap();
        assert!(matches!(next(&mut b), Event::Accepted));
        b.submit(Command::Answer).unwrap();
        let Event::Description(answer) = next(&mut b) else {
            panic!("answer")
        };
        assert!(
            relay
                .policy()
                .import_call_sdp(relay.origin(), "answer", answer.sdp())
                .is_some(),
            "fixture answer did not match managed profile:\n{}",
            answer.sdp()
        );
        a.submit(Command::ManagedAccept {
            kind: answer.kind(),
            sdp: answer.sdp().into(),
        })
        .unwrap();
        assert!(matches!(next(&mut a), Event::Accepted));
        for peer in [&mut a, &mut b] {
            let since = Instant::now();
            loop {
                if matches!(peer.poll().unwrap(), Some(Event::Connection(state)) if state == "connected")
                {
                    break;
                }
                assert!(
                    since.elapsed() < Duration::from_secs(8),
                    "relay peer did not connect"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let pcm = (0..1600)
            .flat_map(|_| 1250i16.to_le_bytes())
            .collect::<Vec<_>>();
        let since = Instant::now();
        let mut next_frame = Instant::now();
        let mut frame = 0i64;
        let mut mic = false;
        let mut camera = false;
        while !(mic && camera) {
            if Instant::now() >= next_frame {
                frame += 1;
                next_frame += Duration::from_millis(125);
                if !mic {
                    a.push_media(1, MediaFrame::Mic(pcm.clone())).unwrap();
                }
                if !camera {
                    // Known Annex-B test payload, without touching a device.
                    a.push_media(
                        2,
                        MediaFrame::Camera {
                            time_100ns: frame * 1_250_000,
                            h264: vec![0, 0, 0, 1, 0x65, 3, 4, 5],
                        },
                    )
                    .unwrap();
                }
            }
            if let Some(ReceivedMedia::Packet { kind, packet }) = b.poll_media() {
                match kind {
                    Kind::Microphone => {
                        assert_eq!(packet.payload.len(), 160);
                        mic = true;
                    }
                    Kind::Camera => {
                        assert_eq!(packet.payload.as_ref(), &[0x65, 3, 4, 5]);
                        camera = true;
                    }
                    _ => panic!("unexpected track"),
                }
            }
            assert!(
                since.elapsed() < Duration::from_secs(5),
                "missing relayed SRTP: mic={mic}, camera={camera}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
