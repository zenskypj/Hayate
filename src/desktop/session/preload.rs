//! At most one speculative link per foreground tab. No page is instantiated.
use super::{Duration, Instant, Network, Url};
use crate::browser::{
    USER_AGENT,
    fetch::{Credentials, FetchContext, FetchRequest, FetchTask, Redirect},
};

#[derive(Default)]
pub(super) struct Preload {
    pending: Option<(Instant, Url, Url)>,
    running: Option<(FetchContext, FetchTask)>,
}

fn candidate(source: &Url, link: &str) -> Option<Url> {
    let mut target = Url::parse(link).ok()?;
    target.set_fragment(None);
    (target.scheme() == "https"
        && target.origin() == source.origin()
        && target.username().is_empty()
        && target.password().is_none()
        && target.query().is_none()
        && target.path() != source.path())
    .then_some(target)
}

impl Preload {
    pub(super) fn delay(&self) -> Option<Duration> {
        self.pending
            .as_ref()
            .map(|(at, ..)| at.saturating_duration_since(Instant::now()))
            .or_else(|| self.running.as_ref().map(|_| Duration::from_millis(100)))
    }

    pub(super) fn schedule(&mut self, source: &Url, link: Option<&str>) {
        *self = Self::default();
        if let Some(target) = link.and_then(|s| candidate(source, s)) {
            self.pending = Some((
                Instant::now() + Duration::from_millis(500),
                source.clone(),
                target,
            ));
        }
    }

    pub(super) fn poll(&mut self, network: &Network, current: Option<&Url>) {
        if let Some((_, task)) = &self.running
            && !matches!(
                task.receiver.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            )
        {
            self.running = None;
        }
        if self
            .pending
            .as_ref()
            .is_none_or(|(at, ..)| *at > Instant::now())
        {
            return;
        }
        let (_, source, target) = self.pending.take().unwrap();
        if current != Some(&source)
            || crate::desktop::is_private()
            || !network.preferences().modules.preload
        {
            return;
        }
        let context = FetchContext::new(network.clone(), source, USER_AGENT);
        let mut headers = ureq::http::HeaderMap::new();
        headers.insert(
            "sec-purpose",
            ureq::http::HeaderValue::from_static("prefetch"),
        );
        // The existing fetch path handles partitioned HTTP caching and cancellation.
        if let Ok(task) = context.start(
            target,
            FetchRequest {
                method: ureq::http::Method::GET,
                headers,
                body: None,
                credentials: Credentials::Omit,
                same_origin_only: true,
                redirect: Redirect::Error,
            },
        ) {
            self.running = Some((context, task));
        }
    }
}

#[test]
fn restricts_link_targets() {
    let source = Url::parse("https://example.org/page").unwrap();
    assert_eq!(
        candidate(&source, "https://example.org/other#section")
            .unwrap()
            .as_str(),
        "https://example.org/other"
    );
    for link in [
        "http://example.org/path",
        "https://other.example/path",
        "https://example.org:444/path",
        "https://example.org/page#x",
        "https://example.org/action?save=1",
        "https://name@example.org/page2",
        "file:///test",
    ] {
        assert!(candidate(&source, link).is_none(), "{link}");
    }
}
