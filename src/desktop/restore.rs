use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior, params};

use super::{MAX_TABS, ZOOM_LEVELS, library::Page};
use crate::browser::storage::open_profile;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SavedTab {
    pub address: String,
    pub zoom: u16,
    pub scroll: f64,
    pub organization: Organization,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Organization {
    pub pinned: bool,
    pub group: Option<String>,
}

impl Organization {
    pub fn new(pinned: bool, group: &str) -> Self {
        let group = group
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .filter(|ch| !ch.is_control())
            .take(40)
            .collect::<String>();
        Self {
            pinned,
            group: (!pinned && !group.is_empty()).then_some(group),
        }
    }
}

impl SavedTab {
    pub fn new(address: &str, zoom: u16, scroll: f64) -> Self {
        Self {
            organization: Organization::default(),
            address: Page::new(address, "").map_or_else(String::new, |page| page.url),
            zoom: if ZOOM_LEVELS.contains(&zoom) {
                zoom
            } else {
                100
            },
            scroll: if scroll.is_finite() {
                scroll.max(0.0)
            } else {
                0.0
            },
        }
    }

    pub fn closed(address: &str, zoom: u16, scroll: f64) -> Self {
        let mut tab = Self::new(address, zoom, scroll);
        if tab.address.is_empty()
            && let Ok(mut url) = url::Url::parse(address)
            && url.scheme() == "hayate"
        {
            // Some internal URLs apply changes using query parameters.
            url.set_query(None);
            url.set_fragment(None);
            if let Ok(validated) = crate::browser::address(url.as_str()) {
                tab.address = validated.into();
            }
        }
        tab
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Snapshot {
    pub tabs: Vec<SavedTab>,
    pub selected: usize,
}

pub(super) struct Store {
    connection: Connection,
    generation: i64,
    last_saved: Snapshot,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<(Self, Snapshot)> {
        open_profile(path)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_millis(40))?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS session (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 generation INTEGER NOT NULL,
                 selected INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO session VALUES (1, 0, 0);
             CREATE TABLE IF NOT EXISTS tabs (
                 position INTEGER PRIMARY KEY,
                 address TEXT NOT NULL,
                 zoom INTEGER NOT NULL,
                 scroll REAL NOT NULL
             );",
        )?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let columns = {
            let mut query = tx.prepare("PRAGMA table_info(tabs)")?;
            query
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if !columns.iter().any(|name| name == "pinned") {
            tx.execute_batch("ALTER TABLE tabs ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;")?;
        }
        if !columns.iter().any(|name| name == "group_name") {
            tx.execute_batch("ALTER TABLE tabs ADD COLUMN group_name TEXT NOT NULL DEFAULT '';")?;
        }
        let (generation, selected): (i64, i64) = tx.query_row(
            "UPDATE session SET generation = generation + 1 WHERE id = 1
             RETURNING generation, selected",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let tabs = {
            let mut stmt =
                tx.prepare("SELECT address, zoom, scroll, pinned, group_name FROM tabs ORDER BY position LIMIT ?1")?;
            stmt.query_map([MAX_TABS as u32], |row| {
                let address: String = row.get(0)?;
                let zoom = u16::try_from(row.get::<_, i64>(1)?).unwrap_or(100);
                let mut tab = SavedTab::new(&address, zoom, row.get(2)?);
                let group: String = row.get(4)?;
                tab.organization = Organization::new(row.get(3)?, &group);
                Ok(tab)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        let selected = usize::try_from(selected)
            .unwrap_or(0)
            .min(tabs.len().saturating_sub(1));
        let snapshot = Snapshot { tabs, selected };
        let store = Self {
            connection,
            generation,
            last_saved: snapshot.clone(),
        };
        Ok((store, snapshot))
    }

    // A later process may take ownership of the session while this window is open.
    pub fn save(&mut self, snapshot: Snapshot) -> rusqlite::Result<bool> {
        if self.last_saved == snapshot {
            return Ok(true);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let owns_session = tx.execute(
            "UPDATE session SET selected = ?1 WHERE id = 1 AND generation = ?2",
            params![snapshot.selected as u32, self.generation],
        )? == 1;
        if owns_session {
            tx.execute("DELETE FROM tabs", [])?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO tabs (position, address, zoom, scroll, pinned, group_name)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (position, tab) in snapshot.tabs.iter().enumerate() {
                insert.execute(params![
                    position as u32,
                    tab.address,
                    tab.zoom,
                    tab.scroll,
                    tab.organization.pinned,
                    tab.organization.group.as_deref().unwrap_or(""),
                ])?;
            }
        }
        tx.commit()?;
        if owns_session {
            self.last_saved = snapshot;
        }
        Ok(owns_session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_order_and_only_the_latest_owner_can_write() {
        let mut random = [0; 8];
        getrandom::getrandom(&mut random).unwrap();
        let path = std::env::temp_dir().join(format!(
            "hayate-tabs-{:x}.sqlite3",
            u64::from_ne_bytes(random)
        ));
        let mut first = SavedTab::new("https://user:password@example.test/a", 125, 25.5);
        let mut second = SavedTab::new("unsupported:private", 250, f64::NAN);
        assert_eq!(first.address, "https://example.test/a");
        assert_eq!(second.address, "");
        assert_eq!(second.scroll, 0.0);
        first.organization = Organization::new(true, "ignored");
        second.organization = Organization::new(false, " 日本語  資料 ");
        assert_eq!(second.organization.group.as_deref(), Some("日本語 資料"));
        assert!(first.organization.group.is_none());
        {
            let legacy = Connection::open(&path).unwrap();
            legacy
                .execute_batch(
                    "CREATE TABLE tabs (position INTEGER PRIMARY KEY, address TEXT NOT NULL,
                     zoom INTEGER NOT NULL, scroll REAL NOT NULL);
                 INSERT INTO tabs VALUES (0, 'https://example.test/legacy', 100, 12);",
                )
                .unwrap();
        }
        {
            let snapshot = Snapshot {
                tabs: vec![first.clone(), second.clone()],
                selected: 1,
            };
            let (mut original, empty) = Store::open(&path).unwrap();
            assert_eq!(empty.tabs.len(), 1);
            assert_eq!(empty.tabs[0].organization, Organization::default());
            assert_eq!(empty.tabs[0].scroll, 12.0);
            assert!(original.save(snapshot).unwrap());
            let (mut reopened, restored) = Store::open(&path).unwrap();
            assert_eq!(restored.tabs, vec![first, second]);
            assert_eq!(restored.selected, 1);
            assert!(!original.save(Snapshot::default()).unwrap());
            assert!(reopened.save(Snapshot::default()).unwrap());
            assert!(Store::open(&path).unwrap().1.tabs.is_empty());
        }
        std::fs::remove_file(path).unwrap();
    }
}
