use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use url::Url;

use crate::{html::Document, layout::LayoutPage, resources::RasterImage};

use super::{Kind, Load, Network, document_base, images::data_image, resource_address};

type Key = (Url, bool);
type Bitmap = Option<Arc<RasterImage>>;

struct Pending {
    jobs: mpsc::Sender<Key>,
    results: mpsc::Receiver<(Key, Bitmap)>,
    cancel: Arc<AtomicBool>,
    count: usize,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn fetch(load: &mut Load<'_>, key: &Key, secure: bool, pixels: &AtomicU64) -> Bitmap {
    let (url, mask) = key;
    let bytes = if url.scheme() == "data" {
        data_image(url.as_str())?
    } else {
        let kind = if *mask { Kind::Mask } else { Kind::Image };
        load.fetch(url.clone(), kind, secure).ok()?.data
    };
    let image = load.network.decode_image(&bytes)?;
    pixels
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            used.checked_add(image.pixel_count())
                .filter(|&total| total <= 8_000_000)
        })
        .ok()?;
    Some(Arc::new(image))
}

impl Pending {
    fn start(network: Network, url: Url, pixels: u64) -> Option<Self> {
        let (jobs, queue) = mpsc::channel();
        let (sender, results) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        // A slow background image must not block unrelated masks and icons.
        // Share the original request and pixel budgets across all workers.
        let queue = Arc::new(Mutex::new(queue));
        let pixels = Arc::new(AtomicU64::new(pixels));
        let requests = Load::new(&network, &cancel, Some(url.clone()), false).requests_left;
        for index in 0..3 {
            #[cfg(target_os = "android")]
            let density = crate::android::density();
            let stop = Arc::clone(&cancel);
            let queue = Arc::clone(&queue);
            let pixels = Arc::clone(&pixels);
            let requests = Arc::clone(&requests);
            let sender = sender.clone();
            let network = network.clone();
            let url = url.clone();
            let worker = std::thread::Builder::new()
                .name("hayate-paint-images".into())
                .spawn(move || {
                    #[cfg(target_os = "android")]
                    crate::android::set_density(density);
                    let secure = url.scheme() == "https";
                    let mut load = Load::new(&network, &stop, Some(url), false);
                    load.requests_left = requests;
                    loop {
                        let key = queue.lock().unwrap().recv();
                        let Ok(key) = key else { break };
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        load.deadline = Instant::now() + Duration::from_secs(4);
                        let image = fetch(&mut load, &key, secure, &pixels);
                        if sender.send((key, image)).is_err() {
                            break;
                        }
                    }
                });
            if worker.is_err() && index == 0 {
                return None;
            }
        }
        Some(Self {
            jobs,
            results,
            cancel,
            count: 0,
        })
    }
}

pub(super) struct PaintResources {
    network: Network,
    cache: RefCell<HashMap<Key, Bitmap>>,
    pending: RefCell<Option<Pending>>,
}

impl PaintResources {
    pub(super) fn new(network: Network) -> Self {
        Self {
            network,
            cache: RefCell::default(),
            pending: RefCell::default(),
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.borrow().is_some()
    }

    pub(super) fn cancel(&self) {
        self.pending.borrow_mut().take();
        self.cache.borrow_mut().retain(|_, image| image.is_some());
    }

    pub(super) fn poll(&self) -> bool {
        let mut slot = self.pending.borrow_mut();
        let Some(batch) = slot.as_mut() else {
            return false;
        };
        let mut changed = false;
        while batch.count > 0 {
            match batch.results.try_recv() {
                Ok((key, image)) => {
                    batch.count -= 1;
                    changed |= image.is_some();
                    self.cache.borrow_mut().insert(key, image);
                }
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        slot.take();
        changed
    }

    pub(super) fn next_frame(&self, painted: Instant) -> Option<Instant> {
        self.cache
            .borrow()
            .values()
            .flatten()
            .filter_map(|image| image.next_frame_after(painted))
            .min()
    }

    pub(super) fn resolve(&self, document: &Document, url: &Url, layout: &mut LayoutPage) {
        let base = document_base(document, url);
        let secure = url.scheme() == "https";
        let cancel = AtomicBool::new(false);
        let mut load = Load::new(&self.network, &cancel, Some(url.clone()), false);
        load.deadline = Instant::now() + Duration::from_secs(4);
        let mut cache = self.cache.borrow_mut();
        let pixels = cache
            .values()
            .flatten()
            .map(|image| image.pixel_count())
            .sum::<u64>();
        let pixels = AtomicU64::new(pixels);
        layout.resolve_paint_images(|reference, mask| {
            if reference.starts_with('#') || reference.len() > 1024 * 1024 {
                return None;
            }
            let address = base.join(reference).ok()?;
            let data = address.scheme() == "data";
            if !data && resource_address(&base, reference).is_none() {
                return None;
            }
            let key = (address.clone(), mask);
            if let Some(entry) = cache.get(&key) {
                return entry.clone();
            }
            if cache.len() >= 128 || load.deadline <= Instant::now() {
                return None;
            }
            let image = if self.network.progressive_images {
                // CSS bitmaps do not affect geometry. Keep the first paint independent
                // of network latency, and reserve each key only once while it loads.
                let mut slot = self.pending.borrow_mut();
                if slot.is_none() {
                    *slot = Pending::start(
                        self.network.clone(),
                        url.clone(),
                        pixels.load(Ordering::Relaxed),
                    );
                }
                let batch = slot.as_mut()?;
                batch.jobs.send(key.clone()).ok()?;
                batch.count += 1;
                None
            } else {
                fetch(&mut load, &key, secure, &pixels)
            };
            cache.insert(key, image.clone());
            image
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::Viewport;

    #[test]
    fn interactive_background_is_queued_once_and_applied_after_polling() {
        let network = Network::default().with_interactive_loading();
        let paint = PaintResources::new(network);
        let url = Url::parse("https://example.org/").unwrap();
        let document = crate::html::parse(concat!(
            r#"<style>div{width:20px;height:20px;background-image:url("data:image/svg+xml,"#,
            "%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='8'%20height='8'/%3E",
            r#"")}</style><div>one</div><div>two</div>"#
        ));
        let mut layout = crate::layout::layout(
            &document,
            Viewport {
                width: 320.0,
                height: 200.0,
            },
            &mut crate::raster::RasterMeasurer::new().unwrap(),
        );
        paint.resolve(&document, &url, &mut layout);
        paint.resolve(&document, &url, &mut layout);
        assert_eq!(paint.pending.borrow().as_ref().unwrap().count, 1);
        assert!(paint.cache.borrow().values().all(Option::is_none));
        let deadline = Instant::now() + Duration::from_secs(3);
        while paint.pending() && Instant::now() < deadline {
            paint.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!paint.pending());
        assert!(paint.cache.borrow().values().all(Option::is_some));
        paint.resolve(&document, &url, &mut layout);
        assert!(!paint.pending());
    }
}
