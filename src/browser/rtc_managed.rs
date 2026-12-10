//! Optional browser-owned configuration for one explicit HTTPS site's relay.
//! Only the parent opens the opt-in file; workers receive just the site origin.
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    net::SocketAddrV4,
    path::Path,
    sync::{Arc, OnceLock},
};
use webrtc::peer_connection::{
    RTCBundlePolicy, RTCConfiguration, RTCConfigurationBuilder, RTCIceServer,
    RTCIceTransportPolicy, RTCRtcpMuxPolicy,
};

use super::rtc_network::ExternalGrant;

const MAX_CONFIG: u64 = 8192;
static POLICY: OnceLock<Option<Arc<ManagedRelay>>> = OnceLock::new();

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    site: String,
    listener: SocketAddrV4,
    first_port: u16,
    last_port: u16,
    username: String,
    credential: String,
}

pub(crate) struct ManagedRelay {
    origin: String,
    grant: ExternalGrant,
    username: String,
    credential: String,
}

impl ManagedRelay {
    fn from_config(config: Config) -> Option<Self> {
        let url = url::Url::parse(&config.site).ok()?;
        if url.scheme() != "https"
            || url.origin().ascii_serialization() != config.site
            || !(1..=512).contains(&config.username.len())
            || !(1..=512).contains(&config.credential.len())
            || config.username.chars().any(char::is_control)
            || config.credential.chars().any(char::is_control)
        {
            return None;
        }
        let grant = ExternalGrant::from_browser(
            &config.site,
            Some(&config.site),
            config.listener,
            config.first_port..=config.last_port,
        )?;
        Some(Self {
            origin: config.site,
            grant,
            username: config.username,
            credential: config.credential,
        })
    }

    fn load(path: &Path) -> Option<Self> {
        if !path.is_absolute() || !path.symlink_metadata().ok()?.file_type().is_file() {
            return None;
        }
        let f = File::open(path).ok()?;
        let metadata = f.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > MAX_CONFIG {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return None;
            }
        }
        let mut bytes = Vec::new();
        f.take(MAX_CONFIG + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() > MAX_CONFIG as usize {
            return None;
        }
        Self::from_config(serde_json::from_slice(&bytes).ok()?)
    }

    pub(crate) fn for_origin(origin: &str) -> Option<Arc<Self>> {
        configured().filter(|policy| policy.origin() == origin)
    }

    pub(crate) fn origin(&self) -> &str {
        &self.origin
    }

    pub(crate) fn listener(&self) -> SocketAddrV4 {
        self.grant.turn_endpoint()
    }

    pub(crate) fn config(&self) -> RTCConfiguration {
        RTCConfigurationBuilder::new()
            .with_ice_transport_policy(RTCIceTransportPolicy::Relay)
            .with_bundle_policy(RTCBundlePolicy::MaxBundle)
            .with_rtcp_mux_policy(RTCRtcpMuxPolicy::Require)
            .with_ice_servers(vec![RTCIceServer {
                urls: vec![format!("turn:{}?transport=udp", self.listener())],
                username: self.username.clone(),
                credential: self.credential.clone(),
            }])
            .build()
    }

    pub(crate) fn policy(&self) -> &ExternalGrant {
        &self.grant
    }
}

pub(crate) fn configured() -> Option<Arc<ManagedRelay>> {
    POLICY
        .get_or_init(|| {
            let path = std::env::var_os("KAZE_RTC_MANAGED_CONFIG")?;
            ManagedRelay::load(Path::new(&path)).map(Arc::new)
        })
        .clone()
}

#[cfg(test)]
impl ManagedRelay {
    pub(crate) fn private_namespace_fixture() -> Arc<Self> {
        Arc::new(
            Self::from_config(Config {
                site: "https://call.test".into(),
                listener: "44.0.0.1:3478".parse().unwrap(),
                first_port: 42000,
                last_port: 42099,
                username: "hayate-local-test".into(),
                credential: "hayate-isolated-fixture".into(),
            })
            .unwrap(),
        )
    }
}
