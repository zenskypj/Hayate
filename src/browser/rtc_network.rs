//! Pure policy for an optional managed, relay-only external RTC transport.
//! No DNS, socket, SDP parser or renderer-facing configuration. Relayed peers
//! must use allocations on the configured relay address within its port range.
//! Construct only from trusted browser UI state, never serialized page IPC.
use std::net::{Ipv4Addr, SocketAddrV4};

pub(super) struct ExternalGrant {
    origin: String,
    turn: SocketAddrV4,
    allocation_ports: std::ops::RangeInclusive<u16>,
}

impl ExternalGrant {
    /// committed_origin is the browser's exact canonical HTTPS origin (not a document URL).
    /// approved_origin is the browser's per-site opt-in, absent for Ask/Block.
    pub(super) fn from_browser(
        committed_origin: &str,
        approved_origin: Option<&str>,
        turn: SocketAddrV4,
        allocation_ports: std::ops::RangeInclusive<u16>,
    ) -> Option<Self> {
        if committed_origin.len() > 2048
            || !url::Url::parse(committed_origin).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host().is_some()
                    && url.origin().ascii_serialization() == committed_origin
            })
            || committed_origin.len() <= 8
            || approved_origin != Some(committed_origin)
            || !public_v4(*turn.ip())
            || turn.port() == 0
            || allocation_ports.is_empty()
            || *allocation_ports.start() < 1024
        {
            return None;
        }
        Some(Self {
            origin: committed_origin.to_owned(),
            turn,
            allocation_ports,
        })
    }

    pub(super) fn turn_endpoint(&self) -> SocketAddrV4 {
        self.turn
    }

    /// Only for a fully parsed numeric UDP relay candidate (no mDNS, related
    /// address, alternate protocol, hidden SDP candidates, or ICE redirects).
    pub(super) fn permits_relay(&self, committed_origin: &str, peer: SocketAddrV4) -> bool {
        self.origin == committed_origin
            && peer.ip() == self.turn.ip()
            && self.allocation_ports.contains(&peer.port())
    }
}

// Conservative v4-only initial implementation: reject entire special-purpose
// blocks (even when individual addresses within them are globally reachable).
fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(matches!(a, 0 | 10 | 127 | 224..=255)
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 0 || b == 168 || (b == 88 && c == 99)))
        || (a == 198 && (matches!(b, 18 | 19) || (b == 51 && c == 100)))
        || (a == 203 && b == 0 && c == 113))
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITE: &str = "https://call.example";
    #[test]
    fn trusted_grant_is_site_and_relay_scoped() {
        // Pure policy fixtures; no socket is ever opened.
        let turn = SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), 3478);
        let grant = |approved| ExternalGrant::from_browser(SITE, approved, turn, 40000..=40100);
        assert!(grant(None).is_none());
        assert!(grant(Some("https://other.example")).is_none());
        let grant = grant(Some(SITE)).unwrap();
        let peer = SocketAddrV4::new(*turn.ip(), 40000);
        assert_eq!(grant.turn_endpoint(), turn);
        assert!(grant.permits_relay(SITE, peer));
        assert!(!grant.permits_relay("https://other.example", peer));
        assert!(!grant.permits_relay(SITE, turn));
        assert!(!grant.permits_relay(SITE, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 40000)));
    }
    #[test]
    fn non_public_relays_do_not_grant_network_access() {
        for raw in [
            "0.0.0.0",
            "10.1.2.3",
            "127.0.0.1",
            "100.64.0.1",
            "169.254.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "198.18.1.1",
            "203.0.113.1",
            "239.1.2.3",
            "255.255.255.255",
        ] {
            let turn = SocketAddrV4::new(raw.parse().unwrap(), 3478);
            assert!(ExternalGrant::from_browser(SITE, Some(SITE), turn, 40000..=40100).is_none());
        }
    }
}

/// Import a deliberately narrow, non-trickle single-data-channel profile.
/// The stack sees only freshly constructed SDP, never untyped input or extensions.
impl ExternalGrant {
    pub(super) fn import_data_sdp(
        &self,
        origin: &str,
        kind: &str,
        raw: &str,
    ) -> Option<webrtc::peer_connection::RTCSessionDescription> {
        if self.origin != origin
            || !matches!(kind, "offer" | "answer")
            || raw.len() > 8192
            || !raw.is_ascii()
        {
            return None;
        }
        let mut attrs = std::collections::BTreeMap::new();
        let mut media = false;
        for (n, line) in raw.lines().enumerate() {
            if n >= 40 || line.len() > 512 || !line.bytes().all(|b| (32..127).contains(&b)) {
                return None;
            }
            let (key, value) = if let Some(a) = line.strip_prefix("a=") {
                let (key, val) = a.split_once(':').unwrap_or((a, ""));
                match (key, media) {
                    ("group" | "extmap-allow-mixed", false)
                    | ("fingerprint", _)
                    | (
                        "mid" | "setup" | "ice-ufrag" | "ice-pwd" | "sctp-port" | "candidate"
                        | "end-of-candidates" | "sendrecv" | "max-message-size",
                        true,
                    ) => (),
                    _ => return None,
                }
                (key, val)
            } else {
                let (k, v) = line.split_once('=')?;
                match (k, media) {
                    ("v" | "o" | "s" | "t", false) => (),
                    ("m", false) if v == "application 9 UDP/DTLS/SCTP webrtc-datachannel" => {
                        media = true
                    }
                    ("c", true) if v == "IN IP4 0.0.0.0" => (),
                    _ => return None,
                }
                (k, v)
            };
            if attrs.insert(key, value).is_some() {
                return None;
            }
        }
        let field = |k| attrs.get(k).copied();
        if field("v") != Some("0")
            || field("s") != Some("-")
            || field("t") != Some("0 0")
            || field("c").is_none()
            || field("sctp-port") != Some("5000")
        {
            return None;
        }
        let origin_parts: Vec<_> = field("o")?.split(' ').collect();
        let [_, sid, vers, "IN", "IP4", addr] = origin_parts.as_slice() else {
            return None;
        };
        if !matches!(*addr, "127.0.0.1" | "0.0.0.0") {
            return None;
        }
        let sid = sid.parse::<u64>().ok()?;
        let vers = vers.parse::<u64>().ok()?;
        let mid = field("mid")?;
        if mid.is_empty()
            || mid.len() > 16
            || !mid.bytes().all(|b| b.is_ascii_alphanumeric())
            || field("group").is_some_and(|g| g != format!("BUNDLE {mid}"))
        {
            return None;
        }
        let role = field("setup")?;
        if !matches!(
            (kind, role),
            ("offer", "actpass") | ("answer", "active" | "passive")
        ) {
            return None;
        }
        let cred = |v: &str, min| {
            (min..=128).contains(&v.len())
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        };
        let u = field("ice-ufrag")?;
        let p = field("ice-pwd")?;
        if !cred(u, 4) || !cred(p, 22) {
            return None;
        }
        let fp = field("fingerprint")?.strip_prefix("sha-256 ")?;
        if fp.len() != 95
            || !fp
                .split(':')
                .all(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
        for k in ["end-of-candidates", "sendrecv", "extmap-allow-mixed"] {
            if field(k).is_some_and(|s| !s.is_empty()) {
                return None;
            }
        }
        let max = field("max-message-size")
            .map(str::parse::<u32>)
            .transpose()
            .ok()?
            .unwrap_or(65536);
        let cand: Vec<_> = field("candidate")?.split(' ').collect();
        let [
            foundation,
            "1",
            transport,
            priority,
            ip,
            port,
            "typ",
            "relay",
            extras @ ..,
        ] = cand.as_slice()
        else {
            return None;
        };
        if !transport.eq_ignore_ascii_case("udp")
            || !cred(foundation, 1)
            || foundation.len() > 32
            || !matches!(extras, [] | ["raddr", "0.0.0.0", "rport", "0"])
        {
            return None;
        }
        let priority = priority.parse::<u32>().ok()?;
        let ip = ip.parse::<Ipv4Addr>().ok()?;
        let port = port.parse::<u16>().ok()?;
        if !self.permits_relay(origin, SocketAddrV4::new(ip, port)) {
            return None;
        }
        let clean = format!(
            "v=0\r\no=- {sid} {vers} IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\na=group:BUNDLE {mid}\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\na=mid:{mid}\r\na=setup:{role}\r\na=fingerprint:sha-256 {fp}\r\na=ice-ufrag:{u}\r\na=ice-pwd:{p}\r\na=sctp-port:5000\r\na=max-message-size:{max}\r\na=candidate:{foundation} 1 udp {priority} {ip} {port} typ relay\r\na=end-of-candidates\r\n"
        );
        use webrtc::peer_connection::RTCSessionDescription as Desc;
        if kind == "offer" {
            Desc::offer(clean).ok()
        } else {
            Desc::answer(clean).ok()
        }
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;
    #[test]
    fn managed_single_data_profile() {
        let site = "https://call.example";
        let turn = "8.8.8.8:3478".parse().unwrap();
        let grant = ExternalGrant::from_browser(site, Some(site), turn, 40000..=40100).unwrap();
        let fp = vec!["AB"; 32].join(":");
        let raw = format!(
            "v=0\r\no=- 123 456 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\na=mid:0\r\na=setup:actpass\r\na=fingerprint:sha-256 {fp}\r\na=ice-ufrag:ABCD\r\na=ice-pwd:abcdefghijklmnopqrstuvwxyz\r\na=sctp-port:5000\r\na=candidate:12 1 udp 1234 8.8.8.8 40010 typ relay\r\na=end-of-candidates\r\n"
        );
        let clean = grant.import_data_sdp(site, "offer", &raw).unwrap();
        assert!(clean.unmarshal().is_ok());
        assert!(!clean.sdp.contains("127.0.0.1"));
        assert!(
            grant
                .import_data_sdp(site, "answer", &raw.replace("actpass", "active"))
                .is_some()
        );
        assert!(
            grant
                .import_data_sdp("https://other.example", "offer", &raw)
                .is_none()
        );
        for s in [
            raw.replace("8.8.8.8", "192.168.0.1"),
            raw.replace("40010", "41000"),
            format!("{raw}a=candidate:13 1 udp 1234 8.8.8.8 40011 typ relay\r\n"),
            format!("{raw}a=rtcp:40010 IN IP4 8.8.8.8\r\n"),
            raw.replace("typ relay", "typ host"),
            raw.replace("IN IP4 0.0.0.0", "IN IP4 8.8.8.8"),
            raw.replace("typ relay", "typ relay raddr 8.8.8.8 rport 40011"),
        ] {
            assert!(grant.import_data_sdp(site, "offer", &s).is_none());
        }
    }
}

impl ExternalGrant {
    /// Offline import for fully gathered, single-transport BUNDLE profiles. No
    /// page-selected ICE servers, separate RTCP endpoints, or further candidates.
    pub(super) fn import_call_sdp(
        &self,
        origin: &str,
        kind: &str,
        raw: &str,
    ) -> Option<webrtc::peer_connection::RTCSessionDescription> {
        use std::collections::BTreeSet;
        if raw.len() > 16_384
            || raw.lines().count() > 120
            || !raw
                .lines()
                .all(|l| l.len() <= 512 && l.bytes().all(|b| (32..127).contains(&b)))
        {
            return None;
        }
        let lines = raw.lines().collect::<Vec<_>>();
        let first = lines.iter().position(|l| l.starts_with("m="))?;
        let head = &lines[..first];
        let mut ix = (first..lines.len())
            .filter(|&i| lines[i].starts_with("m="))
            .collect::<Vec<_>>();
        if ix.len() > 3 {
            return None;
        }
        ix.push(lines.len());
        let mut bundle = None;
        let mut hdr = String::new();
        for l in head {
            if let Some(g) = l.strip_prefix("a=group:BUNDLE ") {
                if bundle.replace(g).is_some() {
                    return None;
                }
            } else {
                hdr.push_str(l);
                hdr.push_str("\r\n");
            }
        }
        let mut mids = Vec::new();
        let mut media_seen = BTreeSet::new();
        let mut shared = None;
        let mut fallback = None;
        let mut cleaned = String::new();
        for (i, w) in ix.windows(2).enumerate() {
            let section = &lines[w[0]..w[1]];
            let m = section[0];
            let fields = m.strip_prefix("m=")?.split(' ').collect::<Vec<_>>();
            let [media, "9", proto, payload] = fields.as_slice() else {
                return None;
            };
            if !media_seen.insert(*media) {
                return None;
            }
            match (*media, *proto, *payload) {
                ("audio", "UDP/TLS/RTP/SAVPF", "0")
                | ("application", "UDP/DTLS/SCTP", "webrtc-datachannel") => (),
                ("video", "UDP/TLS/RTP/SAVPF", p)
                    if p.parse::<u8>()
                        .ok()
                        .is_some_and(|pt| (96..=127).contains(&pt) && pt.to_string() == p) =>
                {
                    ()
                }
                _ => return None,
            }
            let data = *media == "application";
            let mut extra = Vec::new();
            let mut keys = BTreeSet::new();
            let mut projection =
                format!("{hdr}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n");
            let mut cand = None;
            let mut companion = None;
            let mut mid = None;
            let mut source = None;
            for &l in &section[1..] {
                if let Some(v) = l.strip_prefix("a=candidate:") {
                    let f = v.split(' ').collect::<Vec<_>>();
                    if f.len() < 8 {
                        return None;
                    }
                    match f[1] {
                        "1" => {
                            if cand.replace(v).is_some() {
                                return None;
                            }
                        }
                        "2" => {
                            if companion.replace(f).is_some() {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                    continue;
                }
                if let Some(v) = l.strip_prefix("a=mid:") {
                    mid = Some(v)
                }
                let k = l.split(':').next()?;
                if matches!(
                    k,
                    "a=mid"
                        | "a=setup"
                        | "a=fingerprint"
                        | "a=ice-ufrag"
                        | "a=ice-pwd"
                        | "a=end-of-candidates"
                ) || l.starts_with("c=")
                    || data && matches!(k, "a=sctp-port" | "a=max-message-size" | "a=sendrecv")
                {
                    projection.push_str(l);
                    projection.push_str("\r\n");
                    continue;
                }
                if data {
                    return None;
                }
                let tok = |s: &str| {
                    !s.is_empty()
                        && s.len() <= 80
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                };
                let mut uniq = k.to_owned();
                match k {
                    "a=rtcp-mux" | "a=rtcp-rsize" if l == k => (),
                    "a=sendrecv" | "a=sendonly" | "a=recvonly" | "a=inactive" if l == k => {
                        uniq = "direction".into()
                    }
                    "a=rtpmap"
                        if *media == "audio"
                            && matches!(l, "a=rtpmap:0 PCMU/8000" | "a=rtpmap:0 PCMU/8000/1") =>
                    {
                        ()
                    }
                    "a=rtpmap"
                        if *media == "video" && l == format!("a=rtpmap:{payload} H264/90000") =>
                    {
                        ()
                    }
                    "a=fmtp" if *media == "video" => {
                        let v = l.strip_prefix(&format!("a=fmtp:{payload} "))?;
                        let parts = v.split(';').collect::<Vec<_>>();
                        if parts.len() != 3
                            || !parts.contains(&"level-asymmetry-allowed=1")
                            || !parts.contains(&"packetization-mode=1")
                            || !parts.iter().any(|v| {
                                matches!(*v, "profile-level-id=42001f" | "profile-level-id=42e01f")
                            })
                        {
                            return None;
                        }
                    }
                    "a=msid" => {
                        let v = l.strip_prefix("a=msid:")?.split(' ').collect::<Vec<_>>();
                        if v.len() != 2 || !v.iter().all(|s| tok(s)) {
                            return None;
                        }
                    }
                    "a=ssrc" => {
                        let (id, tag) = l.strip_prefix("a=ssrc:")?.split_once(' ')?;
                        let n = id.parse::<u32>().ok()?;
                        if source.replace(n).is_some_and(|old| old != n) {
                            return None;
                        }
                        let (k, val) = tag.split_once(':')?;
                        match k {
                            "msid" => {
                                let (s, t) = val.split_once(' ')?;
                                if !tok(s) || !tok(t) {
                                    return None;
                                }
                            }
                            "label" | "mslabel" | "cname" if tok(val) => (),
                            _ => return None,
                        }
                        uniq = format!("ssrc-{k}");
                    }
                    _ => return None,
                }
                if !keys.insert(uniq) {
                    return None;
                }
                extra.push(l);
            }
            if !data
                && (!keys.contains("a=rtcp-mux")
                    || !keys.contains("a=rtpmap")
                    || !keys.contains("direction")
                    || (*media == "video" && !keys.contains("a=fmtp")))
            {
                return None;
            }
            if !data {
                projection.push_str("a=sctp-port:5000\r\n")
            }
            if (i > 0 && cand.is_some()) || (cand.is_none() && companion.is_some()) {
                return None;
            }
            let c = cand.or(fallback)?;
            if let Some(f) = companion {
                let p = c.split(' ').collect::<Vec<_>>();
                if p.len() != f.len()
                    || p[0] != f[0]
                    || p[2] != f[2]
                    || f[3].parse::<u32>().is_err()
                    || p[4..] != f[4..]
                {
                    return None;
                }
            }
            fallback = Some(c);
            projection.push_str(&format!("a=candidate:{c}\r\n"));
            let d = self.import_data_sdp(origin, kind, &projection)?;
            let mid = mid?;
            if mids.contains(&mid) {
                return None;
            }
            mids.push(mid);
            let transport = d
                .sdp
                .lines()
                .filter(|l| {
                    ["a=setup:", "a=ice-pwd:", "a=ice-ufrag:", "a=fingerprint:"]
                        .iter()
                        .any(|p| l.starts_with(p))
                })
                .collect::<Vec<_>>()
                .join("\r\n");
            if shared.as_ref().is_some_and(|s| s != &transport) {
                return None;
            }
            shared = Some(transport);
            if i == 0 {
                cleaned = d.sdp.split("a=group:BUNDLE ").next()?.into();
                cleaned.push_str(&format!("a=group:BUNDLE {}\r\n", bundle?));
            }
            cleaned.push_str(m);
            cleaned.push_str("\r\n");
            for l in d.sdp.lines().skip_while(|l| !l.starts_with("m=")).skip(1) {
                if !data && (l.starts_with("a=sctp-port:") || l.starts_with("a=max-message-size:"))
                    || i != 0 && (l.starts_with("a=candidate:") || l == "a=end-of-candidates")
                {
                    continue;
                }
                cleaned.push_str(l);
                cleaned.push_str("\r\n");
            }
            for l in extra {
                cleaned.push_str(l);
                cleaned.push_str("\r\n")
            }
        }
        if bundle? != mids.join(" ") {
            return None;
        }
        use webrtc::peer_connection::RTCSessionDescription as D;
        let d = if kind == "offer" {
            D::offer(cleaned)
        } else {
            D::answer(cleaned)
        }
        .ok()?;
        (d.unmarshal().ok()?.media_descriptions.len() == mids.len()).then_some(d)
    }
}

#[cfg(test)]
mod call_tests {
    use super::*;
    #[test]
    fn bundled_call_roundtrips_only_managed_media() {
        let site = "https://call.example";
        let grant = ExternalGrant::from_browser(
            site,
            Some(site),
            "8.8.8.8:3478".parse().unwrap(),
            40000..=40100,
        )
        .unwrap();
        let fp = vec!["AB"; 32].join(":");
        let trans = format!(
            "c=IN IP4 0.0.0.0\r\na=setup:actpass\r\na=fingerprint:sha-256 {fp}\r\na=ice-ufrag:ABCD\r\na=ice-pwd:abcdefghijklmnopqrstuvwxyz\r\n"
        );
        let raw = format!(
            "v=0\r\no=- 123 456 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0 1 2\r\nm=audio 9 UDP/TLS/RTP/SAVPF 0\r\n{trans}a=mid:0\r\na=rtcp-mux\r\na=rtcp-rsize\r\na=sendrecv\r\na=rtpmap:0 PCMU/8000\r\na=ssrc:4321 cname:hayate\r\na=candidate:12 1 udp 1234 8.8.8.8 40010 typ relay\r\na=candidate:12 2 udp 1233 8.8.8.8 40010 typ relay\r\na=end-of-candidates\r\nm=video 9 UDP/TLS/RTP/SAVPF 102\r\n{trans}a=mid:1\r\na=sendrecv\r\na=rtcp-mux\r\na=rtpmap:102 H264/90000\r\na=fmtp:102 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n{trans}a=mid:2\r\na=sctp-port:5000\r\n"
        );
        // Real gatherers can attach a session-level fingerprint and expose local
        // related addresses. Only the locally-minted export route strips these.
        let local = raw
            .replace(&format!("a=fingerprint:sha-256 {fp}\r\n"), "")
            .replace(
                "a=group:BUNDLE",
                &format!("a=fingerprint:sha-256 {fp}\r\na=extmap-allow-mixed\r\na=group:BUNDLE"),
            )
            .replace(" typ relay\r\n", " typ relay raddr 8.8.8.8 rport 32999\r\n")
            .replace(
                "a=candidate:12 1",
                "a=candidate:9 1 udp 214 10.0.0.4 33456 typ host\r\na=candidate:12 1",
            );
        assert!(grant.import_call_sdp(site, "offer", &local).is_none());
        let exported = grant.export_gathered_sdp(site, "offer", &local).unwrap();
        for hidden in ["32999", "10.0.0.4", "raddr", "extmap-allow-mixed"] {
            assert!(!exported.contains(hidden));
        }
        assert!(grant.import_call_sdp(site, "offer", &exported).is_some());
        let local_answer = local
            .replace("actpass", "active")
            .replace("a=group:BUNDLE", "a=msid-semantic:WMS *\r\na=group:BUNDLE");
        assert!(
            grant
                .import_call_sdp(site, "answer", &local_answer)
                .is_none()
        );
        let answer = grant
            .export_gathered_sdp(site, "answer", &local_answer)
            .unwrap();
        assert!(!answer.contains("msid-semantic"));
        assert!(grant.import_call_sdp(site, "answer", &answer).is_some());

        let offer = grant.import_call_sdp(site, "offer", &raw).unwrap();
        assert_eq!(offer.sdp.matches("a=candidate:").count(), 1);
        assert_eq!(offer.unmarshal().unwrap().media_descriptions.len(), 3);
        assert!(
            grant
                .import_call_sdp(site, "answer", &raw.replace("actpass", "passive"))
                .is_some()
        );
        for bad in [
            raw.replace("2 udp 1233 8.8.8.8", "2 udp 1233 127.0.0.1"),
            raw.replace("H264/90000", "VP8/90000"),
            raw.replace("42001f", "64001f"),
            raw.replace("BUNDLE 0 1 2", "BUNDLE 2 1 0"),
            raw.replace("a=mid:1", "a=mid:1\r\na=rtcp:40011 IN IP4 8.8.8.8"),
        ] {
            assert!(grant.import_call_sdp(site, "offer", &bad).is_none());
        }
    }
}

impl ExternalGrant {
    /// Export only descriptions returned by the browser-owned transport's local
    /// gatherer; this is NOT an incoming signaling API. Return clean SDP text.
    pub(super) fn export_gathered_sdp(
        &self,
        origin: &str,
        kind: &str,
        locally_minted_raw: &str,
    ) -> Option<String> {
        let raw = locally_minted_raw;
        if raw.len() > 32 * 1024
            || raw.lines().count() > 200
            || !raw
                .lines()
                .all(|l| l.len() <= 512 && l.bytes().all(|b| (32..127).contains(&b)))
        {
            return None;
        }
        let mut fp = None;
        let mut in_media = false;
        let mut selected = false;
        let mut section = 0;
        let mut clean = String::new();
        for l in raw.lines() {
            // rtc emits an optional wildcard stream semantic in answers.
            // Media-level stream IDs remain intact; the external profile does not need this wildcard.
            if !in_media && matches!(l, "a=extmap-allow-mixed" | "a=msid-semantic:WMS *") {
                continue;
            }
            if !in_media && l.starts_with("a=fingerprint:") {
                if fp.replace(l).is_some() {
                    return None;
                }
                continue;
            }
            if l.starts_with("m=") {
                in_media = true;
                section += 1;
                clean.push_str(l);
                clean.push_str("\r\n");
                if let Some(f) = fp {
                    clean.push_str(f);
                    clean.push_str("\r\n")
                }
                continue;
            }
            if let Some(v) = l.strip_prefix("a=candidate:") {
                if section != 1 || selected {
                    continue;
                }
                let fields = v.split(' ').collect::<Vec<_>>();
                let [
                    foundation,
                    "1",
                    proto,
                    priority,
                    addr,
                    port,
                    "typ",
                    "relay",
                    ..,
                ] = fields.as_slice()
                else {
                    continue;
                };
                if !proto.eq_ignore_ascii_case("udp") {
                    continue;
                }
                let Ok(ip) = addr.parse::<Ipv4Addr>() else {
                    continue;
                };
                let Ok(port) = port.parse::<u16>() else {
                    continue;
                };
                if !self.permits_relay(origin, SocketAddrV4::new(ip, port)) {
                    continue;
                }
                clean.push_str(&format!(
                    "a=candidate:{foundation} 1 udp {priority} {ip} {port} typ relay\r\n"
                ));
                selected = true;
                continue;
            }
            clean.push_str(l);
            clean.push_str("\r\n");
        }
        if !selected {
            return None;
        }
        self.import_call_sdp(origin, kind, &clean).map(|d| d.sdp)
    }
}
