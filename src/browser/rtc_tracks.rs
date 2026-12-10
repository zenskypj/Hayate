//! Local outgoing media tracks for one parent-owned peer. Nothing in this
//! module is exposed to page script, opens a device, or obtains capture access.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use rtc::rtp_transceiver::PayloadType;
use webrtc::{peer_connection::PeerConnection, rtp_transceiver::RtpSender};

use super::{
    permissions::{AUDIO_CHUNK, Kind},
    rtc_audio::PcmuTrack,
    rtc_video::{H264CameraTrack, MAX_H264_ACCESS_UNIT},
};

#[derive(Debug)]
pub(crate) struct TrackGrant(AtomicBool);

impl TrackGrant {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self(AtomicBool::new(true)))
    }

    pub(crate) fn revoke(&self) {
        self.0.store(false, Ordering::Release);
    }

    fn live(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
pub(crate) enum MediaFrame {
    Mic(Vec<u8>),
    Camera { time_100ns: i64, h264: Vec<u8> },
}

impl MediaFrame {
    pub(crate) fn bounded(&self) -> bool {
        match self {
            Self::Mic(pcm) => pcm.len() == AUDIO_CHUNK,
            Self::Camera { time_100ns, h264 } => {
                *time_100ns >= 0 && (4..=MAX_H264_ACCESS_UNIT).contains(&h264.len())
            }
        }
    }
}

enum Source {
    Mic(PcmuTrack),
    Camera(H264CameraTrack),
}

struct Attached {
    id: u64,
    grant: Arc<TrackGrant>,
    source: Source,
    sender: Arc<dyn RtpSender>,
}

async fn negotiate(sender: &dyn RtpSender, mime: &str) -> Option<PayloadType> {
    sender
        .get_parameters()
        .await
        .ok()?
        .rtp_parameters
        .codecs
        .into_iter()
        .find(|codec| {
            codec.rtp_codec.mime_type.eq_ignore_ascii_case(mime)
                && (mime != "video/H264"
                    || (codec
                        .rtp_codec
                        .sdp_fmtp_line
                        .contains("packetization-mode=1")
                        && codec
                            .rtp_codec
                            .sdp_fmtp_line
                            .contains("profile-level-id=4200")))
        })
        .map(|codec| codec.payload_type)
}

#[derive(Default)]
pub(crate) struct OutgoingTracks {
    mic: Option<Attached>,
    camera: Option<Attached>,
}

impl OutgoingTracks {
    /// Called by the peer actor with a token from the verified capture owner.
    /// Only one track of each kind is admitted; SSRC is generated in the host.
    pub(crate) async fn attach(
        &mut self,
        pc: &dyn PeerConnection,
        id: u64,
        kind: Kind,
        grant: Arc<TrackGrant>,
    ) -> Result<(), String> {
        if !grant.live() {
            return Err("capture already revoked".into());
        }
        let occupied = match kind {
            Kind::Microphone => &mut self.mic,
            Kind::Camera => &mut self.camera,
            _ => return Err("capture kind is not an RTC track".into()),
        };
        if occupied
            .as_ref()
            .is_some_and(|existing| existing.grant.live())
        {
            return Err("that track kind already exists".into());
        }
        if let Some(previous) = occupied.take() {
            let _ = pc.remove_track(&previous.sender).await;
        }
        let track_id = match kind {
            Kind::Microphone => format!("hayate-mic-{id}"),
            _ => format!("hayate-camera-{id}"),
        };
        let mut random = [0u8; 4];
        getrandom::getrandom(&mut random).map_err(|e| e.to_string())?;
        let ssrc = u32::from_ne_bytes(random).max(1);
        let (source, sender) = match kind {
            Kind::Microphone => {
                let device =
                    PcmuTrack::new("hayate-capture", &track_id, ssrc).map_err(|e| e.to_string())?;
                let sender = pc
                    .add_track(device.track.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                (Source::Mic(device), sender)
            }
            Kind::Camera => {
                let device = H264CameraTrack::new("hayate-capture", &track_id, ssrc)
                    .map_err(|e| e.to_string())?;
                let sender = pc
                    .add_track(device.track.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                (Source::Camera(device), sender)
            }
            _ => unreachable!(),
        };
        if !grant.live() {
            let _ = pc.remove_track(&sender).await;
            return Err("capture revoked while attaching".into());
        }
        *occupied = Some(Attached {
            id,
            grant,
            source,
            sender,
        });
        Ok(())
    }

    pub(crate) async fn write(&mut self, id: u64, frame: MediaFrame) -> Result<bool, String> {
        if !frame.bounded() {
            return Ok(false);
        }
        let attached = match frame {
            MediaFrame::Mic(_) => self.mic.as_mut(),
            MediaFrame::Camera { .. } => self.camera.as_mut(),
        };
        let Some(Attached {
            id: token,
            grant,
            source,
            sender,
        }) = attached
        else {
            return Ok(false);
        };
        if id != *token || !grant.live() {
            return Ok(false);
        }
        match (source, frame) {
            (Source::Mic(track), MediaFrame::Mic(samples)) => {
                let Some(payload) = negotiate(sender.as_ref(), "audio/PCMU").await else {
                    return Ok(false);
                };
                track
                    .write_capture_while(payload, &samples, || grant.live())
                    .await
            }
            (Source::Camera(track), MediaFrame::Camera { time_100ns, h264 }) => {
                let Some(payload) = negotiate(sender.as_ref(), "video/H264").await else {
                    return Ok(false);
                };
                if !grant.live() {
                    return Ok(false);
                }
                track
                    .write_encoded(payload, time_100ns, h264)
                    .await
                    .map(|_| true)
            }
            _ => Ok(false),
        }
    }

    pub(crate) async fn revoke(&mut self, pc: &dyn PeerConnection, id: u64, kind: Kind) {
        let occupied = match kind {
            Kind::Microphone => &mut self.mic,
            Kind::Camera => &mut self.camera,
            _ => return,
        };
        if occupied.as_ref().is_some_and(|track| track.id == id) {
            let Attached { grant, sender, .. } = occupied.take().unwrap();
            grant.revoke();
            let _ = pc.remove_track(&sender).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actor_frame_bounds_match_host_capture_contract() {
        assert!(MediaFrame::Mic(vec![0; AUDIO_CHUNK]).bounded());
        assert!(!MediaFrame::Mic(vec![0; AUDIO_CHUNK + 1]).bounded());
        assert!(
            MediaFrame::Camera {
                time_100ns: 0,
                h264: vec![0; MAX_H264_ACCESS_UNIT],
            }
            .bounded()
        );
        assert!(
            !MediaFrame::Camera {
                time_100ns: -1,
                h264: vec![0; 10]
            }
            .bounded()
        );
        assert!(
            !MediaFrame::Camera {
                time_100ns: 0,
                h264: vec![0; MAX_H264_ACCESS_UNIT + 1],
            }
            .bounded()
        );
    }

    #[test]
    fn capture_revocation_is_irreversible_and_visible_to_the_peer_actor() {
        let grant = TrackGrant::new();
        let actor_ref = grant.clone();
        assert!(actor_ref.live());
        grant.revoke();
        assert!(!actor_ref.live());
        assert!(!grant.live());
    }
}
