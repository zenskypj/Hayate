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

const QUOTA: usize = 5 * 1024 * 1024;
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

#[derive(Debug)]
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

#[derive(Default, Debug)]
pub(crate) struct Store {
    path: Option<PathBuf>,
    connection: Mutex<Option<Connection>>,
    listeners: Mutex<Vec<Weak<Inbox>>>,
}

impl Store {
    pub fn persistent(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            ..Self::default()
        }
    }

    fn connect(&self) -> StorageResult<Connection> {
        let conn = if let Some(path) = &self.path {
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
            );",
        )?;
        Ok(conn)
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
        self.with_connection(|conn, origin| {
            let count: i64 = conn.query_row(
                "SELECT count(*) FROM web_storage WHERE origin=?1",
                [origin],
                |row| row.get(0),
            )?;
            usize::try_from(count).map_err(|_| Failure::Unavailable)
        })
    }

    pub fn key(&self, index: u32) -> StorageResult<Option<Vec<u16>>> {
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
        const ENTRY_COST: usize = 32;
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
            let used: i64 = transaction.query_row(
                "SELECT coalesce(sum(length(name)+length(value)+?2),0) FROM web_storage WHERE origin=?1",
                params![origin, ENTRY_COST as i64], |row| row.get(0),
            )?;
            let used = usize::try_from(used).map_err(|_| Failure::Unavailable)?;
            let old_cost = existing.as_ref().map_or(0, |old| ENTRY_COST + encoded_name.len() + old.len());
            if used.saturating_sub(old_cost).saturating_add(cost) > QUOTA {
                return Err(Failure::Quota);
            }
            let old_value = existing.map(decode).transpose()?;
            transaction.execute(
                "INSERT INTO web_storage(origin,name,value) VALUES(?1,?2,?3)
                 ON CONFLICT(origin,name) DO UPDATE SET value=excluded.value",
                params![origin, encoded_name, encoded_value],
            )?;
            transaction.commit()?;
            self.broadcast(Some(name.to_vec()), old_value, Some(value.to_vec()));
            Ok(())
        })
    }

    pub fn remove(&self, name: &[u16]) -> StorageResult<()> {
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
        self.with_connection(|conn, origin| {
            if conn.execute("DELETE FROM web_storage WHERE origin=?1", [origin])? != 0 {
                self.broadcast(None, None, None);
            }
            Ok(())
        })
    }

    pub fn keys(&self) -> StorageResult<Vec<Vec<u16>>> {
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
