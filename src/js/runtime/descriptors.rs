//! Most functions and prototypes have exactly one explicit descriptor.
//! A B-tree leaf reserves space for eleven keys and accessor pairs. Delay
//! that allocation until there is a second key, preserving sorted iteration.
use super::{PropertyKey, properties::Attributes};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub(super) enum Descriptors {
    #[default]
    Empty,
    One(Box<(PropertyKey, Attributes)>),
    Many(Box<BTreeMap<PropertyKey, Attributes>>),
}

impl Descriptors {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_) => 1,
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
            Self::One(pair) if pair.0 == *key => Some(&pair.1),
            Self::Many(map) => map.get(key),
            _ => None,
        }
    }

    pub(super) fn contains_key(&self, key: &PropertyKey) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn insert(&mut self, key: PropertyKey, value: Attributes) -> Option<Attributes> {
        match self {
            Self::Empty => *self = Self::One(Box::new((key, value))),
            Self::One(pair) if pair.0 == key => {
                return Some(std::mem::replace(&mut pair.1, value));
            }
            Self::One(_) => {
                let Self::One(old) = std::mem::take(self) else {
                    unreachable!()
                };
                *self = Self::Many(Box::new(BTreeMap::from([*old, (key, value)])));
            }
            Self::Many(map) => return map.insert(key, value),
        }
        None
    }

    pub(super) fn remove(&mut self, key: &PropertyKey) -> Option<Attributes> {
        match self {
            Self::One(pair) if pair.0 == *key => {
                let Self::One(old) = std::mem::take(self) else {
                    unreachable!()
                };
                Some(old.1)
            }
            Self::Many(map) => map.remove(key),
            _ => None,
        }
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&PropertyKey, &Attributes) -> bool) {
        match self {
            Self::One(pair) if !keep(&pair.0, &pair.1) => self.clear(),
            Self::Many(map) => map.retain(|key, value| keep(key, value)),
            _ => {}
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&PropertyKey, &Attributes)> {
        let one = if let Self::One(pair) = self {
            Some((&pair.0, &pair.1))
        } else {
            None
        };
        let many = if let Self::Many(map) = self {
            Some(map.iter())
        } else {
            None
        };
        one.into_iter().chain(many.into_iter().flatten())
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
    assert!(matches!(map, Descriptors::One(_)));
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
