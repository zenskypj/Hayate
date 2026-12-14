//! Decode only bytes fetched by the page loader. Never hand a URL to the OS.
use super::{FRAME_RATE, MAX_SOURCE_BYTES, SAMPLES, VideoFrame};
use std::{collections::VecDeque, io, sync::mpsc::SyncSender, time::Duration};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, StructuredStorage::*},
            Variant::VT_I8,
        },
        UI::Shell::SHCreateMemStream,
    },
    core::{Error, GUID, Result},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const TICKS: i64 = 10_000_000;

pub(crate) fn available() -> bool {
    true
}

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub(crate) fn stream(
    source: &[u8],
    audio_only: bool,
    offset: Duration,
    sender: &SyncSender<io::Result<VideoFrame>>,
) -> io::Result<()> {
    if source.is_empty() || source.len() > MAX_SOURCE_BYTES {
        return Err(io::Error::other("invalid media length"));
    }
    decode(source, audio_only, offset, sender).map_err(io::Error::other)
}

fn configure(reader: &IMFSourceReader, index: u32) -> Result<()> {
    unsafe {
        let ty = MFCreateMediaType()?;
        if index == VIDEO {
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        } else {
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            // Request the decoder's native PCM rate. Some source readers
            // cannot insert a sample-rate converter when setting the type.
            ty.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        }
        reader.SetCurrentMediaType(index, None, &ty)?;
        reader.SetStreamSelection(index, true)
    }
}

fn sample(reader: &IMFSourceReader, index: u32) -> Result<Option<(i64, i64, Vec<u8>)>> {
    unsafe {
        for _ in 0..128 {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(
                index,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            let Some(sample) = sample else { continue };
            let duration = sample.GetSampleDuration().unwrap_or(0);
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            // The contiguous buffer is valid only while locked.
            let data = if !ptr.is_null() && (1..=64 * 1024 * 1024).contains(&len) {
                Some(std::slice::from_raw_parts(ptr, len as usize).to_vec())
            } else {
                None
            };
            buffer.Unlock()?;
            return Ok(Some((time, duration, data.ok_or_else(Error::empty)?)));
        }
        Err(Error::empty())
    }
}

fn rgb(reader: &IMFSourceReader, bytes: &[u8], frame: &mut VideoFrame) -> Result<()> {
    let ty = unsafe { reader.GetCurrentMediaType(VIDEO)? };
    let size = unsafe { ty.GetUINT64(&MF_MT_FRAME_SIZE)? };
    let (w, h) = ((size >> 32) as usize, size as u32 as usize);
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || w * h * 4 > bytes.len() {
        return Err(Error::empty());
    }
    let stride = unsafe { ty.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        .map(|s| s as i32)
        .unwrap_or(-((w * 4) as i32));
    let pitch = stride.unsigned_abs() as usize;
    if pitch < w * 4 || pitch * h > bytes.len() {
        return Err(Error::empty());
    }
    let scale = (960.0 / w as f64).min(540.0 / h as f64).min(1.0);
    frame.width = (w as f64 * scale).round().max(1.0) as u32;
    frame.height = (h as f64 * scale).round().max(1.0) as u32;
    frame
        .rgba
        .reserve((frame.width * frame.height * 4) as usize);
    for y in 0..frame.height as usize {
        let row = y * h / frame.height as usize;
        let start = if stride < 0 { h - 1 - row } else { row } * pitch;
        for x in 0..frame.width as usize {
            let i = start + (x * w / frame.width as usize) * 4;
            frame
                .rgba
                .extend_from_slice(&[bytes[i + 2], bytes[i + 1], bytes[i], 255]);
        }
    }
    Ok(())
}

fn decode(
    source: &[u8],
    audio_only: bool,
    offset: Duration,
    sender: &SyncSender<io::Result<VideoFrame>>,
) -> Result<()> {
    // One MTA and one synchronous source reader per decoder thread.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            CoUninitialize();
            return Err(error);
        }
        let _runtime = Runtime;
        let memory = SHCreateMemStream(Some(source)).ok_or_else(Error::empty)?;
        let stream = MFCreateMFByteStreamOnStream(&memory)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(Error::empty)?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromByteStream(&stream, &attributes)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        let mut video = !audio_only && configure(&reader, VIDEO).is_ok();
        let format = configure(&reader, AUDIO)
            .and_then(|_| reader.GetCurrentMediaType(AUDIO))
            .and_then(|ty| {
                Ok((
                    ty.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
                    ty.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?,
                    ty.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)?,
                ))
            })
            .ok();
        let (rate, channels, bits) = format.unwrap_or_default();
        let mut audio =
            (8000..=192000).contains(&rate) && (1..=8).contains(&channels) && bits == 16;
        if !audio {
            let _ = reader.SetStreamSelection(AUDIO, false);
        }
        let mut phase = 0u32;
        if !video && !audio {
            return Err(Error::empty());
        }
        let duration = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .map(|mut value| {
                let ticks = PropVariantToUInt64(&value).unwrap_or(0);
                let _ = PropVariantClear(&mut value);
                ticks as f64 / TICKS as f64
            })
            .unwrap_or(0.0);
        let start = (offset.as_secs_f64() * TICKS as f64) as i64;
        if start > 0 {
            let mut position = PROPVARIANT::default();
            position.Anonymous.Anonymous = std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_I8,
                Anonymous: PROPVARIANT_0_0_0 { hVal: start },
                ..Default::default()
            });
            reader.SetCurrentPosition(&GUID::zeroed(), &position)?;
        }
        let mut pcm = VecDeque::new();
        let mut image = None;
        let mut until = 0;
        for index in 0i64.. {
            let now = start + index * TICKS / i64::from(FRAME_RATE);
            let mut frame = VideoFrame {
                duration,
                ..Default::default()
            };
            while video && now >= until {
                let Some((time, len, data)) = sample(&reader, VIDEO)? else {
                    video = false;
                    image = None;
                    break;
                };
                until = time.saturating_add(if len > 0 {
                    len
                } else {
                    TICKS / i64::from(FRAME_RATE)
                });
                image = Some(data);
            }
            if let Some(ref bytes) = image {
                rgb(&reader, bytes, &mut frame)?;
            }
            while audio && pcm.len() < SAMPLES {
                let Some((time, _, data)) = sample(&reader, AUDIO)? else {
                    audio = false;
                    break;
                };
                let skip = (start.saturating_sub(time).clamp(0, TICKS * 60) * i64::from(rate)
                    / TICKS) as usize;
                if data.len() > 2_000_000 {
                    return Err(Error::empty());
                }
                for pair in data.chunks_exact(channels as usize * 2).skip(skip) {
                    let left = i16::from_le_bytes([pair[0], pair[1]]);
                    let right = if channels > 1 {
                        i16::from_le_bytes([pair[2], pair[3]])
                    } else {
                        left
                    };
                    phase += 48000;
                    while phase >= rate {
                        pcm.extend([left, right]);
                        phase -= rate;
                    }
                }
            }
            frame.pcm = pcm.drain(..pcm.len().min(SAMPLES)).collect();
            if frame.rgba.is_empty() && frame.pcm.is_empty() {
                return if index == 0 {
                    Err(Error::empty())
                } else {
                    Ok(())
                };
            }
            if sender.send(Ok(frame)).is_err() {
                break;
            }
        }
        Ok(())
    }
}
