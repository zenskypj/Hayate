//! Test-only end-to-end bridge. Two independent page realms communicate through parent-owned
//! transports. Do not install this trusted fixture in untrusted pages: production integration
//! needs document-scoped process IPC, policy, and full DOM/media lifecycle.
use crate::browser::rtc::{Command, DocumentPeer, Event, LocalDescription};
use crate::js::{Limits, ScriptPage, Value};
use serde_json::{Value as Json, json};
use std::{
    thread,
    time::{Duration, Instant},
};

const FIXTURE: &str = r#"
globalThis.ops = [];
globalThis.done = [];
globalThis.callbacks = new Map();
globalThis.sequence = 0;
function request(op,arg) {
    return new Promise((resolve,reject)=>{
        const id=++sequence;callbacks.set(id,{resolve,reject});ops.push({id,op,arg});
    });
}
function ack(id, val) {const cb=callbacks.get(id);callbacks.delete(id);cb.resolve(val);}
class LocalPeer {
    constructor(){this.localDescription=null;this.remoteDescription=null;this.channel=null;}
    createOffer(){ return request("offer"); }
    createAnswer(){ return request("answer"); }
    setLocalDescription(d){return request("local",d).then(full=>{this.localDescription=full;});}
    setRemoteDescription(d){return request("remote",d).then(()=>{this.remoteDescription=d;});}
    createDataChannel(){
        this.channel = new LocalChannel();ops.push({op:"channel"});return this.channel;
    }
    close(){ops.push({op:"close"});}
}
class LocalChannel {
    constructor(){this.readyState="connecting";}
    send(bytes){if(this.readyState!=="open")throw new Error("not open");
        ops.push({op:"send",arg:Array.from(bytes)});}
}
const pc=new LocalPeer();
function channelOpen() {
    if(!pc.channel){pc.channel=new LocalChannel();if(pc.ondatachannel)pc.ondatachannel({channel:pc.channel});}
    pc.channel.readyState="open"; if(pc.channel.onopen)pc.channel.onopen();
}
function receive(bytes) {
    if(!pc.channel || pc.channel.readyState!=="open")channelOpen();
    if(pc.channel.onmessage)pc.channel.onmessage({data:new Uint8Array(bytes).buffer});
}
"#;

struct Page {
    js: ScriptPage,
    peer: DocumentPeer,
    waiting: Option<u64>,
    draft: Option<Json>,
    gathered: Option<LocalDescription>,
    ready: bool,
}
impl Page {
    fn new() -> Self {
        let mut js = ScriptPage::parse("<!doctype html><title>RTC test</title>", Limits::default());
        js.evaluate(FIXTURE).unwrap();
        Self {
            js,
            peer: DocumentPeer::new_loopback().unwrap(),
            waiting: None,
            draft: None,
            gathered: None,
            ready: false,
        }
    }
    fn eval(&mut self, js: &str) -> Value {
        self.js.evaluate(js).unwrap()
    }
    fn call(&mut self, name: &str, args: &[Json]) {
        self.eval(&format!(
            "{}({});",
            name,
            args.iter()
                .map(Json::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    fn ack(&mut self, value: Json) {
        let id = self.waiting.take().unwrap();
        self.call("ack", &[json!(id), value]);
    }
    fn pump(&mut self, other: Option<&LocalDescription>) {
        while let Some(e) = self.peer.poll().unwrap() {
            match e {
                Event::Ready => self.ready = true,
                Event::Draft { kind, sdp } => {
                    let d = json!({"type":kind,"sdp":sdp});
                    self.draft = Some(d.clone());
                    self.ack(d);
                }
                Event::Description(d) => {
                    let data = json!({"type":d.kind(),"sdp":d.sdp()});
                    self.gathered = Some(d);
                    self.ack(data);
                }
                Event::Accepted => self.ack(Json::Null),
                Event::Open => {
                    self.eval("channelOpen()");
                }
                Event::Message(m) => self.call("receive", &[json!(m)]),
                Event::RemoteChannel(_)
                | Event::ChannelClosed
                | Event::Text(_)
                | Event::Connection(_)
                | Event::Gathering(_) => {}
                Event::OperationFailed(_, e) | Event::Failed(e) => panic!("peer operation: {e}"),
            }
        }
        if !self.ready || self.waiting.is_some() {
            return;
        }
        let Value::String(s) = self.eval("JSON.stringify(ops.length ? ops.shift() : null)") else {
            panic!()
        };
        let op: Json = serde_json::from_str(&s.to_string_lossy()).unwrap();
        if op.is_null() {
            return;
        }
        self.waiting = op["id"].as_u64();
        let command = match op["op"].as_str().unwrap() {
            "channel" => Command::OpenChannel,
            "offer" => Command::DraftOffer,
            "answer" => Command::DraftAnswer,
            "local" => {
                assert_eq!(self.draft.take().as_ref(), Some(&op["arg"]));
                Command::SetOwnDraft
            }
            "remote" => {
                let d = other.unwrap();
                assert_eq!(op["arg"]["sdp"], d.sdp());
                assert_eq!(op["arg"]["type"], d.kind());
                Command::Accept(d.clone())
            }
            "send" => Command::Send(serde_json::from_value(op["arg"].clone()).unwrap()),
            "close" => {
                self.peer.close();
                return;
            }
            _ => panic!("unknown operation"),
        };
        self.peer.submit(command).unwrap();
    }
}
fn spin(a: &mut Page, b: &mut Page, mut until: impl FnMut(&mut Page, &mut Page) -> bool) {
    let t = Instant::now();
    while !until(a, b) {
        a.pump(b.gathered.as_ref());
        b.pump(a.gathered.as_ref());
        assert!(t.elapsed() < Duration::from_secs(12), "RTC fixture timeout");
        thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn two_script_pages_offer_answer_then_send_binary() {
    let _network = super::PAGE_NETWORK_TEST
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut a = Page::new();
    let mut b = Page::new();
    a.eval("const dc=pc.createDataChannel(); pc.createOffer().then(d=>pc.setLocalDescription(d));");
    b.eval("let heard=''; pc.ondatachannel=e=>{e.channel.onmessage=m=>{heard=Array.from(new Uint8Array(m.data)).join(',');};};");
    spin(&mut a, &mut b, |a, _| a.gathered.is_some());
    let offer = a.gathered.as_ref().unwrap();
    assert!(offer.sdp().contains("a=candidate:"));
    b.eval(&format!("pc.setRemoteDescription({}).then(()=>pc.createAnswer()).then(d=>pc.setLocalDescription(d));", json!({"sdp":offer.sdp(),"type":offer.kind()})));
    spin(&mut a, &mut b, |_, b| b.gathered.is_some());
    let answer = b.gathered.as_ref().unwrap();
    a.eval(&format!(
        "pc.setRemoteDescription({});",
        json!({"sdp":answer.sdp(),"type":answer.kind()})
    ));
    spin(&mut a, &mut b, |a, _| {
        a.eval("dc.readyState==='open' && pc.remoteDescription!==null") == Value::Boolean(true)
    });
    a.eval("dc.send(new Uint8Array([37,0,255]));");
    spin(&mut a, &mut b, |_, b| {
        b.eval("heard==='37,0,255'") == Value::Boolean(true)
    });
    assert_eq!(
        b.eval("pc.remoteDescription.type==='offer' && pc.localDescription.type==='answer'"),
        Value::Boolean(true)
    );
    a.eval("pc.close()");
    a.pump(b.gathered.as_ref());
    b.eval("pc.close()");
    b.pump(a.gathered.as_ref());
}
