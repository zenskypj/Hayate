use std::{
    io,
    sync::{
        Arc, Mutex,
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
    video_service::{self, MAX_SOURCE_BYTES},
    video_service::{FRAME_RATE, VideoFrame},
};
use crate::{
    html::{Document, NodeId, forms},
    resources::{RasterImage, argb},
};

const FRAME_DELAY: Duration = Duration::from_micros(1_000_000 / FRAME_RATE as u64);

#[derive(Default)]
pub(super) struct Playback {
    checked_autoplay: bool,
    expand: Option<NodeId>,
    active: Option<Box<Active>>,
}

type CachedSource = Arc<Mutex<Option<(Url, Arc<Vec<u8>>)>>>;

struct SubtitleLoader {
    receiver: Receiver<super::media_captions::Track>,
    stop: Arc<AtomicBool>,
}

impl Drop for SubtitleLoader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct Active {
    node: NodeId,
    frames: Receiver<io::Result<VideoFrame>>,
    cancel: Arc<AtomicBool>,
    frame_index: u64,
    start: f64,
    preview: bool,
    attached: bool,
    cues: Option<SubtitleLoader>,
    source: CachedSource,
    output: Option<mpsc::SyncSender<Vec<i16>>>,
    held: Option<VideoFrame>,
    next_frame: Option<Instant>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Page {
    pub(crate) fn take_media_expand(&mut self) -> Option<NodeId> {
        self.video.expand.take()
    }

    pub(crate) fn file_video_delay(&self) -> Option<Duration> {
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
            if (48.0..=76.0).contains(&bottom)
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
            "c" => self.document.media_control(node, "captions", 0.0),
            "f" => self.video.expand = Some(node),
            _ => return false,
        }
        true
    }

    pub(crate) fn poll_file_video(&mut self, network: &Network) -> Option<NodeId> {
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
        match video
            .held
            .take()
            .map(|frame| Ok(Ok(frame)))
            .unwrap_or_else(|| video.frames.try_recv())
        {
            Ok(Ok(mut frame)) => {
                let time = video.start + video.frame_index as f64 / f64::from(FRAME_RATE);
                if video.frame_index == 0
                    && let Some((url, _)) = video.source.lock().unwrap().as_ref()
                {
                    self.document.set_media_source(node, url.clone());
                }
                let duration = frame.duration;
                let image = if frame.rgba.is_empty() {
                    None
                } else {
                    for pixel in frame.rgba.chunks_exact_mut(4) {
                        pixel.copy_from_slice(&argb(pixel[0], pixel[1], pixel[2], pixel[3]));
                    }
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
                if video.preview {
                    video.preview = false;
                    video.held = Some(frame);
                    video.next_frame = None;
                } else {
                    if !media.muted && media.volume > 0.0 && !frame.pcm.is_empty() {
                        let samples = mix(&frame.pcm, media.volume, media.rate);
                        let output = video.output.get_or_insert_with(crate::audio::media_output);
                        let _ = output.try_send(samples);
                    }
                    video.frame_index += 1;
                    let delay = FRAME_DELAY.div_f64(media.rate);
                    video.next_frame = Some((due + delay).max(now + delay / 2));
                }
                self.document
                    .set_file_video_frame(node, time, duration, image);
                Some(node)
            }
            Err(TryRecvError::Empty) => {
                video.next_frame = Some(now + FRAME_DELAY / 2);
                None
            }
            result @ (Ok(Err(_)) | Err(TryRecvError::Disconnected)) => {
                let count = video.frame_index;
                let start = video.start;
                if count == 0 || matches!(result, Ok(Err(_))) {
                    self.video.active = None;
                    self.document.file_video_playing(node, false);
                    self.document
                        .complete_file_video_start(node, Some("No supported video source"));
                } else if self.document().node(node).attribute("loop").is_some() {
                    self.restart_file_video(network, node, true, 0.0);
                } else {
                    self.video.active = None;
                    self.document
                        .finish_file_video(node, start + count as f64 / f64::from(FRAME_RATE));
                }
                Some(node)
            }
        }
    }

    fn set_file_video(&mut self, network: &Network, node: NodeId, play: bool) {
        if self.document.file_video_uses_stream(node) {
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

    fn restart_file_video(&mut self, network: &Network, node: NodeId, play: bool, start: f64) {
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
        let sources = self.file_video_sources(node);
        if sources.is_empty() {
            self.document.file_video_playing(node, false);
            self.document
                .complete_file_video_start(node, Some("No usable video source"));
            return;
        }
        let audio_only = forms::is_html(self.document().node(node), "audio");
        let cache = Arc::clone(&source);
        let offset = Duration::from_secs_f64(start);
        let network = network.clone();
        let parent = self.url.clone();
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
        let (sender, frames) = mpsc::sync_channel(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let cues = resumed.unwrap_or_else(|| {
            self.document.clear_media_tracks(node);
            let base = document_base(self.document(), &self.url);
            let mut tracks: Vec<_> = self
                .document()
                .dom_children(node)
                .iter()
                .map(|id| self.document().node(*id))
                .filter(|entry| {
                    forms::is_html(entry, "track")
                        && entry.attribute("kind").is_none_or(|k| {
                            k.eq_ignore_ascii_case("captions")
                                || k.eq_ignore_ascii_case("subtitles")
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
            if tracks.is_empty() || audio_only {
                return None;
            }
            let (tx, rx) = mpsc::sync_channel(1);
            let network = network.clone();
            let policy = policy.clone();
            let parent = parent.clone();
            let token = Arc::new(AtomicBool::new(false));
            let stop = token.clone();
            thread::Builder::new()
                .name("hayate-subtitles".into())
                .spawn(move || {
                    for (i, (_, url, name)) in tracks.into_iter().enumerate() {
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        let Some(bytes) = load_source(&network, &parent, url, &policy, &stop)
                        else {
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
        });
        let stop = cancel.clone();
        if thread::Builder::new()
            .name("hayate-video-source".into())
            .spawn(move || {
                let mut error = io::Error::other("No supported video source");
                let cached = cache.lock().unwrap().clone();
                let mut forward = |frame| sender.send(Ok(frame)).is_ok();
                if let Some((_, bytes)) = cached
                    && !bytes.is_empty()
                {
                    if let Err(error) =
                        video_service::stream(&bytes, audio_only, offset, &mut forward)
                    {
                        let _ = sender.send(Err(error));
                    }
                    return;
                }
                for url in sources {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let Some((base, bytes)) =
                        fetch_media(&network, &parent, url.clone(), &policy, &stop)
                    else {
                        continue;
                    };
                    if bytes.starts_with(b"#EXTM3U") {
                        *cache.lock().unwrap() = Some((url, Arc::default()));
                        let mut started = false;
                        let result = super::hls::play(
                            base,
                            bytes,
                            offset,
                            |url| fetch_media(&network, &parent, url, &policy, &stop),
                            |data, seek, duration| {
                                video_service::stream(data, audio_only, seek, &mut |mut frame| {
                                    started = true;
                                    frame.duration = duration;
                                    forward(frame)
                                })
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
                    let bytes = Arc::new(bytes);
                    *cache.lock().unwrap() = Some((url, Arc::clone(&bytes)));
                    match video_service::stream(&bytes, audio_only, offset, &mut forward) {
                        Ok(()) => return,
                        Err(next) => error = next,
                    }
                }
                let _ = sender.send(Err(error));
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
            frames,
            cancel,
            frame_index: 0,
            start,
            source,
            cues,
            attached: self.document().includes_node(Document::ROOT, node),
            preview: !play,
            held: None,
            output: None,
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
            if value
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
            {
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
    fn stereo_rate_and_volume_keep_channels_separate() {
        let samples = [1000, -1000, 2000, -2000, 3000, -3000, 4000, -4000];
        assert_eq!(mix(&samples, 0.5, 2.0), [500, -500, 1500, -1500]);
        assert_eq!(&mix(&samples, 1.0, 0.5)[..4], &[1000, -1000, 1500, -1500]);
        assert_eq!(mix(&samples, 0.0, 1.0), [0; 8]);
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
