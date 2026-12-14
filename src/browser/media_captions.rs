//! Plain-text WebVTT subtitles for the native player.
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Track {
    pub label: Arc<str>,
    pub cues: Vec<Cue>,
}

#[derive(Debug)]
pub(crate) struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: Arc<str>,
}

fn timestamp(value: &str) -> Option<f64> {
    let mut parts = value.rsplit(':');
    let seconds = parts.next()?.parse::<f64>().ok()?;
    let minutes = parts.next()?.parse::<u32>().ok()?;
    let hours = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    (parts.next().is_none() && (0.0..60.0).contains(&seconds) && minutes < 60 && hours < 1000)
        .then_some(f64::from(hours * 3600 + minutes * 60) + seconds)
}

pub(super) fn parse(bytes: &[u8]) -> Vec<Cue> {
    if bytes.len() > 2 * 1024 * 1024 {
        return vec![];
    }
    let Ok(input) = std::str::from_utf8(bytes) else {
        return vec![];
    };
    let input = input.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    if !input.starts_with("WEBVTT") {
        return vec![];
    }
    let mut cues = Vec::new();
    for block in input.split("\n\n").skip(1).take(10000) {
        let mut lines = block.trim().lines();
        let Some(first) = lines.next() else { continue };
        if first.starts_with("NOTE") {
            continue;
        }
        let timing = if first.contains("-->") {
            first
        } else {
            lines.next().unwrap_or_default()
        };
        let Some((start, end)) = timing.split_once("-->") else {
            continue;
        };
        let (Some(start), Some(end)) = (
            timestamp(start.trim()),
            end.split_whitespace().next().and_then(timestamp),
        ) else {
            continue;
        };
        if start >= end {
            continue;
        }
        let mut text = String::new();
        let mut tag = false;
        for ch in lines
            .take(3)
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            .take(1024)
        {
            match ch {
                '<' => tag = true,
                '>' => tag = false,
                _ if !tag && ch != '\0' => text.push(ch),
                _ => (),
            }
        }
        let text = text
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        if !text.is_empty() {
            cues.push(Cue {
                start,
                end,
                text: text.into(),
            });
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

#[test]
fn webvtt_parses_timed_unicode_and_rejects_bad_intervals() {
    let cues=parse("WEBVTT\r\n\r\nid\r\n00:00:00.500 --> 00:02.100 align:center\r\n<b>字幕</b> &amp; music\r\n\r\n00:03 --> 00:02\ninvalid".as_bytes());
    assert_eq!(cues.len(), 1);
    assert_eq!((cues[0].start, cues[0].end), (0.5, 2.1));
    assert_eq!(&*cues[0].text, "字幕 & music");
}
