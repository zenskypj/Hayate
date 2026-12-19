//! Opt-in renderer binding. The page-facing API has no direct sockets, devices,
//! document selector, or peer handle from another realm. Normal pages must not enable
//! this incomplete transport until broker/policy/capture/playout integration is ready.
use super::{Error, ErrorKind, ObjectId, ScriptPage, Value};

// Integration tests share the same production-wide eight-peer cap. Serialize
// their socket-owning page fixtures, rather than weakening the cap for tests.
#[cfg(test)]
static PAGE_NETWORK_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[derive(Default)]
pub(super) struct State {
    handle: Option<ObjectId>,
}
impl State {
    pub(super) fn handle_active(&self) -> bool {
        self.handle.is_some()
    }
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(id) = self.handle {
            mark.object(id);
        }
    }
}
impl super::Realm {
    pub(super) fn rtc_playout_request(
        &mut self,
        peer: u32,
        enabled: bool,
    ) -> super::RuntimeResult<Value> {
        let id = self
            .rtc_peer
            .handle
            .ok_or_else(|| Error::new(ErrorKind::Type, "RTC bridge not active"))?;
        self.call(
            Value::Object(id),
            Value::Undefined,
            vec![
                Value::String("playout".into()),
                Value::Number(f64::from(peer)),
                Value::Boolean(enabled),
            ],
        )
    }
    pub(super) fn rtc_capture_ref(
        &self,
        value: &Value,
    ) -> Option<(u64, crate::browser::permissions::Kind)> {
        let Value::Object(id) = value else {
            return None;
        };
        let super::ObjectKind::Capture(obj) = &self.objects.get(id.0)?.kind else {
            return None;
        };
        let super::media_capture::Object::Track {
            capture,
            kind,
            live: true,
            ..
        } = obj.as_ref()
        else {
            return None;
        };
        (capture & super::media_capture::REMOTE_TRACK == 0).then_some((*capture, *kind))
    }
    pub(super) fn install_rtc_data_bridge(&mut self) -> Result<(), Error> {
        if self.rtc_peer.handle.is_some() {
            return Ok(());
        }
        let factory = self.evaluate_builtin(&crate::js::runtime::scripts::RTC)?;
        let native = self.function_builtin("rtcTrackKind", 1, super::Native::RtcCaptureKind);
        let v = self
            .call(factory, Value::Undefined, vec![Value::Object(native)])
            .map_err(|f| self.public_error(f))?;
        let Value::Object(handle) = v else {
            return Err(Error::new(ErrorKind::Type, "invalid RTC bridge"));
        };
        self.rtc_peer.handle = Some(handle);
        Ok(())
    }
}
impl ScriptPage {
    #[cfg(test)]
    pub(crate) fn enable_rtc_data_bridge(&mut self) -> Result<(), Error> {
        self.realm.install_rtc_data_bridge()
    }
    pub(crate) fn rtc_data_bridge_active(&self) -> bool {
        self.realm.rtc_peer.handle.is_some()
    }
    pub(crate) fn has_rtc_request(&mut self) -> bool {
        self.rtc_data_bridge_active()
            && matches!(
                self.call_rtc_data_bridge(vec![Value::String("has".into())]),
                Ok(Value::Boolean(true))
            )
    }
    fn call_rtc_data_bridge(&mut self, args: Vec<Value>) -> Result<Value, Error> {
        let Some(id) = self.realm.rtc_peer.handle else {
            return Ok(Value::Null);
        };
        self.realm.reset_budget();
        let result = self
            .realm
            .call(Value::Object(id), Value::Undefined, args)
            .map_err(|f| self.realm.public_error(f));
        self.realm.complete_evaluation(result)
    }
    /// At most one bounded request per call; host must still validate all fields
    /// including peer identity, state, argument lengths and request count.
    pub(crate) fn take_rtc_request(&mut self) -> Result<Option<String>, Error> {
        match self.call_rtc_data_bridge(Vec::new())? {
            Value::Null => Ok(None),
            pair @ Value::Object(_) => {
                let head = self.realm.property(&pair, &"0".into());
                let track = self.realm.property(&pair, &"1".into());
                let Value::String(raw) = head else {
                    return Err(Error::new(ErrorKind::Type, "invalid RTC track operation"));
                };
                if raw.units().len() > 256 {
                    return Err(Error::new(ErrorKind::Limit, "oversize RTC track header"));
                }
                let mut wire: serde_json::Value = serde_json::from_str(&raw.to_string_lossy())
                    .map_err(|_| Error::new(ErrorKind::Type, "invalid RTC track header"))?;
                if wire["op"] != "bindTrack" {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "unexpected RTC track operation",
                    ));
                }
                if let Some((capture, kind)) = self.realm.rtc_capture_ref(&track) {
                    wire["arg"] = serde_json::json!({"capture":capture,"kind":kind.name()});
                    Ok(Some(wire.to_string()))
                } else {
                    let error = serde_json::json!({"peer":wire["peer"],"id":wire["id"],"kind":"error","value":"MediaStreamTrack ended before binding"});
                    self.dispatch_rtc_event(&error.to_string())?;
                    Ok(None)
                }
            }
            Value::String(s) if s.units().len() <= 128 * 1024 => {
                let raw = s.to_string_lossy();
                if let Some(req) = crate::browser::rtc_wire::Request::decode(&raw)
                    && matches!(req.operation, crate::browser::rtc_wire::Operation::Close)
                {
                    self.stop_rtc_peer_tracks(req.peer);
                }
                Ok(Some(raw))
            }
            _ => Err(Error::new(ErrorKind::Limit, "invalid/oversize RTC request")),
        }
    }
    fn stop_rtc_peer_tracks(&mut self, peer: u32) {
        let token = super::media_capture::REMOTE_TRACK | u64::from(peer);
        for kind in [
            crate::browser::permissions::Kind::Camera,
            crate::browser::permissions::Kind::Microphone,
        ] {
            self.stop_capture_track(token, kind);
        }
    }
    pub(crate) fn receive_rtc_video_frame(&mut self, peer: u32, rgb: String) -> bool {
        use crate::browser::permissions::{CaptureSample, Kind, VIDEO_HEIGHT, VIDEO_WIDTH};
        if peer == 0 || rgb.len() != (VIDEO_WIDTH * VIDEO_HEIGHT * 4) as usize {
            return false;
        }
        self.receive_capture_sample(CaptureSample {
            track: super::media_capture::REMOTE_TRACK | u64::from(peer),
            kind: Kind::Camera,
            data: rgb,
        })
    }
    /// Only the host owning this document generation may dispatch a response; it
    /// must never forward stale events after frame navigation or cancellation.
    pub(crate) fn dispatch_rtc_event(&mut self, json: &str) -> Result<(), Error> {
        if json.len() > 128 * 1024 {
            return Err(Error::new(ErrorKind::Limit, "oversize RTC response"));
        }
        let event: serde_json::Value = serde_json::from_str(json)
            .map_err(|_| Error::new(ErrorKind::Type, "invalid RTC event"))?;
        let peer = event["peer"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(0);
        if peer == 0 {
            return Ok(());
        }
        match (event["kind"].as_str(), event["value"].as_str()) {
            (Some("remoteTrack" | "remoteEnded"), Some(which)) => {
                let kind = match which {
                    "camera" => crate::browser::permissions::Kind::Camera,
                    "microphone" => crate::browser::permissions::Kind::Microphone,
                    _ => return Ok(()),
                };
                let owner = super::media_capture::REMOTE_TRACK | u64::from(peer);
                if event["kind"] == "remoteEnded" {
                    self.stop_capture_track(owner, kind);
                    return Ok(());
                }
                if self.call_rtc_data_bridge(vec![
                    Value::String("hasPeer".into()),
                    Value::Number(f64::from(peer)),
                ])? != Value::Boolean(true)
                {
                    return Ok(());
                }
                let pair = self
                    .realm
                    .rtc_remote_track(peer, kind)
                    .map_err(|f| self.realm.public_error(f))?;
                if let Some((track, stream)) = pair {
                    self.call_rtc_data_bridge(vec![
                        Value::String("remoteTrack".into()),
                        Value::Number(f64::from(peer)),
                        track,
                        stream,
                    ])?;
                }
                return Ok(());
            }
            (Some("fatal"), _) => {
                self.stop_rtc_peer_tracks(peer);
            }
            _ => {}
        }
        self.call_rtc_data_bridge(vec![Value::String(json.into())])
            .map(|_| ())
    }
}
#[cfg(test)]
#[path = "rtc_peer_fixture.rs"]
mod fixture;

#[cfg(test)]
use crate::browser::rtc_document as host;
#[cfg(test)]
mod binding_tests {
    use super::{host::Document, *};
    use crate::js::Limits;
    use serde_json::{Value as Json, json};
    use std::time::{Duration, Instant};
    struct Tab {
        page: ScriptPage,
        host: Document,
        synthetic_mic: Option<u64>,
        synthetic_camera: Option<u64>,
    }
    impl Tab {
        fn new() -> Self {
            let mut page =
                ScriptPage::parse("<!doctype html><title>local rtc</title>", Limits::default());
            page.enable_rtc_data_bridge().unwrap();
            Self {
                page,
                host: Document::default(),
                synthetic_mic: None,
                synthetic_camera: None,
            }
        }
        fn eval(&mut self, code: &str) -> Value {
            self.page.evaluate(code).unwrap()
        }
        fn tick(&mut self, other: &Document) {
            if let Some(r) = self.page.take_rtc_request().unwrap() {
                let req: Json = serde_json::from_str(&r).unwrap();
                let approved = match req["arg"]["kind"].as_str() {
                    Some("microphone") => self
                        .synthetic_mic
                        .map(|v| (v, crate::browser::permissions::Kind::Microphone)),
                    Some("camera") => self
                        .synthetic_camera
                        .map(|v| (v, crate::browser::permissions::Kind::Camera)),
                    _ => None,
                };
                let outcome = if req["op"] == "bindTrack"
                    && let Some((cap, kind)) = approved
                    && Some(cap) == req["arg"]["capture"].as_u64()
                {
                    self.host.bind_authorized_track(
                        req["peer"].as_u64().unwrap() as u32,
                        req["id"].as_u64().unwrap() as u32,
                        7,
                        9,
                        11,
                        cap,
                        kind,
                    )
                } else {
                    self.host.submit(&r, other.description(1))
                };
                if let Err(e) = outcome {
                    let id = req["id"].as_u64().unwrap_or(0);
                    self.page.dispatch_rtc_event(&json!({"peer":req["peer"],"id":id,"kind":if id==0{"fatal"}else{"error"},"value":e}).to_string()).unwrap();
                }
            }
            for e in self.host.drain_received(false, Instant::now()) {
                self.page.dispatch_rtc_event(&e).unwrap();
            }
            for _ in 0..8 {
                match self.host.poll() {
                    Some(e) => self.page.dispatch_rtc_event(&e).unwrap(),
                    None => break,
                }
            }
        }
    }
    fn until(
        phase: &str,
        a: &mut Tab,
        b: &mut Tab,
        mut check: impl FnMut(&mut Tab, &mut Tab) -> bool,
    ) {
        let start = Instant::now();
        while !check(a, b) {
            a.tick(&b.host);
            b.tick(&a.host);
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "RTC wait timed out in {phase}: {:?}", a.eval("typeof connections==='undefined'?'n/a':JSON.stringify({connection:p.connectionState,gather:p.iceGatheringState,states,connections,complete,count:ice.length,candidate:ice[0]&&ice[0].candidate})")
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn rtc_page_authorized_synthetic_microphone_triggers_actual_remote_track_without_sink() {
        let _network = super::PAGE_NETWORK_TEST
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        use crate::browser::permissions::{
            AUDIO_CHUNK, CaptureSample, Kind, Operation, Result as Outcome,
        };
        use base64::{Engine, engine::general_purpose::STANDARD};
        let (mut a, mut b) = (Tab::new(), Tab::new());
        a.page
            .set_location(&url::Url::parse("https://capture.example.test").unwrap());
        a.page.enable_test_capture();
        a.eval("const p=new RTCPeerConnection();let d; navigator.mediaDevices.getUserMedia({audio:true}).then(s=>{p.addTrack(s.getAudioTracks()[0],s);return p.createOffer();}).then(offer=>p.setLocalDescription(offer)).then(()=>{d=p.localDescription;});");
        b.eval("const p=new RTCPeerConnection(); let received='';p.ontrack=e=>{received=e.track.kind+':'+e.streams[0].getAudioTracks().length;};");
        let r = a.page.take_site_permission_requests().pop().unwrap();
        let Operation::Capture(media) = r.operation else {
            panic!()
        };
        a.synthetic_mic = Some(r.id);
        a.page.resolve_site_permission(
            r.id,
            Outcome::Captured {
                track: r.id,
                request: media,
            },
        );
        until("mic offer after parent binding", &mut a, &mut b, |a, _| {
            a.eval("typeof d==='object'") == Value::Boolean(true)
        });
        let d = a.host.description(1).unwrap();
        assert!(d.sdp().contains("m=audio"));
        b.eval(&format!("let local; p.setRemoteDescription({}).then(()=>p.createAnswer()).then(a=>p.setLocalDescription(a)).then(()=>{{local=p.localDescription;}});",json!({"type":d.kind(),"sdp":d.sdp()})));
        until("mic answer", &mut a, &mut b, |_, b| {
            b.eval("typeof local==='object'") == Value::Boolean(true)
        });
        let d = b.host.description(1).unwrap();
        a.eval(&format!(
            "p.setRemoteDescription({});",
            json!({"type":d.kind(),"sdp":d.sdp()})
        ));
        until("accept mic answer", &mut a, &mut b, |a, _| {
            a.eval("p.remoteDescription!==null") == Value::Boolean(true)
        });
        let sample = CaptureSample {
            track: r.id,
            kind: Kind::Microphone,
            data: STANDARD.encode([27u8; AUDIO_CHUNK]),
        };
        let start = Instant::now();
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                a.host.submit_capture(7, 9, 11, &sample);
                next = Instant::now() + Duration::from_millis(100);
            }
            a.tick(&b.host);
            b.tick(&a.host);
            if b.eval("received==='audio:1'") == Value::Boolean(true) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "no remote page audio track"
            );
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!(
            b.page.take_rtc_request().unwrap().is_none(),
            "receiving audio must not request playout"
        );
    }
    #[test]
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[ignore = "requires working bwrap network/PID/user namespaces and local FFmpeg H.264 encoder/decoder"]
    fn rtc_page_authorized_synthetic_camera_sandbox_h264_srtp_remote_painted_frame() {
        use crate::browser::permissions::{CaptureSample, Kind, Operation, Result as Outcome};
        use base64::{Engine, engine::general_purpose::STANDARD};
        let _network = super::PAGE_NETWORK_TEST
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (mut a, mut b) = (Tab::new(), Tab::new());
        a.page
            .set_location(&url::Url::parse("https://capture.example.test").unwrap());
        a.page.enable_test_capture();
        a.eval("const p=new RTCPeerConnection();let ready=false;navigator.mediaDevices.getUserMedia({video:true}).then(s=>{p.addTrack(s.getVideoTracks()[0],s);return p.createOffer();}).then(d=>p.setLocalDescription(d)).then(()=>{ready=true;});");
        b.eval("document.body.innerHTML='<video></video>';const p=new RTCPeerConnection();let received='';p.ontrack=e=>{document.querySelector('video').srcObject=e.streams[0];received=e.track.kind;};");
        let r = a.page.take_site_permission_requests().pop().unwrap();
        let Operation::Capture(permit) = r.operation else {
            panic!()
        };
        a.synthetic_camera = Some(r.id);
        a.page.resolve_site_permission(
            r.id,
            Outcome::Captured {
                track: r.id,
                request: permit,
            },
        );
        until("H264 sender SDP", &mut a, &mut b, |a, _| {
            a.eval("ready") == Value::Boolean(true)
        });
        let d = a.host.description(1).unwrap();
        assert!(d.sdp().contains("H264/90000") && d.sdp().contains("m=video"));
        b.eval(&format!("let ready=false;p.setRemoteDescription({}).then(()=>p.createAnswer()).then(d=>p.setLocalDescription(d)).then(()=>{{ready=true;}});",json!({"type":d.kind(),"sdp":d.sdp()})));
        until("H264 receiver SDP", &mut a, &mut b, |_, b| {
            b.eval("ready") == Value::Boolean(true)
        });
        let d = b.host.description(1).unwrap();
        a.eval(&format!(
            "p.setRemoteDescription({});",
            json!({"type":d.kind(),"sdp":d.sdp()})
        ));
        until("H264 peer connection", &mut a, &mut b, |a, _| {
            a.eval("p.connectionState==='connected'") == Value::Boolean(true)
        });
        let color = [64u8, 96, 160];
        let sample = CaptureSample {
            track: r.id,
            kind: Kind::Camera,
            data: STANDARD.encode(color.repeat(320 * 240)),
        };
        let start = Instant::now();
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                a.host.submit_capture(7, 9, 11, &sample);
                next = Instant::now() + Duration::from_millis(150);
            }
            a.tick(&b.host);
            b.tick(&a.host);
            if let Some((peer, rgb)) = b.host.latest_video()
                && b.page.receive_rtc_video_frame(peer, rgb)
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "No decoded frame; ontrack={:?}",
                b.eval("received")
            );
            std::thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(b.eval("received==='video'"), Value::Boolean(true));
        let img = b.page.document().canvas_images.values().next().unwrap();
        assert_eq!((img.width, img.height), (320, 240));
        let expected = crate::resources::argb(color[0], color[1], color[2], 255);
        assert!(
            img.pixels
                .chunks_exact(4)
                .all(|px| px.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 12))
        );
    }
    #[test]
    fn opt_in_page_data_api_real_two_document_message_and_teardown() {
        let _network = super::PAGE_NETWORK_TEST
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut a = Tab::new();
        let mut b = Tab::new();
        a.eval("const p=new RTCPeerConnection(); let ice=[],states=[],complete=0,connections=[];p.onicecandidate=e=>{if(e.candidate)ice.push(e.candidate.toJSON());else complete++;};p.onicegatheringstatechange=()=>states.push(p.iceGatheringState);p.onconnectionstatechange=()=>connections.push(p.connectionState); const dc=p.createDataChannel('実験'); let offerSDP; p.createOffer().then(d=>p.setLocalDescription(d)).then(()=>{offerSDP=p.localDescription.sdp;});");
        b.eval("const p=new RTCPeerConnection();let log='';p.ondatachannel=e=>{log=e.channel.label;e.channel.onmessage=m=>{log+=':'+ (typeof m.data==='string'?m.data:Array.from(new Uint8Array(m.data)).join(','));};};");
        until("offer and set local", &mut a, &mut b, |a, _| {
            matches!(a.eval("offerSDP"), Value::String(_))
        });
        let offer = a.host.description(1).unwrap();
        b.eval(&format!("let answerSDP; p.setRemoteDescription({}).then(()=>p.createAnswer()).then(d=>p.setLocalDescription(d)).then(()=>{{answerSDP=p.localDescription.sdp;}});",json!({"type":offer.kind(),"sdp":offer.sdp()})));
        until("answer and set local", &mut a, &mut b, |_, b| {
            matches!(b.eval("answerSDP"), Value::String(_))
        });
        let answer = b.host.description(1).unwrap();
        a.eval(&format!(
            "p.setRemoteDescription({});",
            json!({"type":answer.kind(),"sdp":answer.sdp()})
        ));
        until("connected after remote answer", &mut a, &mut b, |a, _| {
            a.eval("dc.readyState==='open' && p.remoteDescription!==null") == Value::Boolean(true)
        });
        until(
            "actual ICE and DTLS state callbacks",
            &mut a,
            &mut b,
            |a, _| {
                a.eval("p.connectionState==='connected' && connections.includes('connected') && p.iceGatheringState==='complete' && states.includes('gathering') && states.includes('complete') && complete===1 && ice.length>0 && ice.every(x=>p.localDescription.sdp.includes('a='+x.candidate) && x.sdpMLineIndex!==null)")==Value::Boolean(true)
            },
        );
        a.eval("dc.send('音'); dc.send(new Uint8Array([7,0,255]));");
        until("receive text and exact binary", &mut a, &mut b, |_, b| {
            b.eval("log==='実験:音:7,0,255'") == Value::Boolean(true)
        });
        a.eval("p.close();");
        b.eval("p.close();");
        until("both document handles released", &mut a, &mut b, |a, b| {
            a.host.is_idle() && b.host.is_idle()
        });
    }
}

#[cfg(test)]
mod track_binding_tests {
    use super::*;
    use crate::browser::permissions::{Kind, Operation, Result as Outcome};
    use crate::browser::rtc_wire::{Operation as Wire, Request};
    use crate::js::Limits;
    #[test]
    fn rtc_add_track_brands_native_track_rechecks_live_and_orders_offer() {
        let mut p = ScriptPage::parse("<body>", Limits::default());
        p.set_location(&url::Url::parse("https://capture.example.test/").unwrap());
        p.enable_test_capture();
        p.enable_rtc_data_bridge().unwrap();
        p.evaluate("const pc=new RTCPeerConnection(); let forged=false;try{pc.addTrack({kind:'audio',id:999});}catch(e){forged=e.name==='TypeError';}let stream; navigator.mediaDevices.getUserMedia({audio:true,video:true}).then(s=>{stream=s;});").unwrap();
        assert_eq!(p.evaluate("forged").unwrap(), Value::Boolean(true));
        let r = p.take_site_permission_requests().pop().unwrap();
        let Operation::Capture(media) = r.operation else {
            panic!("expected capture")
        };
        p.resolve_site_permission(
            r.id,
            Outcome::Captured {
                track: r.id,
                request: media,
            },
        );
        p.evaluate("const a=stream.getAudioTracks()[0], v=stream.getVideoTracks()[0];let rejected=false;const send=pc.addTrack(a,stream);pc.addTrack(v,stream);pc.createOffer().catch(()=>{rejected=true;});").unwrap();
        assert_eq!(
            p.evaluate("pc.getSenders().length===2 && send.track===a")
                .unwrap(),
            Value::Boolean(true)
        );
        assert!(matches!(
            Request::decode(&p.take_rtc_request().unwrap().unwrap())
                .unwrap()
                .operation,
            Wire::New
        ));
        let wire = Request::decode(&p.take_rtc_request().unwrap().unwrap()).unwrap();
        assert!(
            matches!(wire.operation,Wire::BindTrack{capture,kind:Kind::Microphone} if capture==r.id)
        );
        assert!(
            p.take_rtc_request().unwrap().is_none(),
            "must wait for ack before further peer commands"
        );
        p.dispatch_rtc_event(
            &serde_json::json!({"peer":1,"id":wire.id,"kind":"ok","value":null}).to_string(),
        )
        .unwrap();
        p.evaluate("v.stop();").unwrap();
        assert!(
            p.take_rtc_request().unwrap().is_none(),
            "ended camera must never leave renderer"
        );
        assert_eq!(p.evaluate("rejected").unwrap(), Value::Boolean(true));
    }
}

#[cfg(test)]
mod remote_media_tests {
    use super::*;
    use crate::browser::rtc_wire::{Operation, Request};
    use crate::js::Limits;
    use base64::{Engine, engine::general_purpose::STANDARD};
    #[test]
    fn rtc_remote_track_binds_video_but_never_becomes_local_or_autoplays_audio() {
        let mut p = ScriptPage::parse(
            "<button id=listen>listen</button><video></video><audio></audio>",
            Limits::default(),
        );
        p.enable_rtc_data_bridge().unwrap();
        p.evaluate("const pc=new RTCPeerConnection(); let stream,seen=0,rebind=false,blocked=false;const v=document.querySelector('video'),sound=document.querySelector('audio');pc.ontrack=e=>{stream=e.streams[0];seen++; if(e.track.kind==='video'){v.srcObject=stream;try{pc.addTrack(e.track);}catch(x){rebind=x.name==='TypeError';}}else{sound.srcObject=stream;}};").unwrap();
        assert!(matches!(
            Request::decode(&p.take_rtc_request().unwrap().unwrap())
                .unwrap()
                .operation,
            Operation::New
        ));
        p.dispatch_rtc_event(r#"{"peer":1,"id":0,"kind":"remoteTrack","value":"camera"}"#)
            .unwrap();
        p.dispatch_rtc_event(r#"{"peer":1,"id":0,"kind":"remoteTrack","value":"microphone"}"#)
            .unwrap();
        assert_eq!(p.evaluate("seen===2 && rebind && stream===v.srcObject && stream===sound.srcObject && stream.getTracks().length===2").unwrap(),Value::Boolean(true));
        let frame = [9_u8, 51, 247].repeat(320 * 240);
        assert!(!p.receive_rtc_video_frame(2, STANDARD.encode(&frame)));
        assert!(p.receive_rtc_video_frame(1, STANDARD.encode(&frame)));
        let img = p
            .document()
            .canvas_images
            .values()
            .next()
            .expect("remote frame painted");
        assert_eq!(&img.pixels[..4], &crate::resources::argb(9, 51, 247, 255));
        p.evaluate("sound.play().catch(e=>{blocked=e.name==='NotAllowedError';});")
            .unwrap();
        assert_eq!(p.evaluate("blocked").unwrap(), Value::Boolean(true));
        assert!(p.take_rtc_request().unwrap().is_none());
        let button = p.document().element_by_id("listen").unwrap();
        p.pointer_click(button, crate::js::PointerClick::default())
            .unwrap();
        p.evaluate("let played=false;sound.play().then(()=>{played=true;});")
            .unwrap();
        let req = Request::decode(&p.take_rtc_request().unwrap().unwrap()).unwrap();
        assert!(matches!(
            req.operation,
            Operation::Playout { enabled: true }
        ));
        p.dispatch_rtc_event(
            &serde_json::json!({"peer":1,"id":req.id,"kind":"ok","value":null}).to_string(),
        )
        .unwrap();
        assert_eq!(p.evaluate("played").unwrap(), Value::Boolean(true));
        p.evaluate("sound.pause();").unwrap();
        assert!(matches!(
            Request::decode(&p.take_rtc_request().unwrap().unwrap())
                .unwrap()
                .operation,
            Operation::Playout { enabled: false }
        ));
        p.dispatch_rtc_event(r#"{"peer":1,"id":0,"kind":"remoteEnded","value":"camera"}"#)
            .unwrap();
        assert!(!p.receive_rtc_video_frame(1, STANDARD.encode(frame)));
    }
}
