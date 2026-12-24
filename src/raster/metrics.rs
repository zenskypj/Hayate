//! Shaped advances shared by every measurer on a thread. Script geometry,
//! painting and embedded frames measure the same words, so separate caches
//! would shape and retain each of them several times.
use std::cell::{Cell, RefCell};

use crate::{
    css::Font,
    hash::{IndexMap, IndexSet},
    layout::TextMetrics,
};

// Bound the retained text as well as the number of distinct measurements.
const MAX_BYTES: usize = 5 * 1024 * 1024;
const MAX_ENTRIES: usize = 49_152;
const MAX_FONTS: usize = 1024;

/// The parts of a font that select glyphs. Spacing is added after lookup.
#[derive(Hash, PartialEq, Eq)]
struct Face<S> {
    family: S,
    size: u64,
    weight: i32,
    italic: bool,
    language: Option<S>,
    features: S,
    web_context: Option<u64>,
}

impl<'a> Face<&'a str> {
    fn new(font: &'a Font) -> Self {
        Self {
            family: &font.family,
            size: font.size.to_bits(),
            weight: font.weight,
            italic: font.italic,
            language: font.language.as_deref(),
            features: &font.features,
            web_context: font.web_context,
        }
    }

    fn owned(&self) -> Face<Box<str>> {
        Face {
            family: self.family.into(),
            size: self.size,
            weight: self.weight,
            italic: self.italic,
            language: self.language.map(Into::into),
            features: self.features.into(),
            web_context: self.web_context,
        }
    }
}

impl indexmap::Equivalent<Face<Box<str>>> for Face<&str> {
    fn equivalent(&self, key: &Face<Box<str>>) -> bool {
        self.size == key.size
            && self.weight == key.weight
            && self.italic == key.italic
            && self.web_context == key.web_context
            && self.family == &*key.family
            && self.features == &*key.features
            && self.language == key.language.as_deref()
    }
}

#[derive(Hash, PartialEq, Eq)]
struct Run<S> {
    face: u32,
    text: S,
}

impl indexmap::Equivalent<Run<Box<str>>> for Run<&str> {
    fn equivalent(&self, key: &Run<Box<str>>) -> bool {
        self.face == key.face && self.text == &*key.text
    }
}

struct Entry {
    metrics: TextMetrics,
    recently_used: bool,
}

#[derive(Default)]
pub(super) struct Cache {
    generation: usize,
    faces: IndexSet<Face<Box<str>>>,
    // Consecutive runs nearly always share a face.
    last_face: usize,
    runs: IndexMap<Run<Box<str>>, Entry>,
    bytes: usize,
    random: u32,
}

fn cost(text: &str) -> usize {
    // The hash index and allocator headers are part of the retained size.
    std::mem::size_of::<(Run<Box<str>>, Entry)>() + 32 + text.len()
}

impl Cache {
    fn sync(&mut self, generation: usize) {
        if self.generation != generation {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
    }

    fn face(&mut self, font: &Font) -> u32 {
        let face = Face::new(font);
        if self
            .faces
            .get_index(self.last_face)
            .is_some_and(|last| indexmap::Equivalent::equivalent(&face, last))
        {
            return self.last_face as u32;
        }
        self.last_face = if let Some(index) = self.faces.get_index_of(&face) {
            index
        } else {
            if self.faces.len() >= MAX_FONTS {
                self.faces.clear();
                self.runs.clear();
                self.bytes = 0;
            }
            self.faces.insert_full(face.owned()).0
        };
        self.last_face as u32
    }

    fn get(&mut self, font: &Font, text: &str) -> Option<TextMetrics> {
        let face = self.face(font);
        let entry = self.runs.get_mut(&Run { face, text })?;
        entry.recently_used = true;
        Some(entry.metrics)
    }

    fn insert(&mut self, font: &Font, text: &str, metrics: TextMetrics) {
        let cost = cost(text);
        if cost > MAX_BYTES / 4 {
            return;
        }
        while self.bytes + cost > MAX_BYTES || self.runs.len() >= MAX_ENTRIES {
            self.evict();
        }
        let face = self.face(font);
        let key = Run {
            face,
            text: text.into(),
        };
        let entry = Entry {
            metrics,
            recently_used: false,
        };
        if self.runs.insert(key, entry).is_none() {
            self.bytes += cost;
        }
    }

    // Layout scans a document in the same order every time. Strict age order
    // would then evict each run just before its next use as soon as a page
    // exceeds the bound, so sample positions instead.
    fn evict(&mut self) {
        let len = self.runs.len();
        let mut victim = 0;
        for _ in 0..4 {
            self.random = self
                .random
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            victim = ((u64::from(self.random) * len as u64) >> 32) as usize;
            let (_, entry) = self.runs.get_index_mut(victim).expect("cache has entries");
            if !std::mem::take(&mut entry.recently_used) {
                break;
            }
        }
        let (key, _) = self
            .runs
            .swap_remove_index(victim)
            .expect("cache has entries");
        self.bytes -= self::cost(&key.text);
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
    static LEASES: Cell<usize> = const { Cell::new(0) };
}

/// Keeps the thread's cache alive. An idle page drops its measurers, and the
/// last one to go releases the retained text.
#[derive(Default)]
pub(super) struct Lease {
    active: bool,
}

impl Lease {
    pub(super) fn get(
        &mut self,
        generation: usize,
        font: &Font,
        text: &str,
    ) -> Option<TextMetrics> {
        if !self.active {
            self.active = true;
            LEASES.set(LEASES.get() + 1);
        }
        CACHE.with_borrow_mut(|cache| {
            cache.sync(generation);
            cache.get(font, text)
        })
    }

    pub(super) fn insert(&self, font: &Font, text: &str, metrics: TextMetrics) {
        CACHE.with_borrow_mut(|cache| cache.insert(font, text, metrics));
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        CACHE.with_borrow(|cache| cache.runs.len())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        // A measurer in another thread-local can outlive these at exit.
        let last = LEASES.try_with(|leases| {
            leases.set(leases.get() - 1);
            leases.get() == 0
        });
        if last == Ok(true) {
            let _ = CACHE.try_with(|cache| cache.take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(advance: f64) -> TextMetrics {
        TextMetrics {
            advance,
            ..Default::default()
        }
    }

    #[test]
    fn measurers_share_runs_until_the_last_one_is_dropped() {
        let font = crate::css::ComputedStyle::default().font;
        let (mut first, mut second) = (Lease::default(), Lease::default());
        assert!(first.get(1, &font, "word").is_none());
        first.insert(&font, "word", metrics(7.));
        assert_eq!(second.get(1, &font, "word").unwrap().advance, 7.);
        let mut bold = font.clone();
        bold.weight = 700;
        assert!(second.get(1, &bold, "word").is_none());
        drop(first);
        assert_eq!(second.len(), 1);
        // A changed font set invalidates every advance.
        assert!(second.get(2, &font, "word").is_none());
        second.insert(&font, "word", metrics(8.));
        drop(second);
        assert_eq!(Lease::default().len(), 0);
    }

    #[test]
    fn repeated_scans_beyond_the_bound_still_hit() {
        let font = crate::css::ComputedStyle::default().font;
        let mut cache = Cache::default();
        let words: Vec<_> = (0..MAX_ENTRIES + MAX_ENTRIES / 8)
            .map(|n| n.to_string())
            .collect();
        let mut hits = 0;
        for pass in 0..3 {
            for (n, word) in words.iter().enumerate() {
                if let Some(found) = cache.get(&font, word) {
                    assert_eq!(found.advance, n as f64);
                    hits += usize::from(pass == 2);
                } else {
                    cache.insert(&font, word, metrics(n as f64));
                }
            }
        }
        assert!(hits > words.len() / 2, "{hits} of {}", words.len());
        assert!(cache.runs.len() <= MAX_ENTRIES && cache.bytes <= MAX_BYTES);
        let retained: usize = cache.runs.keys().map(|key| cost(&key.text)).sum();
        assert_eq!(cache.bytes, retained);
    }
}
