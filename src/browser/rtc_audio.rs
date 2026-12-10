//! Audio-track adapter between browser PCM and the RTC media backend.
//!
//! This component is fed by an already-authorized capture owner. It does not
//! open devices, infer permission or decide which track is allowed to send.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use rtc::{
    media::Sample,
    rtp_transceiver::{
        PayloadType,
        rtp_sender::{RTCRtpCodec, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind},
    },
};
use webrtc::media_stream::{MediaStreamTrack, track_local::static_sample::TrackLocalStaticSample};

#[cfg(test)]
use super::audio_g711::PCMU_FRAME_SAMPLES;
use super::audio_g711::packetize_capture_block;

#[cfg(test)]
use super::rtc_audio_io::controller::PcmuPlayout;

pub(crate) struct PcmuTrack {
    pub(crate) track: Arc<TrackLocalStaticSample>,
    ssrc: u32,
}

impl PcmuTrack {
    pub(crate) fn new(stream_id: &str, track_id: &str, ssrc: u32) -> webrtc::error::Result<Self> {
        let track = TrackLocalStaticSample::new(
            Instant::now(),
            MediaStreamTrack::new(
                stream_id.into(),
                track_id.into(),
                String::new(),
                RtpCodecKind::Audio,
                vec![RTCRtpEncodingParameters {
                    rtp_coding_parameters: RTCRtpCodingParameters {
                        ssrc: Some(ssrc),
                        ..Default::default()
                    },
                    codec: RTCRtpCodec {
                        mime_type: "audio/PCMU".into(),
                        clock_rate: 8000,
                        channels: 0,
                        sdp_fmtp_line: String::new(),
                        rtcp_feedback: Vec::new(),
                    },
                    ..Default::default()
                }],
            ),
        )?;
        Ok(Self {
            track: Arc::new(track),
            ssrc,
        })
    }

    /// Write one capture block to the currently negotiated PCMU payload type.
    /// The caller owns track lifecycle and must not call after permission is revoked.
    pub(crate) async fn write_capture(
        &self,
        payload_type: PayloadType,
        pcm: &[u8],
    ) -> Result<(), String> {
        self.write_capture_while(payload_type, pcm, || true)
            .await
            .map(|_| ())
    }

    pub(crate) async fn write_capture_while(
        &self,
        payload_type: PayloadType,
        pcm: &[u8],
        allowed: impl Fn() -> bool,
    ) -> Result<bool, String> {
        let packets = packetize_capture_block(pcm).ok_or("invalid PCM capture block")?;
        let now = Instant::now();
        for (index, payload) in packets.into_iter().enumerate() {
            if !allowed() {
                return Ok(false);
            }
            let duration = Duration::from_millis(20);
            self.track
                .sample_writer(self.ssrc, payload_type)
                .write_sample(&Sample {
                    data: payload.to_vec().into(),
                    duration,
                    ..Sample::new(now + duration * index as u32)
                })
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;
    use webrtc::{
        media_stream::track_remote::{TrackRemote, TrackRemoteEvent},
        peer_connection::{
            MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
            RTCIceGatheringState, RTCPeerConnectionState,
        },
        runtime::default_runtime,
    };

    #[test]
    fn pcmu_playout_handles_reordering_loss_and_timestamp_wrap() {
        let mut playout = PcmuPlayout::default();
        let first = u32::MAX - 70;
        let at = |i: u32| first.wrapping_add(i * PCMU_FRAME_SAMPLES as u32);
        assert_eq!(playout.tick(), [0; PCMU_FRAME_SAMPLES]);
        assert!(!playout.push(at(0), &[0; 1]));
        assert!(playout.push(at(0), &[0x80; PCMU_FRAME_SAMPLES]));
        assert!(playout.push(at(2), &[0x00; PCMU_FRAME_SAMPLES]));
        assert!(!playout.push(at(2), &[0x80; PCMU_FRAME_SAMPLES]));
        assert!(playout.push(at(1), &[0xff; PCMU_FRAME_SAMPLES]));
        assert!(!playout.push(at(9), &[0xff; PCMU_FRAME_SAMPLES]));
        assert_eq!(playout.tick(), [32124; PCMU_FRAME_SAMPLES]);
        assert_eq!(playout.tick(), [0; PCMU_FRAME_SAMPLES]);
        assert!(!playout.push(at(1), &[0x80; PCMU_FRAME_SAMPLES]));
        assert_eq!(playout.tick(), [-32124; PCMU_FRAME_SAMPLES]);
        assert!(playout.push(at(4), &[0x80; PCMU_FRAME_SAMPLES]));
        assert_eq!(playout.tick(), [0; PCMU_FRAME_SAMPLES]);
        assert_eq!(playout.tick(), [32124; PCMU_FRAME_SAMPLES]);
    }

    struct Handler {
        states: mpsc::Sender<u8>,
        packets: mpsc::Sender<(u32, Vec<u8>)>,
    }

    #[async_trait::async_trait]
    impl PeerConnectionEventHandler for Handler {
        async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
            if state == RTCIceGatheringState::Complete {
                let _ = self.states.try_send(0);
            }
        }
        async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
            if state == RTCPeerConnectionState::Connected {
                let _ = self.states.try_send(1);
            }
        }
        async fn on_track(&self, track: Arc<dyn TrackRemote>) {
            let tx = self.packets.clone();
            tokio::spawn(async move {
                while let Some(event) = track.poll().await {
                    if let TrackRemoteEvent::OnRtpPacket(packet) = event {
                        if tx
                            .try_send((packet.header.timestamp, packet.payload.to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            });
        }
    }

    async fn peer() -> (
        Arc<dyn PeerConnection>,
        mpsc::Receiver<u8>,
        mpsc::Receiver<(u32, Vec<u8>)>,
    ) {
        let (states, state_rx) = mpsc::channel(4);
        let (packets, packet_rx) = mpsc::channel(8);
        let mut media = MediaEngine::default();
        media.register_default_codecs().unwrap();
        let pc = PeerConnectionBuilder::new()
            .with_handler(Arc::new(Handler { states, packets }))
            .with_media_engine(media)
            .with_runtime(default_runtime().unwrap())
            .with_udp_addrs(vec!["127.0.0.1:0".to_owned()])
            .build()
            .await
            .unwrap();
        (Arc::new(pc), state_rx, packet_rx)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_format_traverses_rtc_as_pcmu_with_correct_timestamps() {
        tokio::time::timeout(Duration::from_secs(12), async {
            let (a, mut a_state, _) = peer().await;
            let (b, mut b_state, mut received) = peer().await;
            let audio = PcmuTrack::new("capture", "test-mic", 0x19785501).unwrap();
            let sender = a.add_track(audio.track.clone()).await.unwrap();
            a.set_local_description(a.create_offer(None).await.unwrap())
                .await
                .unwrap();
            assert_eq!(a_state.recv().await, Some(0));
            b.set_remote_description(a.local_description().await.unwrap())
                .await
                .unwrap();
            b.set_local_description(b.create_answer(None).await.unwrap())
                .await
                .unwrap();
            assert_eq!(b_state.recv().await, Some(0));
            a.set_remote_description(b.local_description().await.unwrap())
                .await
                .unwrap();
            assert_eq!(a_state.recv().await, Some(1));
            assert_eq!(b_state.recv().await, Some(1));
            let pt = sender
                .get_parameters()
                .await
                .unwrap()
                .rtp_parameters
                .codecs
                .into_iter()
                .find(|c| c.rtp_codec.mime_type.eq_ignore_ascii_case("audio/PCMU"))
                .expect("PCMU must be negotiated")
                .payload_type;
            let pcm = (0..800)
                .flat_map(|_| 1250i16.to_le_bytes())
                .cycle()
                .take(3200)
                .collect::<Vec<_>>();
            audio.write_capture(pt, &pcm).await.unwrap();
            let expected = packetize_capture_block(&pcm).unwrap();
            let mut previous = None::<u32>;
            let mut playout = PcmuPlayout::default();
            for payload in expected {
                let (timestamp, data) = received.recv().await.unwrap();
                assert_eq!(data, payload);
                assert!(playout.push(timestamp, &data));
                if let Some(last) = previous {
                    assert_eq!(timestamp.wrapping_sub(last), 160);
                }
                previous = Some(timestamp);
            }
            for _ in 0..5 {
                assert!(
                    playout
                        .tick()
                        .iter()
                        .all(|&value| (i32::from(value) - 1250).abs() <= 32)
                );
            }
            a.close().await.unwrap();
            b.close().await.unwrap();
        })
        .await
        .expect("RTC capture-format loopback timed out");
    }
}
