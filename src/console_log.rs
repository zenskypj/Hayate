//! Page workers reserve stdout for IPC. The desktop drains stderr independently.
use std::{fmt::Display, io::Write, sync::OnceLock, time::Instant};

static START: OnceLock<Instant> = OnceLock::new();

pub(crate) fn enable() {
    START.get_or_init(Instant::now);
    event(
        "engine",
        format_args!(
            "Hayate {} {} {} pid={}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::process::id()
        ),
    );
}

pub(crate) fn event(kind: &str, detail: impl Display) {
    let Some(start) = START.get() else { return };
    let mut line = format!(
        "[+{}ms] [{:?}] [{kind}] {detail}",
        start.elapsed().as_millis(),
        std::thread::current().id()
    );
    if line.len() > 16000 {
        line.truncate(line.floor_char_boundary(16000));
        line.push_str(" … [truncated]");
    }
    let _ = writeln!(
        std::io::stderr().lock(),
        "{}",
        line.replace(['\n', '\r', '\0'], " ")
    );
}

pub(crate) fn target(url: &url::Url) -> String {
    if matches!(url.scheme(), "http" | "https") {
        url.origin().ascii_serialization() + url.path()
    } else {
        format!("{}:", url.scheme())
    }
}

#[test]
fn omit_secrets() {
    for (raw, expected) in [
        (
            "https://me:pw@example.org:8080/path?q=secret#fragment",
            "https://example.org:8080/path",
        ),
        ("data:,secret", "data:"),
        ("file:///secret", "file:"),
    ] {
        assert_eq!(target(&url::Url::parse(raw).unwrap()), expected);
    }
}
