//! Own properties keep their insertion indices when storage grows. Small
//! objects need no hash table, and consecutive array indices need no key
//! in the value vector. Sparse and named properties use the general map.
use super::{IndexMap, PropertyKey, Value, array_index};

const SMALL_LIMIT: usize = 8;

#[derive(Clone, Debug, Default)]
pub(super) enum OwnProperties {
    #[default]
    Empty,
    One(PropertyKey, Value),
    Small(Vec<(PropertyKey, Value)>),
    Dense(Vec<Value>),
    Many(IndexMap<PropertyKey, Value>),
}

impl OwnProperties {
    pub(super) fn dense_array() -> Self {
        Self::Dense(Vec::new())
    }

    fn promote(&mut self, additional: usize) -> &mut IndexMap<PropertyKey, Value> {
        let mut map = IndexMap::with_capacity(self.len() + additional);
        match std::mem::take(self) {
            Self::Empty => {}
            Self::One(key, value) => {
                map.insert(key, value);
            }
            Self::Small(entries) => map.extend(entries),
            Self::Dense(values) => map.extend(
                values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| (PropertyKey::index(index), value)),
            ),
            Self::Many(_) => unreachable!("the properties are already indexed"),
        }
        *self = Self::Many(map);
        let Self::Many(map) = self else {
            unreachable!()
        };
        map
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(..) => 1,
            Self::Small(entries) => entries.len(),
            Self::Dense(values) => values.len(),
            Self::Many(map) => map.len(),
        }
    }

    pub(super) fn get_full(&self, key: &PropertyKey) -> Option<(usize, &PropertyKey, &Value)> {
        match self {
            Self::One(k, v) if key == k => Some((0, k, v)),
            Self::Small(entries) => entries
                .iter()
                .enumerate()
                .find_map(|(i, (k, v))| (key == k).then_some((i, k, v))),
            Self::Dense(values) => {
                let index = array_index(key.units())? as usize;
                Some((index, PropertyKey::cached_index(index)?, values.get(index)?))
            }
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
            Self::Small(entries) => entries
                .iter_mut()
                .find_map(|(k, v)| (key == k).then_some(v)),
            Self::Dense(values) => values.get_mut(array_index(key.units())? as usize),
            Self::Many(map) => map.get_mut(key),
            _ => None,
        }
    }

    pub(super) fn get_index(&self, index: usize) -> Option<(&PropertyKey, &Value)> {
        match self {
            Self::One(k, v) if index == 0 => Some((k, v)),
            Self::Small(entries) => entries.get(index).map(|(k, v)| (k, v)),
            Self::Dense(values) => Some((PropertyKey::cached_index(index)?, values.get(index)?)),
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
                *self = Self::Small(vec![(k, v), (key, value)]);
            }
            Self::Small(entries) => {
                if let Some((_, current)) = entries.iter_mut().find(|(k, _)| *k == key) {
                    return Some(std::mem::replace(current, value));
                }
                if entries.len() < SMALL_LIMIT {
                    entries.push((key, value));
                } else {
                    return self.promote(1).insert(key, value);
                }
            }
            Self::Dense(values) => {
                if let Some(index) = array_index(key.units()).map(|n| n as usize) {
                    if let Some(current) = values.get_mut(index) {
                        return Some(std::mem::replace(current, value));
                    }
                    if index == values.len() && index < PropertyKey::CACHED_INDEX_COUNT {
                        values.push(value);
                        return None;
                    }
                }
                return self.promote(1).insert(key, value);
            }
            Self::Many(map) => return map.insert(key, value),
        }
        None
    }

    pub(super) fn reserve(&mut self, additional: usize) {
        let len = self.len();
        let capacity = len + additional;
        match self {
            Self::Many(map) => map.reserve(additional),
            Self::Dense(values) => {
                values.reserve(capacity.min(PropertyKey::CACHED_INDEX_COUNT) - len);
            }
            _ if capacity > SMALL_LIMIT => {
                self.promote(additional);
            }
            Self::Small(entries) => entries.reserve(additional),
            _ if capacity > 1 => {
                let mut entries = Vec::with_capacity(capacity);
                if let Self::One(k, v) = std::mem::take(self) {
                    entries.push((k, v));
                }
                *self = Self::Small(entries);
            }
            _ => {}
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
            Self::Small(entries) => {
                let index = entries.iter().position(|(k, _)| k == key)?;
                Some(entries.remove(index).1)
            }
            Self::Dense(values) => {
                let index = array_index(key.units())? as usize;
                match (index + 1).cmp(&values.len()) {
                    std::cmp::Ordering::Greater => None,
                    std::cmp::Ordering::Equal => values.pop(),
                    std::cmp::Ordering::Less => self.promote(0).shift_remove(key),
                }
            }
            Self::Many(map) => map.shift_remove(key),
            _ => None,
        }
    }

    pub(super) fn truncate_array(&mut self, length: u32) {
        let keep = |key: &PropertyKey| array_index(key.units()).is_none_or(|index| index < length);
        match self {
            Self::One(k, _) if !keep(k) => self.clear(),
            Self::Small(entries) => entries.retain(|(key, _)| keep(key)),
            Self::Dense(values) => values.truncate(length as usize),
            Self::Many(map) => map.retain(|key, _| keep(key)),
            _ => {}
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::Empty;
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&PropertyKey, &Value)> {
        let (one, small, dense, many) = match self {
            Self::Empty => (None, None, None, None),
            Self::One(k, v) => (Some((k, v)), None, None, None),
            Self::Small(entries) => (None, Some(entries.iter()), None, None),
            Self::Dense(values) => (None, None, Some(values.iter()), None),
            Self::Many(map) => (None, None, None, Some(map.iter())),
        };
        one.into_iter()
            .chain(small.into_iter().flatten().map(|(k, v)| (k, v)))
            .chain(dense.into_iter().flatten().enumerate().map(|(i, value)| {
                (
                    PropertyKey::cached_index(i).expect("dense index is bounded"),
                    value,
                )
            }))
            .chain(many.into_iter().flatten())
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

#[test]
fn dense_arrays_preserve_holes_named_keys_and_insertion_order_on_promotion() {
    let mut props = OwnProperties::dense_array();
    for i in 0..4 {
        props.insert(PropertyKey::index(i), Value::Number(i as f64));
    }
    props.truncate_array(3);
    assert!(matches!(&props, OwnProperties::Dense(values) if values.len() == 3));
    assert_eq!(props.get(&"2".into()), Some(&Value::Number(2.0)));
    assert_eq!(props.shift_remove(&"1".into()), Some(Value::Number(1.0)));
    assert!(!props.contains_key(&"1".into()));
    props.insert("1".into(), Value::Number(10.0));
    props.insert("01".into(), Value::Number(11.0));
    assert_eq!(props.get_full(&"1".into()).unwrap().0, 2);
    assert_eq!(props.get_index(1).unwrap().0, &PropertyKey::index(2));
    props.truncate_array(1);
    assert!(!props.contains_key(&"2".into()));
    assert_eq!(props.get(&"01".into()), Some(&Value::Number(11.0)));
}

#[test]
fn small_map_preserves_indices_when_building_its_hash_table() {
    let mut props = OwnProperties::default();
    for i in 0..=SMALL_LIMIT {
        props.insert(PropertyKey::index(i), Value::Number(i as f64));
    }
    assert!(matches!(&props, OwnProperties::Many(map) if map.len() == SMALL_LIMIT + 1));
    for (i, (key, value)) in props.iter().enumerate() {
        assert_eq!(key, &PropertyKey::index(i));
        assert_eq!(value, &Value::Number(i as f64));
    }
}
