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
}

#[derive(Debug)]
pub(super) enum Object {
    Stream(Vec<ObjectId>),
    Track {
        capture: u64,
        kind: Kind,
        live: bool,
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
    }
}

impl ScriptPage {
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
    ) -> RuntimeResult<Value> {
        let mut tracks = Vec::new();
        for kind in request.kinds() {
            let id = self.object(ObjectKind::Capture(Box::new(Object::Track {
                capture,
                kind,
                live: true,
            })))?;
            self.objects[id.0].prototype = self.media_capture.track;
            self.media_capture.captures.insert((capture, kind), id);
            let (kind_name, local_label) = match kind {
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
            (Method::TrackSettings, Object::Track { kind, .. }) => {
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
        !self.media_capture.preview.contains_key(&node) || self.media_capture.paused.contains(&node)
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
        } = object.as_mut()
        else {
            return Ok(());
        };
        if !std::mem::replace(live, false) {
            return Ok(());
        }
        let (capture, kind) = (*capture, *kind);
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
