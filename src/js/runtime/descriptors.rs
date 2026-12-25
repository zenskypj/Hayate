//! Most functions and prototypes have few explicit descriptors. Keep those
//! entries in a sorted slice before reserving a B-tree leaf.
use super::{PropertyKey, properties::Attributes};
use std::{collections::BTreeMap, sync::LazyLock};

const SMALL_LIMIT: usize = 8;

#[derive(Clone, Debug, Default)]
pub(super) enum Descriptors {
    #[default]
    Empty,
    // Only fixed string keys and data flags are shared. No realm values
    // or accessors can be captured by these process-wide templates.
    Shared(&'static Descriptors),
    Small(Box<[(PropertyKey, Attributes)]>),
    Many(Box<BTreeMap<PropertyKey, Attributes>>),
}

impl Descriptors {
    fn template(keys: &[&str], writable: bool, configurable: bool) -> Self {
        let mut result = Self::Empty;
        for &key in keys {
            result.insert(key.into(), Attributes::data(writable, false, configurable));
        }
        result
    }

    fn install(&mut self, template: &'static Self) {
        if self.is_empty() {
            *self = Self::Shared(template);
        } else {
            for (key, value) in template.iter() {
                self.insert(key.clone(), value.clone());
            }
        }
    }

    pub(super) fn function_metadata(&mut self) {
        static META: LazyLock<Descriptors> =
            LazyLock::new(|| Descriptors::template(&["length", "name"], false, true));
        self.install(&META);
    }

    pub(super) fn constructor(&mut self) {
        static CTOR: LazyLock<Descriptors> =
            LazyLock::new(|| Descriptors::template(&["constructor"], true, true));
        self.install(&CTOR);
    }

    pub(super) fn regexp_index(&mut self) {
        static INDEX: LazyLock<Descriptors> =
            LazyLock::new(|| Descriptors::template(&["lastIndex"], true, false));
        self.install(&INDEX);
    }

    pub(super) fn writable_prototype(&mut self) {
        static PROTO: LazyLock<Descriptors> =
            LazyLock::new(|| Descriptors::template(&["prototype"], true, false));
        self.install(&PROTO);
    }

    fn detach(&mut self) {
        if let Self::Shared(template) = self {
            *self = (**template).clone();
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Shared(template) => template.len(),
            Self::Small(entries) => entries.len(),
            Self::Many(map) => map.len(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(super) fn clear(&mut self) {
        *self = Self::Empty;
    }

    pub(super) fn get(&self, key: &PropertyKey) -> Option<&Attributes> {
        match self {
            Self::Small(entries) => {
                let i = entries.binary_search_by(|(k, _)| k.cmp(key)).ok()?;
                Some(&entries[i].1)
            }
            Self::Shared(template) => template.get(key),
            Self::Many(map) => map.get(key),
            _ => None,
        }
    }

    pub(super) fn contains_key(&self, key: &PropertyKey) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn insert(&mut self, key: PropertyKey, value: Attributes) -> Option<Attributes> {
        match self {
            Self::Shared(_) => {
                self.detach();
                return self.insert(key, value);
            }
            Self::Empty => *self = Self::Small(Box::new([(key, value)])),
            Self::Small(entries) => match entries.binary_search_by(|(k, _)| k.cmp(&key)) {
                Ok(i) => return Some(std::mem::replace(&mut entries[i].1, value)),
                Err(i) => {
                    let mut entries = std::mem::take(entries).into_vec();
                    if entries.len() < SMALL_LIMIT {
                        entries.insert(i, (key, value));
                        *self = Self::Small(entries.into_boxed_slice());
                    } else {
                        let mut map: BTreeMap<_, _> = entries.into_iter().collect();
                        map.insert(key, value);
                        *self = Self::Many(Box::new(map));
                    }
                }
            },
            Self::Many(map) => return map.insert(key, value),
        }
        None
    }

    pub(super) fn remove(&mut self, key: &PropertyKey) -> Option<Attributes> {
        match self {
            Self::Small(entries) => {
                let i = entries.binary_search_by(|(k, _)| k.cmp(key)).ok()?;
                let mut entries = std::mem::take(entries).into_vec();
                let (_, old) = entries.remove(i);
                self.set_small(entries);
                Some(old)
            }
            Self::Shared(template) if template.contains_key(key) => {
                self.detach();
                self.remove(key)
            }
            Self::Many(map) => map.remove(key),
            _ => None,
        }
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&PropertyKey, &Attributes) -> bool) {
        match self {
            Self::Shared(template) => {
                // Run possibly stateful predicates once, including when
                // the shared map must become private during filtering.
                let mut owned = (**template).clone();
                owned.retain(keep);
                if owned.len() != template.len() {
                    *self = owned;
                }
            }
            Self::Small(entries) => {
                let mut entries = std::mem::take(entries).into_vec();
                entries.retain(|(key, value)| keep(key, value));
                self.set_small(entries);
            }
            Self::Many(map) => map.retain(|key, value| keep(key, value)),
            _ => {}
        }
    }

    fn set_small(&mut self, entries: Vec<(PropertyKey, Attributes)>) {
        *self = if entries.is_empty() {
            Self::Empty
        } else {
            Self::Small(entries.into_boxed_slice())
        };
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&PropertyKey, &Attributes)> {
        let map = match self {
            Self::Shared(template) => *template,
            other => other,
        };
        let (small, many) = match map {
            Self::Small(entries) => (Some(entries.iter()), None),
            Self::Many(map) => (None, Some(map.iter())),
            _ => (None, None),
        };
        small
            .into_iter()
            .flatten()
            .map(|(k, v)| (k, v))
            .chain(many.into_iter().flatten())
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &PropertyKey> {
        self.iter().map(|(key, _)| key)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Attributes> {
        self.iter().map(|(_, value)| value)
    }
}

#[test]
fn singleton_replacement_promotion_and_removal_keep_key_order() {
    let mut map = Descriptors::default();
    let data = Attributes::data(true, true, true);
    let b = PropertyKey::from("b");
    map.insert(b.clone(), data.clone());
    assert!(matches!(&map, Descriptors::Small(entries) if entries.len() == 1));
    let hidden = Attributes::data(false, false, false);
    assert!(map.insert(b.clone(), hidden).unwrap().enumerable);
    assert!(!map.remove(&b).unwrap().enumerable);
    assert!(map.is_empty());
    map.insert(b.clone(), data.clone());
    map.insert("a".into(), data);
    assert_eq!(
        map.keys().cloned().collect::<Vec<_>>(),
        vec!["a".into(), b.clone()]
    );
    map.retain(|key, _| key == &b);
    assert!(map.contains_key(&b));
    assert_eq!(map.len(), 1);
    map.clear();
    assert!(map.is_empty());
}

#[test]
fn shared_data_flags_detach_before_mutation() {
    let mut first = Descriptors::default();
    first.function_metadata();
    let second = first.clone();
    let name = PropertyKey::from("name");
    let length = PropertyKey::from("length");
    first.remove(&name);
    first.insert(length.clone(), Attributes::data(true, true, false));
    assert!(!first.contains_key(&name));
    assert!(second.contains_key(&name));
    assert!(!second.get(&length).unwrap().enumerable);
    let mut filtered = second.clone();
    filtered.retain(|key, _| key == &name);
    assert_eq!(filtered.len(), 1);
    assert_eq!(second.len(), 2);
    let mut proto = Descriptors::default();
    proto.constructor();
    let copy = proto.clone();
    proto.clear();
    assert_eq!(copy.len(), 1);
    proto.writable_prototype();
    assert!(!proto.get(&"prototype".into()).unwrap().configurable);
}
