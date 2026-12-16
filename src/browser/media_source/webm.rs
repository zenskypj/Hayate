//! Timing for single-track WebM MediaSource appends. Only inspect complete
//! clusters. Partial, unsupported, or unrecognized inputs still go to the decoder.
use std::ops::Range;

#[derive(Default)]
pub(super) struct Timeline {
    scale: Option<f64>,
    end: f64,
    recent: std::collections::VecDeque<Range<usize>>,
}

impl Timeline {
    pub(super) fn end(&self) -> f64 {
        self.end
    }

    pub(super) fn duplicate(&self, previous: &[u8], bytes: &[u8]) -> bool {
        self.recent
            .iter()
            .rev()
            .any(|range| range.len() == bytes.len() && previous.get(range.clone()) == Some(bytes))
    }

    pub(super) fn append(&mut self, offset: usize, bytes: &[u8]) {
        if offset == 0 {
            self.scale = time_scale(bytes);
        }
        let Some(scale) = self.scale else { return };
        let Some((start, end)) = cluster_times(bytes) else {
            return;
        };
        // TimeRanges currently represents only the contiguous prefix.
        let start = start as f64 * scale;
        let end = end as f64 * scale;
        if start > self.end + 0.1 || end <= self.end {
            return;
        }
        self.end = end;
        if self.recent.len() >= 64 {
            self.recent.pop_front();
        }
        self.recent.push_back(offset..offset + bytes.len());
    }
}

fn uint(bytes: &[u8]) -> Option<u64> {
    if !(1..=8).contains(&bytes.len()) {
        return None;
    }
    Some(bytes.iter().fold(0, |v, &b| (v << 8) | u64::from(b)))
}

// EBML variable-length integer. Element IDs retain the width marker.
fn vint(bytes: &mut &[u8], id: bool) -> Option<u64> {
    let len = bytes.first()?.leading_zeros() as usize + 1;
    let (head, rest) = bytes.split_at_checked(len)?;
    let value = uint(head)?;
    *bytes = rest;
    Some(if id {
        value
    } else {
        value & ((1u64 << (7 * len)) - 1)
    })
}

fn element<'a>(bytes: &mut &'a [u8]) -> Option<(u64, &'a [u8])> {
    let id = vint(bytes, true)?;
    let size = usize::try_from(vint(bytes, false)?).ok()?;
    let (body, rest) = bytes.split_at_checked(size)?;
    *bytes = rest;
    Some((id, body))
}

fn time_scale(mut bytes: &[u8]) -> Option<f64> {
    if element(&mut bytes)?.0 != 0x1a45dfa3 || vint(&mut bytes, true)? != 0x18538067 {
        return None;
    }
    // The Segment normally extends past the initialization segment.
    vint(&mut bytes, false)?;
    for _ in 0..64 {
        let (tag, mut info) = element(&mut bytes)?;
        if tag == 0x1549a966 {
            for _ in 0..64 {
                if info.is_empty() {
                    return Some(0.001);
                }
                let (tag, data) = element(&mut info)?;
                if tag == 0x2ad7b1 {
                    let scale = uint(data)?;
                    return (1..=1_000_000_000)
                        .contains(&scale)
                        .then_some(scale as f64 / 1e9);
                }
            }
            return None;
        }
    }
    None
}

fn cluster_times(mut bytes: &[u8]) -> Option<(u64, u64)> {
    let (tag, mut cluster) = element(&mut bytes)?;
    if tag != 0x1f43b675 || !bytes.is_empty() {
        return None;
    }
    let mut base = None;
    let mut first = None;
    let mut last = None;
    let mut step = 0;
    for _ in 0..16384 {
        if cluster.is_empty() {
            break;
        }
        let (tag, mut data) = element(&mut cluster)?;
        match tag {
            0xe7 => base = Some(uint(data)?),
            0xa3 => {
                vint(&mut data, false)?;
                let delta = i16::from_be_bytes(data.get(..2)?.try_into().ok()?);
                if data.len() < 4 || data[2] & 6 != 0 {
                    return None;
                }
                let time = base?.checked_add_signed(i64::from(delta))?;
                first.get_or_insert(time);
                if let Some(prev) = last {
                    step = time.checked_sub(prev)?;
                }
                last = Some(time);
            }
            _ => {}
        }
    }
    if !cluster.is_empty() || step == 0 {
        return None;
    }
    Some((first?, last?.checked_add(step)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::media_source::Buffer;

    // Empty EBML header, open segment and Info with default millisecond ticks.
    const INIT: &[u8] = &[
        0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0xff, 0x15, 0x49, 0xa9, 0x66, 0x80,
    ];

    fn cluster(base: u8, delta: u8) -> Vec<u8> {
        vec![
            0x1f, 0x43, 0xb6, 0x75, 0x91, 0xe7, 0x81, base, 0xa3, 0x85, 0x81, 0, 0, 0x80, 1, 0xa3,
            0x85, 0x81, 0, delta, 0x80, 2,
        ]
    }

    #[test]
    fn buffered_tracks_advance_on_append_before_decoding() {
        let mut buffer = Buffer::default();
        for track in 0..2 {
            buffer.tracks[track] = Some(vec![]);
            assert!(buffer.append(track, INIT));
        }
        let video = cluster(0, 40);
        assert!(buffer.append(0, &video));
        assert!(buffer.duplicate(0, &video));
        assert!(!buffer.duplicate(1, &video));
        assert_eq!(buffer.buffered(Some(0)), 0.08);
        assert_eq!(buffer.buffered(None), 0.);
        assert!(buffer.append(1, &cluster(0, 20)));
        assert_eq!(buffer.buffered(None), 0.04);
        assert!(buffer.append(1, &cluster(40, 20)));
        assert_eq!(buffer.buffered(None), 0.08);
        assert_eq!(buffer.decoded, 0.);
        assert!(buffer.append(1, &cluster(240, 20)));
        assert_eq!(buffer.buffered(Some(1)), 0.08);
    }

    #[test]
    fn incomplete_or_invalid_ebml_does_not_extend_ranges() {
        let video = cluster(0, 40);
        for length in 0..video.len() {
            assert!(cluster_times(&video[..length]).is_none());
        }
        for length in 0..INIT.len() {
            assert!(time_scale(&INIT[..length]).is_none());
        }
        assert!(cluster_times(&[0; 20]).is_none());
        assert!(cluster_times(&[0x1f, 0x43, 0xb6, 0x75, 0xff]).is_none());
    }
}
