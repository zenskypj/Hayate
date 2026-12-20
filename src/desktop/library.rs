use std::{
    path::Path,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use url::Url;

use super::{MAX_TABS, ZOOM_LEVELS, restore::SavedTab};
use crate::browser::storage::open_profile;

const HISTORY_LIMIT: i64 = 500;

pub(super) fn site_origin(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Page {
    pub url: String,
    pub title: String,
}

pub(super) struct RemovedBookmark {
    page: Page,
    position: i64,
}

impl Page {
    pub(super) fn new(address: &str, title: &str) -> Option<Self> {
        let mut url = Url::parse(address).ok()?;
        if !matches!(url.scheme(), "http" | "https") || address.len() > 8192 {
            return None;
        }
        url.set_password(None).ok()?;
        url.set_username("").ok()?;
        let url = url.to_string();
        let title = title.trim();
        let title = if title.is_empty() { &url } else { title };
        Some(Self {
            title: title.chars().take(256).collect(),
            url,
        })
    }

    pub(super) fn agent_metadata(&self) -> (String, String) {
        let address = Url::parse(&self.url)
            .ok()
            .map(|mut address| {
                address.set_query(None);
                address.set_fragment(None);
                address.to_string()
            })
            .unwrap_or_default();
        // A page without a title uses its URL as its title in the library.
        let title = if self.title.chars().eq(self.url.chars().take(256)) {
            address.clone()
        } else {
            self.title.clone()
        };
        (title, address)
    }
}

struct PendingZoom {
    origin: String,
    zoom: Option<u16>,
    changed: Instant,
}

pub(super) struct Library(Connection, Option<PendingZoom>);

impl Drop for Library {
    fn drop(&mut self) {
        self.flush_site_zoom(true);
    }
}

impl Library {
    pub(super) fn open(path: Option<&Path>) -> rusqlite::Result<Self> {
        let mut connection = if let Some(path) = path {
            open_profile(path)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
            Connection::open(path)?
        } else {
            Connection::open_in_memory()?
        };
        connection.busy_timeout(Duration::from_millis(40))?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS history (
                url TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                position INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS history_recency ON history (position DESC);
             CREATE TABLE IF NOT EXISTS bookmarks (
                id INTEGER PRIMARY KEY,
                url TEXT UNIQUE NOT NULL,
                title TEXT NOT NULL,
                position INTEGER
             );
             CREATE TABLE IF NOT EXISTS closed_tabs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                address TEXT NOT NULL,
                zoom INTEGER NOT NULL,
                scroll REAL NOT NULL
             );
             CREATE TABLE IF NOT EXISTS downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                destination TEXT NOT NULL UNIQUE,
                completed_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS site_zoom (
                origin TEXT PRIMARY KEY NOT NULL,
                zoom INTEGER NOT NULL
             );",
        )?;
        let schema = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_position: bool = schema.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('bookmarks') WHERE name = 'position')",
            [],
            |row| row.get(0),
        )?;
        if !has_position {
            schema.execute("ALTER TABLE bookmarks ADD COLUMN position INTEGER", [])?;
        }
        let has_time: bool = schema.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('history') WHERE name='visited_at')",
            [],
            |row| row.get(0),
        )?;
        if !has_time {
            schema.execute(
                "ALTER TABLE history ADD COLUMN visited_at INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        let has_visit_count: bool = schema.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('history') WHERE name='visit_count')",
            [],
            |row| row.get(0),
        )?;
        if !has_visit_count {
            schema.execute(
                "ALTER TABLE history ADD COLUMN visit_count INTEGER NOT NULL DEFAULT 1",
                [],
            )?;
        }
        schema.commit()?;
        Ok(Self(connection, None))
    }

    pub(super) fn visit(&mut self, page: &Page) -> rusqlite::Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO history(url, title, position, visited_at, visit_count)
             VALUES (?1, ?2, (SELECT ifnull(max(position), 0) + 1 FROM history), CAST(strftime('%s','now') AS INTEGER), 1)
             ON CONFLICT(url) DO UPDATE SET title=excluded.title, position=excluded.position,
                visited_at=excluded.visited_at, visit_count=MIN(history.visit_count + 1, 1000000)",
            params![page.url, page.title],
        )?;
        tx.execute(
            "DELETE FROM history WHERE url IN (
                 SELECT url FROM history ORDER BY position DESC LIMIT -1 OFFSET ?1
             )",
            [HISTORY_LIMIT],
        )?;
        tx.commit()
    }

    pub(super) fn toggle_bookmark(
        &mut self,
        page: &Page,
    ) -> rusqlite::Result<Option<RemovedBookmark>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = Self::take_bookmark(&tx, &page.url)?;
        if removed.is_none() {
            tx.execute(
                "INSERT INTO bookmarks(url, title, position)
                 VALUES (?1, ?2, (SELECT COALESCE(MAX(COALESCE(position, id)), 0) + 1 FROM bookmarks))",
                params![page.url, page.title],
            )?;
        }
        tx.commit()?;
        Ok(removed)
    }

    pub(super) fn bookmark_pages(&mut self, pages: &[Page]) -> rusqlite::Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO bookmarks(url, title, position)
                 VALUES (?1, ?2, (SELECT COALESCE(MAX(COALESCE(position, id)), 0) + 1 FROM bookmarks))
                 ON CONFLICT(url) DO NOTHING",
            )?;
            for page in pages {
                insert.execute(params![page.url, page.title])?;
            }
        }
        tx.commit()
    }

    pub(super) fn remove_bookmark(&self, url: &str) -> rusqlite::Result<Option<RemovedBookmark>> {
        Self::take_bookmark(&self.0, url)
    }

    fn take_bookmark(
        connection: &Connection,
        url: &str,
    ) -> rusqlite::Result<Option<RemovedBookmark>> {
        connection
            .query_row(
                "DELETE FROM bookmarks WHERE url=?1 RETURNING title, COALESCE(position, id)",
                [url],
                |row| {
                    Ok(RemovedBookmark {
                        page: Page {
                            url: url.to_owned(),
                            title: row.get(0)?,
                        },
                        position: row.get(1)?,
                    })
                },
            )
            .optional()
    }

    pub(super) fn restore_bookmark(&self, bookmark: &RemovedBookmark) -> rusqlite::Result<()> {
        self.0.execute(
            "INSERT INTO bookmarks(url, title, position) VALUES (?1, ?2, ?3)
             ON CONFLICT(url) DO NOTHING",
            params![bookmark.page.url, bookmark.page.title, bookmark.position],
        )?;
        Ok(())
    }

    pub(super) fn rename_bookmark(&self, page: &Page) -> rusqlite::Result<()> {
        self.0.execute(
            "UPDATE bookmarks SET title=?2 WHERE url=?1",
            params![page.url, page.title],
        )?;
        Ok(())
    }

    /// Combine visits to different pages without disclosing page paths or titles.
    pub(super) fn frequent_sites(&self) -> rusqlite::Result<Vec<String>> {
        let mut statement = self
            .0
            .prepare("SELECT url, visit_count, position FROM history")?;
        let mut rows = statement.query([])?;
        let mut totals = std::collections::HashMap::new();
        while let Some(row) = rows.next()? {
            let Some(origin) = site_origin(row.get_ref(0)?.as_str().unwrap_or_default()) else {
                continue;
            };
            let (count, recent) = totals.entry(origin).or_insert((0_i64, 0_i64));
            *count = count.saturating_add(row.get(1)?);
            *recent = (*recent).max(row.get(2)?);
        }
        let mut sites: Vec<_> = totals
            .into_iter()
            .filter(|(_, (count, _))| *count >= 2)
            .collect();
        sites.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        Ok(sites
            .into_iter()
            .take(6)
            .map(|(origin, _)| origin)
            .collect())
    }

    pub(super) fn remove_history(&self, url: &str) -> rusqlite::Result<()> {
        self.0.execute("DELETE FROM history WHERE url=?1", [url])?;
        Ok(())
    }

    pub(super) fn clear_history_since(&mut self, since: i64) -> rusqlite::Result<()> {
        let tx = self.0.transaction()?;
        tx.execute("DELETE FROM history WHERE visited_at >= ?1", [since])?;
        // Legacy closed-tab entries have no timestamp; clear all to avoid
        // reopening URLs the user has just removed from history.
        tx.execute("DELETE FROM closed_tabs", [])?;
        tx.commit()
    }

    pub(super) fn clear_history(&mut self) -> rusqlite::Result<()> {
        let tx = self.0.transaction()?;
        tx.execute_batch("DELETE FROM history; DELETE FROM closed_tabs;")?;
        tx.commit()
    }

    pub(super) fn remember_closed(&mut self, tab: &SavedTab) -> rusqlite::Result<()> {
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT INTO closed_tabs(address, zoom, scroll) VALUES (?1, ?2, ?3)",
            params![tab.address, tab.zoom, tab.scroll],
        )?;
        tx.execute(
            "DELETE FROM closed_tabs WHERE id <=
             (SELECT id FROM closed_tabs ORDER BY id DESC LIMIT 1 OFFSET ?1)",
            [MAX_TABS as u32],
        )?;
        tx.commit()
    }

    pub(super) fn take_closed(&self) -> rusqlite::Result<Option<(i64, SavedTab)>> {
        self.0
            .query_row(
                "DELETE FROM closed_tabs WHERE id = (SELECT max(id) FROM closed_tabs)
             RETURNING id, address, zoom, scroll",
                [],
                |row| {
                    let address: String = row.get(1)?;
                    Ok((
                        row.get(0)?,
                        SavedTab::closed(&address, row.get(2)?, row.get(3)?),
                    ))
                },
            )
            .optional()
    }

    pub(super) fn return_closed(&self, id: i64, tab: &SavedTab) -> rusqlite::Result<()> {
        self.0.execute(
            "INSERT INTO closed_tabs VALUES (?1, ?2, ?3, ?4)",
            params![id, tab.address, tab.zoom, tab.scroll],
        )?;
        Ok(())
    }

    // Keep repeated zoom keypresses off the synchronous SQLite commit path.
    pub(super) fn queue_site_zoom(&mut self, origin: &str, zoom: Option<u16>) {
        if self
            .1
            .as_ref()
            .is_some_and(|pending| pending.origin != origin)
        {
            self.flush_site_zoom(true);
        }
        self.1 = Some(PendingZoom {
            origin: origin.to_owned(),
            zoom,
            changed: Instant::now(),
        });
    }

    pub(super) fn flush_site_zoom(&mut self, force: bool) {
        if let Some(pending) = self
            .1
            .take_if(|p| force || p.changed.elapsed() >= Duration::from_millis(350))
            && let Err(error) = self.set_site_zoom(&pending.origin, pending.zoom)
        {
            crate::ui_eprintln!(
                "サイトの倍率を保存できません: {error}",
                "Could not save site zoom: {error}"
            );
        }
    }

    pub(super) fn site_zoom(&self, origin: &str) -> rusqlite::Result<Option<u16>> {
        if let Some(pending) = &self.1
            && pending.origin == origin
        {
            return Ok(pending.zoom);
        }
        let zoom = self
            .0
            .query_row(
                "SELECT zoom FROM site_zoom WHERE origin = ?1",
                [origin],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        Ok(zoom
            .and_then(|zoom| u16::try_from(zoom).ok())
            .filter(|zoom| ZOOM_LEVELS.contains(zoom)))
    }

    pub(super) fn set_site_zoom(&self, origin: &str, zoom: Option<u16>) -> rusqlite::Result<()> {
        if let Some(zoom) = zoom {
            self.0.execute(
                "INSERT INTO site_zoom VALUES (?1, ?2)
                 ON CONFLICT(origin) DO UPDATE SET zoom = excluded.zoom",
                params![origin, zoom],
            )?;
        } else {
            self.0
                .execute("DELETE FROM site_zoom WHERE origin = ?1", [origin])?;
        }
        Ok(())
    }

    pub(super) fn move_bookmark(
        &mut self,
        source: &str,
        target: &str,
        after: bool,
    ) -> rusqlite::Result<()> {
        if source == target {
            return Ok(());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut order = {
            let mut query =
                tx.prepare("SELECT url FROM bookmarks ORDER BY COALESCE(position, id), id")?;
            query
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if let Some(source) = order.iter().position(|url| url == source) {
            let source = order.remove(source);
            if let Some(target) = order.iter().position(|url| url == target) {
                order.insert(target + usize::from(after), source);
                let mut update =
                    tx.prepare_cached("UPDATE bookmarks SET position = ?1 WHERE url = ?2")?;
                for (index, url) in order.iter().enumerate() {
                    update.execute(params![
                        i64::try_from(index + 1).map_err(|error| {
                            rusqlite::Error::ToSqlConversionFailure(Box::new(error))
                        })?,
                        url
                    ])?;
                }
            }
        }
        tx.commit()
    }

    pub(super) fn remember_download(
        &self,
        destination: &str,
        completed_at: i64,
        limit: usize,
    ) -> rusqlite::Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO downloads(destination, completed_at) VALUES(?1, ?2)",
            params![destination, completed_at],
        )?;
        tx.execute(
            "DELETE FROM downloads WHERE id IN (
                SELECT id FROM downloads ORDER BY id DESC LIMIT -1 OFFSET ?1
             )",
            [limit as u32],
        )?;
        tx.commit()
    }

    pub(super) fn download_history(&self, limit: usize) -> rusqlite::Result<Vec<(String, i64)>> {
        self.0
            .prepare_cached(
                "SELECT destination, completed_at FROM downloads ORDER BY id DESC LIMIT ?1",
            )?
            .query_map([limit as u32], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub(super) fn forget_download(&self, destination: &str) -> rusqlite::Result<()> {
        self.0
            .execute("DELETE FROM downloads WHERE destination=?1", [destination])?;
        Ok(())
    }

    pub(super) fn clear_download_history_since(&self, cutoff: i64) -> rusqlite::Result<()> {
        self.0.execute(
            "DELETE FROM downloads WHERE ?1=0 OR completed_at>=?1",
            [cutoff],
        )?;
        Ok(())
    }

    pub(super) fn address_candidates(&self) -> rusqlite::Result<Vec<Page>> {
        // A recent visit or bookmark can outrank a stale URL with many visits.
        let mut statement = self.0.prepare_cached(
            "WITH candidates AS (
                SELECT history.url, COALESCE(bookmarks.title, history.title) AS title, history.position,
                       4 * MIN(history.visit_count, 12)
                       + CASE
                           WHEN history.visited_at >= unixepoch() - 86400 THEN 24
                           WHEN history.visited_at >= unixepoch() - 604800 THEN 12
                           WHEN history.visited_at >= unixepoch() - 2592000 THEN 6
                           ELSE 0
                         END
                       + CASE WHEN bookmarks.id IS NULL THEN 0 ELSE 18 END AS score
                FROM history LEFT JOIN bookmarks ON bookmarks.url = history.url
                UNION ALL
                SELECT bookmarks.url, bookmarks.title, 0, 18
                FROM bookmarks WHERE NOT EXISTS (SELECT 1 FROM history WHERE history.url = bookmarks.url)
             )
             SELECT url, title FROM candidates ORDER BY score DESC, position DESC, url",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Page {
                url: row.get(0)?,
                title: row.get(1)?,
            })
        })?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|page| Page::new(&page.url, &page.title))
            .collect())
    }

    pub(super) fn search_agent_entries(
        &self,
        bookmarks: bool,
        query: &str,
    ) -> rusqlite::Result<Vec<(Page, Option<i64>)>> {
        let sql = if bookmarks {
            "SELECT url, title, NULL FROM bookmarks ORDER BY COALESCE(position, id) DESC, id DESC"
        } else {
            "SELECT url, title, visited_at FROM history ORDER BY position DESC"
        };
        let mut statement = self.0.prepare_cached(sql)?;
        let mut rows = statement.query([])?;
        let query = query.to_lowercase();
        let mut results = Vec::new();
        while let Some(row) = rows.next()? {
            let (url, title): (String, String) = (row.get(0)?, row.get(1)?);
            let Some(page) = Page::new(&url, &title) else {
                continue;
            };
            let (title, address) = page.agent_metadata();
            if address.to_lowercase().contains(&query) || title.to_lowercase().contains(&query) {
                results.push((page, row.get(2)?));
                if results.len() == 12 {
                    break;
                }
            }
        }
        Ok(results)
    }

    pub(super) fn entries(&self, bookmarks: bool) -> rusqlite::Result<Vec<Page>> {
        let sql = if bookmarks {
            "SELECT url, title FROM bookmarks ORDER BY COALESCE(position, id) DESC, id DESC"
        } else {
            "SELECT url, title FROM history ORDER BY position DESC"
        };
        let mut statement = self.0.prepare_cached(sql)?;
        let rows = statement.query_map([], |row| {
            Ok(Page {
                url: row.get(0)?,
                title: row.get(1)?,
            })
        })?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|page| Page::new(&page.url, &page.title))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequent_sites_group_by_origin_and_follow_history_deletion() {
        let mut library = Library::open(None).unwrap();
        for path in [
            "first.test/a",
            "first.test/b?x=secret",
            "other.test/a",
            "other.test/a",
            "once.test/",
        ] {
            library
                .visit(&Page::new(&format!("https://{path}"), "Private title").unwrap())
                .unwrap();
        }
        assert_eq!(
            library.frequent_sites().unwrap(),
            ["https://other.test", "https://first.test"]
        );
        library.remove_history("https://first.test/a").unwrap();
        assert_eq!(library.frequent_sites().unwrap(), ["https://other.test"]);
        library.clear_history().unwrap();
        assert!(library.frequent_sites().unwrap().is_empty());
    }

    #[test]
    fn ai_search_keeps_collections_separate_and_does_not_match_hidden_url_data() {
        let mut library = Library::open(None).unwrap();
        let history = Page::new(
            "https://example.test/history?hidden=history-secret#private-fragment",
            "History item",
        )
        .unwrap();
        let bookmark = Page::new(
            "https://example.test/bookmark?secret=bookmark-only",
            "Bookmark item",
        )
        .unwrap();
        library.visit(&history).unwrap();
        library.bookmark_pages(&[bookmark.clone()]).unwrap();
        let visits = library.search_agent_entries(false, "").unwrap();
        assert_eq!(visits.len(), 1);
        assert_eq!(visits[0].0, history);
        assert!(visits[0].1.is_some());
        assert_eq!(
            library.search_agent_entries(true, "BOOKMARK").unwrap(),
            vec![(bookmark, None)]
        );
        assert!(
            library
                .search_agent_entries(false, "history-secret")
                .unwrap()
                .is_empty()
        );
        assert!(
            library
                .search_agent_entries(false, "private-fragment")
                .unwrap()
                .is_empty()
        );
        assert!(
            library
                .search_agent_entries(true, "bookmark-only")
                .unwrap()
                .is_empty()
        );
        let untitled =
            Page::new("https://example.test/untitled?hidden=untitled-secret", "").unwrap();
        library.visit(&untitled).unwrap();
        let expected = "https://example.test/untitled".to_owned();
        assert_eq!(untitled.agent_metadata(), (expected.clone(), expected));
        assert!(
            library
                .search_agent_entries(false, "untitled-secret")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn address_candidates_use_frequency_recency_and_saved_titles() {
        let mut library = Library::open(None).unwrap();
        let frequent = Page::new("https://example.test/frequent", "Frequent").unwrap();
        let newest = Page::new("https://example.test/newest", "Newest").unwrap();
        let saved = Page::new(&frequent.url, "Saved title").unwrap();
        library
            .bookmark_pages(std::slice::from_ref(&saved))
            .unwrap();
        for _ in 0..4 {
            library.visit(&frequent).unwrap();
        }
        library.visit(&newest).unwrap();
        assert_eq!(
            library.address_candidates().unwrap(),
            [saved.clone(), newest.clone()]
        );
        assert_eq!(library.entries(false).unwrap()[0], newest);
        library.clear_history().unwrap();
        assert_eq!(library.address_candidates().unwrap(), [saved]);
    }

    #[test]
    fn undo_bookmark_removal_restores_title_and_position() {
        let mut library = Library::open(None).unwrap();
        let pages = [
            Page::new("https://example.org/one", "One").unwrap(),
            Page::new("https://example.org/two", "Custom title").unwrap(),
            Page::new("https://example.org/three", "Three").unwrap(),
        ];
        library.bookmark_pages(&pages).unwrap();
        let before = library.entries(true).unwrap();
        let removed = library.remove_bookmark(&pages[1].url).unwrap().unwrap();
        assert_eq!(library.entries(true).unwrap().len(), 2);
        library.restore_bookmark(&removed).unwrap();
        library.restore_bookmark(&removed).unwrap();
        assert_eq!(library.entries(true).unwrap(), before);
    }

    #[test]
    fn old_bookmarks_are_migrated_and_keep_drag_order_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite3");
        let old = Connection::open(&path).unwrap();
        old.execute_batch("CREATE TABLE bookmarks(id INTEGER PRIMARY KEY, url TEXT UNIQUE NOT NULL, title TEXT NOT NULL);
            INSERT INTO bookmarks VALUES (1, 'https://example.test/a', 'A'), (2, 'https://example.test/b', 'B');").unwrap();
        drop(old);
        let mut library = Library::open(Some(&path)).unwrap();
        let old_order = library.entries(true).unwrap();
        assert_eq!(
            old_order
                .iter()
                .map(|page| page.title.as_str())
                .collect::<Vec<_>>(),
            ["B", "A"]
        );
        library
            .move_bookmark("https://example.test/a", "https://example.test/b", true)
            .unwrap();
        library
            .bookmark_pages(&[Page::new("https://example.test/c", "C").unwrap()])
            .unwrap();
        drop(library);
        let restored = Library::open(Some(&path)).unwrap().entries(true).unwrap();
        assert_eq!(
            restored
                .iter()
                .map(|page| page.title.as_str())
                .collect::<Vec<_>>(),
            ["C", "A", "B"]
        );
    }

    #[test]
    fn history_and_bookmarks_have_separate_lifetimes() {
        let mut library = Library::open(None).unwrap();
        let first = Page::new("https://user:secret@example.test/first", "First").unwrap();
        let last = Page::new("https://example.test/last", "Last").unwrap();
        assert_eq!(first.url, "https://example.test/first");
        assert!(Page::new("hayate:home", "Private").is_none());
        library.visit(&first).unwrap();
        library.visit(&last).unwrap();
        library.visit(&first).unwrap();
        let entries = library.entries(false).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].url, first.url);
        assert!(library.toggle_bookmark(&last).unwrap().is_none());
        let renamed = Page::new(&last.url, "Saved title").unwrap();
        library.rename_bookmark(&renamed).unwrap();
        library.remove_history(&last.url).unwrap();
        assert_eq!(library.entries(false).unwrap().len(), 1);
        assert_eq!(library.entries(true).unwrap()[0].title, "Saved title");
        library.clear_history().unwrap();
        assert!(library.entries(false).unwrap().is_empty());
        assert_eq!(library.entries(true).unwrap()[0].url, last.url);
        assert!(library.toggle_bookmark(&last).unwrap().is_some());
        assert!(library.entries(true).unwrap().is_empty());
    }

    #[test]
    fn bookmarking_all_tabs_keeps_existing_custom_titles() {
        let mut library = Library::open(None).unwrap();
        let saved = Page::new("https://example.test/", "Saved title").unwrap();
        let duplicate = Page::new(&saved.url, "Current tab title").unwrap();
        let new = Page::new("https://example.test/other", "Other").unwrap();
        assert!(library.toggle_bookmark(&saved).unwrap().is_none());
        library.bookmark_pages(&[duplicate, new.clone()]).unwrap();
        assert_eq!(library.entries(true).unwrap(), [new, saved]);
    }

    #[test]
    fn zoom_coalesces_changes_and_persists_on_switch_and_close() {
        let mut random = [0; 8];
        getrandom::getrandom(&mut random).unwrap();
        let path =
            std::env::temp_dir().join(format!("zoom-{:x}.sqlite3", u64::from_ne_bytes(random)));
        let mut library = Library::open(Some(&path)).unwrap();
        let a = "https://a.test";
        let b = "https://b.test";
        library.queue_site_zoom(a, Some(110));
        library.queue_site_zoom(a, Some(125));
        assert_eq!(library.site_zoom(a).unwrap(), Some(125));
        assert_eq!(
            Library::open(Some(&path)).unwrap().site_zoom(a).unwrap(),
            None
        );
        library.queue_site_zoom(b, Some(125));
        assert_eq!(library.site_zoom(a).unwrap(), Some(125));
        library.1.as_mut().unwrap().changed -= Duration::from_secs(1);
        library.flush_site_zoom(false);
        assert!(library.1.is_none());
        library.queue_site_zoom(a, None);
        assert_eq!(library.site_zoom(a).unwrap(), None);
        drop(library);
        let reopened = Library::open(Some(&path)).unwrap();
        assert_eq!(reopened.site_zoom(a).unwrap(), None);
        assert_eq!(reopened.site_zoom(b).unwrap(), Some(125));
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn profile_restores_recent_tabs_and_site_zoom() {
        let mut random = [0; 8];
        getrandom::getrandom(&mut random).unwrap();
        let path = std::env::temp_dir().join(format!(
            "hayate-library-{:x}.sqlite3",
            u64::from_ne_bytes(random)
        ));
        let site = site_origin("https://user:pass@example.test:443/one?q=two").unwrap();
        assert_eq!(site, "https://example.test");
        assert_ne!(
            site_origin("http://example.test").as_deref(),
            Some(site.as_str())
        );
        assert_ne!(
            site_origin("https://example.test:8443").as_deref(),
            Some(site.as_str())
        );
        assert_eq!(site_origin("hayate:settings"), None);
        let tab = SavedTab::closed("hayate:settings?theme=dark", 125, 25.5);
        assert_eq!(tab.address, "hayate:settings");
        {
            let mut library = Library::open(Some(&path)).unwrap();
            for index in 0..MAX_TABS {
                let address = format!("{site}/{index}");
                library
                    .remember_closed(&SavedTab::closed(&address, 100, 0.0))
                    .unwrap();
            }
            library.remember_closed(&tab).unwrap();
            library.set_site_zoom(&site, Some(125)).unwrap();
        }
        {
            let mut library = Library::open(Some(&path)).unwrap();
            assert_eq!(library.site_zoom(&site).unwrap(), Some(125));
            let (id, restored) = library.take_closed().unwrap().unwrap();
            assert_eq!(restored, tab);
            library.return_closed(id, &restored).unwrap();
            assert_eq!(library.take_closed().unwrap(), Some((id, tab)));
            for index in (1..MAX_TABS).rev() {
                assert_eq!(
                    library.take_closed().unwrap().unwrap().1.address,
                    format!("{site}/{index}")
                );
            }
            assert!(library.take_closed().unwrap().is_none());
            library
                .remember_closed(&SavedTab::closed(&site, 100, 0.0))
                .unwrap();
            library.clear_history().unwrap();
            assert!(library.take_closed().unwrap().is_none());
            library.set_site_zoom(&site, None).unwrap();
            assert_eq!(library.site_zoom(&site).unwrap(), None);
        }
        std::fs::remove_file(path).unwrap();
    }
}
