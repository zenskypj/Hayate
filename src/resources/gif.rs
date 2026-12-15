use std::{
    borrow::Cow,
    io::{self, Cursor, Write},
    sync::Arc,
    time::{Duration, Instant},
};

use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};

use super::{IMAGE_PIXELS, RasterImage, argb, pixel_bytes};

const FRAME_HEADER: usize = size_of::<u64>() + size_of::<u32>();
const FRAME_METADATA_PIXELS: usize = (size_of::<u64>() + size_of::<Box<[u8]>>()) / 4;
pub(super) const PACKET_HEADER: usize = size_of::<u32>() * 2 + size_of::<u64>();

#[derive(Debug)]
pub(crate) struct Animation {
    started: Instant,
    // A missing loop limit means the GIF repeats indefinitely.
    cycles: Option<u32>,
    ends: Vec<u64>,
    frame_bytes: usize,
    // A frame shorter than frame_bytes holds lossless DEFLATE data. Only
    // frames actually used by a paint operation are expanded.
    later_pixels: Vec<Box<[u8]>>,
}

impl Animation {
    pub(super) fn frame_count(&self) -> usize {
        self.ends.len()
    }

    pub(super) fn frame(&self, time: Instant) -> (usize, Option<Instant>) {
        let cycle_length = *self.ends.last().unwrap();
        let elapsed = time.saturating_duration_since(self.started).as_millis() as u64;
        let cycle = elapsed / cycle_length;
        if self.cycles.is_some_and(|cycles| cycle >= u64::from(cycles)) {
            return (self.ends.len() - 1, None);
        }
        let offset = elapsed % cycle_length;
        let index = self.ends.partition_point(|&end| end <= offset);
        let last_frame = self
            .cycles
            .is_some_and(|cycles| cycle + 1 == u64::from(cycles))
            && index + 1 == self.ends.len();
        let next = (!last_frame)
            .then(|| self.ends[index] - offset)
            .and_then(|delay| {
                self.started
                    .checked_add(Duration::from_millis(elapsed.saturating_add(delay)))
            });
        (index, next)
    }

    pub(super) fn pixels(&self, index: usize) -> Option<Cow<'_, [u8]>> {
        use flate2::{Decompress, FlushDecompress, Status};

        let stored = self.later_pixels.get(index.checked_sub(1)?)?;
        if stored.len() == self.frame_bytes {
            return Some(Cow::Borrowed(stored));
        }
        let mut pixels = vec![0; self.frame_bytes];
        let mut stream = Decompress::new(false);
        let status = stream
            .decompress(stored, &mut pixels, FlushDecompress::Finish)
            .ok()?;
        (status == Status::StreamEnd
            && stream.total_in() == stored.len() as u64
            && stream.total_out() == self.frame_bytes as u64)
            .then_some(Cow::Owned(pixels))
    }

    pub(super) fn write(&self, mut output: impl Write) -> io::Result<()> {
        output.write_all(&self.cycles.unwrap_or(0).to_le_bytes())?;
        output.write_all(&(self.ends.len() as u32).to_le_bytes())?;
        output.write_all(&self.ends[0].to_le_bytes())?;
        for (&end, pixels) in self.ends[1..].iter().zip(&self.later_pixels) {
            output.write_all(&end.to_le_bytes())?;
            output.write_all(&(pixels.len() as u32).to_le_bytes())?;
            output.write_all(pixels)?;
        }
        Ok(())
    }

    pub(super) fn unpack(packet: &[u8], frame_bytes: usize) -> Option<Arc<Self>> {
        let cycles = u32::from_le_bytes(packet.get(..4)?.try_into().ok()?);
        let count = u32::from_le_bytes(packet.get(4..8)?.try_into().ok()?) as usize;
        let first_end = u64::from_le_bytes(packet.get(8..PACKET_HEADER)?.try_into().ok()?);
        let mut frames = packet.get(PACKET_HEADER..)?;
        if !(2..=frames.len() / (FRAME_HEADER + 1) + 1).contains(&count)
            || (frame_bytes / 4 + FRAME_METADATA_PIXELS).checked_mul(count)? > IMAGE_PIXELS
            || first_end == 0
        {
            return None;
        }
        let mut ends = Vec::with_capacity(count);
        ends.push(first_end);
        let mut later_pixels = Vec::with_capacity(count - 1);
        for _ in 1..count {
            let (header, rest) = frames.split_first_chunk::<FRAME_HEADER>()?;
            let end = u64::from_le_bytes(header[..8].try_into().ok()?);
            let length = u32::from_le_bytes(header[8..].try_into().ok()?) as usize;
            if end <= *ends.last()? || !(1..=frame_bytes).contains(&length) {
                return None;
            }
            let (pixels, remaining) = rest.split_at_checked(length)?;
            frames = remaining;
            ends.push(end);
            later_pixels.push(pixels.into());
        }
        if !frames.is_empty() {
            return None;
        }
        Some(Arc::new(Self {
            started: Instant::now(),
            cycles: (cycles > 0).then_some(cycles),
            ends,
            frame_bytes,
            later_pixels,
        }))
    }
}

fn pack_frame(pixels: Vec<u8>) -> Box<[u8]> {
    if pixels.len() >= 1024 {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        if encoder.write_all(&pixels).is_ok()
            && let Ok(packed) = encoder.finish()
            && packed.len() < pixels.len()
        {
            return packed.into_boxed_slice();
        }
    }
    pixels.into_boxed_slice()
}

pub(super) fn decode(input: &[u8]) -> Option<RasterImage> {
    let mut decoder = GifDecoder::new(Cursor::new(input)).ok()?;
    let (width, height) = decoder.dimensions();
    pixel_bytes(width, height)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    decoder.set_limits(limits).ok()?;
    let (count, cycles) = metadata(input).unwrap_or((1, Some(1)));
    // Keep every frame by downsampling the canvas to fit the decoded pixel budget.
    let frame_budget =
        (IMAGE_PIXELS / count).saturating_sub(if count > 1 { FRAME_METADATA_PIXELS } else { 0 });
    if frame_budget == 0 {
        return None;
    }
    let stride = (1..).find(|&step| {
        width.div_ceil(step) as usize * height.div_ceil(step) as usize <= frame_budget
    })?;
    let pixel_width = width.div_ceil(stride);
    let pixel_height = height.div_ceil(stride);
    let frame_bytes = pixel_bytes(pixel_width, pixel_height)?;
    let mut ends = Vec::with_capacity(count);
    let mut frames = Vec::with_capacity(count);
    let mut end = 0;
    for frame in decoder.into_frames().take(count) {
        let frame = frame.ok()?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let delay = numerator.div_ceil(denominator);
        // Match the conventional fallback for missing or one-centisecond delays.
        end += u64::from(if delay < 20 { 100 } else { delay });
        ends.push(end);
        let buffer = frame.into_buffer();
        let mut pixels = Vec::with_capacity(frame_bytes);
        for row in buffer
            .as_raw()
            .chunks_exact(width as usize * 4)
            .step_by(stride as usize)
        {
            for color in row.chunks_exact(4).step_by(stride as usize) {
                pixels.extend_from_slice(&argb(color[0], color[1], color[2], color[3]));
            }
        }
        frames.push(if frames.is_empty() {
            pixels.into_boxed_slice()
        } else {
            pack_frame(pixels)
        });
    }
    if frames.len() != count {
        return None;
    }
    let mut frames = frames.into_iter();
    let pixels = frames.next()?;
    Some(RasterImage {
        width,
        height,
        pixel_width,
        pixel_height,
        pixels,
        webgl_rgba: None,
        animation: (count > 1).then(|| {
            Arc::new(Animation {
                started: Instant::now(),
                cycles,
                ends,
                frame_bytes,
                later_pixels: frames.collect(),
            })
        }),
    })
}

fn metadata(input: &[u8]) -> Option<(usize, Option<u32>)> {
    let mut options = ::gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut decoder = options.read_info(input).ok()?;
    let mut count = 0;
    while decoder.next_frame_info().ok()?.is_some() {
        count += 1;
    }
    let cycles = match decoder.repeat() {
        ::gif::Repeat::Infinite => None,
        ::gif::Repeat::Finite(repeats) => Some(u32::from(repeats) + 1),
    };
    Some((count.max(1), cycles))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::gif::{Encoder, Frame, Repeat};

    #[test]
    fn preserves_frame_delays_and_finite_repeats_in_the_worker_packet() {
        let mut encoded = Vec::new();
        {
            let mut encoder = Encoder::new(&mut encoded, 1, 1, &[255, 0, 0, 0, 0, 255]).unwrap();
            encoder.set_repeat(Repeat::Finite(1)).unwrap();
            let first = Frame {
                width: 1,
                height: 1,
                delay: 5,
                buffer: vec![0].into(),
                ..Frame::default()
            };
            let second = Frame {
                delay: 10,
                buffer: vec![1].into(),
                ..first.clone()
            };
            encoder.write_frame(&first).unwrap();
            encoder.write_frame(&second).unwrap();
        }
        let mut packet = Vec::new();
        super::super::run_image_worker(encoded.as_slice(), &mut packet).unwrap();
        let start = super::super::IMAGE_HEADER;
        assert_eq!(&packet[start..start + 4], &argb(255, 0, 0, 255));
        let animation = Animation::unpack(&packet[start + 4..], 4).unwrap();
        assert_eq!(animation.frame_count(), 2);
        let elapsed = |ms| animation.started + Duration::from_millis(ms);
        assert_eq!(animation.frame(elapsed(49)).0, 0);
        assert_eq!(animation.frame(elapsed(50)).0, 1);
        assert_eq!(
            animation.pixels(1).as_deref(),
            Some(argb(0, 0, 255, 255).as_slice())
        );
        assert_eq!(animation.frame(elapsed(150)).0, 0);
        assert_eq!(animation.frame(elapsed(250)), (1, None));
    }

    #[test]
    fn plays_past_frame_256_after_worker_packet_round_trip() {
        let count = 7_000;
        let delay = u16::MAX;
        let delay_ms = u64::from(delay) * 10;
        let mut encoded = Vec::new();
        {
            let mut encoder = Encoder::new(&mut encoded, 1, 1, &[255, 0, 0, 0, 0, 255]).unwrap();
            encoder.set_repeat(Repeat::Infinite).unwrap();
            for index in 0..count {
                encoder
                    .write_frame(&Frame {
                        width: 1,
                        height: 1,
                        delay,
                        buffer: vec![(index % 2) as u8].into(),
                        ..Frame::default()
                    })
                    .unwrap();
            }
        }
        let mut packet = Vec::new();
        super::super::run_image_worker(encoded.as_slice(), &mut packet).unwrap();
        let animation = Animation::unpack(&packet[super::super::IMAGE_HEADER + 4..], 4).unwrap();
        assert_eq!(animation.frame_count(), count);
        assert_eq!(
            animation
                .frame(animation.started + Duration::from_millis((count as u64 - 1) * delay_ms))
                .0,
            count - 1
        );
        assert_eq!(
            animation.pixels(count - 1).as_deref(),
            Some(argb(0, 0, 255, 255).as_slice())
        );
        assert_eq!(
            animation
                .frame(animation.started + Duration::from_millis(count as u64 * delay_ms))
                .0,
            0
        );
    }

    #[test]
    fn compressed_frames_round_trip_and_invalid_lengths_are_rejected() {
        let pixels = argb(0, 0, 255, 255).repeat(512);
        let stored = pack_frame(pixels.clone());
        assert!(stored.len() < pixels.len());
        let animation = Animation {
            started: Instant::now(),
            cycles: None,
            ends: vec![50, 150],
            frame_bytes: pixels.len(),
            later_pixels: vec![stored],
        };
        let mut packet = Vec::new();
        animation.write(&mut packet).unwrap();
        let unpacked = Animation::unpack(&packet, pixels.len()).unwrap();
        assert_eq!(unpacked.pixels(1).as_deref(), Some(pixels.as_slice()));
        assert!(Animation::unpack(&packet[..packet.len() - 1], pixels.len()).is_none());
        // The renderer must check the decompressed length before passing a
        // frame to Cairo, even if the worker sent a valid compressed stream.
        let truncated = Animation::unpack(&packet, pixels.len() - 4).unwrap();
        assert!(truncated.pixels(1).is_none());
    }
}
