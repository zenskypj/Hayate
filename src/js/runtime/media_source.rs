use super::*;
use crate::{
    browser::media_source::{LIMIT, Shared},
    html::NodeId,
};

pub(super) struct Registration {
    pub(super) callback: Value,
    attached: Option<NodeId>,
    revoked: bool,
    data: Shared,
}

impl crate::js::runtime::dom::ScriptPage {
    pub(crate) fn media_source(&self, url: &Url, node: NodeId) -> Option<Shared> {
        self.realm
            .workers
            .media
            .get(url.as_str())
            .filter(|r| r.attached == Some(node))
            .map(|r| r.data.clone())
    }
}

impl Realm {
    // An attached MediaSource is selected before the first decoded frame.
    // Revoking the object URL only prevents future attachments.
    pub(in crate::js::runtime) fn attached_mse_url(&self, node: NodeId) -> Option<&str> {
        if !self.get_video_stream(node).nullish() {
            return None;
        }
        self.workers.media.iter().find_map(|(url, registration)| {
            (registration.attached == Some(node)).then_some(url.as_str())
        })
    }

    pub(in crate::js::runtime) fn install_mse(&mut self) {
        let method = self.function_builtin("MediaSource", 4, Native::Worker(Method::MediaSource));
        if let Ok(install) = self.evaluate_builtin(&crate::js::runtime::scripts::MEDIA_SOURCE)
            && let Ok(keys) = self.evaluate_builtin(&crate::js::runtime::scripts::CLEAR_KEY)
        {
            let _ = self.call(install, Value::Undefined, vec![Value::Object(method), keys]);
        }
    }

    pub(in crate::js::runtime) fn attach_mse(&mut self, node: NodeId, next: Option<&str>) {
        let mut calls = vec![];
        self.workers.media.retain(|url, r| {
            if r.attached == Some(node) {
                r.attached = None;
                r.data.lock().unwrap().closed = true;
                calls.push((r.callback.clone(), false));
                if r.revoked {
                    return false;
                }
            }
            if !r.revoked && next == Some(url.as_str()) && r.attached.is_none() {
                r.data = Shared::default();
                r.attached = Some(node);
                calls.push((r.callback.clone(), true));
            }
            true
        });
        for (callback, open) in calls {
            if let Ok(element) = self.dom_wrapper(node) {
                let _ = self.call(
                    callback,
                    Value::Undefined,
                    vec![Value::Boolean(open), Value::Object(element)],
                );
            }
        }
    }

    pub(super) fn revoke_mse(&mut self, url: &str) {
        if let Some(r) = self.workers.media.get_mut(url) {
            r.revoked = true;
            if r.attached.is_none() {
                self.workers.media.remove(url);
            }
        }
    }

    pub(super) fn mse_native(&mut self, args: Vec<Value>) -> RuntimeResult<Value> {
        let arg = |n: usize| args.get(n).cloned().unwrap_or(Value::Undefined);
        let op = self.as_string(arg(0))?.to_string_lossy();
        let key = self.as_string(arg(1))?.to_string_lossy();
        if op == "secure" {
            let url = &self.dom.as_ref().unwrap().location;
            return Ok(Value::Boolean(
                url.scheme() == "https"
                    || (url.scheme() == "http"
                        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))),
            ));
        }
        if op == "support" {
            let mime = key
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            return Ok(Value::Boolean(
                matches!(
                    mime.as_str(),
                    "video/mp4"
                        | "audio/mp4"
                        | "video/webm"
                        | "audio/webm"
                        | "audio/mpeg"
                        | "audio/aac"
                ) && !crate::browser::video_service::supported_type(&key).is_empty(),
            ));
        }
        if op == "register" {
            if self.workers.media.len() >= 32 || !self.workers.urls.contains_key(&key) {
                return Ok(Value::Boolean(false));
            }
            self.workers.media.insert(
                key,
                Registration {
                    callback: arg(2),
                    attached: None,
                    revoked: false,
                    data: Shared::default(),
                },
            );
            return Ok(Value::Boolean(true));
        }
        let Some(reg) = self.workers.media.get(&key) else {
            return Ok(Value::Boolean(false));
        };
        let data = reg.data.clone();
        let track = usize::from(arg(2) == Value::Boolean(true));
        let mut state = data.lock().unwrap();
        if matches!(op.as_str(), "add" | "drop" | "append" | "end")
            && std::env::var_os("KAZE_TRACE").is_some()
        {
            eprintln!(
                "KAZE_MSE {op} track={track} buffered_bytes={}",
                state.size()
            );
        }
        match op.as_str() {
            "add" | "drop" => {
                state.reset_timeline(track);
                state.tracks[track] = (op == "add").then(Vec::new);
                state.keys[track] = None;
                state.kids[track] = None;
            }
            "kid" => {
                let kid = state.kids[track];
                drop(state);
                return match kid {
                    Some(id) => self.byte_array(id.to_vec()),
                    None => Ok(Value::Null),
                };
            }
            "key" => {
                state.keys[track] = if let Value::Object(id) = arg(3) {
                    self.buffer_source(id).and_then(|b| b.try_into().ok())
                } else {
                    None
                };
            }
            "end" => {
                state.ended = true;
                return Ok(Value::Boolean(true));
            }
            "duration" => {
                if let Value::Number(value) = arg(3) {
                    state.duration = Some(value);
                }
                return Ok(Value::Number(state.duration.unwrap_or(
                    if state.ended && state.decoded > 0.0 {
                        state.decoded
                    } else {
                        f64::NAN
                    },
                )));
            }
            "buffered" => {
                let index = matches!(arg(2), Value::Boolean(_)).then_some(track);
                return Ok(Value::Number(state.buffered(index)));
            }
            "append" => {
                let Value::Object(id) = arg(3) else {
                    return Err(Error::new(ErrorKind::Type, "BufferSource required").into());
                };
                let bytes = self
                    .buffer_source(id)
                    .ok_or_else(|| Error::new(ErrorKind::Type, "Invalid BufferSource"))?;
                let other: usize = self
                    .workers
                    .media
                    .values()
                    .filter(|r| !Arc::ptr_eq(&data, &r.data))
                    .map(|r| r.data.lock().unwrap().size())
                    .sum();
                if state.duplicate(track, bytes) && !state.ended {
                    return Ok(Value::Boolean(true));
                }
                if other + state.size() + bytes.len() > LIMIT || !state.append(track, bytes) {
                    return Ok(Value::Boolean(false));
                }
                let kid = crate::browser::clear_key::kid(state.tracks[track].as_ref().unwrap());
                if kid != state.kids[track] {
                    state.keys[track] = None;
                    state.kids[track] = kid;
                }
                state.ended = false;
            }
            _ => return Ok(Value::Boolean(false)),
        }
        state.generation = state.generation.wrapping_add(1);
        Ok(Value::Boolean(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::{Limits, ScriptPage};

    #[test]
    fn media_ranges_snapshot_before_decoding() {
        let mut page = ScriptPage::parse("<audio></audio>", Limits::default());
        page.set_location(&Url::parse("https://example.test/").unwrap());
        page.evaluate(
            r#"
            var el = document.querySelector('audio'), source = new MediaSource();
            var before = el.seekable, caught = '';
            try { before.start(0); } catch (e) { caught = e.name; }
            source.onsourceopen = () => { source.duration = 12; };
            el.src = URL.createObjectURL(source);
        "#,
        )
        .unwrap();
        for _ in 0..6 {
            page.poll_timer();
        }
        assert_eq!(
            page.evaluate("[caught,before.length,el.buffered.length,el.seekable instanceof TimeRanges,el.seekable.start(0),el.seekable.end(0)].join(',')").unwrap(),
            Value::String("IndexSizeError,0,0,true,0,12".into())
        );
    }

    #[test]
    fn video_media_source_appends_views_and_detaches() {
        let mut page = ScriptPage::parse("<video></video>", Limits::default());
        page.set_location(&Url::parse("https://example.test/").unwrap());
        assert_eq!(
            page.evaluate("typeof MediaSource").unwrap(),
            Value::String("function".into())
        );
        page.evaluate(
            r#"
            var video = document.querySelector('video'), media = new MediaSource(), events = [];
            var url = URL.createObjectURL(media);
            media.addEventListener('sourceopen', () => {
                if (video.currentSrc !== url) throw new Error("missing selected MSE URL");
                events.push(media.readyState);
                URL.revokeObjectURL(url);
                var buffer = media.addSourceBuffer('video/mp4; codecs="avc1.42E01E"');
                buffer.onupdateend = () => {events.push('updateend'); media.endOfStream()};
                buffer.appendBuffer(new Uint8Array([1,2,3,4]).subarray(1,3));
                events.push(buffer.updating);
            });
            media.onsourceended = () => events.push(media.readyState);
            media.onsourceclose = () => events.push(media.readyState);
            video.src = url;
        "#,
        )
        .unwrap();
        for _ in 0..12 {
            page.poll_timer();
        }
        assert_eq!(
            page.evaluate("events.join(',')").unwrap(),
            Value::String("open,true,updateend,ended".into()),
            "{:?}",
            page.errors()
        );
        assert_eq!(
            page.evaluate("video.currentSrc === url").unwrap(),
            Value::Boolean(true)
        );
        let reg = page.realm.workers.media.values().next().unwrap();
        assert_eq!(
            reg.data.lock().unwrap().tracks[0].as_deref(),
            Some(&[2, 3][..])
        );
        page.evaluate("video.src='other.mp4'").unwrap();
        assert_eq!(
            page.evaluate("video.currentSrc === url").unwrap(),
            Value::Boolean(false)
        );
        for _ in 0..4 {
            page.poll_timer();
        }
        assert_eq!(
            page.evaluate("events.pop()").unwrap(),
            Value::String("closed".into())
        );
        assert!(page.realm.workers.media.is_empty());
    }
}
