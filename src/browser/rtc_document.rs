//! Parent-side, document-scoped RTC host: no renderer sockets.
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
use crate::browser::rtc_video::native::{CameraEncoder, RemoteVideo};
use crate::browser::rtc_wire::{Description, DescriptionKind, Operation, Request};
use crate::browser::{
    permissions::{CaptureSample, Kind},
    rtc::{Command, DocumentPeer, Event, LocalDescription, ReceivedMedia},
    rtc_audio_io::{BoundCapturePcm, controller::AudioController},
    rtc_managed::{self, ManagedRelay},
    rtc_tracks::{MediaFrame, TrackGrant},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{sync::Arc, time::Instant};
use tokio::sync::oneshot;
#[derive(Default)]
pub struct Document {
    peers: BTreeMap<u32, Slot>,
    playout: Option<AudioController>,
    managed: Option<Arc<ManagedRelay>>,
}
struct Slot {
    peer: DocumentPeer,
    pending: Option<u32>,
    draft: Option<Value>,
    local: Option<LocalDescription>,
    mic: Option<BoundTrack>,
    remote_mic: Option<u32>,
    remote_camera: Option<u32>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    decoder: Option<RemoteVideo>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    decoder_attempted: bool,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    camera: Option<BoundTrack>,
}
struct BoundTrack {
    capture: u64,
    grant: Arc<TrackGrant>,
    identity: (u64, u64, u64),
    ack: Option<(u32, oneshot::Receiver<Result<(), String>>)>,
    pcm: Option<BoundCapturePcm>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    encoder: Option<CameraEncoder>,
}
impl Drop for BoundTrack {
    fn drop(&mut self) {
        self.grant.revoke();
    }
}
fn object(d: Description) -> Value {
    json!({"type":match d.kind{DescriptionKind::Offer=>"offer",DescriptionKind::Answer=>"answer"},"sdp":d.sdp})
}
impl Document {
    pub(crate) fn for_site(origin: &str) -> Self {
        Self {
            managed: ManagedRelay::for_origin(origin),
            ..Self::default()
        }
    }

    /// Select by exact document/peer identity, never by searching global SDP.
    pub fn description(&self, peer: u32) -> Option<&LocalDescription> {
        self.peers.get(&peer)?.local.as_ref()
    }
    pub fn is_idle(&self) -> bool {
        self.peers.is_empty()
    }
    /// Untrusted serialized page operation. A trusted embedder must explicitly
    /// provide an authorized counterpart's previously gathered description for
    /// remote negotiation. An SDP string from a page grants no network capability.
    pub fn submit(
        &mut self,
        serialized: &str,
        allowed: Option<&LocalDescription>,
    ) -> Result<(), String> {
        let r = Request::decode(serialized).ok_or("invalid RTC request")?;
        if matches!(r.operation, Operation::New) {
            if self.peers.len() >= 4 || self.peers.contains_key(&r.peer) {
                return Err("invalid peer allocation".into());
            }
            self.peers.insert(
                r.peer,
                Slot {
                    peer: if let Some(relay) = self.managed.as_ref() {
                        DocumentPeer::new_managed(relay.clone())?
                    } else {
                        DocumentPeer::new_loopback()?
                    },
                    pending: None,
                    draft: None,
                    local: None,
                    mic: None,
                    remote_mic: None,
                    remote_camera: None,
                    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                    decoder: None,
                    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                    decoder_attempted: false,
                    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                    camera: None,
                },
            );
            return Ok(());
        }
        if matches!(r.operation, Operation::Close) {
            self.peers.remove(&r.peer);
            if let Some(playout) = self.playout.as_mut() {
                playout.stop_playout(u64::from(r.peer));
            }
            return Ok(());
        }
        let s = self.peers.get_mut(&r.peer).ok_or("unknown peer")?;
        let promised = r.id != 0;
        if promised && s.pending.is_some() {
            return Err("operation not ready".into());
        }
        let c = match r.operation {
            Operation::Channel(l) => Command::NamedChannel(l),
            Operation::CloseChannel => Command::CloseChannel,
            Operation::Binary(data) => Command::Send(data),
            Operation::Text(text) => Command::Text(text),
            Operation::Offer => Command::DraftOffer,
            Operation::Answer => Command::DraftAnswer,
            Operation::Local(desc) => {
                if s.draft.as_ref() != Some(&object(desc)) {
                    return Err("not this peer's current draft".into());
                }
                Command::SetOwnDraft
            }
            Operation::Remote(desc) if self.managed.is_some() => Command::ManagedAccept {
                kind: match desc.kind {
                    DescriptionKind::Offer => "offer".into(),
                    DescriptionKind::Answer => "answer".into(),
                },
                sdp: desc.sdp,
            },
            Operation::Remote(desc) => {
                let d = allowed.ok_or("no permitted counterpart")?;
                if object(desc) != json!({"type":d.kind(),"sdp":d.sdp()}) {
                    return Err("unrecognized remote description".into());
                }
                Command::Accept(d.clone())
            }
            Operation::BindTrack { .. } | Operation::Playout { .. } => {
                return Err("RTC capture must be authorized by the desktop".into());
            }
            Operation::New | Operation::Close => unreachable!(),
        };
        s.peer
            .submit_with_id(Some(r.id), c)
            .map_err(|e| format!("RTC queue: {e:?}"))?;
        if promised {
            s.pending = Some(r.id);
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Option<String> {
        for (&peer, s) in self.peers.iter_mut() {
            let ready = Self::poll_attach(peer, &mut s.mic);
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            let ready = ready.or_else(|| Self::poll_attach(peer, &mut s.camera));
            if ready.is_some() {
                return ready;
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            if let Some(track) = s.camera.as_ref()
                && track.ack.is_none()
                && let Some(encoder) = &track.encoder
                && let Ok(Some(frame)) = encoder.try_read()
            {
                let _ = s.peer.push_media(
                    track.capture,
                    MediaFrame::Camera {
                        time_100ns: frame.time_100ns,
                        h264: frame.bytes,
                    },
                );
            }
            let e = match s.peer.poll() {
                Ok(Some(e)) => e,
                Ok(None) => continue,
                Err(_) => Event::Failed("RTC peer shut down".into()),
            };
            let (kind, id, v) = match e {
                Event::Ready => continue,
                Event::Connection(s) => ("connectionState", 0, json!(s)),
                Event::Gathering(s) => ("iceGatheringState", 0, json!(s)),
                Event::Draft { kind, sdp } => {
                    let d = json!({"type":kind,"sdp":sdp});
                    s.draft = Some(d.clone());
                    ("ok", s.pending.take().unwrap_or(0), d)
                }
                Event::Description(d) => {
                    let value = json!({"type":d.kind(),"sdp":d.sdp()});
                    s.local = Some(d);
                    s.draft = None;
                    ("ok", s.pending.take().unwrap_or(0), value)
                }
                Event::Accepted => ("ok", s.pending.take().unwrap_or(0), Value::Null),
                Event::RemoteChannel(label) => ("channel", 0, json!(label)),
                Event::Open => ("open", 0, Value::Null),
                Event::ChannelClosed => ("channelClosed", 0, Value::Null),
                Event::Text(t) => ("text", 0, json!(t)),
                Event::Message(m) => ("binary", 0, json!(m)),
                Event::OperationFailed(id, text) if id != 0 && s.pending == Some(id) => {
                    s.pending = None;
                    ("error", id, json!(text))
                }
                Event::OperationFailed(_, text) | Event::Failed(text) => ("fatal", 0, json!(text)),
            };
            let out = json!({"peer":peer,"id":id,"kind":kind,"value":v}).to_string();
            if kind == "fatal" {
                self.peers.remove(&peer);
                if let Some(playout) = self.playout.as_mut() {
                    playout.stop_playout(u64::from(peer));
                }
            }
            return Some(out);
        }
        None
    }
}

// The privileged desktop explicitly opts one numeric loopback origin into this
// local transport; arbitrary hostnames, LAN addresses, wildcard ports and path
// scopes are not accepted. Child processes get only the validated origin.
static WORKER_ORIGIN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
fn normalize_origin(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw).ok()?;
    if !matches!(u.scheme(), "http" | "https")
        || u.path() != "/"
        || u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return None;
    }
    match u.host()? {
        url::Host::Ipv4(ip) if ip.is_loopback() => {}
        url::Host::Ipv6(ip) if ip.is_loopback() => {}
        _ => return None,
    }
    Some(u.origin().ascii_serialization())
}
pub(crate) fn configured_origin() -> Option<String> {
    rtc_managed::configured()
        .map(|relay| relay.origin().to_owned())
        .or_else(|| {
            std::env::var("KAZE_RTC_LOOPBACK_ORIGIN")
                .ok()
                .as_deref()
                .and_then(normalize_origin)
        })
}
pub(crate) fn configure_worker(origin: Option<String>) {
    let origin = origin.filter(|v| {
        normalize_origin(v).is_some()
            || url::Url::parse(v).is_ok_and(|url| {
                url.scheme() == "https" && url.origin().ascii_serialization() == *v
            })
    });
    let _ = WORKER_ORIGIN.set(origin);
}
pub(crate) fn worker_origin_allows(url: &url::Url) -> bool {
    WORKER_ORIGIN
        .get()
        .and_then(Option::as_ref)
        .is_some_and(|o| o == &url.origin().ascii_serialization())
}
impl Document {
    /// Remote candidates must exactly match a previously gathered description on
    /// a different peer in THIS document. No arbitrary SDP, DNS, STUN or TURN.
    pub fn submit_local(&mut self, raw: &str) -> Result<(), String> {
        let req = Request::decode(raw).ok_or("invalid RTC request")?;
        let allowed = if let Operation::Remote(d) = req.operation {
            let mut found = None;
            for (&id, slot) in &self.peers {
                if id != req.peer
                    && let Some(l) = &slot.local
                    && l.sdp() == d.sdp
                {
                    found = Some(l.clone());
                    break;
                }
            }
            found
        } else {
            None
        };
        self.submit(raw, allowed.as_ref())
    }
}

impl Document {
    /// Match only a complete previously gathered SDP after the desktop verifies
    /// profile, both top-level origins and both live document generations.
    pub fn matching_local(&self, sdp: &str, except: Option<u32>) -> Option<&LocalDescription> {
        self.peers
            .iter()
            .filter(|(id, _)| Some(**id) != except)
            .filter_map(|(_, slot)| slot.local.as_ref())
            .find(|d| d.sdp() == sdp)
    }
}

impl Document {
    /// The desktop has verified exact scope, matching kind and a live permission.
    /// Do not call directly with renderer-supplied capture IDs.
    pub(crate) fn bind_authorized_track(
        &mut self,
        peer: u32,
        id: u32,
        tab: u64,
        version: u64,
        document: u64,
        capture: u64,
        kind: Kind,
    ) -> Result<(), String> {
        let slot = self.peers.get_mut(&peer).ok_or("unknown RTC peer")?;
        let destination = match kind {
            Kind::Microphone => &mut slot.mic,
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            Kind::Camera => &mut slot.camera,
            _ => return Err("RTC track kind is not supported on this platform".into()),
        };
        if id == 0 || destination.is_some() {
            return Err("RTC track already attached or invalid request".into());
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        let encoder = if kind == Kind::Camera {
            Some(CameraEncoder::new(tab, version, document, capture).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let grant = TrackGrant::new();
        let ack = slot
            .peer
            .attach_media(capture, kind, grant.clone())
            .map_err(|e| format!("RTC media queue: {e:?}"))?;
        *destination = Some(BoundTrack {
            capture,
            grant,
            identity: (tab, version, document),
            ack: Some((id, ack)),
            pcm: (kind == Kind::Microphone)
                .then(|| BoundCapturePcm::new(tab, version, document, capture)),
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            encoder,
        });
        Ok(())
    }

    fn poll_attach(peer: u32, destination: &mut Option<BoundTrack>) -> Option<String> {
        let track = destination.as_mut()?;
        let (id, rx) = track.ack.as_mut()?;
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(oneshot::error::TryRecvError::Closed) => Err("RTC peer closed".into()),
        };
        let id = *id;
        track.ack = None;
        let (kind, value) = match result {
            Ok(()) => ("ok", Value::Null),
            Err(error) => {
                *destination = None;
                ("error", json!(error))
            }
        };
        Some(json!({"peer":peer, "id":id, "kind":kind, "value":value}).to_string())
    }

    pub(crate) fn submit_capture(
        &mut self,
        tab: u64,
        version: u64,
        doc: u64,
        sample: &CaptureSample,
    ) {
        for slot in self.peers.values_mut() {
            if let Some(bound) = slot.mic.as_ref().filter(|bound| bound.ack.is_none())
                && let Some(pcm) = bound
                    .pcm
                    .as_ref()
                    .and_then(|binding| binding.take_if_matches(tab, version, doc, sample))
            {
                let _ = slot.peer.push_media(bound.capture, MediaFrame::Mic(pcm));
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            if let Some(bound) = slot.camera.as_mut().filter(|bound| bound.ack.is_none())
                && let Some(encoder) = bound.encoder.as_mut()
            {
                let _ = encoder.offer(tab, version, doc, sample);
            }
        }
    }

    pub(crate) fn end_capture(
        &mut self,
        tab: u64,
        version: u64,
        doc: u64,
        capture: u64,
        kind: Kind,
    ) {
        for slot in self.peers.values_mut() {
            let media = match kind {
                Kind::Microphone => &mut slot.mic,
                #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                Kind::Camera => &mut slot.camera,
                _ => continue,
            };
            if media
                .as_ref()
                .is_some_and(|b| b.capture == capture && b.identity == (tab, version, doc))
            {
                let track = media.take().unwrap();
                slot.peer.end_media(capture, kind, &track.grant);
            }
        }
    }

    pub(crate) fn playout(
        &mut self,
        peer: u32,
        id: u32,
        tab: u64,
        version: u64,
        document: u64,
        enabled: bool,
        gesture: bool,
    ) -> Result<String, String> {
        if !enabled {
            if let Some(audio) = &mut self.playout {
                audio.stop_playout(u64::from(peer));
            }
        } else {
            if !gesture
                || !self
                    .peers
                    .get(&peer)
                    .is_some_and(|slot| slot.remote_mic.is_some())
            {
                return Err(
                    "Playback requires a recent foreground click and a negotiated remote track"
                        .into(),
                );
            }
            self.playout
                .get_or_insert_with(|| AudioController::new(tab, version, document))
                .allow_playout(u64::from(peer))
                .map_err(|e| e.to_string())?;
        }
        Ok(json!({"peer":peer,"id":id,"kind":"ok","value":Value::Null}).to_string())
    }

    pub(crate) fn drain_received(&mut self, focused: bool, now: Instant) -> Vec<String> {
        if !focused {
            self.playout = None;
        }
        let mut events = Vec::new();
        let mut budget = 24;
        for (&id, slot) in &mut self.peers {
            while budget != 0 {
                let Some(media) = slot.peer.poll_media() else {
                    break;
                };
                budget -= 1;
                let (kind, packet) = match media {
                    ReceivedMedia::Packet { kind, packet } => (kind, packet),
                    ReceivedMedia::Ended { kind, ssrc } => {
                        let (current, name) = match kind {
                            Kind::Microphone => (&mut slot.remote_mic, "microphone"),
                            Kind::Camera => (&mut slot.remote_camera, "camera"),
                            _ => continue,
                        };
                        if *current != Some(ssrc) {
                            continue;
                        }
                        *current = None;
                        if kind == Kind::Microphone {
                            if let Some(audio) = self.playout.as_mut() {
                                audio.stop_playout(id.into());
                            }
                        } else {
                            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                            {
                                slot.decoder = None;
                                slot.decoder_attempted = false;
                            }
                        }
                        events.push(
                            json!({"peer":id,"id":0,"kind":"remoteEnded","value":name}).to_string(),
                        );
                        continue;
                    }
                };
                let ssrc = packet.header.ssrc;
                let (track, name) = match kind {
                    Kind::Microphone => (&mut slot.remote_mic, "microphone"),
                    Kind::Camera => (&mut slot.remote_camera, "camera"),
                    _ => continue,
                };
                if track.is_none() {
                    *track = Some(ssrc);
                    events.push(
                        json!({"peer":id,"id":0,"kind":"remoteTrack","value":name}).to_string(),
                    );
                }
                if *track != Some(ssrc) {
                    continue;
                }
                match kind {
                    Kind::Microphone => {
                        if let Some(audio) = self.playout.as_mut() {
                            audio.packet(id.into(), packet.header.timestamp, &packet.payload, now);
                        }
                    }
                    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                    Kind::Camera => {
                        if let Some(decoder) = slot.decoder.as_mut() {
                            let _ = decoder.offer(&packet);
                        } else if !slot.decoder_attempted {
                            slot.decoder_attempted = true;
                            if let Ok(mut decoder) = RemoteVideo::new() {
                                let _ = decoder.offer(&packet);
                                slot.decoder = Some(decoder);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        events
    }

    pub(crate) fn tick_playout(&mut self, focused: bool, now: Instant) {
        if !focused {
            self.playout = None;
        } else if let Some(audio) = self.playout.as_mut() {
            audio.tick(now);
        }
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn latest_video(&mut self) -> Option<(u32, String)> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        self.peers.iter_mut().find_map(|(id, slot)| {
            let decoder = slot.decoder.as_mut()?;
            let frame = decoder.try_read().ok()??;
            Some((*id, STANDARD.encode(frame.bytes)))
        })
    }
}
