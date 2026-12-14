//! Only the page loader resolves playlist URLs. Decoders see individual media bytes.
use super::{resource_address, video_service::MAX_SOURCE_BYTES};
use std::{io, time::Duration};
use url::Url;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unsupported HLS playlist")
}

struct Segment {
    url: Url,
    seconds: f64,
    init: Option<Url>,
}

#[derive(Default)]
struct Playlist {
    variant: Option<Url>,
    segments: Vec<Segment>,
    sequence: u64,
    target: u32,
    ended: bool,
}

fn parse(base: &Url, bytes: &[u8]) -> io::Result<Playlist> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut lines = std::str::from_utf8(bytes)
        .map_err(|_| invalid())?
        .lines()
        .map(str::trim);
    if lines.next() != Some("#EXTM3U") {
        return Err(invalid());
    }
    let resolve = |name: &str| resource_address(base, name).ok_or_else(invalid);
    let mut url_budget = 32 * 1024 * 1024usize;
    let mut list = Playlist::default();
    let mut seconds = None;
    let mut init = None;
    let mut variant = false;
    for line in lines {
        if let Some(value) = line.strip_prefix("#EXTINF:") {
            seconds = Some(
                value
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .parse::<f64>()
                    .ok()
                    .filter(|v| *v > 0.0 && *v <= u32::MAX as f64)
                    .ok_or_else(invalid)?,
            );
        } else if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            list.sequence = value.parse().map_err(|_| invalid())?;
        } else if let Some(value) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            list.target = value.parse().map_err(|_| invalid())?;
        } else if line == "#EXT-X-ENDLIST" {
            list.ended = true;
        } else if line.starts_with("#EXT-X-STREAM-INF:") {
            variant = true;
        } else if let Some(value) = line.strip_prefix("#EXT-X-MAP:") {
            if value.contains("BYTERANGE=") {
                return Err(invalid());
            }
            let name = value
                .strip_prefix("URI=\"")
                .and_then(|s| s.split_once('"'))
                .ok_or_else(invalid)?
                .0;
            init = Some(resolve(name)?);
        } else if line.starts_with("#EXT-X-BYTERANGE:")
            || (line.starts_with("#EXT-X-KEY:") && line != "#EXT-X-KEY:METHOD=NONE")
        {
            return Err(invalid());
        } else if !line.is_empty() && !line.starts_with('#') {
            if variant {
                list.variant = Some(resolve(line)?);
                return Ok(list);
            }
            if list.segments.len() >= 100_000 {
                return Err(invalid());
            }
            let url = resolve(line)?;
            url_budget = url_budget
                .checked_sub(url.as_str().len() + init.as_ref().map_or(0, |u| u.as_str().len()))
                .ok_or_else(invalid)?;
            list.segments.push(Segment {
                url,
                seconds: seconds.take().ok_or_else(invalid)?,
                init: init.clone(),
            });
        }
    }
    if list.segments.is_empty() && (list.ended || list.target == 0) {
        return Err(invalid());
    }
    Ok(list)
}

pub(super) fn play(
    mut base: Url,
    mut manifest: Vec<u8>,
    offset: Duration,
    mut fetch: impl FnMut(Url) -> Option<(Url, Vec<u8>)>,
    mut decode: impl FnMut(&[u8], Duration, f64) -> io::Result<()>,
    mut stopped: impl FnMut(Duration) -> bool,
) -> io::Result<()> {
    let mut next = None;
    let mut skip = offset.as_secs_f64();
    let mut depth = 0;
    let mut init: Option<(Url, Vec<u8>)> = None;
    let mut live = false;
    loop {
        let list = parse(&base, &manifest)?;
        if let Some(url) = list.variant {
            depth += 1;
            if depth > 4 || next.is_some() {
                return Err(invalid());
            }
            (base, manifest) = fetch(url).ok_or_else(invalid)?;
            continue;
        }
        live |= !list.ended;
        let duration = if live {
            f64::INFINITY
        } else {
            list.segments.iter().map(|s| s.seconds).sum()
        };
        if live && next.is_none() {
            skip = 0.0;
            next = Some(
                list.sequence
                    .checked_add(list.segments.len().saturating_sub(3) as u64)
                    .ok_or_else(invalid)?,
            );
        }
        let mut advanced = false;
        for (i, segment) in list.segments.into_iter().enumerate() {
            if stopped(Duration::ZERO) {
                return Ok(());
            }
            let seq = list.sequence.checked_add(i as u64).ok_or_else(invalid)?;
            if next.is_some_and(|n| seq < n) {
                continue;
            }
            next = Some(seq.checked_add(1).ok_or_else(invalid)?);
            if skip >= segment.seconds {
                skip -= segment.seconds;
                continue;
            }
            let mut data = if let Some(url) = segment.init {
                if init.as_ref().is_none_or(|(key, _)| *key != url) {
                    let (_, bytes) = fetch(url.clone()).ok_or_else(invalid)?;
                    init = Some((url, bytes));
                }
                init.as_ref().unwrap().1.clone()
            } else {
                Vec::new()
            };
            let (_, mut bytes) = fetch(segment.url).ok_or_else(invalid)?;
            if data.len() + bytes.len() > MAX_SOURCE_BYTES {
                return Err(invalid());
            }
            if data.is_empty() {
                data = bytes;
            } else {
                data.append(&mut bytes);
            }
            advanced = true;
            decode(&data, Duration::from_secs_f64(skip), duration)?;
            skip = 0.0;
        }
        if list.ended {
            return Ok(());
        }
        let delay = Duration::from_millis(u64::from(list.target.clamp(1, 20)) * 500);
        let mut retries = 0;
        loop {
            if stopped(if advanced && retries == 0 {
                Duration::ZERO
            } else {
                delay
            }) {
                return Ok(());
            }
            if let Some(new) = fetch(base.clone()) {
                (base, manifest) = new;
                break;
            }
            retries += 1;
            if retries == 3 {
                return Err(invalid());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://test.example/media/index.m3u8").unwrap()
    }

    #[test]
    fn master_redirect_and_vod_seek_with_initialization() {
        let mut requests = vec![];
        let mut decoded = vec![];
        play(base(), b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500\nlow/list\n".to_vec(),
            Duration::from_millis(1750),
            |url| {
                requests.push(url.path().to_owned());
                if url.path() == "/media/low/list" {
                    Some((url.join("/cdn/list").unwrap(), b"#EXTM3U\n#EXT-X-MAP:URI=\"init\"\n#EXTINF:1.5,\na\n#EXTINF:2,\nb\n#EXTINF:2,\nc\n#EXT-X-ENDLIST".to_vec()))
                } else {
                    let bytes = url.path().as_bytes()[5..].to_vec();
                    Some((url,bytes))
                }
            },
            |bytes, offset, duration| {
                assert_eq!(duration,5.5);
                decoded.push((bytes.to_vec(),offset.as_millis()));
                Ok(())
            }, |_| false).unwrap();
        assert_eq!(
            requests,
            ["/media/low/list", "/cdn/init", "/cdn/b", "/cdn/c"]
        );
        assert_eq!(decoded, [(b"initb".to_vec(), 250), (b"initc".to_vec(), 0)]);
    }

    #[test]
    fn sliding_live_window_retries_and_deduplicates_until_end() {
        let mut refreshes = 0;
        let mut seen = vec![];
        play(base(), b"#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:9\n#EXTINF:1,\na\n#EXTINF:1,\nb\n#EXTINF:1,\nc\n#EXTINF:1,\nd".to_vec(),
            Duration::ZERO,
            |url| {
                if url == base() {
                    refreshes += 1;
                    if refreshes == 1 {return None;}
                    return Some((url,b"#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:12\n#EXTINF:1,\nd\n#EXTINF:1,\ne\n#EXT-X-ENDLIST".to_vec()));
                }
                seen.push(url.path().to_owned());
                Some((url,vec![1]))
            }, |_,_,duration| { assert_eq!(duration,f64::INFINITY); Ok(()) }, |_| false).unwrap();
        assert_eq!(seen, ["/media/b", "/media/c", "/media/d", "/media/e"]);
    }

    #[test]
    fn rejects_encryption_ranges_and_non_network_segments() {
        for body in [
            "#EXT-X-KEY:METHOD=AES-128\n#EXTINF:1,\na",
            "#EXTINF:1,\n#EXT-X-BYTERANGE:5@0\na",
            "#EXTINF:1,\nfile:///tmp/a",
            "#EXTINF:NaN,\na",
        ] {
            assert!(parse(&base(), format!("#EXTM3U\n{body}").as_bytes()).is_err());
        }
    }
}
