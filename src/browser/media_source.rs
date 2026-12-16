//! Page-owned MediaSource input. The decoder reads immutable snapshots without
//! holding a lock while waiting for playback, networking, or another append.
mod webm;

use super::video_service::{self, Input, PlaybackOptions, VideoFrame};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(crate) const LIMIT: usize = 128 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Buffer {
    pub(crate) tracks: [Option<Vec<u8>>; 2],
    pub(crate) kids: [Option<[u8; 16]>; 2],
    pub(crate) keys: [Option<[u8; 16]>; 2],
    pub(crate) ended: bool,
    pub(crate) closed: bool,
    pub(crate) duration: Option<f64>,
    pub(crate) generation: u64,
    pub(crate) decoded: f64,
    timelines: [webm::Timeline; 2],
}
pub(crate) type Shared = Arc<Mutex<Buffer>>;

impl Buffer {
    pub(crate) fn reset_timeline(&mut self, track: usize) {
        self.timelines[track] = Default::default();
    }

    pub(crate) fn buffered(&self, track: Option<usize>) -> f64 {
        if let Some(track) = track {
            return self.decoded.max(self.timelines[track].end());
        }
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is_some())
            .map(|(i, _)| self.buffered(Some(i)))
            .reduce(f64::min)
            .unwrap_or(self.decoded)
    }

    pub(crate) fn duplicate(&self, track: usize, bytes: &[u8]) -> bool {
        self.tracks[track]
            .as_deref()
            .is_some_and(|prev| self.timelines[track].duplicate(prev, bytes))
    }

    pub(crate) fn append(&mut self, track: usize, bytes: &[u8]) -> bool {
        let Some(buffer) = self.tracks[track].as_mut() else {
            return false;
        };
        if buffer.try_reserve(bytes.len()).is_err() {
            return false;
        }
        self.timelines[track].append(buffer.len(), bytes);
        buffer.extend_from_slice(bytes);
        if std::env::var_os("KAZE_TRACE").is_some() {
            eprintln!(
                "KAZE_MSE range track={track} end={:.3}",
                self.timelines[track].end()
            );
        }
        true
    }

    pub(crate) fn size(&self) -> usize {
        self.tracks.iter().flatten().map(Vec::len).sum()
    }
}

pub(super) fn play(
    source: &Shared,
    options: PlaybackOptions,
    offset: Duration,
    stop: &AtomicBool,
    send: &mut dyn FnMut(VideoFrame) -> bool,
) -> io::Result<()> {
    let mut position = offset.as_secs_f64();
    let mut last = None;
    let mut produced = false;
    let mut waiting_for_track = false;
    while !stop.load(Ordering::Acquire) {
        let (mut video, mut audio, keys, ended, duration) = {
            let state = source.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            if (0..2).any(|i| state.kids[i].is_some() && state.keys[i].is_none()) {
                drop(state);
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            let ready = state.size() > 0 && state.tracks.iter().flatten().all(|t| !t.is_empty());
            if (last == Some(state.generation) && !(state.ended && waiting_for_track)) || !ready {
                if state.ended {
                    return if produced {
                        Ok(())
                    } else {
                        Err(io::Error::other("no decodable MSE frames"))
                    };
                }
                drop(state);
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            last = Some(state.generation);
            (
                state.tracks[0].clone(),
                state.tracks[1].clone(),
                state.keys,
                state.ended,
                state.duration,
            )
        };
        let mut incomplete = false;
        for (track, key) in [&mut video, &mut audio].into_iter().zip(keys) {
            if let (Some(bytes), Some(key)) = (track, key)
                && super::clear_key::decrypt(bytes, key).is_none()
            {
                if ended {
                    return Err(io::Error::other("unsupported CENC sample table"));
                }
                incomplete = true;
            }
        }
        if incomplete {
            continue;
        }
        let mut options = options;
        let input = match (&video, &audio) {
            (Some(v), Some(a)) if !options.audio_only => Input::Tracks(v, a),
            (_, Some(a)) => {
                options.audio_only = true;
                options.accelerate = false;
                Input::Bytes(a)
            }
            (Some(v), None) => Input::Bytes(v),
            _ => continue,
        };
        let mut cancelled = false;
        waiting_for_track = false;
        let result = video_service::stream(
            input,
            options,
            Duration::from_secs_f64(position),
            &mut |mut frame| {
                // Appends for separate tracks can arrive out of order. Do not
                // advance the shared clock past the shorter snapshot.
                if !ended
                    && matches!(input, Input::Tracks(_, _))
                    && (frame.rgba.is_empty() || frame.pcm.is_empty())
                {
                    waiting_for_track = true;
                    return false;
                }
                if let Some(seconds) = duration {
                    frame.duration = seconds;
                } else if !ended {
                    frame.duration = 0.0;
                }
                position += 1.0 / f64::from(frame.fps);
                // Expose progress while the decoder is still streaming a long snapshot.
                {
                    let mut state = source.lock().unwrap();
                    state.decoded = state.decoded.max(position);
                }
                produced = true;
                cancelled = stop.load(Ordering::Acquire) || !send(frame);
                !cancelled
            },
        );
        if cancelled {
            return Ok(());
        }
        let mut state = source.lock().unwrap();
        state.decoded = state.decoded.max(position);
        if ended {
            return result;
        }
        // An initialization segment or an incomplete fragment can yield no
        // samples. Sleep until appendBuffer supplies the following bytes.
    }
    Ok(())
}
