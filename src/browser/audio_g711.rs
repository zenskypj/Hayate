//! G.711 PCMU for an RTP voice track (8 kHz, mono, one octet per sample).
//!
//! The capture broker supplies mono 16 kHz PCM. On receive the mixer can
//! schedule the returned samples using the original 8 kHz RTP timestamps.

const BIAS: i32 = 0x84;
pub(crate) const PCMU_FRAME_SAMPLES: usize = 160;
pub(crate) const CAPTURE_BLOCK_BYTES: usize = PCMU_FRAME_SAMPLES * 4 * 5;

fn encode(sample: i16) -> u8 {
    let sample = i32::from(sample);
    let negative = sample < 0;
    let magnitude = sample.abs().min(32635) + BIAS;
    let exponent = magnitude.ilog2().saturating_sub(7);
    let mantissa = ((magnitude >> (exponent + 3)) & 0xf) as u8;
    !((u8::from(negative) << 7) | ((exponent as u8) << 4) | mantissa)
}

fn decode(code: u8) -> i16 {
    let code = !code;
    let magnitude = (((i32::from(code & 0xf) << 3) + BIAS) << ((code >> 4) & 7)) - BIAS;
    if code & 0x80 == 0 {
        magnitude as i16
    } else {
        -(magnitude as i16)
    }
}

/// Downsample one complete 16 kHz little-endian capture block to PCMU.
/// Reject incomplete pairs rather than silently changing the RTP clock.
pub(crate) fn encode_capture(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|pair| {
                let a = i32::from(i16::from_le_bytes([pair[0], pair[1]]));
                let b = i32::from(i16::from_le_bytes([pair[2], pair[3]]));
                encode(((a + b) / 2) as i16)
            })
            .collect(),
    )
}

/// Decode an RTP PCMU payload as mono 8 kHz linear PCM.
pub(crate) fn decode_payload(bytes: &[u8]) -> Vec<i16> {
    bytes.iter().copied().map(decode).collect()
}

/// The native capture IPC delivers 100 ms PCM blocks; send these as five
/// 20 ms RTP samples, so each submitted sample advances an 8 kHz clock by 160.
pub(crate) fn packetize_capture_block(bytes: &[u8]) -> Option<[[u8; PCMU_FRAME_SAMPLES]; 5]> {
    let input: &[u8; CAPTURE_BLOCK_BYTES] = bytes.try_into().ok()?;
    let mut packets = [[0; PCMU_FRAME_SAMPLES]; 5];
    for (input, packet) in input.chunks_exact(PCMU_FRAME_SAMPLES * 4).zip(&mut packets) {
        packet.copy_from_slice(&encode_capture(input)?);
    }
    Some(packets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_standard_pcmu_values_and_bounds_roundtrip_error() {
        assert_eq!(
            decode_payload(&[0xff, 0x7f, 0x80, 0x00]),
            [0, 0, 32124, -32124]
        );
        assert_eq!(encode(0), 0xff);
        for sample in i16::MIN..=i16::MAX {
            assert!((i32::from(sample) - i32::from(decode(encode(sample)))).abs() <= 644);
        }
    }

    #[test]
    fn capture_preserves_clock_and_handles_sample_pairs() {
        let bytes = [0i16, 0, 1000, 1000, 3000, -3000]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(encode_capture(&bytes), Some(vec![0xff, encode(1000), 0xff]));
        assert_eq!(encode_capture(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn captures_packetize_without_drift_or_padding() {
        let mut source = [0; CAPTURE_BLOCK_BYTES];
        let flip = PCMU_FRAME_SAMPLES * 4;
        for value in source[flip..2 * flip].chunks_exact_mut(2) {
            value.copy_from_slice(&1000i16.to_le_bytes());
        }
        let packets = packetize_capture_block(&source).unwrap();
        assert_eq!(packets.len() * PCMU_FRAME_SAMPLES, 800);
        assert_eq!(packets[0], [0xff; PCMU_FRAME_SAMPLES]);
        assert_eq!(packets[1], [encode(1000); PCMU_FRAME_SAMPLES]);
        assert_eq!(packets[2], [0xff; PCMU_FRAME_SAMPLES]);
        assert!(packetize_capture_block(&source[..source.len() - 4]).is_none());
    }
}
