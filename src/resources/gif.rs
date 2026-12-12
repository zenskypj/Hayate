use std::{
    io::{self, Cursor, Write},
    sync::Arc,
    time::{Duration, Instant},
};

use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};

use super::{IMAGE_PIXELS, RasterImage, argb, pixel_bytes};

const FRAME_END_BYTES: usize = size_of::<u64>();
pub(super) const PACKET_HEADER: usize = size_of::<u32>() + FRAME_END_BYTES;

#[derive(Debug)]
pub(crate) struct Animation {
    started: Instant,
    // A missing loop limit means the GIF repeats indefinitely.
    cycles: Option<u32>,
    ends: Vec<u64>,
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

    pub(super) fn pixels(&self, index: usize) -> Option<&[u8]> {
        index
            .checked_sub(1)
            .and_then(|index| self.later_pixels.get(index))
            .map(Box::as_ref)
    }

    pub(super) fn write(&self, mut output: impl Write) -> io::Result<()> {
        output.write_all(&self.cycles.unwrap_or(0).to_le_bytes())?;
        output.write_all(&self.ends[0].to_le_bytes())?;
        for (&end, pixels) in self.ends[1..].iter().zip(&self.later_pixels) {
            output.write_all(&end.to_le_bytes())?;
            output.write_all(pixels)?;
        }
        Ok(())
    }

    pub(super) fn unpack(packet: &[u8], frame_bytes: usize) -> Option<Arc<Self>> {
        let cycles = u32::from_le_bytes(packet.get(..4)?.try_into().ok()?);
        let first_end = u64::from_le_bytes(packet.get(4..PACKET_HEADER)?.try_into().ok()?);
        let chunks = packet
            .get(PACKET_HEADER..)?
            .chunks_exact(FRAME_END_BYTES + frame_bytes);
        let count = chunks.len() + 1;
        if count < 2
            || !chunks.remainder().is_empty()
            || (frame_bytes / 4).checked_mul(count)? > IMAGE_PIXELS
            || first_end == 0
        {
            return None;
        }
        let mut ends = vec![first_end];
        let mut later_pixels = Vec::with_capacity(count - 1);
        for frame in chunks {
            let end = u64::from_le_bytes(frame[..FRAME_END_BYTES].try_into().ok()?);
            if end <= *ends.last()? {
                return None;
            }
            ends.push(end);
            later_pixels.push(frame[FRAME_END_BYTES..].into());
        }
        Some(Arc::new(Self {
            started: Instant::now(),
            cycles: (cycles > 0).then_some(cycles),
            ends,
            later_pixels,
        }))
    }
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
    let frame_budget = IMAGE_PIXELS / count;
    if frame_budget == 0 {
        return None;
    }
    let stride = (1..).find(|&step| {
        width.div_ceil(step) as usize * height.div_ceil(step) as usize <= frame_budget
    })?;
    let pixel_width = width.div_ceil(stride);
    let pixel_height = height.div_ceil(stride);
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
        let mut pixels = Vec::with_capacity(pixel_bytes(pixel_width, pixel_height)?);
        for row in buffer
            .as_raw()
            .chunks_exact(width as usize * 4)
            .step_by(stride as usize)
        {
            for color in row.chunks_exact(4).step_by(stride as usize) {
                pixels.extend_from_slice(&argb(color[0], color[1], color[2], color[3]));
            }
        }
        frames.push(pixels.into_boxed_slice());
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
        assert_eq!(animation.pixels(1), Some(argb(0, 0, 255, 255).as_slice()));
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
            animation.pixels(count - 1),
            Some(argb(0, 0, 255, 255).as_slice())
        );
        assert_eq!(
            animation
                .frame(animation.started + Duration::from_millis(count as u64 * delay_ms))
                .0,
            0
        );
    }
}
