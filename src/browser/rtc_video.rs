//! H.264 send adapter for an already-authorized fixed-size camera track.
//! Device access and lifetime stay with the parent capture owner.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use rtc::{
    media::Sample,
    rtp::{Packet, codec::h264::H264Packet, packetizer::Depacketizer},
    rtp_transceiver::{
        PayloadType,
        rtp_sender::{RTCRtpCodec, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind},
    },
};
use webrtc::media_stream::{MediaStreamTrack, track_local::static_sample::TrackLocalStaticSample};

use super::permissions::VIDEO_RATE;

pub(crate) const MAX_H264_ACCESS_UNIT: usize = 512 * 1024;
const FRAME_DURATION: Duration = Duration::from_nanos(1_000_000_000 / VIDEO_RATE as u64);
const MAX_FRAME_GAP: Duration = Duration::from_secs(1);

pub(crate) struct H264CameraTrack {
    pub(crate) track: Arc<TrackLocalStaticSample>,
    ssrc: u32,
    started: Instant,
    last_time: Option<u64>,
}

fn has_annex_b_prefix(bytes: &[u8]) -> bool {
    (4..=MAX_H264_ACCESS_UNIT).contains(&bytes.len())
        && if let Some(nal) = bytes.strip_prefix(&[0, 0, 0, 1]) {
            nal.first()
        } else {
            bytes.strip_prefix(&[0, 0, 1]).and_then(|nal| nal.first())
        }
        .is_some_and(|header| header & 0x80 == 0 && (1..=23).contains(&(header & 31)))
}

fn time_delta(previous: Option<u64>, current: u64) -> Option<Duration> {
    match previous {
        None => Some(FRAME_DURATION),
        Some(last) if current > last => {
            Some(Duration::from_nanos((current - last).saturating_mul(100)).min(MAX_FRAME_GAP))
        }
        _ => None,
    }
}

impl H264CameraTrack {
    pub(crate) fn new(stream_id: &str, track_id: &str, ssrc: u32) -> webrtc::error::Result<Self> {
        let started = Instant::now();
        let track = TrackLocalStaticSample::new(
            started,
            MediaStreamTrack::new(
                stream_id.into(),
                track_id.into(),
                String::new(),
                RtpCodecKind::Video,
                vec![RTCRtpEncodingParameters {
                    rtp_coding_parameters: RTCRtpCodingParameters {
                        ssrc: Some(ssrc),
                        ..Default::default()
                    },
                    codec: RTCRtpCodec {
                        mime_type: "video/H264".into(),
                        clock_rate: 90_000,
                        channels: 0,
                        sdp_fmtp_line:
                            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f"
                                .into(),
                        rtcp_feedback: Vec::new(),
                    },
                    ..Default::default()
                }],
            ),
        )?;
        Ok(Self {
            track: Arc::new(track),
            ssrc,
            started,
            last_time: None,
        })
    }

    /// Accept a single bounded Annex-B access unit from the authorized codec worker.
    /// The owner supplies the negotiated H.264 payload type, not one from page script.
    pub(crate) async fn write_encoded(
        &mut self,
        payload_type: PayloadType,
        time_100ns: i64,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        if !has_annex_b_prefix(&bytes) {
            return Err("invalid H.264 access unit".into());
        }
        let time = u64::try_from(time_100ns).map_err(|_| "invalid camera frame time")?;
        let duration = time_delta(self.last_time, time).ok_or("non-monotonic camera frame")?;
        let elapsed = Duration::from_nanos(time.saturating_mul(100));
        let produced = self
            .started
            .checked_add(elapsed)
            .ok_or("invalid camera frame time")?;
        self.track
            .sample_writer(self.ssrc, payload_type)
            .write_sample(&Sample {
                data: bytes.into(),
                duration,
                ..Sample::new(produced)
            })
            .await
            .map_err(|error| error.to_string())?;
        self.last_time = Some(time);
        Ok(())
    }
}

const MAX_RTP_FRAGMENT: usize = 1500;
const MAX_RTP_PACKETS: usize = 512;

/// Reassembles ordered H.264 packets for one already-negotiated remote track.
/// One incomplete picture is retained. A gap drops that picture rather than
/// passing a partial fragment or an unbounded queue to the decoder.
#[derive(Default)]
pub(crate) struct H264Reassembly {
    timestamp: Option<u32>,
    next_seq: Option<u16>,
    last_done: Option<u32>,
    fragments: usize,
    dropped: bool,
    fragment_open: bool,
    depacketizer: H264Packet,
    bytes: Vec<u8>,
}

impl H264Reassembly {
    pub(crate) fn push(&mut self, packet: &Packet) -> Option<(u32, Vec<u8>)> {
        let ts = packet.header.timestamp;
        if self.timestamp != Some(ts) {
            if self
                .last_done
                .is_some_and(|old| ts.wrapping_sub(old) == 0 || ts.wrapping_sub(old) >= (1 << 31))
            {
                return None;
            }
            self.timestamp = Some(ts);
            self.next_seq = None;
            self.fragments = 0;
            self.dropped = false;
            self.fragment_open = false;
            self.depacketizer = H264Packet::default();
            self.bytes.clear();
        }
        if self.last_done == Some(ts) {
            return None;
        }

        let payload = &packet.payload;
        let seq = packet.header.sequence_number;
        if self.next_seq.is_some_and(|next| next != seq)
            || payload.len() < 2
            || payload.len() > MAX_RTP_FRAGMENT
            || self.fragments >= MAX_RTP_PACKETS
            || payload[0] & 0x80 != 0
        {
            self.dropped = true;
        }
        self.next_seq = Some(seq.wrapping_add(1));

        if !self.dropped {
            self.fragments += 1;
            let kind = payload[0] & 31;
            if kind == 28 {
                let start = payload[1] & 0x80 != 0;
                let end = payload[1] & 0x40 != 0;
                let fragmented_kind = payload[1] & 31;
                if payload.len() < 3
                    || !(1..=23).contains(&fragmented_kind)
                    || start == self.fragment_open
                    || (start && end)
                {
                    self.dropped = true;
                }
                self.fragment_open = !end;
            } else if self.fragment_open {
                self.dropped = true;
            }
            if !self.dropped {
                match self.depacketizer.depacketize(payload) {
                    Ok(bytes) if self.bytes.len() + bytes.len() <= MAX_H264_ACCESS_UNIT => {
                        self.bytes.extend_from_slice(&bytes)
                    }
                    _ => self.dropped = true,
                }
            }
        }
        if !packet.header.marker {
            return None;
        }
        self.last_done = Some(ts);
        if self.dropped || self.fragment_open || !has_annex_b_prefix(&self.bytes) {
            self.bytes.clear();
            None
        } else {
            Some((ts, std::mem::take(&mut self.bytes)))
        }
    }
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod native {
    use std::{io, time::Instant};

    use base64::{Engine, engine::general_purpose::STANDARD};

    use crate::browser::permissions::{CaptureSample, Kind, VIDEO_HEIGHT, VIDEO_WIDTH};
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use crate::browser::rtc_linux_codec::{
        LinuxCodec as Codec, LinuxCodecFrame as CodecFrame, LinuxCodecMode as CodecMode,
    };
    #[cfg(windows)]
    use crate::sandbox::{
        WindowsCodec as Codec, WindowsCodecFrame as CodecFrame, WindowsCodecMode as CodecMode,
    };

    use super::{FRAME_DURATION, H264Reassembly, Packet};

    const RGB_BYTES: usize = (VIDEO_WIDTH as usize) * (VIDEO_HEIGHT as usize) * 3;

    pub(crate) struct CameraEncoder {
        bound: (u64, u64, u64, u64),
        worker: Codec,
        started: Instant,
        last_submit: Option<Instant>,
    }

    impl CameraEncoder {
        /// Parent opens this only after resolving the live camera grant.
        pub(crate) fn new(tab: u64, worker: u64, doc: u64, track: u64) -> io::Result<Self> {
            Ok(Self {
                bound: (tab, worker, doc, track),
                worker: Codec::start(CodecMode::Encode)?,
                started: Instant::now(),
                last_submit: None,
            })
        }

        pub(crate) fn offer(
            &mut self,
            tab: u64,
            version: u64,
            doc: u64,
            sample: &CaptureSample,
        ) -> io::Result<bool> {
            if self.bound != (tab, version, doc, sample.track)
                || sample.kind != Kind::Camera
                || sample.data.len() != RGB_BYTES.div_ceil(3) * 4
            {
                return Ok(false);
            }
            let now = Instant::now();
            if self
                .last_submit
                .is_some_and(|last| now - last < FRAME_DURATION / 2)
            {
                return Ok(false);
            }
            let Ok(bytes) = STANDARD.decode(sample.data.as_bytes()) else {
                return Ok(false);
            };
            if bytes.len() != RGB_BYTES {
                return Ok(false);
            }
            let time_100ns =
                i64::try_from((now - self.started).as_nanos() / 100).map_err(io::Error::other)?;
            match self.worker.try_write(CodecFrame { time_100ns, bytes }) {
                Ok(()) => {
                    self.last_submit = Some(now);
                    Ok(true)
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
                Err(error) => Err(error),
            }
        }

        pub(crate) fn try_read(&self) -> io::Result<Option<CodecFrame>> {
            self.worker.try_read()
        }
    }

    pub(crate) struct RemoteVideo {
        worker: Codec,
        reassembly: H264Reassembly,
        last_timestamp: Option<u32>,
        ticks: u64,
    }

    impl RemoteVideo {
        /// Open only for an attached remote video track with a live document.
        pub(crate) fn new() -> io::Result<Self> {
            Ok(Self {
                worker: Codec::start(CodecMode::Decode)?,
                reassembly: H264Reassembly::default(),
                last_timestamp: None,
                ticks: 0,
            })
        }

        pub(crate) fn offer(&mut self, packet: &Packet) -> io::Result<bool> {
            let Some((stamp, bytes)) = self.reassembly.push(packet) else {
                return Ok(false);
            };
            if let Some(last) = self.last_timestamp.replace(stamp) {
                self.ticks = self
                    .ticks
                    .saturating_add(u64::from(stamp.wrapping_sub(last)));
            }
            let time_100ns = i64::try_from(u128::from(self.ticks) * 10_000_000 / 90_000)
                .map_err(io::Error::other)?;
            match self.worker.try_write(CodecFrame { time_100ns, bytes }) {
                Ok(()) => Ok(true),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
                Err(error) => Err(error),
            }
        }

        pub(crate) fn try_read(&self) -> io::Result<Option<CodecFrame>> {
            self.worker.try_read()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_track_only_accepts_bounded_annex_b() {
        assert!(has_annex_b_prefix(&[0, 0, 0, 1, 0x67, 1]));
        assert!(has_annex_b_prefix(&[0, 0, 1, 0x65, 1]));
        assert!(!has_annex_b_prefix(&[0, 0, 0, 1]));
        assert!(!has_annex_b_prefix(&[0, 0, 1, 0xE7, 1]));
        assert!(!has_annex_b_prefix(&[0, 0, 1, 0x78, 1]));
        assert!(!has_annex_b_prefix(&[0, 0, 0, 2, 0x65, 1]));
        let mut too_large = vec![0; MAX_H264_ACCESS_UNIT + 1];
        too_large[2..4].copy_from_slice(&[1, 0x65]);
        assert!(!has_annex_b_prefix(&too_large));
    }

    #[test]
    fn camera_track_preserves_clock_gap_with_a_bound() {
        assert_eq!(time_delta(None, 0), Some(Duration::from_millis(125)));
        assert_eq!(
            time_delta(Some(0), 1_250_000),
            Some(Duration::from_millis(125))
        );
        assert_eq!(
            time_delta(Some(1_250_000), 3_750_000),
            Some(Duration::from_millis(250))
        );
        assert_eq!(
            time_delta(Some(100), u64::MAX),
            Some(Duration::from_secs(1))
        );
        assert_eq!(time_delta(Some(100), 100), None);
        assert_eq!(time_delta(Some(101), 100), None);
    }

    fn pkt(time: u32, seq: u16, marker: bool, bytes: &[u8]) -> Packet {
        Packet {
            header: rtc::rtp::Header {
                version: 2,
                timestamp: time,
                sequence_number: seq,
                marker,
                ..Default::default()
            },
            payload: bytes.to_vec().into(),
        }
    }

    #[test]
    fn reassembly_delivers_complete_fragmented_access_units_across_wrap() {
        let mut h = H264Reassembly::default();
        let ts = u32::MAX - 10;
        assert!(
            h.push(&pkt(ts, u16::MAX, false, &[0x7c, 0x85, 1]))
                .is_none()
        );
        assert_eq!(
            h.push(&pkt(ts, 0, true, &[0x7c, 0x45, 2])).unwrap(),
            (ts, vec![0, 0, 0, 1, 0x65, 1, 2])
        );
        assert!(h.push(&pkt(ts, 0, true, &[0x65, 3, 4])).is_none());
        assert_eq!(
            h.push(&pkt(15, 1, true, &[0x65, 3, 4])).unwrap(),
            (15, vec![0, 0, 0, 1, 0x65, 3, 4])
        );
    }

    #[test]
    fn reassembly_discards_gaps_oversize_and_incomplete_fragments() {
        let mut h = H264Reassembly::default();
        assert!(h.push(&pkt(1, 0, false, &[0x7c, 0x85, 1])).is_none());
        assert!(h.push(&pkt(1, 2, true, &[0x7c, 0x45, 2])).is_none());
        assert!(h.push(&pkt(2, 3, true, &[0x7c, 0x85, 3])).is_none());
        assert!(
            h.push(&pkt(3, 4, true, &[0x65; MAX_RTP_FRAGMENT + 1]))
                .is_none()
        );
        assert!(h.push(&pkt(4, 5, true, &[0x65, 4, 5])).is_some());
    }
}
