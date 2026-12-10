//! Origin-scoped permission decisions and the page-to-browser request protocol.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) enum Kind {
    Notifications,
    Location,
    Camera,
    Microphone,
    ClipboardRead,
    ClipboardWrite,
}

impl Kind {
    pub(crate) const ALL: [Self; 6] = [
        Self::Notifications,
        Self::Location,
        Self::Camera,
        Self::Microphone,
        Self::ClipboardRead,
        Self::ClipboardWrite,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Notifications => "notifications",
            Self::Location => "geolocation",
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::ClipboardRead => "clipboard-read",
            Self::ClipboardWrite => "clipboard-write",
        }
    }

    pub(crate) fn supported(self) -> bool {
        match self {
            Self::Camera | Self::Microphone => cfg!(any(target_os = "linux", windows)),
            Self::Location => cfg!(target_os = "linux"),
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Decision {
    #[default]
    Ask,
    Allow,
    Block,
}

impl Decision {
    pub(crate) fn state(self) -> &'static str {
        match self {
            Self::Ask => "prompt",
            Self::Allow => "granted",
            Self::Block => "denied",
        }
    }

    pub(crate) fn notification(self) -> &'static str {
        match self {
            Self::Ask => "default",
            other => other.state(),
        }
    }
}

pub(crate) fn secure_origin(url: &url::Url) -> Option<String> {
    let secure = match (url.scheme(), url.host()) {
        ("https", Some(_)) => true,
        ("http", Some(url::Host::Domain(host))) => {
            host == "localhost" || host.ends_with(".localhost")
        }
        ("http", Some(url::Host::Ipv4(host))) => host.is_loopback(),
        ("http", Some(url::Host::Ipv6(host))) => host.is_loopback(),
        _ => false,
    };
    secure.then(|| url.origin().ascii_serialization())
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Operation {
    Query(Kind),
    AskNotifications,
    Notify { title: String, body: String },
    Locate { precise: bool, timeout_ms: u32 },
    ClipboardRead,
    ClipboardWrite(String),
    Capture(CaptureRequest),
    StopCapture { track: u64, kind: Kind },
}

impl Operation {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Query(kind) => *kind,
            Self::AskNotifications | Self::Notify { .. } => Kind::Notifications,
            Self::Locate { .. } => Kind::Location,
            Self::ClipboardRead => Kind::ClipboardRead,
            Self::ClipboardWrite(_) => Kind::ClipboardWrite,
            Self::Capture(request) => {
                if request.video {
                    Kind::Camera
                } else {
                    Kind::Microphone
                }
            }
            Self::StopCapture { kind, .. } => *kind,
        }
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CaptureRequest {
    pub audio: bool,
    pub video: bool,
}

impl CaptureRequest {
    pub(crate) fn kinds(self) -> impl Iterator<Item = Kind> {
        [(self.video, Kind::Camera), (self.audio, Kind::Microphone)]
            .into_iter()
            .filter_map(|(requested, kind)| requested.then_some(kind))
    }
}

pub(crate) const VIDEO_WIDTH: u32 = 320;
pub(crate) const VIDEO_HEIGHT: u32 = 240;
pub(crate) const VIDEO_RATE: u32 = 8;
pub(crate) const AUDIO_RATE: u32 = 16_000;
pub(crate) const AUDIO_CHUNK: usize = AUDIO_RATE as usize / 10 * 2;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct CaptureSample {
    pub track: u64,
    pub kind: Kind,
    // Binary packets use base64 to bound the overhead of the JSON engine protocol.
    pub data: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Request {
    pub id: u64,
    pub operation: Operation,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Position {
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy: f64,
    pub timestamp: f64,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Result {
    Decision(Decision),
    Position(Position),
    Text(String),
    Complete,
    Denied,
    Unavailable,
    Timeout,
    Captured { track: u64, request: CaptureRequest },
    DeviceNotFound,
    DeviceBusy,
}

/// Determine which top-document operations the response disallows.
pub(crate) fn blocked_by_policy(headers: &ureq::http::HeaderMap, url: &url::Url) -> Vec<Kind> {
    let Some(origin) = secure_origin(url) else {
        return Kind::ALL.to_vec();
    };
    let mut blocked = Vec::new();
    for value in headers.get_all("permissions-policy") {
        let Ok(value) = value.to_str() else {
            return Kind::ALL.to_vec();
        };
        for directive in value.split(',') {
            let Some((name, allow)) = directive.split_once('=') else {
                continue;
            };
            let Some(kind) = Kind::ALL
                .into_iter()
                .find(|kind| kind.name() == name.trim())
            else {
                continue;
            };
            let allow = allow.trim();
            let allowed = allow == "*"
                || allow
                    .strip_prefix('(')
                    .and_then(|value| value.strip_suffix(')'))
                    .is_some_and(|tokens| {
                        tokens.split_ascii_whitespace().any(|token| {
                            token == "self"
                                || token
                                    .strip_prefix('"')
                                    .and_then(|value| value.strip_suffix('"'))
                                    == Some(origin.as_str())
                        })
                    });
            if !allowed && !blocked.contains(&kind) {
                blocked.push(kind);
            }
        }
    }
    blocked
}
