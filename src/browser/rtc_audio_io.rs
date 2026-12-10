//! Local end of the voice path. This module never opens an input device.
//! A host-created binding accepts only samples from the same authorized
//! document and microphone track. Checking live permission remains mandatory
//! at the point where the broker supplies the sample.
use super::permissions::{AUDIO_CHUNK, CaptureSample, Kind};
use base64::{Engine, engine::general_purpose::STANDARD};

#[derive(Debug)]
pub(crate) struct BoundCapturePcm {
    identity: (u64, u64, u64, u64),
}

impl BoundCapturePcm {
    pub(crate) fn new(tab: u64, document_version: u64, document: u64, track: u64) -> Self {
        Self {
            identity: (tab, document_version, document, track),
        }
    }

    /// Invoke only with host-owned identity and capture records; never with
    /// identities supplied by page JavaScript. No partial or oversized block
    /// reaches the outgoing PCMU encoder.
    pub(crate) fn take_if_matches(
        &self,
        tab: u64,
        document_version: u64,
        document: u64,
        sample: &CaptureSample,
    ) -> Option<Vec<u8>> {
        if self.identity != (tab, document_version, document, sample.track)
            || sample.kind != Kind::Microphone
            || sample.data.len() != AUDIO_CHUNK.div_ceil(3) * 4
        {
            return None;
        }
        let bytes = STANDARD.decode(sample.data.as_bytes()).ok()?;
        (bytes.len() == AUDIO_CHUNK).then_some(bytes)
    }
}

#[cfg(windows)]
#[path = "rtc_wave_out.rs"]
mod wave_out;
#[cfg(windows)]
pub(crate) use wave_out::WindowsPcmSink;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn microphone_blocks_are_bound_to_tab_worker_document_and_track() {
        let binding = BoundCapturePcm::new(1, 2, 3, 4);
        let pcm = (0..AUDIO_CHUNK).map(|i| i as u8).collect::<Vec<_>>();
        let mut sample = CaptureSample {
            track: 4,
            kind: Kind::Microphone,
            data: STANDARD.encode(&pcm),
        };
        assert_eq!(binding.take_if_matches(1, 2, 3, &sample), Some(pcm));
        for ids in [(0, 2, 3), (1, 9, 3), (1, 2, 8)] {
            assert!(
                binding
                    .take_if_matches(ids.0, ids.1, ids.2, &sample)
                    .is_none()
            );
        }
        sample.track = 9;
        assert!(binding.take_if_matches(1, 2, 3, &sample).is_none());
        sample.track = 4;
        sample.kind = Kind::Camera;
        assert!(binding.take_if_matches(1, 2, 3, &sample).is_none());
        sample.kind = Kind::Microphone;
        for wrong in [
            STANDARD.encode(vec![0; AUDIO_CHUNK - 1]),
            STANDARD.encode(vec![0; AUDIO_CHUNK + 1]),
            "not-base64".repeat(AUDIO_CHUNK),
        ] {
            sample.data = wrong;
            assert!(binding.take_if_matches(1, 2, 3, &sample).is_none());
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
#[path = "rtc_audio_controller.rs"]
pub(crate) mod controller;
