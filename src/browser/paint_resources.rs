use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

use url::Url;

use crate::{html::Document, layout::LayoutPage, resources::RasterImage};

use super::{Kind, Load, Network, document_base, images::data_image, resource_address};

pub(super) struct PaintResources {
    network: Network,
    cache: RefCell<HashMap<(Url, bool), Option<Arc<RasterImage>>>>,
}

impl PaintResources {
    pub(super) fn new(network: Network) -> Self {
        Self {
            network,
            cache: RefCell::default(),
        }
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
        let mut pixels = cache
            .values()
            .flatten()
            .map(|image| image.pixel_count())
            .sum::<u64>();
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
            let image = if data {
                data_image(reference).and_then(|bytes| self.network.decode_image(&bytes))
            } else {
                let kind = if mask { Kind::Mask } else { Kind::Image };
                load.fetch(address, kind, secure)
                    .ok()
                    .and_then(|response| self.network.decode_image(&response.data))
            }
            .filter(|image| {
                let count = image.pixel_count();
                if pixels + count > 8_000_000 {
                    return false;
                }
                pixels += count;
                true
            })
            .map(Arc::new);
            cache.insert(key, image.clone());
            image
        });
    }
}
