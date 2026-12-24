//! Hash collections for the engine's own keys: node IDs, property names,
//! selectors and measured text. Lookups dominate script and layout time, and
//! the keys are short, so SipHash costs more than the probe itself. Seeds are
//! still random per process and per map.
pub(crate) type State = foldhash::fast::RandomState;
pub(crate) type HashMap<K, V> = std::collections::HashMap<K, V, State>;
pub(crate) type HashSet<K> = std::collections::HashSet<K, State>;
pub(crate) type IndexMap<K, V> = indexmap::IndexMap<K, V, State>;
pub(crate) type IndexSet<K> = indexmap::IndexSet<K, State>;
