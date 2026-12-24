//! Own properties keep their insertion indices when storage grows. Small
//! objects need no hash table, and consecutive array indices need no key
//! in the value vector. Sparse and named properties use the general map.
use super::{IndexMap, PropertyKey, Value, array_index};
use std::borrow::Cow;

const SMALL_LIMIT: usize = 8;

#[derive(Clone, Debug, Default)]
pub(super) enum OwnProperties {
    #[default]
    Empty,
    One(PropertyKey, Value),
    Small(Vec<(PropertyKey, Value)>),
    // Two elements fit in the space already occupied by Many. Preserve a
    // contiguous slice when a longer array moves to the heap.
    Dense(smallvec::SmallVec<[Value; 2]>),
    Many(IndexMap<PropertyKey, Value>),
}

impl OwnProperties {
    pub(super) fn dense_array() -> Self {
        Self::Dense(smallvec::SmallVec::new())
    }

    fn promote(&mut self, additional: usize) -> &mut IndexMap<PropertyKey, Value> {
        let mut map =
            IndexMap::with_capacity_and_hasher(self.len() + additional, Default::default());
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

    pub(super) fn get_full(&self, key: &PropertyKey) -> Option<(usize, &Value)> {
        match self {
            Self::One(k, v) if key == k => Some((0, v)),
            Self::Small(entries) => entries
                .iter()
                .enumerate()
                .find_map(|(i, (k, v))| (key == k).then_some((i, v))),
            Self::Dense(values) => {
                let index = array_index(key.units())? as usize;
                Some((index, values.get(index)?))
            }
            Self::Many(map) => map.get_full(key).map(|(i, _, v)| (i, v)),
            _ => None,
        }
    }

    pub(super) fn contains_key(&self, key: &PropertyKey) -> bool {
        self.get_full(key).is_some()
    }

    pub(super) fn get(&self, key: &PropertyKey) -> Option<&Value> {
        self.get_full(key).map(|(_, v)| v)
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

    pub(super) fn stored_slot(&self, index: usize) -> Option<(&PropertyKey, &Value)> {
        match self {
            Self::One(k, v) if index == 0 => Some((k, v)),
            Self::Small(entries) => entries.get(index).map(|(k, v)| (k, v)),
            // Dense slots have implicit indices and no stored key.
            Self::Dense(_) => None,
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
                    if index == values.len() {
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
                values.reserve(additional);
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

    // Only explicit keys can reference symbols or carry a string budget.
    pub(super) fn stored_entries(&self) -> impl Iterator<Item = (&PropertyKey, &Value)> {
        let (one, small, many) = match self {
            Self::Empty | Self::Dense(_) => (None, None, None),
            Self::One(k, v) => (Some((k, v)), None, None),
            Self::Small(entries) => (None, Some(entries.iter()), None),
            Self::Many(map) => (None, None, Some(map.iter())),
        };
        one.into_iter()
            .chain(small.into_iter().flatten().map(|(k, v)| (k, v)))
            .chain(many.into_iter().flatten())
    }

    pub(super) fn dense_values(&self) -> &[Value] {
        match self {
            Self::Dense(values) => values,
            _ => &[],
        }
    }

    // Enumerate implicit keys on demand. Large indices never enter the
    // process-wide cache, even when JS asks for all of an array's keys.
    pub(super) fn iter(&self) -> impl Iterator<Item = (Cow<'_, PropertyKey>, &Value)> {
        self.stored_entries()
            .map(|(k, v)| (Cow::Borrowed(k), v))
            .chain(self.dense_values().iter().enumerate().map(|(i, value)| {
                let key = PropertyKey::cached_index(i)
                    .map(Cow::Borrowed)
                    .unwrap_or_else(|| Cow::Owned(PropertyKey::index(i)));
                (key, value)
            }))
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = Cow<'_, PropertyKey>> {
        self.iter().map(|(k, _)| k)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Value> {
        self.stored_entries()
            .map(|(_, v)| v)
            .chain(self.dense_values())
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
    assert_eq!(props.stored_slot(0).unwrap().0, &second);
    assert_eq!(props.get_full(&first).unwrap().0, 1);
    props.clear();
    props.insert(first.clone(), Value::Null);
    props.insert(second.clone(), Value::Null);
    assert_eq!(
        props.keys().map(Cow::into_owned).collect::<Vec<_>>(),
        [first, second]
    );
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
    assert_eq!(props.stored_slot(1).unwrap().0, &PropertyKey::index(2));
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
        assert_eq!(key.as_ref(), &PropertyKey::index(i));
        assert_eq!(value, &Value::Number(i as f64));
    }
}

#[test]
fn dense_storage_is_independent_of_decimal_key_cache() {
    let n = PropertyKey::CACHED_INDEX_COUNT + 3;
    let mut props = OwnProperties::dense_array();
    props.reserve(n);
    for i in 0..n {
        props.insert(PropertyKey::index(i), Value::Number(i as f64));
    }
    assert_eq!(props.dense_values().len(), n);
    assert_eq!(props.stored_entries().count(), 0);
    assert_eq!(props.values().count(), n);
    assert_eq!(
        props.keys().last().unwrap().as_ref(),
        &PropertyKey::index(n - 1)
    );
    props.truncate_array((n - 1) as u32);
    assert_eq!(
        props.shift_remove(&PropertyKey::index(n - 2)),
        Some(Value::Number((n - 2) as f64))
    );
    assert_eq!(props.dense_values().len(), n - 2);
    props.insert("label".into(), Value::Null);
    assert_eq!(
        props.get(&PropertyKey::index(n - 3)),
        Some(&Value::Number((n - 3) as f64))
    );
    assert_eq!(props.get(&"label".into()), Some(&Value::Null));
}

#[test]
fn short_dense_arrays_do_not_allocate_a_separate_value_buffer() {
    let mut props = OwnProperties::dense_array();
    for i in 0..2 {
        props.insert(PropertyKey::index(i), Value::Number(i as f64));
        assert!(matches!(&props, OwnProperties::Dense(items) if !items.spilled()));
    }
    props.insert(PropertyKey::index(2), Value::Null);
    assert!(matches!(&props, OwnProperties::Dense(items) if items.spilled()));
    assert_eq!(
        props.dense_values(),
        &[Value::Number(0.), Value::Number(1.), Value::Null]
    );
    assert_eq!(
        props.shift_remove(&PropertyKey::index(0)),
        Some(Value::Number(0.))
    );
    assert_eq!(props.get(&PropertyKey::index(2)), Some(&Value::Null));
}
