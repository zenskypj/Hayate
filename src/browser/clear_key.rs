//! Temporary Clear Key for single-track ISO BMFF files using CENC (AES-CTR).
//! Only process sample bytes inside mdat. Keys never enter the decoder IPC.
use aes::cipher::{KeyIvInit, StreamCipher};
use std::ops::Range;

fn u32_at(data: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(offset..offset + 4)?.try_into().ok()?) as usize)
}

// Return the payload, excluding the box header.
fn child(data: &[u8], mut range: Range<usize>, tag: &[u8; 4]) -> Option<Range<usize>> {
    for _ in 0..4096 {
        let i = range.start;
        if range.len() < 8 {
            return None;
        }
        let length = u32_at(data, i)?;
        if !(8..=range.len()).contains(&length) {
            return None;
        }
        if &data[i + 4..i + 8] == tag {
            return Some(i + 8..i + length);
        }
        range.start += length;
    }
    None
}

struct Track {
    table: Range<usize>,
    sample: Range<usize>,
    sinf: Range<usize>,
    kid: [u8; 16],
    iv_size: usize,
}
fn track(data: &[u8]) -> Option<Track> {
    let mut table = 0..data.len();
    for name in [b"moov", b"trak", b"mdia", b"minf", b"stbl"] {
        table = child(data, table, name)?;
    }
    let desc = child(data, table.clone(), b"stsd")?;
    let entries = desc.start + 8..desc.end;
    let (sample, skip) = if let Some(video) = child(data, entries.clone(), b"encv") {
        (video, 78)
    } else {
        (child(data, entries, b"enca")?, 28)
    };
    let sinf = child(data, sample.start + skip..sample.end, b"sinf")?;
    let scheme = child(data, sinf.clone(), b"schm")?;
    if data[scheme].get(4..8)? != b"cenc" {
        return None;
    }
    let schi = child(data, sinf.clone(), b"schi")?;
    let enc = &data[child(data, schi, b"tenc")?];
    if enc.len() < 24 || enc[0] != 0 || enc[6] != 1 || !matches!(enc[7], 8 | 16) {
        return None;
    }
    Some(Track {
        table,
        sample,
        sinf,
        kid: enc[8..24].try_into().ok()?,
        iv_size: enc[7] as usize,
    })
}

pub(crate) fn kid(data: &[u8]) -> Option<[u8; 16]> {
    Some(track(data)?.kid)
}

pub(super) fn decrypt(data: &mut [u8], key: [u8; 16]) -> Option<()> {
    let t = track(data)?;
    let media = child(data, 0..data.len(), b"mdat")?;
    let format = child(data, t.sinf.clone(), b"frma")?;
    if format.len() != 4 {
        return None;
    }
    let sizes = child(data, t.table.clone(), b"stsz")?;
    let chunks = child(data, t.table.clone(), b"stco")?;
    let senc = child(data, t.table.clone(), b"senc")?;
    let flags = u32_at(&data[senc.clone()], 0)?;
    let count = u32_at(&data[senc.clone()], 4)?;
    let fixed = u32_at(&data[sizes.clone()], 4)?;
    if !matches!(flags, 0 | 2)
        || count == 0
        || count > 1_000_000
        || count != u32_at(&data[sizes.clone()], 8)?
        || u32_at(&data[chunks.clone()], 4)? != 1
    {
        return None;
    }
    let mut pos = u32_at(&data[chunks], 8)?;
    if pos < media.start {
        return None;
    }
    let mut cursor = senc.start + 8;
    for i in 0..count {
        let len = if fixed == 0 {
            u32_at(&data[sizes.clone()], 12 + i * 4)?
        } else {
            fixed
        };
        let end = pos.checked_add(len)?;
        if end > media.end || cursor + t.iv_size > senc.end {
            return None;
        }
        let mut iv = [0u8; 16];
        iv[..t.iv_size].copy_from_slice(&data[cursor..cursor + t.iv_size]);
        cursor += t.iv_size;
        let mut cipher = ctr::Ctr128BE::<aes::Aes128>::new(&key.into(), &iv.into());
        if flags == 0 {
            cipher.try_apply_keystream(&mut data[pos..end]).ok()?;
        } else {
            let records =
                u16::from_be_bytes(data.get(cursor..cursor + 2)?.try_into().ok()?) as usize;
            cursor += 2;
            if cursor + records * 6 > senc.end {
                return None;
            }
            for _ in 0..records {
                let clear = u16::from_be_bytes(data[cursor..cursor + 2].try_into().ok()?) as usize;
                let encrypted = u32_at(data, cursor + 2)?;
                cursor += 6;
                pos += clear;
                if pos + encrypted > end {
                    return None;
                }
                cipher
                    .try_apply_keystream(&mut data[pos..pos + encrypted])
                    .ok()?;
                pos += encrypted;
            }
            if pos != end {
                return None;
            }
        }
        pos = end;
    }
    data.copy_within(format, t.sample.start - 4);
    for range in [
        Some(t.sinf),
        Some(senc),
        child(data, t.table.clone(), b"saio"),
        child(data, t.table, b"saiz"),
    ]
    .into_iter()
    .flatten()
    {
        data[range.start - 4..range.start].copy_from_slice(b"free");
    }
    Some(())
}
