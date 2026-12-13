//! Most ordinary functions and their prototypes only have one own property.
//! Keep that pair in the space otherwise occupied by an empty IndexMap.
//! The bytecode cache uses insertion indices, so promotion preserves slot zero.
use super::{IndexMap, PropertyKey, Value};

#[derive(Clone, Debug, Default)]
pub(super) enum OwnProperties {
    #[default]
    Empty,
    One(PropertyKey, Value),
    Many(IndexMap<PropertyKey, Value>),
}

impl OwnProperties {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(..) => 1,
            Self::Many(map) => map.len(),
        }
    }

    pub(super) fn get_full(&self, key: &PropertyKey) -> Option<(usize, &PropertyKey, &Value)> {
        match self {
            Self::One(k, v) if key == k => Some((0, k, v)),
            Self::Many(map) => map.get_full(key),
            _ => None,
        }
    }

    pub(super) fn contains_key(&self, key: &PropertyKey) -> bool {
        self.get_full(key).is_some()
    }

    pub(super) fn get(&self, key: &PropertyKey) -> Option<&Value> {
        self.get_full(key).map(|(_, _, v)| v)
    }

    pub(super) fn get_mut(&mut self, key: &PropertyKey) -> Option<&mut Value> {
        match self {
            Self::One(k, v) if key == k => Some(v),
            Self::Many(map) => map.get_mut(key),
            _ => None,
        }
    }

    pub(super) fn get_index(&self, index: usize) -> Option<(&PropertyKey, &Value)> {
        match self {
            Self::One(k, v) if index == 0 => Some((k, v)),
            Self::Many(map) => map.get_index(index),
            _ => None,
        }
    }

    pub(super) fn insert(&mut self, key: PropertyKey, value: Value) -> Option<Value> {
        match self {
            Self::Empty => *self = Self::One(key, value),
            Self::One(k, v) if *k == key => return Some(std::mem::replace(v, value)),
            Self::One(..) => {
                let Self::One(k, v) = std::mem::take(self) else {
                    unreachable!()
                };
                *self = Self::Many(IndexMap::from([(k, v), (key, value)]));
            }
            Self::Many(map) => return map.insert(key, value),
        }
        None
    }

    pub(super) fn reserve(&mut self, additional: usize) {
        if let Self::Many(map) = self {
            map.reserve(additional);
        } else if self.len() + additional > 1 {
            let mut map = IndexMap::with_capacity(self.len() + additional);
            if let Self::One(k, v) = std::mem::take(self) {
                map.insert(k, v);
            }
            *self = Self::Many(map);
        }
    }

    pub(super) fn shift_remove(&mut self, key: &PropertyKey) -> Option<Value> {
        match self {
            Self::One(k, _) if k == key => {
                let Self::One(_, v) = std::mem::take(self) else {
                    unreachable!()
                };
                Some(v)
            }
            Self::Many(map) => map.shift_remove(key),
            _ => None,
        }
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&PropertyKey, &mut Value) -> bool) {
        match self {
            Self::One(k, v) => {
                if !keep(k, v) {
                    self.clear();
                }
            }
            Self::Many(map) => map.retain(keep),
            Self::Empty => {}
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::Empty;
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&PropertyKey, &Value)> {
        let (one, many) = match self {
            Self::Empty => (None, None),
            Self::One(k, v) => (Some((k, v)), None),
            Self::Many(map) => (None, Some(map.iter())),
        };
        one.into_iter().chain(many.into_iter().flatten())
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &PropertyKey> {
        self.iter().map(|(k, _)| k)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(_, v)| v)
    }
}

impl Extend<(PropertyKey, Value)> for OwnProperties {
    fn extend<T: IntoIterator<Item = (PropertyKey, Value)>>(&mut self, iter: T) {
        for (key, value) in iter {
            self.insert(key, value);
        }
    }
}

#[test]
fn slot_order_survives_replacement_reservation_deletion_and_reinsertion() {
    let mut props = OwnProperties::default();
    let first = PropertyKey::from("z");
    let second = PropertyKey::from("a");
    props.insert(first.clone(), Value::Null);
    assert_eq!(
        props.insert(first.clone(), Value::Undefined),
        Some(Value::Null)
    );
    props.reserve(1);
    props.insert(second.clone(), Value::Null);
    assert_eq!(props.get_full(&first).unwrap().0, 0);
    assert_eq!(props.shift_remove(&first), Some(Value::Undefined));
    props.insert(first.clone(), Value::Null);
    assert_eq!(props.get_index(0).unwrap().0, &second);
    assert_eq!(props.get_full(&first).unwrap().0, 1);
    props.clear();
    props.insert(first.clone(), Value::Null);
    props.insert(second.clone(), Value::Null);
    assert_eq!(props.keys().collect::<Vec<_>>(), [&first, &second]);
}
