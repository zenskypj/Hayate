//! One tightly packed ARGB32 rectangle relative to an acknowledged snapshot.
//! Compare final pixels (including alpha), never infer damage from DOM bounds.
use super::{Tile, invalid, tile_size};
use crate::raster::{Frame, Painted, RasterError};
use std::io::{self, Read, Write};

pub(super) const CACHE_BYTES: usize = 32 * 1024 * 1024;
pub(super) const HEADER: usize = 24;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Damage {
    pub base: u64,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

impl Damage {
    pub(super) fn between(base: u64, old: &Tile, new: &Tile) -> Option<Self> {
        if base == 0
            || old.width != new.width
            || old.height != new.height
            || old.top.to_bits() != new.top.to_bits()
            || old.pixels.len() != new.pixels.len()
            || old.pixels.len() > CACHE_BYTES
        {
            return None;
        }
        let stride = new.width as usize * 4;
        let mut left = stride;
        let mut right = 0;
        let mut top = new.height as usize;
        let mut bottom = 0;
        for (y, (a, b)) in old
            .pixels
            .chunks_exact(stride)
            .zip(new.pixels.chunks_exact(stride))
            .enumerate()
        {
            if a == b {
                continue;
            }
            top = top.min(y);
            bottom = y + 1;
            // Search only outside the current bounds. Compare 64-byte blocks
            // so large uniform margins use memcmp even in debug builds.
            let mut x = 0;
            while x < left {
                let end = (x + 64).min(left);
                if a[x..end] != b[x..end] {
                    while a[x..x + 4] == b[x..x + 4] {
                        x += 4;
                    }
                    left = x;
                    break;
                }
                x = end;
            }
            x = stride;
            while x > right {
                let start = x.saturating_sub(64).max(right);
                if a[start..x] != b[start..x] {
                    while a[x - 4..x] == b[x - 4..x] {
                        x -= 4;
                    }
                    right = x;
                    break;
                }
                x = start;
            }
            if (right - left) * (bottom - top) >= new.pixels.len() / 2 {
                return None;
            }
        }
        if bottom == 0 {
            return Some(Self {
                base,
                ..Self::default()
            });
        }
        Some(Self {
            base,
            x: left / 4,
            y: top,
            width: (right - left) / 4,
            height: bottom - top,
        })
    }

    // Coordinates are logical canvas pixels. Allow a pixel for Cairo's
    // bilinear filter when the viewport starts on a fractional row.
    pub(crate) fn redraw_area(self, offset: f64, viewport_height: i32) -> Option<[i32; 4]> {
        let y = self.y as f64 + offset;
        let start = (y.floor() - 1.0).max(0.0) as i32;
        let end = ((y + self.height as f64).ceil() + 1.0).min(viewport_height as f64) as i32;
        (self.width != 0 && end > start)
            .then(|| [self.x as i32, start, self.width as i32, end - start])
    }

    pub(super) fn read(input: &mut impl Read, sequence: u64) -> io::Result<Self> {
        let mut header = [0; HEADER];
        input.read_exact(&mut header)?;
        let base = u64::from_le_bytes(header[..8].try_into().unwrap());
        if base == 0 || base >= sequence {
            return Err(invalid("invalid viewport base"));
        }
        let field = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()) as usize;
        Ok(Self {
            base,
            x: field(8),
            y: field(12),
            width: field(16),
            height: field(20),
        })
    }

    pub(super) fn size(self, width: i32, height: i32) -> io::Result<usize> {
        let full = tile_size(width, height, 0.0)?;
        if full > CACHE_BYTES
            || self
                .x
                .checked_add(self.width)
                .is_none_or(|x| x > width as usize)
            || self
                .y
                .checked_add(self.height)
                .is_none_or(|y| y > height as usize)
            || ((self.width == 0 || self.height == 0)
                && (self.x | self.y | self.width | self.height) != 0)
        {
            return Err(invalid("invalid viewport damage"));
        }
        // Both dimensions are bounded by the already checked full tile.
        Ok(self.width * self.height * 4)
    }

    fn rows(self, width: i32) -> impl Iterator<Item = std::ops::Range<usize>> {
        (self.y..self.y + self.height).map(move |y| {
            let start = (y * width as usize + self.x) * 4;
            start..start + self.width * 4
        })
    }

    pub(super) fn write(self, output: &mut impl Write, tile: &Tile) -> io::Result<()> {
        self.size(tile.width, tile.height)?;
        output.write_all(&self.base.to_le_bytes())?;
        for n in [self.x, self.y, self.width, self.height] {
            output.write_all(&(n as u32).to_le_bytes())?;
        }
        for row in self.rows(tile.width) {
            output.write_all(&tile.pixels[row])?;
        }
        Ok(())
    }

    pub(crate) fn apply(self, displayed: u64, tile: &mut Tile, patch: &Tile) -> io::Result<()> {
        if self.base != displayed
            || tile.width != patch.width
            || tile.height != patch.height
            || tile.top.to_bits() != patch.top.to_bits()
            || tile_size(tile.width, tile.height, tile.top)? != tile.pixels.len()
            || self.size(tile.width, tile.height)? != patch.pixels.len()
        {
            return Err(invalid("viewport base mismatch"));
        }
        // Only the GTK thread owns this vector. Cairo's temporary surface
        // has been destroyed by the time the draw callback returns.
        if self.width != 0 {
            for (row, bytes) in self
                .rows(tile.width)
                .zip(patch.pixels.chunks_exact(self.width * 4))
            {
                tile.pixels[row].copy_from_slice(bytes);
            }
        }
        Ok(())
    }
}

/// Only the paint thread owns these slots. It takes the writable slot before
/// rasterizing and publishes it after the pipe has finished reading it.
#[derive(Default)]
pub(super) struct PaintCache {
    previous: Option<(super::PaintRequest, Tile)>,
    painted: Option<Painted>,
    spare: Vec<u8>,
}

impl PaintCache {
    /// Paint `request`, reusing the last tile when only animations moved.
    pub(super) fn paint(
        &mut self,
        request: &super::PaintRequest,
        frame: &Frame,
        scale: f64,
    ) -> Result<Tile, RasterError> {
        let mut spare = self.take_buffer(request);
        let painted = self.painted.take();
        let current = frame.painted(painted.as_ref());
        let tile = if let Some((last, old)) = &self.previous
            && let Some(painted) = painted
            && (last.width, last.height, last.zoom, last.dpi)
                == (request.width, request.height, request.zoom, request.dpi)
            && (last.left, last.top) == (request.left, request.top)
            && let Some(tile) =
                frame.repaint_tile(&painted, &current, old, scale, request.left, &mut spare)
        {
            tile
        } else {
            frame.tile_from(
                [request.width, request.height],
                scale,
                [request.left, request.top],
                spare,
                &current,
            )
        }?;
        // Published next, so it describes the previous tile of the next paint.
        self.painted = Some(current);
        Ok(tile)
    }

    pub(super) fn has_buffer(&self, request: &super::PaintRequest) -> bool {
        !self.spare.is_empty()
            && tile_size(request.width, request.height, request.top).ok() == Some(self.spare.len())
    }

    fn take_buffer(&mut self, request: &super::PaintRequest) -> Vec<u8> {
        let spare = std::mem::take(&mut self.spare);
        if tile_size(request.width, request.height, request.top).ok() == Some(spare.len()) {
            spare
        } else {
            Vec::new()
        }
    }

    pub(super) fn compare(&self, request: &super::PaintRequest, tile: &Tile) -> Option<Damage> {
        let (last, old) = self.previous.as_ref()?;
        // The worker already matched the exact layout generation before
        // rasterizing. A reflow within this document can still produce the
        // same final pixels, so compare with the acknowledged display.
        let geometry = |r: &super::PaintRequest| {
            r.expected_layout
                .map(|(version, document, size, zoom, _)| (version, document, size, zoom))
        };
        if request.base != last.sequence
            || last.zoom != request.zoom
            || last.dpi != request.dpi
            || last.left != request.left
            || geometry(last) != geometry(request)
        {
            return None;
        }
        Damage::between(request.base, old, tile)
    }

    pub(super) fn publish(&mut self, request: super::PaintRequest, tile: Tile) {
        self.publish_with_budget(request, tile, CACHE_BYTES);
    }

    fn publish_with_budget(&mut self, request: super::PaintRequest, tile: Tile, budget: usize) {
        let remaining = budget.checked_sub(tile.pixels.capacity());
        self.spare = self
            .previous
            .take()
            .filter(|(_, old)| remaining.is_some_and(|room| old.pixels.capacity() <= room))
            .map_or_else(Vec::new, |(_, old)| old.pixels);
        self.previous = remaining.map(|_| (request, tile));
    }
}

#[test]
fn exhausted_cache_and_changed_generations_fall_back_to_full_frames() {
    let mut cache = PaintCache::default();
    let tile = || Tile {
        width: 7,
        height: 4,
        top: 0.0,
        pixels: vec![0; 112],
    };
    let mut request = super::PaintRequest {
        base: 0,
        sequence: 1,
        width: 7,
        height: 4,
        zoom: 100,
        dpi: 1,
        left: 0.0,
        top: 0.0,
        expected_layout: Some((1, 2, (7, 4), 100, 1)),
    };
    cache.publish_with_budget(request, tile(), 111);
    assert!(cache.previous.is_none());
    assert!(cache.take_buffer(&request).is_empty());
    cache.publish(request, tile());
    request.base = 1;
    request.sequence = 2;
    assert!(cache.compare(&request, &tile()).is_some());
    for stale in [
        super::PaintRequest { dpi: 2, ..request },
        super::PaintRequest {
            left: 3.0,
            ..request
        },
        super::PaintRequest {
            zoom: 125,
            ..request
        },
        super::PaintRequest { base: 0, ..request },
        super::PaintRequest {
            expected_layout: Some((1, 3, (7, 4), 100, 1)),
            ..request
        },
    ] {
        assert!(cache.compare(&stale, &tile()).is_none());
    }
    cache.publish_with_budget(request, tile(), 112);
    assert!(cache.take_buffer(&request).is_empty());
    cache.publish(request, tile());
    let writable = cache.take_buffer(&request);
    assert_eq!(writable.len(), 112);
    assert!(cache.take_buffer(&request).is_empty());
    assert_ne!(
        writable.as_ptr(),
        cache.previous.as_ref().unwrap().1.pixels.as_ptr()
    );
}

#[test]
fn tight_damage_includes_alpha_and_fractional_scroll_filter() {
    let blank = || Tile {
        width: 67,
        height: 12,
        top: 0.0,
        pixels: vec![0; 67 * 12 * 4],
    };
    let old = blank();
    let mut next = blank();
    for (x, y) in [(31, 3), (12, 6), (35, 6), (17, 7)] {
        next.pixels[(y * 67 + x) * 4 + 3] = 255;
    }
    let patch = Damage::between(1, &old, &next).unwrap();
    assert_eq!(
        (patch.x, patch.y, patch.width, patch.height),
        (12, 3, 24, 5)
    );
    assert_eq!(patch.redraw_area(-1.5, 12), Some([12, 0, 24, 8]));
    assert_eq!(patch.redraw_area(6.0, 10), Some([12, 8, 24, 2]));
    assert_eq!(patch.redraw_area(-10.0, 12), None);
    assert_eq!(patch.redraw_area(20.0, 12), None);
}
