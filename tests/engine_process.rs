//! Exercise the actual desktop-to-renderer protocol through a child process.

#[cfg(not(windows))]
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

#[cfg(not(windows))]
use serde_json::{Value, json};

#[cfg(not(windows))]
struct Worker(Child);

#[cfg(not(windows))]
impl Worker {
    fn send(&mut self, request: Value) {
        let data = serde_json::to_vec(&request).unwrap();
        let input = self.0.stdin.as_mut().unwrap();
        input.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        input.write_all(&data).unwrap();
        input.flush().unwrap();
    }
}

#[cfg(not(windows))]
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(not(windows))]
fn messages(child: &mut Worker) -> mpsc::Receiver<Value> {
    let mut output = child.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        loop {
            let mut header = [0; 4];
            if output.read_exact(&mut header).is_err() {
                break;
            }
            let size = u32::from_le_bytes(header) as usize;
            if size == 0 {
                // Binary viewport packets have a fixed header followed by raw pixels.
                let mut header = [0; 48];
                output.read_exact(&mut header).unwrap();
                let tab = u64::from_le_bytes(header[..8].try_into().unwrap());
                let sequence = u64::from_le_bytes(header[8..16].try_into().unwrap());
                let width = i32::from_le_bytes(header[16..20].try_into().unwrap());
                let height = i32::from_le_bytes(header[20..24].try_into().unwrap());
                let top = f64::from_le_bytes(header[24..32].try_into().unwrap());
                assert_eq!((tab, width, height, top), (1, 600, 420, 0.0));
                let mut pixels = vec![0; 600 * 420 * 4];
                output.read_exact(&mut pixels).unwrap();
                let first = &pixels[..4];
                assert!(pixels.chunks_exact(4).any(|pixel| pixel != first));
                sender.send(json!({"Paint":{"sequence":sequence}})).unwrap();
                continue;
            }
            assert!((1..=8 * 1024 * 1024).contains(&size));
            let mut bytes = vec![0; size];
            output.read_exact(&mut bytes).unwrap();
            if sender
                .send(serde_json::from_slice(&bytes).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    receiver
}

#[cfg(not(windows))]
fn observe(replies: &mpsc::Receiver<Value>, predicate: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..16 {
        let reply = replies
            .recv_timeout(Duration::from_secs(5))
            .expect("engine reply");
        if predicate(&reply) {
            return reply;
        }
    }
    panic!("engine reply not found");
}

#[cfg(not(windows))]
#[test]
fn independent_engine_owns_navigation_and_rasterization() {
    let mut child = Worker(
        Command::new(env!("CARGO_BIN_EXE_hayate"))
            .arg("--engine-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let replies = messages(&mut child);
    let ready = observe(&replies, |message| message.get("Ready").is_some());
    assert_eq!(ready["Ready"]["protocol"], 21);
    assert_eq!(ready["Ready"]["pid"], child.0.id());
    assert_ne!(child.0.id(), std::process::id());

    child.send(json!({"Open": {"tab": 1, "zoom": 100}}));
    child.send(json!({"Action": {"tab": 1, "command": {"Navigate": {
        "action": {"Address": ["hayate:home", null]},
        "version": 1, "scroll": 0.0
    }}}}));
    let loaded = observe(&replies, |message| {
        message["View"]["tab"] == 1 && message["View"]["view"]["done"] == true
    });
    assert!(loaded["View"]["view"]["page_height"].as_f64().unwrap() > 0.0);
    assert!(loaded["View"]["view"]["page_width"].as_f64().unwrap() > 0.0);
    assert_eq!(loaded["View"]["view"]["scroll_delta"], json!([0.0, 0.0]));
    assert!(loaded["View"]["view"].get("frame").is_none());

    child.send(json!({"Open": {"tab": 2, "zoom": 100}}));
    observe(&replies, |message| message["TabClosed"]["tab"] == 2);
    child.send(json!({"Paint": {"tab": 1, "request": {
        "sequence": 1, "base": 0, "dpi": 1, "width": 600, "height": 420, "zoom": 100,
        "left": 0.0, "top": 0.0
    }}}));
    observe(&replies, |message| message["Paint"]["sequence"] == 1);

    child.0.stdin.take();
    assert!(child.0.wait().unwrap().success());
}

#[cfg(not(windows))]
#[test]
fn rejects_truncated_or_oversized_engine_packets() {
    for header in [0u32, 44 * 1024 * 1024 + 1, 25] {
        let mut child = Worker(
            Command::new(env!("CARGO_BIN_EXE_hayate"))
                .arg("--engine-worker")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let replies = messages(&mut child);
        observe(&replies, |message| message.get("Ready").is_some());
        child
            .0
            .stdin
            .take()
            .unwrap()
            .write_all(&header.to_le_bytes())
            .unwrap();
        assert!(!child.0.wait().unwrap().success());
    }
}

#[cfg(windows)]
#[test]
fn direct_engine_start_is_refused_before_the_protocol_opens() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_hayate"))
        .arg("--engine-worker")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
}

#[cfg(not(windows))]
#[path = "fixtures/pdf.rs"]
mod pdf;

#[cfg(not(windows))]
#[test]
fn local_file_pdf_is_rendered_in_the_worker_and_survives_history_navigation() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut child = Worker(
        Command::new(env!("CARGO_BIN_EXE_hayate"))
            .arg("--engine-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let replies = messages(&mut child);
    observe(&replies, |message| message.get("Ready").is_some());
    child.send(json!({"Open": {"tab": 1, "zoom": 100}}));
    let url = "file:///local%20document.PDF";
    let data = STANDARD.encode(pdf::fixture());
    let actions = [
        json!({"Local": [{"Ok": [url, data]}, false]}),
        json!({"Address": ["hayate:home", null]}),
        json!("Back"),
    ];
    for (i, action) in actions.into_iter().enumerate() {
        let version = i + 1;
        child.send(json!({"Action": {"tab": 1, "command": {"Navigate": {
            "action": action, "version": version, "scroll": 0.0
        }}}}));
        let reply = observe(&replies, |message| {
            let view = &message["View"]["view"];
            view["version"] == version && view["done"] == true
        });
        let view = &reply["View"]["view"];
        if i == 1 {
            assert_eq!(view["home"], true);
        } else {
            assert_eq!(view["title"], "PDF", "{}", view["status"]);
            assert_eq!(view["url"], url);
            assert!(view["page_height"].as_f64().unwrap() > 0.0);
            assert!(reply["View"]["download"].is_null());
        }
    }
}
