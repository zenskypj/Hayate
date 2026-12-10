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
use base64::{Engine, engine::general_purpose::STANDARD};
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
    assert!(loaded["View"]["view"].get("frame").is_none());

    child.send(json!({"Open": {"tab": 2, "zoom": 100}}));
    observe(&replies, |message| message["TabClosed"]["tab"] == 2);
    child.send(json!({"Paint": {"tab": 1, "request": {
        "sequence": 1, "width": 600, "height": 420, "zoom": 100, "top": 0.0
    }}}));
    let reply = observe(&replies, |message| message["Paint"]["sequence"] == 1);
    let tile = &reply["Paint"]["tile"]["Ok"];
    assert_eq!(tile["width"], 600);
    assert_eq!(tile["height"], 420);
    let pixels = STANDARD
        .decode(tile["pixels"].as_str().expect("viewport pixels"))
        .unwrap();
    assert_eq!(pixels.len(), 600 * 420 * 4);
    let first = &pixels[..4];
    assert!(pixels.chunks_exact(4).any(|pixel| pixel != first));

    child.0.stdin.take();
    assert!(child.0.wait().unwrap().success());
}

#[cfg(not(windows))]
#[test]
fn rejects_truncated_or_oversized_engine_packets() {
    for header in [0u32, 24 * 1024 * 1024 + 1, 25] {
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
