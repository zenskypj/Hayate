use std::{
    io::{self, Read, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use url::Url;

use super::{
    Kind, Load, Network, Page, document_base,
    embed_policy::SourceLists,
    resource_address,
    video_service::{self, Input, MAX_FILE_BYTES, MAX_SOURCE_BYTES, PlaybackOptions},
    video_service::{FRAME_RATE, VideoFrame},
};
use crate::{
    html::{Document, NodeId, forms},
    resources::RasterImage,
};

const FRAME_DELAY: Duration = Duration::from_micros(1_000_000 / FRAME_RATE as u64);

#[derive(Default)]
pub(super) struct Playback {
    checked_autoplay: bool,
    expand: Option<NodeId>,
    active: Option<Box<Active>>,
}

enum Source {
    Bytes(Vec<u8>),
    File(tempfile::NamedTempFile),
    Blob(Arc<[u8]>),
    Playlist,
}
impl Source {
    fn input(&self) -> Option<Input<'_>> {
        match self {
            Self::Bytes(data) => Some(Input::Bytes(data)),
            Self::Blob(data) => Some(Input::Bytes(data)),
            Self::File(file) => Some(Input::File(file)),
            Self::Playlist => None,
        }
    }
}
type CachedSource = Arc<Mutex<Option<(Url, Arc<Source>)>>>;

struct SubtitleLoader {
    receiver: Receiver<super::media_captions::Track>,
    stop: Arc<AtomicBool>,
}

impl Drop for SubtitleLoader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

// Page layout and JavaScript can occupy the UI thread for multiple frames.
// Pace PCM on the decoder thread and retain only the newest image for painting.
struct Presentation {
    playing: bool,
    volume: f64,
    rate: f64,
    latest: Option<(f64, VideoFrame)>,
}

type SharedPresentation = Arc<(Mutex<Presentation>, Condvar)>;

struct PlaybackClock {
    presentation: SharedPresentation,
    position: f64,
    deadline: Option<Instant>,
    output: Option<mpsc::SyncSender<Vec<i16>>>,
}

impl PlaybackClock {
    fn present(&mut self, mut frame: VideoFrame, stop: &AtomicBool) -> bool {
        let (lock, wake) = &*self.presentation;
        let mut state = lock.lock().unwrap();
        let seconds = 1.0 / f64::from(frame.fps);
        let pcm = std::mem::take(&mut frame.pcm);
        let preview = self.deadline.is_none() && !state.playing;
        let mut frame = Some(frame);
        if preview {
            state.latest = Some((self.position, frame.take().unwrap()));
        }
        let mut due = self.deadline.unwrap_or_else(Instant::now);
        loop {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            if !state.playing {
                state = wake.wait(state).unwrap();
                due = Instant::now();
                continue;
            }
            let remaining = due.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            state = wake.wait_timeout(state, remaining).unwrap().0;
        }
        let rate = state.rate;
        let volume = state.volume;
        if let Some(frame) = frame {
            state.latest = Some((self.position, frame));
        }
        drop(state);
        let delay = Duration::from_secs_f64(seconds / rate);
        self.deadline = Some((due + delay).max(Instant::now() + delay / 2));
        self.position += seconds;
        if volume > 0.0 && !pcm.is_empty() {
            let samples = if volume == 1.0 && rate == 1.0 {
                pcm
            } else {
                mix(&pcm, volume, rate)
            };
            let output = self.output.get_or_insert_with(crate::audio::media_output);
            let _ = output.try_send(samples);
        }
        true
    }
}

struct Active {
    node: NodeId,
    failure: Receiver<io::Error>,
    presentation: SharedPresentation,
    cancel: Arc<AtomicBool>,
    frame_index: u64,
    position: f64,
    preview: bool,
    attached: bool,
    cues: Option<SubtitleLoader>,
    source: CachedSource,

    next_frame: Option<Instant>,
}

impl Drop for Active {
    fn drop(&mut self) {
        let _guard = self.presentation.0.lock().unwrap();
        self.cancel.store(true, Ordering::Release);
        self.presentation.1.notify_all();
    }
}

impl Page {
    pub(crate) fn take_media_expand(&mut self) -> Option<NodeId> {
        self.video.expand.take()
    }

    pub fn file_video_delay(&self) -> Option<Duration> {
        if self.document.file_video_pending() {
            return Some(Duration::ZERO);
        }
        let active = self.video.active.as_ref()?;
        active
            .next_frame
            .map(|at| at.saturating_duration_since(Instant::now()))
            .or_else(|| active.cues.as_ref().map(|_| Duration::from_millis(80)))
    }

    pub(crate) fn media_action(
        &mut self,
        node: NodeId,
        key: &str,
        point: Option<(crate::layout::Rect, f64, f64)>,
    ) -> bool {
        let entry = self.document().node(node);
        if !video_service::available()
            || !matches!(entry.name(), Some("audio" | "video"))
            || entry.attribute("controls").is_none()
            || self.document.file_video_uses_stream(node)
        {
            return false;
        }
        let media = self.document().media_state(node);
        let mut action = key;
        if let Some((rect, x, y)) = point {
            let scale = (rect.width / 300.0).min(rect.height / 46.0).min(1.0);
            let right = (rect.right() - x) / scale;
            let bottom = (rect.bottom() - y) / scale;
            if self.preferences.modules.captions
                && (48.0..=76.0).contains(&bottom)
                && right < 128.0
                && !self.document().media_tracks(node).is_empty()
            {
                self.document.media_control(node, "captions", 0.0);
                return true;
            }
            if bottom <= 46.0
                && bottom >= 30.0
                && media.duration.is_finite()
                && media.duration > 0.0
            {
                let fraction =
                    ((x - rect.x - 12.0 * scale) / (rect.width - 24.0 * scale)).clamp(0.0, 1.0);
                self.document
                    .media_control(node, "currentTime", media.duration * fraction);
                return true;
            }
            if bottom < 30.0 {
                action = if right < 30.0 {
                    "f"
                } else if right < 67.0 {
                    "rate"
                } else if right < 126.0 {
                    self.document.media_control(
                        node,
                        "volume",
                        ((121.0 - right) / 49.0).clamp(0.0, 1.0),
                    );
                    self.document.media_control(node, "muted", 0.0);
                    return true;
                } else if right < 154.0 {
                    "m"
                } else {
                    " "
                };
            }
        }
        match action {
            " " | "k" | "Enter" => self.document.toggle_file_video(node),
            "m" => self
                .document
                .media_control(node, "muted", if media.muted { 0.0 } else { 1.0 }),
            "ArrowRight" | "ArrowLeft" => self.document.media_control(
                node,
                "currentTime",
                media.time + if action == "ArrowRight" { 5.0 } else { -5.0 },
            ),
            "ArrowUp" | "ArrowDown" => self.document.media_control(
                node,
                "volume",
                (media.volume + if action == "ArrowUp" { 0.1 } else { -0.1 }).clamp(0.0, 1.0),
            ),
            "rate" => self.document.media_control(
                node,
                "playbackRate",
                [0.5, 0.75, 1.0, 1.25, 1.5, 2.0]
                    .into_iter()
                    .find(|rate| *rate > media.rate)
                    .unwrap_or(0.5),
            ),
            "c" if self.preferences.modules.captions => {
                self.document.media_control(node, "captions", 0.0)
            }
            "f" if self.preferences.modules.fullscreen => self.video.expand = Some(node),
            _ => return false,
        }
        true
    }

    pub fn poll_file_video(&mut self, network: &Network) -> Option<NodeId> {
        if !video_service::available() {
            return None;
        }
        if self
            .video
            .active
            .as_ref()
            .is_some_and(|video| !self.document.owns_file_video(video.node))
        {
            self.video.active = None;
        }
        let checked = std::mem::replace(&mut self.video.checked_autoplay, true);
        let intent = self.document.take_file_video_intent().or_else(|| {
            if checked {
                return None;
            }
            self.document()
                .walk(Document::ROOT)
                .find(|(_, node)| {
                    matches!(node.name(), Some("audio" | "video"))
                        && node.attribute("autoplay").is_some()
                        && node.attribute("muted").is_some()
                })
                .map(|(node, _)| (node, true))
        });
        if !checked && intent.is_none() {
            let preload = self
                .document()
                .walk(Document::ROOT)
                .find(|(_, entry)| {
                    matches!(entry.name(), Some("video" | "audio"))
                        && entry
                            .attribute("preload")
                            .is_some_and(|v| matches!(v, "auto" | "metadata" | ""))
                        && entry.attribute("poster").is_none()
                })
                .map(|(id, _)| id);
            if let Some(node) = preload {
                self.restart_file_video(network, node, false, 0.0);
                return Some(node);
            }
        }
        if let Some((node, play)) = intent {
            self.set_file_video(network, node, play);
            return Some(node);
        }
        if self.video.active.as_ref().is_some_and(|video| {
            video.attached && !self.document().includes_node(Document::ROOT, video.node)
                || self.document.file_video_uses_stream(video.node)
        }) {
            if let Some(video) = self.video.active.take() {
                self.document.file_video_playing(video.node, false);
                self.document.abort_file_video(video.node);
            }
            return None;
        }

        let node = self.video.active.as_ref()?.node;
        let media = self.document().media_state(node);
        let video = self.video.active.as_mut()?;
        if let Some(rx) = &video.cues {
            match rx.receiver.try_recv() {
                Ok(track) => {
                    self.document.add_media_track(node, track);
                    if video.next_frame.is_none() {
                        return Some(node);
                    }
                }
                Err(TryRecvError::Disconnected) => video.cues = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let due = video.next_frame?;
        let now = Instant::now();
        if due > now {
            return None;
        }
        let mut presentation = video.presentation.0.lock().unwrap();
        presentation.volume = if media.muted { 0.0 } else { media.volume };
        presentation.rate = media.rate;
        let latest = presentation.latest.take();
        let status = if latest.is_none() {
            video.failure.try_recv()
        } else {
            Err(TryRecvError::Empty)
        };
        drop(presentation);
        match latest {
            Some((time, mut frame)) => {
                if video.frame_index == 0
                    && let Some((url, _)) = video.source.lock().unwrap().as_ref()
                {
                    self.document.set_media_source(node, url.clone());
                }
                let duration = frame.duration;
                let image = if frame.rgba.is_empty() {
                    None
                } else {
                    Some(Arc::new(RasterImage {
                        width: frame.width,
                        height: frame.height,
                        pixel_width: frame.width,
                        pixel_height: frame.height,
                        pixels: std::mem::take(&mut frame.rgba).into_boxed_slice(),
                        webgl_rgba: None,
                        animation: None,
                    }))
                };
                video.frame_index += 1;
                let seconds = 1.0 / f64::from(frame.fps);
                video.position = time + seconds;
                video.next_frame = (!video.preview)
                    .then(|| now + Duration::from_secs_f64(seconds / media.rate) / 2);
                video.preview = false;
                self.document
                    .set_file_video_frame(node, time, duration, image);
                Some(node)
            }
            None if matches!(status, Err(TryRecvError::Empty)) => {
                video.next_frame = Some(now + FRAME_DELAY / 2);
                None
            }
            None => {
                let count = video.frame_index;
                let end = video.position;
                if count == 0 || status.is_ok() {
                    self.video.active = None;
                    self.document.file_video_playing(node, false);
                    self.document
                        .complete_file_video_start(node, Some("No supported video source"));
                } else if self.document().node(node).attribute("loop").is_some() {
                    self.restart_file_video(network, node, true, 0.0);
                } else {
                    self.video.active = None;
                    self.document.finish_file_video(node, end);
                }
                Some(node)
            }
        }
    }

    fn set_file_video(&mut self, network: &Network, node: NodeId, play: bool) {
        if self.document.file_video_uses_stream(node) {
            return;
        }
        // A page has one decoder. A load or seek on a paused preview
        // cannot preempt another element's playback. An explicit play
        // still switches sources and honors any pending seek.
        if !play
            && self.video.active.as_ref().is_some_and(|active| {
                active.node != node && self.document().media_state(active.node).playing
            })
        {
            self.document.take_media_load(node);
            return;
        }
        let media = self.document().media_state(node);
        if media.seeking {
            let time = if media.duration.is_finite() {
                media
                    .time
                    .min((media.duration - FRAME_DELAY.as_secs_f64()).max(0.0))
            } else {
                media.time
            };
            return self.restart_file_video(network, node, play, time);
        }
        if let Some(video) = &mut self.video.active
            && video.node == node
        {
            if play && video.frame_index != 0 && video.next_frame.is_some() {
                self.document.complete_file_video_start(node, None);
            }
            video.preview = false;
            {
                let mut state = video.presentation.0.lock().unwrap();
                state.playing = play;
                state.volume = if media.muted { 0.0 } else { media.volume };
                state.rate = media.rate;
                video.presentation.1.notify_all();
            }
            video.next_frame = play.then(Instant::now);
            self.document.file_video_playing(node, play);
            if !play {
                self.document.abort_file_video(node);
            }
            return;
        }
        if play || self.document.take_media_load(node) {
            self.restart_file_video(network, node, play, 0.0);
        }
    }

    fn playback_policy(&self) -> SourceLists {
        let mut policy = self.media_sources.clone();
        for (_, entry) in self.document().walk(Document::ROOT) {
            if forms::is_html(entry, "meta")
                && entry
                    .attribute("http-equiv")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("content-security-policy"))
                && let Some(value) = entry.attribute("content")
            {
                policy.add_media_policy(value);
            }
        }
        policy
    }

    fn load_captions(
        &mut self,
        network: &Network,
        node: NodeId,
        policy: &SourceLists,
    ) -> Option<SubtitleLoader> {
        self.document.clear_media_tracks(node);
        if !self.preferences.modules.captions {
            return None;
        }
        let base = document_base(self.document(), &self.url);
        let mut tracks: Vec<_> = self
            .document()
            .dom_children(node)
            .iter()
            .map(|id| self.document().node(*id))
            .filter(|entry| {
                forms::is_html(entry, "track")
                    && entry.attribute("kind").is_none_or(|k| {
                        k.eq_ignore_ascii_case("captions") || k.eq_ignore_ascii_case("subtitles")
                    })
            })
            .filter_map(|entry| {
                let url = super::images::image_address(&base, entry.attribute("src")?.trim())?;
                let label = ["label", "srclang"]
                    .into_iter()
                    .filter_map(|attr| entry.attribute(attr).map(str::trim))
                    .find(|s| !s.is_empty())
                    .unwrap_or("");
                Some((
                    entry.attribute("default").is_some(),
                    url,
                    label.chars().take(12).collect::<String>(),
                ))
            })
            .take(16)
            .collect();
        tracks.sort_by_key(|(default, _, _)| !default);
        if tracks.is_empty() || forms::is_html(self.document().node(node), "audio") {
            return None;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let network = network.clone();
        let policy = policy.clone();
        let parent = self.url.clone();
        let token = Arc::new(AtomicBool::new(false));
        let stop = token.clone();
        thread::Builder::new()
            .name("hayate-subtitles".into())
            .spawn(move || {
                for (i, (_, url, name)) in tracks.into_iter().enumerate() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Some(bytes) = load_source(&network, &parent, url, &policy, &stop) else {
                        continue;
                    };
                    let cues = super::media_captions::parse(&bytes);
                    if cues.is_empty() {
                        continue;
                    }
                    let label = if name.is_empty() {
                        format!("CC · {}", i + 1)
                    } else {
                        format!("CC · {name}")
                    }
                    .into();
                    if tx
                        .send(super::media_captions::Track { label, cues })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(SubtitleLoader {
            receiver: rx,
            stop: token,
        })
    }

    pub(super) fn update_playback(&mut self, network: &Network, old: &super::Settings) -> bool {
        let modules = self.preferences.modules;
        if !modules.fullscreen {
            self.video.expand = None;
        }
        let Some(active) = self.video.active.as_ref() else {
            return false;
        };
        let node = active.node;
        let position = active.position;
        if !self.document.owns_file_video(node) {
            self.video.active = None;
            return false;
        }
        let audio = forms::is_html(self.document().node(node), "audio");
        if (audio && !modules.audio) || (!audio && !modules.video) {
            self.video.active = None;
            self.document.release_file_video(node);
            return true;
        }
        let captions = !audio && modules.captions != old.modules.captions;
        if captions {
            let cues = self.load_captions(network, node, &self.playback_policy());
            self.video.active.as_mut().unwrap().cues = cues;
        }
        if !audio && old.video_acceleration != self.preferences.video_acceleration {
            let play = self.document().media_state(node).playing;
            self.restart_file_video(network, node, play, position);
            return true;
        }
        captions
    }

    fn restart_file_video(&mut self, network: &Network, node: NodeId, play: bool, start: f64) {
        let modules = self.preferences.modules;
        let enabled = if forms::is_html(self.document().node(node), "audio") {
            modules.audio
        } else {
            modules.video
        };
        if !enabled {
            self.document.file_video_playing(node, false);
            self.document
                .complete_file_video_start(node, Some("Media playback disabled"));
            return;
        }
        let sources = self.file_video_sources(node);
        if sources.is_empty() {
            if self.document.owns_file_video(node) {
                self.video.active = None;
                self.document.file_video_playing(node, false);
            }
            self.document
                .complete_file_video_start(node, Some("No usable video source"));
            return;
        }
        let mut source = Arc::new(Mutex::new(None));
        let mut resumed = None;
        if let Some(mut previous) = self.video.active.take() {
            if previous.node == node {
                resumed = Some(previous.cues.take());
                source = Arc::clone(&previous.source);
            } else {
                self.document.file_video_playing(previous.node, false);
                self.document.abort_file_video(previous.node);
            }
        }
        if !self.document().media_state(node).ready {
            self.document.file_video_event(node, "loadstart");
        }
        let audio_only = forms::is_html(self.document().node(node), "audio");
        let options = PlaybackOptions {
            audio_only,
            accelerate: !audio_only && self.preferences.video_acceleration,
        };
        let cache = Arc::clone(&source);
        let offset = Duration::from_secs_f64(start);
        let network = network.clone();
        let parent = self.url.clone();
        let policy = self.playback_policy();
        let (sender, failure) = mpsc::sync_channel(1);
        let media = self.document().media_state(node);
        let presentation = Arc::new((
            Mutex::new(Presentation {
                playing: play,
                volume: if media.muted { 0.0 } else { media.volume },
                rate: media.rate,
                latest: None,
            }),
            Condvar::new(),
        ));
        let mut clock = PlaybackClock {
            presentation: Arc::clone(&presentation),
            position: start,
            deadline: None,
            output: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let cues = resumed.unwrap_or_else(|| self.load_captions(&network, node, &policy));
        // Resolve only URLs registered by this page, before leaving its JS thread.
        let sources: Vec<_> = sources
            .into_iter()
            .filter_map(|url| {
                let mut mse = None;
                let blob = if url.scheme() == "blob" {
                    if !policy.allows(&parent, &url) {
                        return None;
                    }
                    mse = self.document.media_source(&url, node);
                    if mse.is_some() {
                        None
                    } else {
                        Some(self.document.media_blob(&url)?)
                    }
                } else {
                    None
                };
                Some((url, blob, mse))
            })
            .collect();
        let stop = cancel.clone();
        if thread::Builder::new()
            .name("hayate-video-source".into())
            .spawn(move || {
                let mut error = io::Error::other("No supported video source");
                let cached = cache.lock().unwrap().clone();
                let mut forward = |frame| clock.present(frame, &stop);
                if let Some((_, bytes)) = cached
                    && let Some(input) = bytes.input()
                {
                    if let Err(error) = video_service::stream(input, options, offset, &mut forward)
                    {
                        let _ = sender.send(error);
                    }
                    return;
                }
                for (url, blob, mse) in sources {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(mse) = mse {
                        *cache.lock().unwrap() = Some((url, Arc::new(Source::Playlist)));
                        if let Err(e) =
                            super::media_source::play(&mse, options, offset, &stop, &mut forward)
                        {
                            let _ = sender.send(e);
                        }
                        return;
                    }
                    let (base, source) = if let Some(data) = blob {
                        (url.clone(), Source::Blob(data))
                    } else if let Some(input) =
                        fetch_source(&network, &parent, url.clone(), &policy, &stop)
                    {
                        input
                    } else {
                        continue;
                    };
                    if let Source::Bytes(bytes) = &source
                        && bytes.starts_with(b"#EXTM3U")
                    {
                        *cache.lock().unwrap() = Some((url, Arc::new(Source::Playlist)));
                        let mut started = false;
                        let result = super::hls::play(
                            base,
                            bytes.clone(),
                            offset,
                            |url| fetch_media(&network, &parent, url, &policy, &stop),
                            |data, seek, duration| {
                                video_service::stream(
                                    Input::Bytes(data),
                                    options,
                                    seek,
                                    &mut |mut frame| {
                                        started = true;
                                        frame.duration = duration;
                                        forward(frame)
                                    },
                                )
                            },
                            |delay| {
                                let until = Instant::now() + delay;
                                while !stop.load(Ordering::Acquire) {
                                    let left = until.saturating_duration_since(Instant::now());
                                    if left.is_zero() {
                                        return false;
                                    }
                                    thread::sleep(left.min(Duration::from_millis(50)));
                                }
                                true
                            },
                        );
                        match result {
                            Ok(()) => return,
                            Err(next) => error = next,
                        }
                        if started {
                            break;
                        }
                        continue;
                    }
                    let bytes = Arc::new(source);
                    let Some(input) = bytes.input() else {
                        continue;
                    };
                    *cache.lock().unwrap() = Some((url, Arc::clone(&bytes)));
                    match video_service::stream(input, options, offset, &mut forward) {
                        Ok(()) => return,
                        Err(next) => error = next,
                    }
                }
                let _ = sender.send(error);
            })
            .is_err()
        {
            self.document
                .complete_file_video_start(node, Some("Cannot start video decoding"));
            return;
        }
        self.document.file_video_playing(node, play);
        self.video.active = Some(Box::new(Active {
            node,
            failure,
            presentation,
            cancel,
            frame_index: 0,
            position: start,
            source,
            cues,
            attached: self.document().includes_node(Document::ROOT, node),
            preview: !play,

            next_frame: Some(Instant::now()),
        }));
    }

    fn file_video_sources(&self, node: NodeId) -> Vec<Url> {
        let doc = self.document();
        let element = doc.node(node);
        let base = document_base(doc, &self.url);
        let resolve = |value: &str| {
            let value = value.trim();
            if value.is_empty() {
                return None;
            }
            if value.get(..5).is_some_and(|prefix| {
                prefix.eq_ignore_ascii_case("data:") || prefix.eq_ignore_ascii_case("blob:")
            }) {
                return (value.len() <= MAX_SOURCE_BYTES)
                    .then(|| Url::parse(value).ok())
                    .flatten();
            }
            resource_address(&base, value)
        };
        if let Some(src) = element.attribute("src") {
            return resolve(src).into_iter().collect();
        }
        doc.dom_children(node)
            .iter()
            .filter_map(|&id| {
                let child = doc.node(id);
                if !forms::is_html(child, "source") {
                    return None;
                }
                resolve(child.attribute("src")?)
            })
            .take(5)
            .collect()
    }
}

fn mix(samples: &[i16], volume: f64, rate: f64) -> Vec<i16> {
    let frames = samples.len() / 2;
    let count = (frames as f64 / rate).round() as usize;
    let mut result = Vec::with_capacity(count * 2);
    for n in 0..count {
        let position = n as f64 * rate;
        let i = (position as usize).min(frames - 1);
        let next = (i + 1).min(frames - 1);
        for channel in 0..2 {
            let a = f64::from(samples[2 * i + channel]);
            let b = f64::from(samples[2 * next + channel]);
            result.push(((a + (b - a) * position.fract()) * volume).round() as i16);
        }
    }
    result
}

// Fetch through the same redirect, media-src and CORS checks as HLS segments.
// Files that outgrow the memory window stay seekable for the life of the element.
fn fetch_source(
    network: &Network,
    parent: &Url,
    url: Url,
    policy: &SourceLists,
    cancel: &AtomicBool,
) -> Option<(Url, Source)> {
    if url.scheme() == "data" {
        return fetch_media(network, parent, url, policy, cancel)
            .map(|(u, b)| (u, Source::Bytes(b)));
    }
    if !policy.allows(parent, &url) {
        return None;
    }
    let mut load = Load::new(network, cancel, Some(parent.clone()), false);
    load.media_sources = Some(policy);
    let mut opened = load
        .open(
            url,
            Kind::Video,
            parent.scheme() == "https",
            None,
            false,
            None,
        )
        .ok()?;
    if !(200..300).contains(&opened.status) {
        return None;
    }
    let source = buffer_source(opened.body.body_mut().as_reader(), cancel, MAX_FILE_BYTES).ok()?;
    Some((opened.url, source))
}

const MEMORY_WINDOW: usize = 8 * 1024 * 1024;

fn buffer_source(mut reader: impl Read, cancel: &AtomicBool, limit: u64) -> io::Result<Source> {
    let mut data = Vec::new();
    let mut file: Option<tempfile::NamedTempFile> = None;
    let mut chunk = vec![0; 128 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        if total > MEMORY_WINDOW as u64 && file.is_none() {
            let mut temp = tempfile::Builder::new()
                .prefix("hayate-media-")
                .rand_bytes(24)
                .tempfile()?;
            temp.write_all(&data)?;
            data = Vec::new();
            file = Some(temp);
        }
        if let Some(temp) = &mut file {
            temp.write_all(&chunk[..n])?;
        } else {
            data.extend_from_slice(&chunk[..n]);
        }
    }
    Ok(match file {
        Some(file) => Source::File(file),
        None => Source::Bytes(data),
    })
}

fn load_source(
    network: &Network,
    parent: &Url,
    url: Url,
    policy: &SourceLists,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    fetch_media(network, parent, url, policy, cancel).map(|(_, bytes)| bytes)
}

fn fetch_media(
    network: &Network,
    parent: &Url,
    url: Url,
    policy: &SourceLists,
    cancel: &AtomicBool,
) -> Option<(Url, Vec<u8>)> {
    if !policy.allows(parent, &url) {
        return None;
    }
    if url.scheme() == "data" {
        if url.as_str().len() > MAX_SOURCE_BYTES {
            return None;
        }
        let source = data_url::DataUrl::process(url.as_str()).ok()?;
        let (bytes, _) = source.decode_to_vec().ok()?;
        return (bytes.len() <= MAX_SOURCE_BYTES).then_some((url, bytes));
    }
    let mut load = Load::new(network, cancel, Some(parent.clone()), false);
    load.media_sources = Some(policy);
    let response = load
        .fetch(url, Kind::Video, parent.scheme() == "https")
        .ok()?;
    (200..300)
        .contains(&response.status)
        .then_some((response.url, response.data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_advances_without_layout_and_stops_on_cancellation() {
        let presentation = Arc::new((
            Mutex::new(Presentation {
                playing: true,
                rate: 1.0,
                volume: 0.0,
                latest: None,
            }),
            Condvar::new(),
        ));
        let mut clock = PlaybackClock {
            presentation: presentation.clone(),
            position: 1.0,
            deadline: None,
            output: None,
        };
        let stop = AtomicBool::new(false);
        let frame = |byte| VideoFrame {
            width: 1,
            height: 1,
            rgba: vec![byte; 4],
            pcm: vec![],
            duration: 2.0,
            fps: 60,
        };
        for byte in 1..=4 {
            assert!(clock.present(frame(byte), &stop));
        }
        let (time, newest) = presentation.0.lock().unwrap().latest.take().unwrap();
        assert!((time - 1.05).abs() < 1e-6);
        assert_eq!(newest.rgba, [4; 4]);
        stop.store(true, Ordering::Release);
        assert!(!clock.present(frame(5), &stop));
        assert!(presentation.0.lock().unwrap().latest.is_none());
    }

    #[test]
    fn stereo_rate_and_volume_keep_channels_separate() {
        let samples = [1000, -1000, 2000, -2000, 3000, -3000, 4000, -4000];
        assert_eq!(mix(&samples, 0.5, 2.0), [500, -500, 1500, -1500]);
        assert_eq!(&mix(&samples, 1.0, 0.5)[..4], &[1000, -1000, 1500, -1500]);
        assert_eq!(mix(&samples, 0.0, 1.0), [0; 8]);
    }

    #[test]
    fn media_file_spills_to_disk_and_removes_partial_files() {
        let stop = AtomicBool::new(false);
        let length = MEMORY_WINDOW as u64 + 17;
        let input = || io::repeat(0x55).take(length);
        let Source::File(file) = buffer_source(input(), &stop, length).unwrap() else {
            panic!()
        };
        assert_eq!(file.as_file().metadata().unwrap().len(), length);
        let path = file.path().to_owned();
        drop(file);
        assert!(!path.exists());
        assert_eq!(
            buffer_source(input(), &stop, length - 1)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::FileTooLarge
        );
        stop.store(true, Ordering::Release);
        assert_eq!(
            buffer_source(input(), &stop, length).err().unwrap().kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn video_object_urls_respect_revocation() {
        let mut page = Network::default()
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts().evaluate(r#"document.body.innerHTML='<video id="v"></video>'; var u = URL.createObjectURL(new Blob(["abc"])); document.querySelector("video").src=u;"#).unwrap();
        let node = page.document().element_by_id("v").unwrap();
        let url = page.file_video_sources(node).pop().unwrap();
        assert_eq!(&*page.document.media_blob(&url).unwrap(), b"abc");
        page.scripts().evaluate("URL.revokeObjectURL(u)").unwrap();
        assert!(page.document.media_blob(&url).is_none());
    }

    #[test]
    fn live_disable_stops_only_the_matching_decoder_and_preserves_input() {
        let network = Network::default();
        let mut page = Page::internal(
            Url::parse("https://example.org/").unwrap(),
            "<input id='draft'><video id='v'></video>".into(),
        );
        page.scripts()
            .evaluate("document.getElementById('draft').value='unsent'")
            .unwrap();
        let node = page.document().element_by_id("v").unwrap();
        page.document.file_video_playing(node, true);
        let cancel = Arc::new(AtomicBool::new(false));
        page.video.active = Some(Box::new(Active {
            node,
            failure: mpsc::channel().1,
            presentation: Arc::new((
                Mutex::new(Presentation {
                    playing: true,
                    volume: 1.0,
                    rate: 1.0,
                    latest: None,
                }),
                Condvar::new(),
            )),
            cancel: cancel.clone(),
            frame_index: 0,
            position: 1.0,
            preview: false,
            attached: true,
            cues: None,
            source: Default::default(),
            next_frame: None,
        }));
        let mut settings = (*page.preferences).clone();
        settings.modules.audio = false;
        settings.modules.video = true;
        page.apply_preferences(&network, &Arc::new(settings.clone()));
        assert!(!cancel.load(Ordering::Acquire));
        settings.modules.video = false;
        assert!(page.apply_preferences(&network, &Arc::new(settings)));
        assert!(cancel.load(Ordering::Acquire));
        assert!(!page.document.owns_file_video(node));
        assert!(page.video.active.is_none());
        page.scripts()
            .evaluate("if(document.getElementById('draft').value!=='unsent')throw Error('input')")
            .unwrap();
    }

    #[test]
    fn captions_cycle_languages_and_off_without_changing_playback() {
        use crate::browser::media_captions::{Track, parse};
        let mut page = Network::default()
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts()
            .evaluate(r#"document.body.innerHTML = '<video id="v" controls></video>'"#)
            .unwrap();
        let node = page.document().element_by_id("v").unwrap();
        for text in ["日本語", "English"] {
            page.document.add_media_track(
                node,
                Track {
                    label: text.into(),
                    cues: parse(format!("WEBVTT\n\n00:00.000 --> 00:05.000\n{text}").as_bytes()),
                },
            );
        }
        for expected in [Some("日本語"), Some("English"), None, Some("日本語")] {
            let doc = page.document();
            assert_eq!(doc.media_caption(node).as_deref(), expected);
            assert_eq!(
                doc.track_label(node).as_deref(),
                expected.or(Some("CC · OFF"))
            );
            assert_eq!(doc.media_state(node).time, 0.);
            page.document.media_control(node, "captions", 0.);
        }
        page.document.clear_media_tracks(node);
        assert!(page.document().track_label(node).is_none());
    }

    #[test]
    fn video_sources_respect_src_precedence_and_media_policy() {
        let network = Network::default();
        let cancel = AtomicBool::new(false);
        let mut page = network
            .load(Url::parse("hayate:home").unwrap(), &cancel)
            .unwrap();
        page.scripts().evaluate(r#"
            document.body.innerHTML = '<video id="v"><source src="file:///private"><source src="https://example.test/test.webm"></video>';
            var clip = document.querySelector("video");
        "#).unwrap();
        let node = page.document().element_by_id("v").unwrap();
        let sources = page.file_video_sources(node);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].as_str(), "https://example.test/test.webm");
        page.scripts().evaluate("clip.src = '  '").unwrap();
        assert!(page.file_video_sources(node).is_empty());
        page.scripts()
            .evaluate("clip.src = 'data:video/webm;base64,AQID'")
            .unwrap();
        let sources = page.file_video_sources(node);
        assert_eq!(sources.len(), 1);
        let mut policy = SourceLists::default();
        policy.add_media_policy("default-src 'none'; media-src data:");
        let load = |policy: &SourceLists| {
            load_source(&network, &page.url, sources[0].clone(), policy, &cancel)
        };
        assert_eq!(load(&policy), Some(vec![1, 2, 3]));
        policy.add_media_policy("media-src 'none'");
        assert_eq!(load(&policy), None);
    }
}
