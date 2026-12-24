use crate::hash::{HashMap, HashSet};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use url::Url;

use crate::{
    css::{MediaQueries, Viewport, image_source_size},
    html::{Document, Node, NodeId},
    layout::{LayoutPage, Rect},
    resources::{ImageRequest, RasterImage, Resources},
};

use super::{
    AssetSource, ImageLoading, Kind, Load, Media, Network, referrer::Policy, resource_address,
};

const MAX_FALLBACKS: usize = 5;
const WORKERS: usize = 4;
const PAGE_PIXELS: u64 = 96_000_000;
const LAZY_PREFETCH_MARGIN: f64 = 400.0;

type ImageJob = ((Vec<Url>, Policy), Vec<(NodeId, bool)>);
type ImageResult = (usize, Option<(usize, RasterImage)>);

pub(super) struct PendingImages {
    jobs: Arc<Vec<ImageJob>>,
    queue: Arc<Mutex<Vec<usize>>>,
    bounds: Vec<(usize, Rect)>,
    results: mpsc::Receiver<ImageResult>,
    cancel: Arc<AtomicBool>,
}

impl PendingImages {
    pub(super) fn start(
        load: &Load<'_>,
        jobs: Vec<ImageJob>,
        assets: &Resources,
        secure: bool,
    ) -> Option<Self> {
        if jobs.is_empty() || load.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let mut seen = HashSet::default();
        let pixels: u64 = assets
            .images
            .values()
            .chain(assets.backgrounds.values())
            .filter(|image| seen.insert(Arc::as_ptr(image)))
            .map(|image| image.pixel_count())
            .sum();
        crate::console_log::event(
            "images",
            format_args!("queued={} workers={}", jobs.len(), WORKERS.min(jobs.len())),
        );
        let jobs = Arc::new(jobs);
        let cancel = Arc::new(AtomicBool::new(false));
        let queue = Arc::new(Mutex::new((0..jobs.len()).rev().collect::<Vec<_>>()));
        // Interactive pages may be busy laying out an article while images
        // arrive. Only synchronous callers need a deadline for the entire batch.
        let deadline =
            (!load.network.progressive_images).then(|| Instant::now() + Duration::from_secs(15));
        // Reserve pixels before enqueueing. This bounds queued and displayed
        // images together without blocking downloads after four thumbnails.
        let remaining = Arc::new(AtomicU64::new(PAGE_PIXELS.saturating_sub(pixels)));
        let (sender, results) = mpsc::channel();
        for _ in 0..WORKERS.min(jobs.len()) {
            #[cfg(target_os = "android")]
            let density = crate::android::density();
            let sender = sender.clone();
            let remaining = Arc::clone(&remaining);
            let (jobs, cancel, queue) =
                (Arc::clone(&jobs), Arc::clone(&cancel), Arc::clone(&queue));
            let (network, initiator, rules) = (
                load.network.clone(),
                load.initiator.clone(),
                Arc::clone(&load.rules),
            );
            let _ = std::thread::Builder::new()
                .name("hayate-image".into())
                .spawn(move || {
                    #[cfg(target_os = "android")]
                    crate::android::set_density(density);
                    while !cancel.load(Ordering::Relaxed)
                        && deadline.is_none_or(|end| Instant::now() < end)
                    {
                        let Some(index) = queue.lock().unwrap().pop() else {
                            break;
                        };
                        let ((urls, referrer), _) = &jobs[index];
                        let mut loading = Load::new(&network, &cancel, initiator.clone(), false);
                        loading.image_referrer = *referrer;
                        loading.rules = Arc::clone(&rules);
                        let started = Instant::now();
                        let job_end = started + Duration::from_secs(5);
                        loading.deadline = deadline.map_or(job_end, |end| end.min(job_end));
                        loading.requests_left.store(12, Ordering::Relaxed);
                        let image = urls.iter().enumerate().find_map(|(choice, url)| {
                            if cancel.load(Ordering::Relaxed) || Instant::now() >= loading.deadline
                            {
                                return None;
                            }
                            crate::console_log::event(
                                "image",
                                format_args!("job={index} {}", crate::console_log::target(url)),
                            );
                            if url.scheme() == "data" {
                                return network
                                    .decode_image(&data_image(url.as_str())?)
                                    .map(|image| (choice, image));
                            }
                            let response = loading.fetch(url.clone(), Kind::Image, secure).ok()?;
                            network
                                .decode_image(&response.data)
                                .map(|image| (choice, image))
                        });
                        let decoded = image.is_some();
                        let image = image.filter(|(_, image)| {
                            remaining
                                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                                    left.checked_sub(image.pixel_count())
                                })
                                .is_ok()
                        });
                        crate::console_log::event(
                            "image",
                            format_args!(
                                "job={index} decoded={decoded} accepted={} {}ms",
                                image.is_some(),
                                started.elapsed().as_millis()
                            ),
                        );
                        if sender.send((index, image)).is_err() {
                            break;
                        }
                    }
                });
        }
        Some(Self {
            jobs,
            queue,
            bounds: Vec::new(),
            results,
            cancel,
        })
    }

    fn update_bounds(&mut self, layout: &LayoutPage) {
        let remaining = self.queue.lock().unwrap().clone();
        self.bounds.clear();
        if remaining.len() < 2 {
            return;
        }
        let mut by_node = HashMap::default();
        for index in remaining {
            for &(node, _) in &self.jobs[index].1 {
                if node != Document::ROOT {
                    by_node.insert(node, index);
                }
            }
        }
        for (rect, fragment) in layout.fragments() {
            if let Some(id) = fragment.node
                && let Some(index) = by_node.remove(&id)
            {
                self.bounds.push((index, rect));
                if by_node.is_empty() {
                    break;
                }
            }
        }
    }

    fn prioritize(&self, viewport: Rect) {
        if self.bounds.is_empty() {
            return;
        }
        let mut visible = vec![false; self.jobs.len()];
        for &(index, rect) in &self.bounds {
            if rect.intersection(viewport).is_some() {
                visible[index] = true;
            }
        }
        // Workers pop from the end. Preserve source order within each group,
        // including when scrolling back past an earlier priority change.
        self.queue
            .lock()
            .unwrap()
            .sort_unstable_by_key(|&index| (visible[index], std::cmp::Reverse(index)));
    }

    fn apply(&mut self, assets: &mut Resources, (index, image): ImageResult) -> bool {
        crate::console_log::event(
            "image apply",
            format_args!("job={index} ok={}", image.is_some()),
        );
        let Some((choice, image)) = image else {
            for &(id, _) in &self.jobs[index].1 {
                assets.failed_images.insert(id, Instant::now());
            }
            return false;
        };
        let image = Arc::new(image);
        for &(id, background) in &self.jobs[index].1 {
            let destination = if background {
                &mut assets.backgrounds
            } else {
                if let Some(request) = assets.image_requests.get_mut(&id) {
                    request.selected = choice;
                }
                &mut assets.images
            };
            destination.insert(id, Arc::clone(&image));
        }
        true
    }

    pub(super) fn wait(mut self, assets: &mut Resources, cancel: &AtomicBool) {
        while !cancel.load(Ordering::Relaxed) {
            match self.results.recv_timeout(Duration::from_millis(25)) {
                Ok(result) => {
                    self.apply(assets, result);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    pub(super) fn poll(&mut self, assets: &mut Resources) -> (bool, bool) {
        let mut changed = false;
        loop {
            match self.results.try_recv() {
                Ok(result) => changed |= self.apply(assets, result),
                Err(mpsc::TryRecvError::Empty) => return (changed, false),
                Err(mpsc::TryRecvError::Disconnected) => return (changed, true),
            }
        }
    }
}

impl super::Page {
    pub(crate) fn prioritize_images(
        &mut self,
        network: &Network,
        layout: Option<&LayoutPage>,
        size: Viewport,
        scroll: f64,
    ) {
        let viewport = Rect {
            x: self.viewport_left(),
            y: scroll,
            width: size.width,
            height: size.height,
        };
        self.activate_lazy_images(layout, viewport);
        if !self.lazy_images_stopped
            && self.pending_images.is_none()
            && self.asset_sources.iter().any(|(id, source)| {
                matches!(source, AssetSource::Image(_, _, ImageLoading::InRange))
                    && !self.resources.images.contains_key(id)
                    && !self.resources.failed_images.contains_key(id)
            })
        {
            self.pending_images = self.start_eligible_images(network, &AtomicBool::new(false));
        }
        if let Some(batch) = &mut self.pending_images {
            if let Some(layout) = layout {
                batch.update_bounds(layout);
            }
            batch.prioritize(viewport);
        }
    }

    pub(super) fn update_auto_sizes(&mut self, layout: &LayoutPage) -> bool {
        let document = self.document.document();
        let requests = &mut self.resources.image_requests;
        if !requests
            .keys()
            .any(|&id| allows_auto_sizes(document.node(id)))
        {
            return false;
        }
        let mut changed = false;
        for (rect, fragment) in layout.fragments() {
            let Some(id) = fragment.node else { continue };
            let Some(request) = requests.get_mut(&id) else {
                continue;
            };
            if request.densities.is_empty() || !allows_auto_sizes(document.node(id)) {
                continue;
            }
            let crate::layout::FragmentKind::Box(paint) = &fragment.kind else {
                continue;
            };
            let width = (rect.width
                - paint.padding[1]
                - paint.padding[3]
                - paint.border_width[1]
                - paint.border_width[3])
                .max(0.);
            if request
                .auto_width
                .is_none_or(|old| (old - width).abs() > 1e-5)
            {
                request.auto_width = Some(width);
                request.needs_selection = true;
                changed = true;
            }
        }
        changed
    }

    // Shared by progressive display and non-progressive rendering. A
    // synchronous page starts newly eligible requests on the next asset pass.
    pub(super) fn activate_lazy_images(
        &mut self,
        layout: Option<&LayoutPage>,
        viewport: Rect,
    ) -> bool {
        if !self.lazy_images_stopped
            && let Some(layout) = layout
        {
            self.lazy_image_bounds.clear();
            if self.asset_sources.values().any(is_deferred) {
                for (rect, fragment) in layout.fragments() {
                    if let Some(id) = fragment.node
                        && self.asset_sources.get(&id).is_some_and(is_deferred)
                    {
                        self.lazy_image_bounds
                            .entry(id)
                            .and_modify(|bounds| *bounds = bounds.union(rect))
                            .or_insert(rect);
                    }
                }
            }
        }
        let preload = Rect {
            x: viewport.x - LAZY_PREFETCH_MARGIN,
            y: viewport.y - LAZY_PREFETCH_MARGIN,
            width: viewport.width + 2.0 * LAZY_PREFETCH_MARGIN,
            height: viewport.height + 2.0 * LAZY_PREFETCH_MARGIN,
        };
        let mut changed = false;
        self.lazy_image_bounds.retain(|id, rect| {
            let Some(AssetSource::Image(_, _, mode @ ImageLoading::Deferred)) =
                self.asset_sources.get_mut(id)
            else {
                return false;
            };
            // Wait for selection at the new slot width before starting I/O.
            if self
                .resources
                .image_requests
                .get(id)
                .is_some_and(|r| r.needs_selection)
            {
                return true;
            }
            // Not-yet-loaded images frequently have zero area. Touching
            // the preload rectangle is enough to begin loading them.
            if rect.right() >= preload.x
                && rect.x <= preload.right()
                && rect.bottom() >= preload.y
                && rect.y <= preload.bottom()
            {
                changed = true;
                *mode = ImageLoading::InRange;
                false
            } else {
                true
            }
        });
        changed
    }

    fn start_eligible_images(
        &mut self,
        network: &Network,
        cancel: &AtomicBool,
    ) -> Option<PendingImages> {
        let loading = Load::new(network, cancel, Some(self.url.clone()), false);
        let mut sources = self
            .asset_sources
            .iter()
            .filter(|(id, source)| match source {
                AssetSource::Image(..) => !self.resources.images.contains_key(id),
                AssetSource::Background(..) => !self.resources.backgrounds.contains_key(id),
                _ => false,
            })
            .collect::<Vec<_>>();
        sources.sort_unstable_by_key(|(id, _)| **id);
        loading.image_assets(sources, &mut self.resources, self.url.scheme() == "https")
    }

    /// Resolve off-screen images before printing or a full-page capture.
    /// Returns true when the caller needs a fresh layout.
    pub fn load_deferred_images_for_print(
        &mut self,
        network: &Network,
        cancel: &AtomicBool,
    ) -> bool {
        if !self.asset_sources.iter().any(|(id, source)| {
            matches!(
                source,
                AssetSource::Image(_, _, ImageLoading::Deferred | ImageLoading::InRange)
            ) && !self.resources.images.contains_key(id)
                && !self.resources.failed_images.contains_key(id)
        }) {
            return false;
        }
        for source in self.asset_sources.values_mut() {
            if let AssetSource::Image(_, _, mode @ ImageLoading::Deferred) = source {
                *mode = ImageLoading::InRange;
            }
        }
        self.lazy_image_bounds.clear();
        self.pending_images = None;
        let network = Network {
            progressive_images: false,
            ..network.clone()
        };
        if let Some(batch) = self.start_eligible_images(&network, cancel) {
            batch.wait(&mut self.resources, cancel);
        }
        self.document.set_resources(&self.resources);
        true
    }
}

fn is_deferred(source: &AssetSource) -> bool {
    matches!(source, AssetSource::Image(_, _, ImageLoading::Deferred))
}

impl Drop for PendingImages {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Descriptor {
    Density(f64),
    Width(f64),
}

pub(super) fn tab_icon_sources(document: &Document, page: &Url, base: &Url) -> Vec<Url> {
    if !matches!(page.scheme(), "http" | "https") {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for (_, node) in document.walk(Document::ROOT) {
        if node.name() != Some("link")
            || !node.attribute("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|value| value.eq_ignore_ascii_case("icon"))
            })
        {
            continue;
        }
        if let Some(url) = node
            .attribute("href")
            .and_then(|href| image_address(base, href))
            && !candidates.contains(&url)
        {
            candidates.push(url);
            if candidates.len() == 3 {
                break;
            }
        }
    }
    if let Ok(fallback) = page.join("/favicon.ico")
        && !candidates.contains(&fallback)
    {
        candidates.push(fallback);
    }
    candidates
}

pub(super) fn image_address(base: &Url, source: &str) -> Option<Url> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    let url = base.join(source).ok()?;
    if url.scheme() == "data" {
        return (url.as_str().len() <= 8 * 1024 * 1024).then_some(url);
    }
    resource_address(base, source)
}

fn allows_auto_sizes(image: &Node) -> bool {
    image.name() == Some("img")
        && image
            .attribute("loading")
            .is_some_and(|s| s.eq_ignore_ascii_case("lazy"))
        && image.attribute("sizes").is_some_and(|s| {
            s.split_once(',')
                .map_or(s, |(first, _)| first)
                .eq_ignore_ascii_case("auto")
        })
}

pub(super) fn sources(
    document: &Document,
    id: NodeId,
    base: &Url,
    viewport: Viewport,
    previous: Option<&AssetSource>,
    auto_width: Option<f64>,
    mut allowed: impl FnMut(&Url) -> bool,
) -> ImageRequest {
    let image = document.node(id);
    let poster = image.name() == Some("video");
    if !poster
        && (image.attribute("srcset").is_some()
            || image
                .parent
                .is_some_and(|p| document.node(p).name() == Some("picture")))
    {
        let auto_width = auto_width.filter(|_| allows_auto_sizes(image));
        let (urls, densities): (Vec<_>, Vec<_>) =
            responsive_sources(document, id, base, viewport, auto_width)
                .into_iter()
                .filter(|(url, _)| allowed(url))
                .unzip();
        return ImageRequest {
            urls: urls.into(),
            densities: densities.into(),
            auto_width,
            ..Default::default()
        };
    }
    let raw = image
        .attribute(if poster { "poster" } else { "src" })
        .unwrap_or("")
        .trim();
    // Only exact absolute URLs can survive a base URL change. Large data URLs
    // in particular should not be parsed and copied on every animation frame.
    if let Some(AssetSource::Image(urls, ..)) = previous
        && urls.len() == 1
        && urls[0].as_str() == raw
    {
        return if allowed(&urls[0]) {
            ImageRequest {
                urls: Arc::clone(urls),
                ..Default::default()
            }
        } else {
            ImageRequest::default()
        };
    }
    ImageRequest {
        urls: image_address(base, raw)
            .filter(|url| allowed(url))
            .map_or_else(Arc::default, |url| Arc::from([url])),
        ..Default::default()
    }
}

fn responsive_sources(
    document: &Document,
    id: NodeId,
    base: &Url,
    viewport: Viewport,
    auto_width: Option<f64>,
) -> Vec<(Url, f64)> {
    let image = document.node(id);
    let candidates = |node: &Node| {
        candidates_at_density(
            node,
            base,
            viewport,
            crate::css::device_pixel_ratio(),
            node.attribute("sizes")
                .or_else(|| image.attribute("sizes"))
                .unwrap_or(""),
            auto_width,
        )
    };
    let mut result = Vec::new();
    if let Some(source) = picture_sources(document, id, viewport)
        .map(candidates)
        .find(|candidates| !candidates.is_empty())
    {
        result.extend(source.into_iter().take(2));
    }
    result.extend(
        candidates(image)
            .into_iter()
            .take(MAX_FALLBACKS - result.len()),
    );
    let mut seen = HashSet::default();
    result.retain(|(url, _)| seen.insert(url.clone()));
    result
}

pub(crate) fn picture_sources(
    document: &Document,
    id: NodeId,
    viewport: Viewport,
) -> impl Iterator<Item = &Node> {
    document
        .node(id)
        .parent
        .into_iter()
        .map(|parent| document.node(parent))
        .filter(|parent| {
            parent.name() == Some("picture")
                && parent.namespace() == Some(crate::html::Namespace::Html)
        })
        .flat_map(|parent| parent.children.iter().copied())
        .take_while(move |&child| child != id)
        .map(|child| document.node(child))
        .filter(move |source| {
            source.name() == Some("source")
                && source
                    .attribute("srcset")
                    .is_some_and(|value| parse_srcset(value).next().is_some())
                && source
                    .attribute("media")
                    .is_none_or(|media| MediaQueries::parse(media).matches(viewport))
                && source.attribute("type").is_none_or(|value| {
                    let media = Media::parse(value);
                    media.mime.starts_with("image/") && media.is_displayable()
                })
        })
}

fn candidates_at_density(
    node: &Node,
    base: &Url,
    viewport: Viewport,
    target: f64,
    sizes: &str,
    auto_width: Option<f64>,
) -> Vec<(Url, f64)> {
    let mut candidates = node
        .attribute("srcset")
        .into_iter()
        .flat_map(parse_srcset)
        .filter_map(|(url, descriptor)| Some((image_address(base, url)?, descriptor)))
        .collect::<Vec<_>>();
    let width_descriptors = candidates
        .iter()
        .any(|(_, descriptor)| matches!(descriptor, Descriptor::Width(_)));
    let fallback = node
        .attribute("src")
        .and_then(|value| image_address(base, value));
    if !width_descriptors
        && !candidates
            .iter()
            .any(|(_, value)| *value == Descriptor::Density(1.0))
        && let Some(url) = &fallback
    {
        candidates.push((url.clone(), Descriptor::Density(1.0)));
    }
    let source_size = image_source_size(sizes, viewport, auto_width);
    candidates
        .retain(|(_, descriptor)| matches!(descriptor, Descriptor::Width(_)) == width_descriptors);
    let effective_density = |descriptor: Descriptor| match descriptor {
        Descriptor::Density(density) => density,
        Descriptor::Width(width) => width / source_size,
    };
    let score = |descriptor: Descriptor| {
        let density = effective_density(descriptor);
        // Prefer the smallest candidate that covers the device pixels.
        (
            density < target,
            if density < target { -density } else { density },
        )
    };
    candidates.sort_by(|(_, a), (_, b)| {
        let a = score(*a);
        let b = score(*b);
        a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
    });
    let mut result = candidates
        .into_iter()
        .map(|(url, descriptor)| (url, effective_density(descriptor)))
        .take(MAX_FALLBACKS - 1)
        .collect::<Vec<_>>();
    result.extend(fallback.map(|url| (url, 1.0)));
    result
}

fn html_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn parse_srcset(mut input: &str) -> impl Iterator<Item = (&str, Descriptor)> {
    std::iter::from_fn(move || {
        loop {
            input = input.trim_start_matches(|ch| html_space(ch) || ch == ',');
            if input.is_empty() {
                return None;
            }
            let end = input.find(html_space).unwrap_or(input.len());
            let (url, rest) = input.split_at(end);
            input = rest;
            let trimmed = url.trim_end_matches(',');
            if trimmed != url {
                return Some((trimmed, Descriptor::Density(1.0)));
            }
            let end = input.find(',').unwrap_or(input.len());
            let (descriptor, rest) = input.split_at(end);
            input = rest;
            let descriptor = descriptor.trim_matches(html_space);
            if descriptor.is_empty() {
                return Some((url, Descriptor::Density(1.0)));
            }
            if let Some(width) = descriptor
                .strip_suffix('w')
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|width| *width > 0)
            {
                return Some((url, Descriptor::Width(f64::from(width))));
            }
            if let Some(density) = descriptor
                .strip_suffix('x')
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|density| density.is_finite() && *density > 0.0)
            {
                return Some((url, Descriptor::Density(density)));
            }
        }
    })
    .take(128)
}

pub(super) fn data_image(source: &str) -> Option<Vec<u8>> {
    let url = data_url::DataUrl::process(source).ok()?;
    if !url.mime_type().type_.eq_ignore_ascii_case("image") {
        return None;
    }
    Some(url.decode_to_vec().ok()?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_finish_while_layout_is_busy() {
        let network = super::super::Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let load = Load::new(&network, &cancel, None, false);
        let url = Url::parse("data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='8'%20height='8'/%3E").unwrap();
        let jobs = vec![((vec![url], Policy::None), vec![(Document::ROOT, false)]); 32];
        let mut assets = Resources::default();
        let mut batch = PendingImages::start(&load, jobs, &assets, false).unwrap();
        let limit = Instant::now() + Duration::from_secs(3);
        while !batch.queue.lock().unwrap().is_empty() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(batch.queue.lock().unwrap().is_empty());
        let mut completed = 0;
        while let Ok(result) = batch.results.recv_timeout(Duration::from_secs(3)) {
            assert!(batch.apply(&mut assets, result));
            completed += 1;
        }
        assert_eq!(completed, 32);
    }

    #[test]
    fn scroll_prioritizes_visible_images_without_requeueing_started_jobs() {
        let doc = crate::html::parse(
            "<style>img{display:block;width:40px;height:200px}</style><img id=a><img id=b><img id=c>",
        );
        let jobs = ["a", "b", "c"].map(|id| {
            (
                (Vec::new(), Policy::None),
                vec![(doc.element_by_id(id).unwrap(), false)],
            )
        });
        let mut batch = PendingImages {
            jobs: Arc::new(jobs.into()),
            queue: Arc::new(Mutex::new(vec![2, 1, 0])),
            bounds: Vec::new(),
            results: mpsc::channel().1,
            cancel: Arc::default(),
        };
        let size = Viewport {
            width: 320.0,
            height: 100.0,
        };
        let layout = crate::layout::layout(
            &doc,
            size,
            &mut crate::raster::RasterMeasurer::new().unwrap(),
        );
        batch.update_bounds(&layout);
        let mut viewport = Rect {
            y: 450.0,
            width: size.width,
            height: size.height,
            ..Rect::default()
        };
        batch.prioritize(viewport);
        assert_eq!(batch.queue.lock().unwrap().pop(), Some(2));
        viewport.y = 250.0;
        batch.prioritize(viewport);
        assert_eq!(batch.queue.lock().unwrap().pop(), Some(1));
        assert_eq!(*batch.queue.lock().unwrap(), vec![0]);
    }

    #[test]
    fn simple_images_reuse_absolute_urls_but_recheck_policy_and_resolve_relative_urls() {
        let doc = crate::html::parse(
            r#"<img id="a" src="data:image/png,abc"><img id="b" src="test.png">"#,
        );
        let a = doc.element_by_id("a").unwrap();
        let b = doc.element_by_id("b").unwrap();
        let base = Url::parse("https://example.test/").unwrap();
        let size = Viewport {
            width: 640.0,
            height: 480.0,
        };
        let urls = sources(&doc, a, &base, size, None, None, |_| true).urls;
        let initial = AssetSource::Image(Arc::clone(&urls), Policy::None, ImageLoading::Eager);
        let reused = sources(&doc, a, &base, size, Some(&initial), None, |_| true).urls;
        assert!(Arc::ptr_eq(&urls, &reused));
        assert!(
            sources(&doc, a, &base, size, Some(&initial), None, |_| false)
                .urls
                .is_empty()
        );
        let changed = sources(&doc, b, &base, size, Some(&initial), None, |_| true).urls;
        assert_eq!(changed[0].path(), "/test.png");
        let previous = AssetSource::Image(changed, Policy::None, ImageLoading::Eager);
        let new_base = base.join("other/").unwrap();
        let resolved = sources(&doc, b, &new_base, size, Some(&previous), None, |_| true).urls;
        assert_eq!(resolved[0].path(), "/other/test.png");
    }

    #[test]
    fn media_and_sizes_select_a_picture_source_with_fallbacks() {
        let doc = crate::html::parse(
            r#"<picture>
                <source type="image/unsupported" srcset="missing.avif">
                <source media="(max-width: 500px)" sizes="50vw" srcset="small.png 200w, large.png 400w">
                <img id="photo" src="backup.png" srcset="retina.png 2x">
            </picture>"#,
        );
        let image = doc.element_by_id("photo").unwrap();
        let base = Url::parse("https://example.test/").unwrap();
        let selected = |width| {
            responsive_sources(
                &doc,
                image,
                &base,
                Viewport {
                    width,
                    height: 600.0,
                },
                None,
            )
            .iter()
            .map(|(url, _)| url.path().to_owned())
            .collect::<Vec<_>>()
        };
        assert_eq!(
            selected(390.0),
            ["/small.png", "/large.png", "/backup.png", "/retina.png"]
        );
        assert_eq!(selected(800.0), ["/backup.png", "/retina.png"]);
    }

    #[test]
    fn high_density_images_use_sizes_and_fall_back_to_largest() {
        let doc = crate::html::parse(
            r#"<img id="i" sizes="50vw" srcset="s 180w, m 360w, l 720w"><img id="j" src="a" srcset="b 2x, c 3x">"#,
        );
        let base = Url::parse("https://example.test/").unwrap();
        let first = |id, target| {
            candidates_at_density(
                doc.node(doc.element_by_id(id).unwrap()),
                &base,
                Viewport {
                    width: 360.,
                    height: 640.,
                },
                target,
                doc.node(doc.element_by_id(id).unwrap())
                    .attribute("sizes")
                    .unwrap_or(""),
                None,
            )[0]
            .0
            .path()
            .to_owned()
        };
        assert_eq!(first("i", 1.5), "/m");
        assert_eq!(first("i", 3.), "/l");
        assert_eq!(first("j", 1.), "/a");
        assert_eq!(first("j", 4.), "/c");
    }

    #[test]
    fn data_url_comma_does_not_split_a_candidate() {
        let mut urls = parse_srcset("data:image/png;base64,abcd 1x, photo.png 2x");
        assert_eq!(urls.next().unwrap().0, "data:image/png;base64,abcd");
        assert_eq!(urls.next().unwrap().0, "photo.png");
        assert!(urls.next().is_none());
    }
}
