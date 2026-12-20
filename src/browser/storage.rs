use std::{
    collections::VecDeque,
    fmt,
    fs::{DirBuilder, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

pub(crate) mod indexed;
pub(crate) const QUOTA: usize = 5 * 1024 * 1024;
const ENTRY_COST: usize = 32;
const EVENT_QUEUE_LIMIT: usize = 64;
const EVENT_BYTES_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug)]
pub(crate) struct Change {
    pub key: Option<Vec<u16>>,
    pub old_value: Option<Vec<u16>>,
    pub new_value: Option<Vec<u16>>,
    pub source: Arc<str>,
}

impl Change {
    fn byte_len(&self) -> usize {
        self.source.len()
            + [&self.key, &self.old_value, &self.new_value]
                .into_iter()
                .flatten()
                .map(|units| units.len() * 2)
                .sum::<usize>()
    }
}

#[derive(Default)]
struct Pending {
    events: VecDeque<Arc<Change>>,
    bytes: usize,
}

struct Inbox {
    origin: Arc<str>,
    pending: Mutex<Pending>,
    wake: Option<Wake>,
}

impl fmt::Debug for Inbox {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Inbox")
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

impl Inbox {
    fn enqueue(&self, change: &Arc<Change>) {
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        let wake = pending.events.is_empty();
        let size = change.byte_len();
        while pending.bytes + size > EVENT_BYTES_LIMIT || pending.events.len() >= EVENT_QUEUE_LIMIT
        {
            let Some(event) = pending.events.pop_front() else {
                return;
            };
            pending.bytes -= event.byte_len();
        }
        pending.bytes += size;
        pending.events.push_back(Arc::clone(change));
        drop(pending);
        if wake && let Some(wake) = &self.wake {
            wake();
        }
    }

    fn drain(&self) -> VecDeque<Arc<Change>> {
        self.pending
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending).events)
            .unwrap_or_default()
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum Failure {
    Quota,
    Unavailable,
}

type StorageResult<T> = Result<T, Failure>;

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) {
            Self::Quota
        } else {
            Self::Unavailable
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Operation {
    Len,
    Usage,
    ClearOrigin,
    Indexed(indexed::Operation),
    Key(u32),
    Keys,
    Get(Vec<u16>),
    Set(Vec<u16>, Vec<u16>),
    Remove(Vec<u16>),
    Clear,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Answer {
    Indexed(indexed::Answer),
    Count(usize),
    Item(Option<Vec<u16>>),
    Names(Vec<Vec<u16>>),
    Done,
}

type RemoteAccess = Box<dyn Fn(&str, Operation) -> StorageResult<Answer> + Send + Sync>;

#[derive(Default)]
pub(crate) struct Store {
    remote: Option<RemoteAccess>,
    path: Option<PathBuf>,
    connection: Mutex<Option<Connection>>,
    listeners: Mutex<Vec<Weak<Inbox>>>,
}

impl fmt::Debug for Store {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Store")
            .field("persistent", &self.path.is_some())
            .field("remote", &self.remote.is_some())
            .finish_non_exhaustive()
    }
}

impl Store {
    pub fn persistent(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            ..Self::default()
        }
    }

    pub(crate) fn remote(
        handle: impl Fn(&str, Operation) -> StorageResult<Answer> + Send + Sync + 'static,
    ) -> Self {
        Self {
            remote: Some(Box::new(handle)),
            ..Self::default()
        }
    }

    pub(crate) fn execute(
        self: &Arc<Self>,
        origin: &str,
        operation: Operation,
    ) -> StorageResult<Answer> {
        let allowed = url::Url::parse(origin).ok().is_some_and(|url| {
            matches!(url.scheme(), "http" | "https") && url.origin().ascii_serialization() == origin
        });
        if !allowed || self.remote.is_some() {
            return Err(Failure::Unavailable);
        }
        let area = Area::new(Arc::clone(self), Arc::from(origin), Arc::from(origin), None);
        match operation {
            Operation::ClearOrigin => self.clear_origin(origin).map(|_| Answer::Done),
            Operation::Indexed(operation) => area.indexed(operation).map(Answer::Indexed),
            Operation::Len => area.len().map(Answer::Count),
            Operation::Usage => area.usage().map(Answer::Count),
            Operation::Key(index) => area.key(index).map(Answer::Item),
            Operation::Keys => area.keys().map(Answer::Names),
            Operation::Get(name) => area.get(&name).map(Answer::Item),
            Operation::Set(name, value) => area.set(&name, &value).map(|()| Answer::Done),
            Operation::Remove(name) => area.remove(&name).map(|()| Answer::Done),
            Operation::Clear => area.clear().map(|()| Answer::Done),
        }
    }

    fn connect(&self) -> StorageResult<Connection> {
        let mut conn = if let Some(path) = &self.path {
            open_profile(path).map_err(|_| Failure::Unavailable)?;
            Connection::open(path)?
        } else {
            Connection::open_in_memory()?
        };
        conn.busy_timeout(Duration::from_millis(750))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS web_storage (
                origin TEXT NOT NULL,
                name BLOB NOT NULL,
                value BLOB NOT NULL,
                UNIQUE (origin, name)
            );
            CREATE TABLE IF NOT EXISTS indexed_storage (
                origin TEXT NOT NULL, name BLOB NOT NULL,
                version TEXT NOT NULL, generation TEXT NOT NULL,
                snapshot BLOB NOT NULL, modified_at INTEGER NOT NULL,
                PRIMARY KEY (origin,name)
            );",
        )?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_time: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('web_storage') WHERE name='modified_at')", [], |row| row.get(0))?;
        if !has_time {
            tx.execute(
                "ALTER TABLE web_storage ADD COLUMN modified_at INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        tx.commit()?;
        Ok(conn)
    }

    pub(crate) fn clear_origin(&self, origin: &str) -> StorageResult<()> {
        if let Some(remote) = &self.remote {
            return remote(origin, Operation::ClearOrigin).map(|_| ());
        }

        let mut guard = self.connection.lock().map_err(|_| Failure::Unavailable)?;
        if guard.is_none() {
            *guard = Some(self.connect()?);
        }
        let connection = guard.as_mut().unwrap();
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM web_storage WHERE origin = ?1", [origin])?;
        tx.execute("DELETE FROM indexed_storage WHERE origin = ?1", [origin])?;
        tx.commit()?;
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.retain(|listener| {
                let Some(listener) = listener.upgrade() else {
                    return false;
                };
                if listener.origin.as_ref() == origin {
                    listener.enqueue(&Arc::new(Change {
                        key: None,
                        old_value: None,
                        new_value: None,
                        source: Arc::from(""),
                    }));
                }
                true
            });
        }
        Ok(())
    }

    pub(crate) fn clear_since(&self, since: i64) -> StorageResult<()> {
        // The desktop clears its private-window store before asking workers
        // to clear their tab-local sessionStorage.
        if self.remote.is_some() {
            return Ok(());
        }
        let mut guard = self.connection.lock().map_err(|_| Failure::Unavailable)?;
        if guard.is_none() {
            *guard = Some(self.connect()?);
        }
        let connection = guard.as_mut().unwrap();
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM web_storage WHERE modified_at >= ?1", [since])?;
        tx.execute(
            "DELETE FROM indexed_storage WHERE modified_at >= ?1",
            [since],
        )?;
        tx.commit()?;
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.retain(|listener| {
                let Some(listener) = listener.upgrade() else {
                    return false;
                };
                listener.enqueue(&Arc::new(Change {
                    key: None,
                    old_value: None,
                    new_value: None,
                    source: Arc::from(""),
                }));
                true
            });
        }
        Ok(())
    }
}

pub(crate) fn open_profile(path: &Path) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)?;
    Ok(())
}

fn used_bytes(connection: &Connection, origin: &str) -> StorageResult<usize> {
    let used: i64 = connection.query_row(
        "SELECT coalesce(sum(length(name)+length(value)+?2),0) FROM web_storage WHERE origin=?1",
        params![origin, ENTRY_COST as i64],
        |row| row.get(0),
    )?;
    usize::try_from(used).map_err(|_| Failure::Unavailable)
}

#[derive(Clone, Debug)]
pub(crate) struct Area {
    store: Arc<Store>,
    inbox: Arc<Inbox>,
    source: Arc<str>,
}

impl Area {
    pub fn new(store: Arc<Store>, origin: Arc<str>, source: Arc<str>, wake: Option<Wake>) -> Self {
        let inbox = Arc::new(Inbox {
            origin,
            pending: Mutex::default(),
            wake,
        });
        if let Ok(mut listeners) = store.listeners.lock() {
            listeners.retain(|listener| listener.strong_count() > 0);
            listeners.push(Arc::downgrade(&inbox));
        }
        Self {
            store,
            inbox,
            source,
        }
    }

    pub fn update_source(&mut self, source: Arc<str>) {
        self.source = source;
    }

    pub fn take_changes(&self) -> VecDeque<Arc<Change>> {
        self.inbox.drain()
    }

    fn broadcast(
        &self,
        key: Option<Vec<u16>>,
        old_value: Option<Vec<u16>>,
        new_value: Option<Vec<u16>>,
    ) {
        let Ok(mut listeners) = self.store.listeners.lock() else {
            return;
        };
        let change = Arc::new(Change {
            key,
            old_value,
            new_value,
            source: Arc::clone(&self.source),
        });
        listeners.retain(|listener| {
            let Some(listener) = listener.upgrade() else {
                return false;
            };
            if listener.origin == self.inbox.origin && !Arc::ptr_eq(&self.inbox, &listener) {
                listener.enqueue(&change);
            }
            true
        });
    }

    fn with_connection<T>(
        &self,
        op: impl FnOnce(&mut Connection, &str) -> StorageResult<T>,
    ) -> StorageResult<T> {
        let mut guard = self
            .store
            .connection
            .lock()
            .map_err(|_| Failure::Unavailable)?;
        if guard.is_none() {
            *guard = Some(self.store.connect()?);
        }
        op(guard.as_mut().unwrap(), &self.inbox.origin)
    }

    pub fn len(&self) -> StorageResult<usize> {
        if let Some(remote) = &self.store.remote {
            return match remote(&self.inbox.origin, Operation::Len)? {
                Answer::Count(value) => Ok(value),
                _ => Err(Failure::Unavailable),
            };
        }
        self.with_connection(|conn, origin| {
            let count: i64 = conn.query_row(
                "SELECT count(*) FROM web_storage WHERE origin=?1",
                [origin],
                |row| row.get(0),
            )?;
            usize::try_from(count).map_err(|_| Failure::Unavailable)
        })
    }

    pub(crate) fn usage(&self) -> StorageResult<usize> {
        if let Some(remote) = &self.store.remote {
            return match remote(&self.inbox.origin, Operation::Usage)? {
                Answer::Count(value) => Ok(value),
                _ => Err(Failure::Unavailable),
            };
        }
        self.with_connection(|connection, origin| {
            Ok(used_bytes(connection, origin)?
                .saturating_add(indexed::used_bytes(connection, origin)?))
        })
    }

    pub fn key(&self, index: u32) -> StorageResult<Option<Vec<u16>>> {
        if let Some(remote) = &self.store.remote {
            return match remote(&self.inbox.origin, Operation::Key(index))? {
                Answer::Item(value) => Ok(value),
                _ => Err(Failure::Unavailable),
            };
        }
        self.with_connection(|conn, origin| {
            let encoded = conn
                .query_row(
                    "SELECT name FROM web_storage WHERE origin=?1 ORDER BY rowid LIMIT 1 OFFSET ?2",
                    params![origin, index],
                    |row| row.get::<_, Vec<u8>>(0),
                )
                .optional()?;
            encoded.map(decode).transpose()
        })
    }

    pub fn get(&self, name: &[u16]) -> StorageResult<Option<Vec<u16>>> {
        if let Some(remote) = &self.store.remote {
            return match remote(&self.inbox.origin, Operation::Get(name.to_vec()))? {
                Answer::Item(value) => Ok(value),
                _ => Err(Failure::Unavailable),
            };
        }
        self.with_connection(|conn, origin| {
            let encoded = conn
                .query_row(
                    "SELECT value FROM web_storage WHERE origin=?1 AND name=?2",
                    params![origin, encode(name)],
                    |row| row.get::<_, Vec<u8>>(0),
                )
                .optional()?;
            encoded.map(decode).transpose()
        })
    }

    pub fn set(&self, name: &[u16], value: &[u16]) -> StorageResult<()> {
        if let Some(remote) = &self.store.remote {
            return remote(
                &self.inbox.origin,
                Operation::Set(name.to_vec(), value.to_vec()),
            )
            .map(|_| ());
        }
        let cost =
            ENTRY_COST.saturating_add(name.len().saturating_add(value.len()).saturating_mul(2));
        if cost > QUOTA {
            return Err(Failure::Quota);
        }
        let encoded_name = encode(name);
        let encoded_value = encode(value);
        self.with_connection(|conn, origin| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = transaction.query_row(
                "SELECT value FROM web_storage WHERE origin=?1 AND name=?2",
                params![origin, encoded_name], |row| row.get::<_, Vec<u8>>(0),
            ).optional()?;
            if existing.as_ref() == Some(&encoded_value) {
                return Ok(());
            }
            let used = used_bytes(&transaction, origin)?;
            let old_cost = existing.as_ref().map_or(0, |old| ENTRY_COST + encoded_name.len() + old.len());
            if used.saturating_sub(old_cost).saturating_add(cost) > QUOTA {
                return Err(Failure::Quota);
            }
            let old_value = existing.map(decode).transpose()?;
            transaction.execute(
                "INSERT INTO web_storage(origin,name,value,modified_at) VALUES(?1,?2,?3,CAST(strftime('%s','now') AS INTEGER))
                 ON CONFLICT(origin,name) DO UPDATE SET value=excluded.value,modified_at=excluded.modified_at",
                params![origin, encoded_name, encoded_value],
            )?;
            transaction.commit()?;
            self.broadcast(Some(name.to_vec()), old_value, Some(value.to_vec()));
            Ok(())
        })
    }

    pub fn remove(&self, name: &[u16]) -> StorageResult<()> {
        if let Some(remote) = &self.store.remote {
            return remote(&self.inbox.origin, Operation::Remove(name.to_vec())).map(|_| ());
        }
        self.with_connection(|conn, origin| {
            let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let removed = transaction
                .query_row(
                    "DELETE FROM web_storage WHERE origin=?1 AND name=?2 RETURNING value",
                    params![origin, encode(name)],
                    |row| row.get::<_, Vec<u8>>(0),
                )
                .optional()?;
            let removed = removed.map(decode).transpose()?;
            transaction.commit()?;
            if let Some(value) = removed {
                self.broadcast(Some(name.to_vec()), Some(value), None);
            }
            Ok(())
        })
    }

    pub fn clear(&self) -> StorageResult<()> {
        if let Some(remote) = &self.store.remote {
            return remote(&self.inbox.origin, Operation::Clear).map(|_| ());
        }
        self.with_connection(|conn, origin| {
            if conn.execute("DELETE FROM web_storage WHERE origin=?1", [origin])? != 0 {
                self.broadcast(None, None, None);
            }
            Ok(())
        })
    }

    pub fn keys(&self) -> StorageResult<Vec<Vec<u16>>> {
        if let Some(remote) = &self.store.remote {
            return match remote(&self.inbox.origin, Operation::Keys)? {
                Answer::Names(value) => Ok(value),
                _ => Err(Failure::Unavailable),
            };
        }
        self.with_connection(|conn, origin| {
            let mut query =
                conn.prepare_cached("SELECT name FROM web_storage WHERE origin=?1 ORDER BY rowid")?;
            let names = query.query_map([origin], |row| row.get::<_, Vec<u8>>(0))?;
            names.map(|name| decode(name?)).collect()
        })
    }
}

fn encode(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

fn decode(bytes: Vec<u8>) -> StorageResult<Vec<u16>> {
    if bytes.len() > QUOTA || bytes.len() % 2 != 0 {
        return Err(Failure::Unavailable);
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_by_time_updates_live_areas_and_keeps_older_entries() {
        let store = Arc::new(Store::default());
        let origin: Arc<str> = Arc::from("https://example.test");
        let first = Area::new(store.clone(), origin.clone(), origin.clone(), None);
        let second = Area::new(store.clone(), origin.clone(), origin, None);
        first.set(&[1], &[10]).unwrap();
        first.set(&[2], &[20]).unwrap();
        store
            .connection
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .execute(
                "UPDATE web_storage SET modified_at=1 WHERE name=?1",
                [encode(&[1])],
            )
            .unwrap();
        second.take_changes();
        store.clear_since(2).unwrap();
        assert_eq!(first.get(&[1]).unwrap(), Some(vec![10]));
        assert_eq!(second.get(&[2]).unwrap(), None);
        let changes = second.take_changes();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].key.is_none());
        store.clear_since(0).unwrap();
        assert_eq!(first.len().unwrap(), 0);
    }

    #[test]
    fn old_storage_schema_is_migrated_without_deleting_existing_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("storage.sqlite3");
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE web_storage(origin TEXT NOT NULL,name BLOB NOT NULL,value BLOB NOT NULL,UNIQUE(origin,name));").unwrap();
        connection
            .execute(
                "INSERT INTO web_storage VALUES(?1,?2,?3)",
                params!["https://example.test", encode(&[1]), encode(&[10])],
            )
            .unwrap();
        drop(connection);
        let store = Arc::new(Store::persistent(path));
        let origin: Arc<str> = Arc::from("https://example.test");
        let area = Area::new(store.clone(), origin.clone(), origin, None);
        assert_eq!(area.get(&[1]).unwrap(), Some(vec![10]));
        store.clear_since(1).unwrap();
        assert_eq!(area.get(&[1]).unwrap(), Some(vec![10]));
        store.clear_since(0).unwrap();
        assert_eq!(area.len().unwrap(), 0);
    }

    #[test]
    fn quota_failure_preserves_the_existing_items() {
        let origin = Arc::from("https://example.test");
        let area = Area::new(Arc::default(), Arc::clone(&origin), origin, None);
        let half = vec![0xd800; QUOTA / 4];
        area.set(&[0], &half).unwrap();
        assert!(matches!(area.set(&[1], &half), Err(Failure::Quota)));
        assert_eq!(area.get(&[0]).unwrap().unwrap(), half);
        assert_eq!(area.len().unwrap(), 1);
        area.set(&[0], &[0xd800]).unwrap();
        area.set(&[1], &half).unwrap();
        assert_eq!(area.key(0).unwrap(), Some(vec![0]));
    }
}
