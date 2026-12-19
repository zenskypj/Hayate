//! Browser-managed capture tracks, video previews and PCM recordings.

use std::{collections::HashMap, sync::Arc};

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::{
    browser::permissions::{
        AUDIO_CHUNK, AUDIO_RATE, CaptureRequest, CaptureSample, Kind, VIDEO_HEIGHT, VIDEO_RATE,
        VIDEO_WIDTH,
    },
    html::NodeId,
    resources::{RasterImage, argb},
};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, dom::ScriptPage,
};

pub(super) const REMOTE_TRACK: u64 = 1 << 63;
const RECORDING_LIMIT: usize = AUDIO_RATE as usize * 2 * 120;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Illegal,
    AllTracks,
    AudioTracks,
    VideoTracks,
    StopTrack,
    TrackSettings,
    Recorder,
    IsTypeSupported,
    Start,
    Stop,
    PlayVideo,
    PauseVideo,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    CanPlayVideoType,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    LoadMedia,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    Audio,
}

#[derive(Debug)]
pub(super) enum Object {
    Stream(Vec<ObjectId>),
    Track {
        capture: u64,
        kind: Kind,
        live: bool,
        display: bool,
    },
    Recorder {
        audio: ObjectId,
        recording: bool,
        samples: Vec<u8>,
    },
}

impl Object {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::Stream(tracks) => tracks.iter().for_each(|&track| mark.object(track)),
            Self::Recorder { audio, .. } => mark.object(*audio),
            Self::Track { .. } => {}
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    stream: Option<ObjectId>,
    track: Option<ObjectId>,
    recorder: Option<ObjectId>,
    captures: HashMap<(u64, Kind), ObjectId>,
    preview: HashMap<NodeId, ObjectId>,
    paused: std::collections::HashSet<NodeId>,
    streams: HashMap<u64, ObjectId>,
    recordings: Vec<ObjectId>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    file_intent: Option<(NodeId, bool)>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    file_load: Option<NodeId>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    file_pending: Option<(NodeId, ObjectId)>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    file_playing: Option<NodeId>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    file_owner: Option<NodeId>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(super) sources: HashMap<NodeId, url::Url>,
}

impl State {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for &id in self
            .stream
            .iter()
            .chain(self.track.iter())
            .chain(self.recorder.iter())
            .chain(self.captures.values())
            .chain(self.preview.values())
            .chain(self.streams.values())
            .chain(&self.recordings)
        {
            mark.object(id);
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if let Some((_, id)) = self.file_pending {
            mark.object(id);
        }
    }
}

impl ScriptPage {
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn file_video_pending(&self) -> bool {
        self.realm.media_capture.file_intent.is_some()
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn owns_file_video(&self, node: NodeId) -> bool {
        self.realm.media_capture.file_owner == Some(node)
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn file_video_event(&mut self, node: NodeId, name: &'static str) {
        self.realm
            .dom
            .as_mut()
            .unwrap()
            .resource_events
            .push_back((node, name));
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn finish_file_video(&mut self, node: NodeId, duration: f64) {
        let state = self.realm.dom.as_mut().unwrap().document.media_mut(node);
        let live = state.duration.is_infinite();
        if !state.duration.is_finite() {
            state.duration = duration;
        }
        state.time = state.duration;
        state.ended = true;
        if live {
            self.file_video_event(node, "durationchange");
        }
        self.file_video_event(node, "timeupdate");
        self.file_video_playing(node, false);
        self.file_video_event(node, "ended");
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn abort_file_video(&mut self, node: NodeId) {
        if self
            .realm
            .media_capture
            .file_pending
            .is_some_and(|(id, _)| id == node)
        {
            self.run_permission_job(|realm| realm.interrupt_file_play());
        }
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn take_media_load(&mut self, node: NodeId) -> bool {
        self.realm.media_capture.file_load.take() == Some(node)
    }
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn take_file_video_intent(&mut self) -> Option<(NodeId, bool)> {
        self.realm.media_capture.file_intent.take()
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn file_video_uses_stream(&self, node: NodeId) -> bool {
        self.realm.media_capture.preview.contains_key(&node)
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn toggle_file_video(&mut self, node: NodeId) {
        let state = &mut self.realm.media_capture;
        state.file_intent = Some((node, state.file_playing != Some(node)));
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn set_media_source(&mut self, node: NodeId, url: url::Url) {
        self.realm.media_capture.sources.insert(node, url);
    }
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn clear_media_tracks(&mut self, node: NodeId) {
        let doc = &mut self.realm.dom.as_mut().unwrap().document;
        doc.media_track = None;
        doc.media_mut(node).caption_index = 0;
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn add_media_track(
        &mut self,
        node: NodeId,
        track: crate::browser::media_captions::Track,
    ) {
        let doc = &mut self.realm.dom.as_mut().unwrap().document;
        let (_, tracks) = doc.media_track.get_or_insert_with(|| (node, Vec::new()));
        tracks.push(Arc::new(track));
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn media_control(&mut self, node: NodeId, name: &str, value: f64) {
        self.run_permission_job(|realm| realm.change_media(node, name, value));
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn release_file_video(&mut self, node: NodeId) {
        self.file_video_playing(node, false);
        self.abort_file_video(node);
        self.clear_media_tracks(node);
        if self.realm.media_capture.file_owner == Some(node) {
            self.realm.media_capture.file_owner = None;
            let doc = &mut self.realm.dom.as_mut().unwrap().document;
            doc.canvas_images.remove(&node);
            doc.media_mut(node).ready = false;
            doc.revision = doc.revision.wrapping_add(1);
        }
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn file_video_playing(&mut self, node: NodeId, playing: bool) {
        let state = &mut self.realm.media_capture;
        let dom = self.realm.dom.as_mut().unwrap();
        if state.file_owner != Some(node) {
            if let Some(previous) = state.file_owner {
                dom.document.canvas_images.remove(&previous);
                let old = dom.document.media_mut(previous);
                old.playing = false;
                old.ready = false;
                dom.document.revision = dom.document.revision.wrapping_add(1);
            }
            state.file_owner = Some(node);
        }
        let media = dom.document.media_mut(node);
        media.playing = playing;
        if playing && state.file_playing != Some(node) {
            let resume = media.ready && !media.seeking;
            media.ended = false;
            state.file_playing = Some(node);
            self.file_video_event(node, "play");
            if resume {
                self.file_video_event(node, "playing");
            }
        } else if !playing && state.file_playing == Some(node) {
            state.file_playing = None;
            self.file_video_event(node, "pause");
        }
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn set_file_video_frame(
        &mut self,
        node: NodeId,
        time: f64,
        duration: f64,
        image: Option<Arc<RasterImage>>,
    ) {
        let dom = self.realm.dom.as_mut().unwrap();
        let media = dom.document.media_mut(node);
        if duration > 0.0 && media.duration != duration {
            media.duration = duration;
            dom.resource_events.push_back((node, "durationchange"));
        }
        let first = !media.ready;
        if first {
            media.ready = true;
            media.failed = false;
            for name in ["loadedmetadata", "loadeddata", "canplay", "canplaythrough"] {
                dom.resource_events.push_back((node, name));
            }
        }
        let seek = media.seeking;
        if media.seeking {
            media.seeking = false;
            dom.resource_events.push_back((node, "timeupdate"));
            dom.resource_events.push_back((node, "seeked"));
        } else if (media.time * 4.0).floor() != (time * 4.0).floor() {
            dom.resource_events.push_back((node, "timeupdate"));
        }
        if (first || seek && self.realm.media_capture.file_pending.is_some()) && media.playing {
            dom.resource_events.push_back((node, "playing"));
        }
        media.time = time;
        if let Some(image) = image {
            dom.document.canvas_images.insert(node, image);
        }
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn complete_file_video_start(&mut self, node: NodeId, error: Option<&'static str>) {
        if error.is_some() {
            let media = self.realm.dom.as_mut().unwrap().document.media_mut(node);
            media.seeking = false;
            media.failed = true;
            self.file_video_event(node, "error");
        }
        if let Some((target, promise)) = self.realm.media_capture.file_pending
            && target == node
        {
            self.run_permission_job(|realm| {
                let value = if let Some(message) = error {
                    realm.dom_exception("NotSupportedError".into(), message.into())?
                } else {
                    Value::Undefined
                };
                realm.media_capture.file_pending = None;
                realm.settle(promise, value, error.is_some());
                Ok(())
            });
        }
    }

    pub(crate) fn receive_capture_sample(&mut self, sample: CaptureSample) -> bool {
        self.realm.capture_sample(sample)
    }

    pub(crate) fn stop_capture_track(&mut self, track: u64, kind: Kind) {
        self.run_permission_job(|realm| {
            if let Some(&id) = realm.media_capture.captures.get(&(track, kind)) {
                realm.end_capture_track(id, false)?;
            }
            Ok(())
        });
    }
}

fn media_error(message: &str) -> Error {
    Error::new(ErrorKind::Type, message)
}

impl Realm {
    pub(super) fn install_capture(&mut self, event_target: ObjectId) {
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        {
            let audio = self.function_builtin("Audio", 1, Native::Capture(Method::Audio));
            self.define_global("Audio", audio);
        }
        for (name, constructor, methods) in [
            (
                "MediaStream",
                Method::Illegal,
                &[
                    ("getTracks", Method::AllTracks, 0),
                    ("getAudioTracks", Method::AudioTracks, 0),
                    ("getVideoTracks", Method::VideoTracks, 0),
                ][..],
            ),
            (
                "MediaStreamTrack",
                Method::Illegal,
                &[
                    ("stop", Method::StopTrack, 0),
                    ("getSettings", Method::TrackSettings, 0),
                ][..],
            ),
            (
                "MediaRecorder",
                Method::Recorder,
                &[("start", Method::Start, 0), ("stop", Method::Stop, 0)][..],
            ),
        ] {
            let prototype = self.builtin(ObjectKind::Ordinary);
            self.objects[prototype.0].prototype = Some(event_target);
            let function = self.function_builtin(
                name,
                if matches!(constructor, Method::Recorder) {
                    1
                } else {
                    0
                },
                Native::Capture(constructor),
            );
            self.link_constructor(function, prototype);
            self.define_global(name, function);
            for &(name, method, length) in methods {
                let method = self.function_builtin(name, length, Native::Capture(method));
                self.install_builtin_method(prototype, name, method);
            }
            match name {
                "MediaStream" => self.media_capture.stream = Some(prototype),
                "MediaStreamTrack" => self.media_capture.track = Some(prototype),
                _ => {
                    self.media_capture.recorder = Some(prototype);
                    let supported = self.function_builtin(
                        "isTypeSupported",
                        1,
                        Native::Capture(Method::IsTypeSupported),
                    );
                    self.install_builtin_method(function, "isTypeSupported", supported);
                }
            }
        }
    }

    pub(super) fn new_capture_stream(
        &mut self,
        capture: u64,
        request: CaptureRequest,
        display: bool,
    ) -> RuntimeResult<Value> {
        let mut tracks = Vec::new();
        for kind in request.kinds() {
            let id = self.object(ObjectKind::Capture(Box::new(Object::Track {
                capture,
                kind,
                live: true,
                display,
            })))?;
            self.objects[id.0].prototype = self.media_capture.track;
            self.media_capture.captures.insert((capture, kind), id);
            let (kind_name, local_label) = match kind {
                Kind::Camera if display => ("video", "Screen"),
                Kind::Camera => ("video", "Camera"),
                _ => ("audio", "Microphone"),
            };
            let label = if capture & REMOTE_TRACK != 0 {
                if kind == Kind::Camera {
                    "Remote video"
                } else {
                    "Remote audio"
                }
            } else {
                local_label
            };
            for (key, value) in [
                ("kind", Value::String(kind_name.into())),
                ("label", Value::String(label.into())),
                (
                    "id",
                    Value::String(format!("{capture}-{kind_name}").as_str().into()),
                ),
                ("readyState", Value::String("live".into())),
                ("enabled", Value::Boolean(true)),
            ] {
                self.set_property(id, key.into(), value)?;
            }
            tracks.push(id);
        }
        if capture & REMOTE_TRACK != 0
            && let Some(&stream) = self.media_capture.streams.get(&capture)
        {
            // A later remote SSRC can replace an ended track while its sibling
            // remains live. Keep at most the two native active track identities;
            // old JS references remain ended, never reused for a new source.
            let active = self
                .media_capture
                .captures
                .iter()
                .filter_map(|((owner, _), id)| (*owner == capture).then_some(*id))
                .collect::<Vec<_>>();
            let ObjectKind::Capture(obj) = &mut self.objects[stream.0].kind else {
                unreachable!()
            };
            let Object::Stream(existing) = obj.as_mut() else {
                unreachable!()
            };
            existing.retain(|id| active.contains(id));
            existing.extend(tracks);
            return Ok(Value::Object(stream));
        }
        let stream = self.object(ObjectKind::Capture(Box::new(Object::Stream(tracks))))?;
        self.objects[stream.0].prototype = self.media_capture.stream;
        self.set_property(
            stream,
            "id".into(),
            Value::String(capture.to_string().as_str().into()),
        )?;
        self.set_property(stream, "active".into(), Value::Boolean(true))?;
        self.media_capture.streams.insert(capture, stream);
        Ok(Value::Object(stream))
    }

    pub(super) fn rtc_remote_track(
        &mut self,
        peer: u32,
        kind: Kind,
    ) -> RuntimeResult<Option<(Value, Value)>> {
        let owner = REMOTE_TRACK | u64::from(peer);
        if self.media_capture.captures.contains_key(&(owner, kind)) {
            return Ok(None);
        }
        let stream = self.new_capture_stream(
            owner,
            CaptureRequest {
                audio: kind == Kind::Microphone,
                video: kind == Kind::Camera,
            },
            false,
        )?;
        let track = self.media_capture.captures[&(owner, kind)];
        Ok(Some((Value::Object(track), stream)))
    }
    fn remote_audio_owner(&self, node: NodeId) -> Option<u32> {
        let stream = *self.media_capture.preview.get(&node)?;
        let track = self.stream_track(Value::Object(stream), Kind::Microphone)?;
        let (
            _,
            Object::Track {
                capture,
                live: true,
                ..
            },
        ) = self.object_capture(Value::Object(track)).ok()?
        else {
            return None;
        };
        (capture & REMOTE_TRACK != 0).then_some(*capture as u32)
    }
    fn object_capture(&self, value: Value) -> Result<(ObjectId, &Object), Error> {
        if let Value::Object(id) = value
            && let ObjectKind::Capture(object) = &self.objects[id.0].kind
        {
            return Ok((id, object));
        }
        Err(media_error("media capture object required"))
    }

    pub(super) fn capture_native(
        &mut self,
        method: Method,
        receiver: Value,
        mut arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let first = if arguments.is_empty() {
            Value::Undefined
        } else {
            arguments.remove(0)
        };
        if matches!(method, Method::Illegal) {
            return Err(media_error("Illegal constructor").into());
        }
        if matches!(method, Method::IsTypeSupported) {
            let mime = self.as_string(first)?.to_string_lossy();
            return Ok(Value::Boolean(
                mime.is_empty() || mime.eq_ignore_ascii_case("audio/wav"),
            ));
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if matches!(method, Method::Audio) {
            if self.dom.is_none() {
                return Err(media_error("Audio requires a document").into());
            }
            let node = self.create_dom_node(
                crate::html::NodeKind::Element {
                    namespace: crate::html::Namespace::Html,
                    name: "audio".into(),
                    attributes: Vec::new(),
                },
                crate::html::Document::ROOT,
            )?;
            if first != Value::Undefined {
                let src = self.as_string(first)?.to_string_lossy();
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .set_attribute(node, "src".into(), Some(src));
            }
            return Ok(Value::Object(self.dom_wrapper(node)?));
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if matches!(method, Method::LoadMedia) {
            let node = self.node_id(&receiver)?;
            let entry = self.dom.as_ref().unwrap().document.node(node);
            if !matches!(entry.name(), Some("video" | "audio")) {
                return Err(media_error("media receiver required").into());
            }
            self.reset_file_video(node);
            // A metadata preload must not replace another element's pending
            // play or pause. This element can still start via play() later.
            if self.media_capture.file_intent.is_some() {
                return Ok(Value::Undefined);
            }
            self.media_capture.file_load = Some(node);
            self.media_capture.file_intent = Some((node, false));
            return Ok(Value::Undefined);
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if matches!(method, Method::CanPlayVideoType) {
            let mime = self.as_string(first)?.to_string_lossy();
            return Ok(Value::String(
                crate::browser::video_service::can_play_type(&mime).into(),
            ));
        }
        if matches!(method, Method::Recorder) {
            let audio = self
                .stream_track(first, Kind::Microphone)
                .ok_or_else(|| media_error("MediaRecorder requires an audio track"))?;
            if matches!(arguments.first(), Some(Value::Object(_))) {
                let mime = self.read_property(&arguments[0], &"mimeType".into())?;
                if !mime.nullish()
                    && !self
                        .as_string(mime)?
                        .to_string_lossy()
                        .eq_ignore_ascii_case("audio/wav")
                {
                    return Err(media_error("only audio/wav recording is supported").into());
                }
            }
            let id = self.object(ObjectKind::Capture(Box::new(Object::Recorder {
                audio,
                recording: false,
                samples: Vec::new(),
            })))?;
            self.objects[id.0].prototype = self.media_capture.recorder;
            self.set_property(id, "state".into(), Value::String("inactive".into()))?;
            self.set_property(id, "mimeType".into(), Value::String("audio/wav".into()))?;
            return Ok(Value::Object(id));
        }

        if matches!(method, Method::PlayVideo | Method::PauseVideo) {
            let Value::Object(receiver) = receiver else {
                return Err(media_error("video receiver required").into());
            };
            let ObjectKind::DomNode(node) = self.objects[receiver.0].kind else {
                return Err(media_error("video receiver required").into());
            };
            let document = &self.dom.as_ref().unwrap().document;
            if !crate::html::forms::is_html(document.node(node), "video")
                && !crate::html::forms::is_html(document.node(node), "audio")
            {
                return Err(media_error("video receiver required").into());
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            if !self.media_capture.preview.contains_key(&node)
                && crate::browser::video_service::available()
            {
                let playing = matches!(method, Method::PlayVideo);
                if !playing
                    && self.media_capture.file_playing != Some(node)
                    && !self
                        .media_capture
                        .file_intent
                        .is_some_and(|(id, _)| id == node)
                {
                    return Ok(Value::Undefined);
                }
                if playing
                    && let Some((id, promise)) = self.media_capture.file_pending
                    && node == id
                {
                    return Ok(Value::Object(promise));
                }
                self.media_capture.file_load = None;
                self.media_capture.file_intent = Some((node, playing));
                self.interrupt_file_play()?;
                if !playing {
                    return Ok(Value::Undefined);
                }
                let promise = self.host_promise()?;
                self.media_capture.file_pending = Some((node, promise));
                return Ok(Value::Object(promise));
            }
            #[cfg(any(target_os = "linux", windows))]
            if let Some(peer) = self.remote_audio_owner(node) {
                if matches!(method, Method::PauseVideo) {
                    self.media_capture.paused.insert(node);
                    let _ = self.rtc_playout_request(peer, false)?;
                    return Ok(Value::Undefined);
                }
                if !self.rtc_trusted_activation()
                    || self
                        .property(&Value::Object(receiver), &"muted".into())
                        .truthy()
                {
                    let p = self.host_promise()?;
                    let error = self.dom_exception(
                        "NotAllowedError".into(),
                        "Remote audio requires an unmuted user-initiated play".into(),
                    )?;
                    self.settle(p, error, true);
                    return Ok(Value::Object(p));
                }
                self.media_capture.paused.remove(&node);
                return self.rtc_playout_request(peer, true);
            }
            if matches!(method, Method::PauseVideo) {
                self.media_capture.paused.insert(node);
                return Ok(Value::Undefined);
            }
            let promise = self.host_promise()?;
            if self.media_capture.preview.contains_key(&node) {
                self.media_capture.paused.remove(&node);
                self.settle(promise, Value::Undefined, false);
            } else {
                let error = self.dom_exception(
                    "NotSupportedError".into(),
                    "No capture stream was attached".into(),
                )?;
                self.settle(promise, error, true);
            }
            return Ok(Value::Object(promise));
        }
        let (id, object) = self.object_capture(receiver)?;
        match (method, object) {
            (
                Method::AllTracks | Method::AudioTracks | Method::VideoTracks,
                Object::Stream(tracks),
            ) => {
                let mut result = Vec::new();
                for &track in tracks {
                    let (_, Object::Track { kind, .. }) =
                        self.object_capture(Value::Object(track))?
                    else {
                        continue;
                    };
                    if matches!(method, Method::AllTracks)
                        || (matches!(method, Method::AudioTracks) && *kind == Kind::Microphone)
                        || (matches!(method, Method::VideoTracks) && *kind == Kind::Camera)
                    {
                        result.push(Value::Object(track));
                    }
                }
                self.array_values(result.into_iter())
            }
            (Method::StopTrack, Object::Track { .. }) => {
                self.end_capture_track(id, true)?;
                Ok(Value::Undefined)
            }
            (Method::TrackSettings, Object::Track { kind, display, .. }) => {
                let display = *display;
                let values = if *kind == Kind::Camera {
                    [
                        ("width", VIDEO_WIDTH),
                        ("height", VIDEO_HEIGHT),
                        ("frameRate", VIDEO_RATE),
                    ]
                    .as_slice()
                } else {
                    [
                        ("sampleRate", AUDIO_RATE),
                        ("channelCount", 1),
                        ("sampleSize", 16),
                    ]
                    .as_slice()
                };
                let settings = self.object(ObjectKind::Ordinary)?;
                if display {
                    self.set_property(
                        settings,
                        "displaySurface".into(),
                        Value::String("monitor".into()),
                    )?;
                }
                for (name, value) in values {
                    self.set_property(settings, (*name).into(), Value::Number(f64::from(*value)))?;
                }
                Ok(Value::Object(settings))
            }
            (
                Method::Start,
                Object::Recorder {
                    audio, recording, ..
                },
            ) => {
                if *recording
                    || self.media_capture.recordings.len() >= 4
                    || !matches!(
                        self.object_capture(Value::Object(*audio))?.1,
                        Object::Track { live: true, .. }
                    )
                {
                    return Err(media_error("recording cannot start").into());
                }
                if !first.nullish() {
                    return Err(media_error("recording timeslice is unavailable").into());
                }
                let ObjectKind::Capture(object) = &mut self.objects[id.0].kind else {
                    unreachable!()
                };
                let Object::Recorder { recording, .. } = object.as_mut() else {
                    unreachable!()
                };
                *recording = true;
                self.media_capture.recordings.push(id);
                self.set_property(id, "state".into(), Value::String("recording".into()))?;
                self.fire_event(id, "start", false, None, &[], true);
                Ok(Value::Undefined)
            }
            (
                Method::Stop,
                Object::Recorder {
                    recording: true, ..
                },
            ) => {
                self.finish_recording(id)?;
                Ok(Value::Undefined)
            }
            _ => Err(media_error("invalid media capture operation").into()),
        }
    }

    fn stream_track(&self, value: Value, requested: Kind) -> Option<ObjectId> {
        let (_, Object::Stream(tracks)) = self.object_capture(value).ok()? else {
            return None;
        };
        tracks.iter().copied().find(|&track| matches!(
            self.object_capture(Value::Object(track)), Ok((_, Object::Track { kind, live:true,.. })) if *kind == requested
        ))
    }

    pub(super) fn capture_video_method(&mut self, play: bool) -> RuntimeResult<Value> {
        let (name, method) = if play {
            ("play", Method::PlayVideo)
        } else {
            ("pause", Method::PauseVideo)
        };
        let method = self.function_builtin(name, 0, Native::Capture(method));
        Ok(Value::Object(method))
    }

    pub(super) fn capture_video_paused(&self, node: NodeId) -> bool {
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if !self.media_capture.preview.contains_key(&node) {
            return self
                .media_capture
                .file_intent
                .filter(|(id, _)| *id == node)
                .map_or(
                    self.media_capture.file_playing != Some(node),
                    |(_, play)| !play,
                );
        }
        !self.media_capture.preview.contains_key(&node) || self.media_capture.paused.contains(&node)
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    fn interrupt_file_play(&mut self) -> RuntimeResult<()> {
        if let Some((_, previous)) = self.media_capture.file_pending.take() {
            let error = self.dom_exception(
                "AbortError".into(),
                "The previous play request was interrupted".into(),
            )?;
            self.settle(previous, error, true);
        }
        Ok(())
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(super) fn reset_file_video(&mut self, node: NodeId) {
        let state = &mut self.media_capture;
        let doc = &mut self.dom.as_mut().unwrap().document;
        if doc.media_track.as_ref().is_some_and(|(id, _)| *id == node) {
            doc.media_track = None;
        }
        state.sources.remove(&node);
        if let Some(old) = doc.media.remove(&node) {
            let media = doc.media_mut(node);
            media.muted = old.muted;
            media.rate = old.rate;
            media.volume = old.volume;
            doc.revision = doc.revision.wrapping_add(1);
        }
        if state.file_owner == Some(node) {
            state.file_owner = None;
            state.file_playing = None;
            let dom = self.dom.as_mut().unwrap();
            dom.resource_events.retain(|(id, _)| *id != node);
            dom.document.canvas_images.remove(&node);
            dom.resource_events.push_back((node, "emptied"));
        }
        if state.file_load == Some(node) {
            state.file_load = None;
        }
        if state.file_intent.is_some_and(|(id, _)| id == node) {
            state.file_intent = None;
        }
        if state.file_pending.is_some_and(|(id, _)| id == node) {
            let _ = self.interrupt_file_play();
        }
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    pub(super) fn change_media(
        &mut self,
        node: NodeId,
        name: &str,
        value: f64,
    ) -> RuntimeResult<()> {
        if !value.is_finite() {
            return Err(media_error("finite media value required").into());
        }
        let dom = self.dom.as_mut().unwrap();
        let count = dom.document.media_tracks(node).len();
        let media = dom.document.media_mut(node);
        let event = match name {
            "currentTime" => {
                if media.duration.is_infinite() {
                    return Ok(());
                }
                media.time = value.clamp(
                    0.0,
                    if media.duration.is_finite() {
                        media.duration
                    } else {
                        f64::from(u32::MAX)
                    },
                );
                media.ended = false;
                let play = self
                    .media_capture
                    .file_intent
                    .filter(|(id, _)| *id == node)
                    .map_or(media.playing, |(_, play)| play);
                self.media_capture.file_intent = Some((node, play));
                if media.seeking {
                    return Ok(());
                }
                media.seeking = true;
                "seeking"
            }
            "captions" => {
                if count == 0 {
                    return Ok(());
                }
                if media.captions && media.caption_index + 1 < count {
                    media.caption_index += 1;
                } else {
                    media.caption_index = 0;
                    media.captions = !media.captions;
                }
                "change"
            }
            "volume" => {
                if !(0.0..=1.0).contains(&value) {
                    return Err(super::Fault::Throw(self.dom_exception(
                        "IndexSizeError".into(),
                        "volume must be between zero and one".into(),
                    )?));
                }
                if media.volume == value {
                    return Ok(());
                }
                media.volume = value;
                "volumechange"
            }
            "muted" => {
                if media.muted == (value != 0.0) {
                    return Ok(());
                }
                media.muted = value != 0.0;
                "volumechange"
            }
            _ => {
                if !(0.25..=4.0).contains(&value) {
                    return Err(super::Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "unsupported playback rate".into(),
                    )?));
                }
                if media.rate == value {
                    return Ok(());
                }
                media.rate = value;
                "ratechange"
            }
        };
        dom.document.revision = dom.document.revision.wrapping_add(1);
        dom.resource_events.push_back((node, event));
        Ok(())
    }

    pub(super) fn get_video_stream(&self, node: NodeId) -> Value {
        self.media_capture
            .preview
            .get(&node)
            .copied()
            .map_or(Value::Null, Value::Object)
    }

    pub(super) fn set_video_stream(&mut self, node: NodeId, value: Value) -> RuntimeResult<()> {
        #[cfg(any(target_os = "linux", windows))]
        if let Some(peer) = self.remote_audio_owner(node) {
            let _ = self.rtc_playout_request(peer, false)?;
        }
        self.media_capture.paused.remove(&node);
        if value.nullish() {
            self.media_capture.preview.remove(&node);
        } else {
            let (id, Object::Stream(_)) = self.object_capture(value)? else {
                return Err(media_error("video srcObject requires a MediaStream").into());
            };
            if self.media_capture.preview.len() >= 8
                && !self.media_capture.preview.contains_key(&node)
            {
                return Err(media_error("video preview limit reached").into());
            }
            self.media_capture.preview.insert(node, id);
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        self.reset_file_video(node);
        let document = &mut self.dom.as_mut().unwrap().document;
        document.canvas_images.remove(&node);
        document.revision = document.revision.wrapping_add(1);
        Ok(())
    }

    fn end_capture_track(&mut self, id: ObjectId, local: bool) -> RuntimeResult<()> {
        let ObjectKind::Capture(object) = &mut self.objects[id.0].kind else {
            return Ok(());
        };
        let Object::Track {
            capture,
            kind,
            live,
            display,
        } = object.as_mut()
        else {
            return Ok(());
        };
        if !std::mem::replace(live, false) {
            return Ok(());
        }
        let (capture, kind) = (*capture, *kind);
        if *display && let Some(stream) = self.media_capture.streams.get(&capture) {
            let doc = &mut self.dom.as_mut().unwrap().document;
            for (&node, source) in &self.media_capture.preview {
                if source == stream && doc.canvas_images.remove(&node).is_some() {
                    doc.revision = doc.revision.wrapping_add(1);
                }
            }
        }
        self.media_capture.captures.remove(&(capture, kind));
        if !self
            .media_capture
            .captures
            .keys()
            .any(|(owner, _)| *owner == capture)
            && let Some(stream) = self.media_capture.streams.remove(&capture)
        {
            self.set_property(stream, "active".into(), Value::Boolean(false))?;
            self.fire_event(stream, "inactive", false, None, &[], true);
        }
        #[cfg(any(target_os = "linux", windows))]
        if capture & REMOTE_TRACK != 0 && kind == Kind::Microphone && self.rtc_peer.handle_active()
        {
            let _ = self.rtc_playout_request(capture as u32, false);
        }
        if local && capture & REMOTE_TRACK == 0 {
            self.stop_device_capture(capture, kind);
        }
        self.set_property(id, "readyState".into(), Value::String("ended".into()))?;
        if !local {
            self.fire_event(id, "ended", false, None, &[], true);
        }
        let recorders = self.media_capture.recordings.clone();
        for recorder in recorders {
            if matches!(self.object_capture(Value::Object(recorder)), Ok((_, Object::Recorder { audio, .. })) if *audio == id)
            {
                self.finish_recording(recorder)?;
            }
        }
        Ok(())
    }

    fn finish_recording(&mut self, id: ObjectId) -> RuntimeResult<()> {
        let ObjectKind::Capture(object) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        let Object::Recorder {
            samples, recording, ..
        } = object.as_mut()
        else {
            unreachable!()
        };
        *recording = false;
        let samples = std::mem::take(samples);
        self.media_capture
            .recordings
            .retain(|&recorder| recorder != id);
        self.set_property(id, "state".into(), Value::String("inactive".into()))?;
        let blob = self.create_blob(wav(samples), "audio/wav".into())?;
        self.fire_event(
            id,
            "dataavailable",
            false,
            None,
            &[("data", Value::Object(blob))],
            true,
        );
        self.fire_event(id, "stop", false, None, &[], true);
        Ok(())
    }

    fn capture_sample(&mut self, sample: CaptureSample) -> bool {
        let Some(&id) = self
            .media_capture
            .captures
            .get(&(sample.track, sample.kind))
        else {
            return false;
        };
        let enabled = self.objects[id.0]
            .properties
            .get(&super::PropertyKey::from("enabled"))
            .is_none_or(Value::truthy);
        let expected = match sample.kind {
            Kind::Camera => (VIDEO_WIDTH * VIDEO_HEIGHT * 3) as usize,
            Kind::Microphone => AUDIO_CHUNK,
            _ => return false,
        };
        if sample.data.len() != expected.div_ceil(3) * 4 {
            return false;
        }
        let Ok(data) = STANDARD.decode(sample.data) else {
            return false;
        };
        if data.len() != expected {
            return false;
        }
        if sample.kind == Kind::Microphone {
            for &recorder in &self.media_capture.recordings {
                if let ObjectKind::Capture(object) = &mut self.objects[recorder.0].kind
                    && let Object::Recorder { audio, samples, .. } = object.as_mut()
                    && *audio == id
                    && samples.len() < RECORDING_LIMIT
                {
                    if enabled {
                        samples.extend_from_slice(&data);
                    } else {
                        samples.resize(samples.len() + AUDIO_CHUNK, 0);
                    }
                }
            }
            return false;
        }
        let nodes = self
            .media_capture
            .preview
            .iter()
            .filter_map(|(&node, &stream)| {
                (!self.media_capture.paused.contains(&node)
                    && self.stream_track(Value::Object(stream), Kind::Camera) == Some(id))
                .then_some(node)
            })
            .collect::<Vec<_>>();
        if nodes.is_empty() {
            return false;
        }
        let Some(mut image) = RasterImage::transparent(VIDEO_WIDTH, VIDEO_HEIGHT) else {
            return false;
        };
        for (source, dest) in data.chunks_exact(3).zip(image.pixels.chunks_exact_mut(4)) {
            let [r, g, b] = if enabled {
                [source[0], source[1], source[2]]
            } else {
                [0; 3]
            };
            dest.copy_from_slice(&argb(r, g, b, 255));
        }
        let image = Arc::new(image);
        let document = &mut self.dom.as_mut().unwrap().document;
        for node in nodes {
            document.canvas_images.insert(node, image.clone());
        }
        document.revision = document.revision.wrapping_add(1);
        true
    }
}

fn wav(samples: Vec<u8>) -> Vec<u8> {
    let mut file = Vec::with_capacity(44 + samples.len());
    let size = samples.len() as u32;
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + size).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&AUDIO_RATE.to_le_bytes());
    file.extend_from_slice(&(AUDIO_RATE * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend(samples);
    file
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::*;
    use crate::browser::permissions::{Operation, Result as Outcome};
    use crate::js::Limits;

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    #[test]
    fn preview_load_preserves_another_elements_pending_play() {
        let mut page = ScriptPage::parse(
            "<video id=main></video><video id=preview></video>",
            Limits::default(),
        );
        let main = page.document().element_by_id("main").unwrap();
        page.toggle_file_video(main);
        page.evaluate("document.getElementById('preview').load()")
            .unwrap();
        assert_eq!(page.take_file_video_intent(), Some((main, true)));
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    #[test]
    fn file_video_events_and_dynamic_source_reset() {
        let mut page = ScriptPage::parse(
            "<video id=v><source></video><audio id=a></audio>",
            Limits::default(),
        );
        page.set_location(&url::Url::parse("https://example.test/clips/").unwrap());
        let node = page.document().element_by_id("v").unwrap();
        page.evaluate(
            r#"
            var video = document.querySelector('video'), events = [];
            var source = document.querySelector('source');
            source.src = 'first.webm';
            video.src = '../movie.mp4';
            for (const name of ['play','loadedmetadata','loadeddata','canplay','playing',
                                'timeupdate','pause','ended','emptied','error']) {
                video.addEventListener(name, e => events.push(e.type));
            }
        "#,
        )
        .unwrap();
        assert_eq!(
            page.evaluate("source.src + ' ' + video.src").unwrap(),
            Value::String(
                "https://example.test/clips/first.webm https://example.test/movie.mp4".into()
            )
        );
        let image = Arc::new(RasterImage::transparent(16, 9).unwrap());
        page.file_video_playing(node, true);
        page.set_file_video_frame(node, 0.0, 0.5, Some(Arc::clone(&image)));
        page.set_file_video_frame(node, 0.25, 0.5, Some(image));
        assert_eq!(page.evaluate("!video.paused && !video.ended && video.currentTime === 0.25 && video.videoWidth === 16").unwrap(), Value::Boolean(true));
        page.finish_file_video(node, 0.5);
        for _ in 0..12 {
            page.poll_timer();
        }
        assert_eq!(
            page.evaluate("events.join(',')").unwrap(),
            Value::String(
                "play,loadedmetadata,loadeddata,canplay,playing,timeupdate,timeupdate,pause,ended"
                    .into()
            )
        );
        assert_eq!(
            page.evaluate("video.ended && video.paused && video.currentTime === 0.5")
                .unwrap(),
            Value::Boolean(true)
        );
        let audio = page.document().element_by_id("a").unwrap();
        page.file_video_playing(audio, true);
        assert_eq!(
            page.evaluate("video.ended && video.paused").unwrap(),
            Value::Boolean(true)
        );
        page.file_video_playing(audio, false);
        page.file_video_playing(node, true);
        page.evaluate("video.src = 'new.webm'").unwrap();
        assert!(!page.owns_file_video(node));
        page.complete_file_video_start(node, Some("Invalid video"));
        for _ in 0..6 {
            page.poll_timer();
        }
        assert_eq!(page.evaluate("!video.ended && video.currentTime === 0 && video.videoWidth === 0 && events.slice(-2).join(',') === 'emptied,error'").unwrap(), Value::Boolean(true));
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    #[test]
    fn audio_controls_reflect_attributes_and_validate_numeric_values() {
        let mut page = ScriptPage::parse("<audio id=a muted controls></audio>", Limits::default());
        page.set_location(&url::Url::parse("https://example.test/page").unwrap());
        assert_eq!(
            page.evaluate(
                r#"
            var a=document.querySelector('audio');
            a.muted && a.defaultMuted && a.controls && a.paused && !a.ended &&
            a.volume===1 && a.playbackRate===1 && a.currentTime===0 && a.readyState===0 &&
            typeof a.play==='function' && typeof a.pause==='function' && typeof a.load==='function'
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            page.evaluate(
                r#"
            var count=0;
            a.loop=true;
            a.volume=0.25;
            a.muted=false;
            a.playbackRate=1.5;
            try { a.volume=2; } catch(e) { if(e.name==='IndexSizeError') count++; }
            try { a.playbackRate=0; } catch(e) { if(e.name==='NotSupportedError') count++; }
            a.currentTime=2;
            count===2 && a.hasAttribute('loop') && a.volume===0.25 && !a.muted && a.defaultMuted &&
            a.playbackRate===1.5 && a.seeking && a.currentTime===2
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            page.evaluate(
                r#"
            var clip=new Audio('music.mp3');
            clip.src==='https://example.test/music.mp3' && clip.paused && !clip.controls
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn capture_stream_previews_video_records_pcm_and_stops_tracks() {
        let mut page = ScriptPage::parse(
            "<video></video><canvas width=320 height=240></canvas>",
            Limits::default(),
        );
        page.set_location(&url::Url::parse("https://capture.example.test/").unwrap());
        page.enable_test_capture();
        page.evaluate(
            r#"
            var stream, recorder, recordedSize = 0, recordedHeader = '';
            navigator.mediaDevices.getUserMedia({audio:true, video:true}).then(value => {
                stream = value;
                const video = document.querySelector("video");
                video.srcObject = stream;
                video.play();
                recorder = new MediaRecorder(stream, {mimeType:"audio/wav"});
                recorder.ondataavailable = event => {
                    recordedSize = event.data.size;
                    event.data.arrayBuffer().then(buffer => {
                        const data = new Uint8Array(buffer);
                        recordedHeader = String.fromCharCode(data[0], data[1], data[2], data[3]);
                    });
                };
                recorder.start();
            });
        "#,
        )
        .unwrap();
        let request = page.take_site_permission_requests().pop().unwrap();
        let Operation::Capture(media) = request.operation else {
            panic!("capture request expected");
        };
        assert!(media.audio && media.video);
        page.resolve_site_permission(
            request.id,
            Outcome::Captured {
                track: request.id,
                request: media,
            },
        );
        let frame = [240, 20, 30].repeat((VIDEO_WIDTH * VIDEO_HEIGHT) as usize);
        assert!(page.receive_capture_sample(CaptureSample {
            track: request.id,
            kind: Kind::Camera,
            data: STANDARD.encode(frame)
        }));
        assert!(!page.receive_capture_sample(CaptureSample {
            track: request.id,
            kind: Kind::Microphone,
            data: STANDARD.encode(vec![1; AUDIO_CHUNK])
        }));
        let result = page.evaluate(r#"
            const canvas = document.querySelector("canvas").getContext("2d");
            const video = document.querySelector("video");
            canvas.drawImage(video, 0, 0);
            recorder.stop();
            stream.getTracks().forEach(track => track.stop());
            [stream.active, video.videoWidth, recordedSize, ...canvas.getImageData(0, 0, 1, 1).data].join(",");
        "#).unwrap();
        assert_eq!(
            result,
            Value::String(
                format!("false,320,{},240,20,30,255", AUDIO_CHUNK + 44)
                    .as_str()
                    .into()
            )
        );
        assert_eq!(
            page.evaluate("recordedHeader").unwrap(),
            Value::String("RIFF".into())
        );
        assert_eq!(page.take_site_permission_requests().len(), 2);
    }
}
