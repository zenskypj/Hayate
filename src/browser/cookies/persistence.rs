//! Desktop-owned persistent cookie database. Each save applies only changed
//! keys, so a second browser process cannot delete unrelated cookies.

use crate::hash::HashMap;
use std::{io, path::Path, time::Duration as StdDuration};

use super::*;
use rusqlite::{Connection, params};

#[derive(Clone, PartialEq, Eq)]
struct Row {
    domain: String,
    path: String,
    name: String,
    raw: String,
    origin: String,
    expires: i64,
    created: u64,
    created_at: i64,
}

type Key = (String, String, String);

pub(super) struct Database {
    connection: Connection,
    saved: HashMap<Key, Row>,
}

impl Database {
    pub(super) fn open(path: &Path) -> io::Result<(Self, Contents)> {
        crate::browser::storage::open_profile(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        let connection = Connection::open(path).map_err(io::Error::other)?;
        connection
            .busy_timeout(StdDuration::from_secs(2))
            .map_err(io::Error::other)?;
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS cookies (
               domain TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
               raw TEXT NOT NULL, origin TEXT NOT NULL, expires INTEGER NOT NULL,
               created INTEGER NOT NULL, created_at INTEGER NOT NULL,
               PRIMARY KEY(domain, path, name)
             );",
            )
            .map_err(io::Error::other)?;
        let now = OffsetDateTime::now_utc();
        connection
            .execute(
                "DELETE FROM cookies WHERE expires <= ?1",
                [now.unix_timestamp()],
            )
            .map_err(io::Error::other)?;
        let rows = {
            let mut statement = connection.prepare(
                "SELECT domain,path,name,raw,origin,expires,created,created_at FROM cookies ORDER BY created LIMIT 3000"
            ).map_err(io::Error::other)?;
            statement
                .query_map([], |row| {
                    Ok(Row {
                        domain: row.get(0)?,
                        path: row.get(1)?,
                        name: row.get(2)?,
                        raw: row.get(3)?,
                        origin: row.get(4)?,
                        expires: row.get(5)?,
                        created: row.get(6)?,
                        created_at: row.get(7)?,
                    })
                })
                .map_err(io::Error::other)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(io::Error::other)?
        };
        let mut contents = Contents::default();
        for row in &rows {
            let Ok(origin) = Url::parse(&row.origin) else {
                continue;
            };
            // Reuse every cookie policy check, then restore absolute expiration;
            // re-parsing Max-Age must never extend a cookie's lifetime on restart.
            contents.store(&origin, &row.raw, false, true);
            if let Some(entry) = contents.cookies.iter_mut().find(|entry| {
                host(&entry.cookie) == row.domain
                    && entry.cookie.path.as_ref() == row.path
                    && entry.cookie.name() == row.name
            }) && let Ok(expires) = OffsetDateTime::from_unix_timestamp(row.expires)
            {
                entry.cookie.expires =
                    CookieExpiration::AtUtc(expires.min(now + Duration::days(400)));
                entry.created = row.created;
                entry.created_at = row.created_at;
                contents.sequence = contents.sequence.max(row.created);
            }
        }
        let saved = rows
            .into_iter()
            .map(|row| {
                (
                    (row.domain.clone(), row.path.clone(), row.name.clone()),
                    row,
                )
            })
            .collect();
        Ok((Self { connection, saved }, contents))
    }

    pub(super) fn clear_site(&mut self, domain: &str) -> io::Result<()> {
        let belongs_to_site = |origin: &str| {
            Url::parse(origin).ok().is_some_and(
                |url| matches!(Site::of(&url), Site::Http { domain: site, .. } if site == domain),
            )
        };
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(io::Error::other)?;
        let keys = {
            let mut statement = tx
                .prepare("SELECT domain, path, name, origin FROM cookies")
                .map_err(io::Error::other)?;
            statement
                .query_map([], |row| {
                    Ok((
                        (
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ),
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(io::Error::other)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(io::Error::other)?
        };
        for ((host, path, name), origin) in keys {
            if belongs_to_site(&origin) {
                tx.execute(
                    "DELETE FROM cookies WHERE domain=?1 AND path=?2 AND name=?3",
                    params![host, path, name],
                )
                .map_err(io::Error::other)?;
            }
        }
        tx.commit().map_err(io::Error::other)?;
        self.saved.retain(|_, row| !belongs_to_site(&row.origin));
        Ok(())
    }

    pub(super) fn save(&mut self, contents: &Contents) -> io::Result<()> {
        let now = OffsetDateTime::now_utc();
        let mut current = HashMap::default();
        for entry in &contents.cookies {
            let CookieExpiration::AtUtc(expires) = entry.cookie.expires else {
                continue;
            };
            if expires <= now {
                continue;
            }
            let row = Row {
                domain: host(&entry.cookie).to_owned(),
                path: entry.cookie.path.to_string(),
                name: entry.cookie.name().to_owned(),
                raw: entry.cookie.to_string(),
                origin: entry.origin.to_string(),
                expires: expires.unix_timestamp(),
                created: entry.created,
                created_at: entry.created_at,
            };
            current.insert(
                (row.domain.clone(), row.path.clone(), row.name.clone()),
                row,
            );
        }
        if current == self.saved {
            return Ok(());
        }
        let tx = self.connection.transaction().map_err(io::Error::other)?;
        for (key, old) in &self.saved {
            if !current.contains_key(key) {
                // A newer value written by another process must not be removed
                // by this process's stale snapshot or expiry cleanup.
                tx.execute("DELETE FROM cookies WHERE domain=?1 AND path=?2 AND name=?3 AND raw=?4 AND expires=?5",
                    params![key.0,key.1,key.2,old.raw,old.expires]).map_err(io::Error::other)?;
            }
        }
        for (key, row) in &current {
            if self.saved.get(key) == Some(row) {
                continue;
            }
            tx.execute(
                "INSERT INTO cookies(domain,path,name,raw,origin,expires,created,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(domain,path,name) DO UPDATE SET raw=excluded.raw,origin=excluded.origin,
                   expires=excluded.expires,created=excluded.created,created_at=excluded.created_at",
                params![row.domain,row.path,row.name,row.raw,row.origin,row.expires,row.created,row.created_at]
            ).map_err(io::Error::other)?;
        }
        tx.commit().map_err(io::Error::other)?;
        self.saved = current;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_only_and_domain_attributes_replace_one_persistent_identity() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cookies.sqlite3");
        let origin = Url::parse("https://example.test/").unwrap();
        let child = Url::parse("https://sub.example.test/").unwrap();
        let jar = CookieJar::persistent(&path).unwrap();
        jar.receive(
            &origin,
            ["id=host; Path=/; Max-Age=3600"].iter(),
            true,
            true,
        );
        jar.receive(
            &origin,
            ["id=domain; Domain=example.test; Path=/; Max-Age=3600"].iter(),
            true,
            true,
        );
        assert_eq!(jar.request_header(&origin, true, true), "id=domain");
        assert_eq!(jar.request_header(&child, true, true), "id=domain");
        jar.flush().unwrap();
        let restored = CookieJar::persistent(&path).unwrap();
        assert_eq!(restored.request_header(&origin, true, true), "id=domain");
        assert_eq!(restored.request_header(&child, true, true), "id=domain");

        restored.receive(
            &origin,
            ["id=host-again; Path=/; Max-Age=3600"].iter(),
            true,
            true,
        );
        assert_eq!(
            restored.request_header(&origin, true, true),
            "id=host-again"
        );
        assert_eq!(restored.request_header(&child, true, true), "");
        restored.flush().unwrap();
        let final_jar = CookieJar::persistent(&path).unwrap();
        assert_eq!(
            final_jar.request_header(&origin, true, true),
            "id=host-again"
        );
        assert_eq!(final_jar.request_header(&child, true, true), "");
        // Deletion uses the same key even if Domain presence changes.
        final_jar.receive(
            &origin,
            ["id=; Domain=example.test; Path=/; Max-Age=0"].iter(),
            true,
            true,
        );
        final_jar.flush().unwrap();
        assert_eq!(final_jar.request_header(&origin, true, true), "");
        assert_eq!(
            CookieJar::persistent(&path)
                .unwrap()
                .request_header(&origin, true, true),
            ""
        );
    }

    #[test]
    fn changing_domain_presence_cannot_overwrite_http_only_or_secure_cookies() {
        let origin = Url::parse("https://example.test/").unwrap();
        let jar = Arc::new(CookieJar::default());
        jar.receive(
            &origin,
            ["id=protected; Secure; HttpOnly; Path=/; Max-Age=3600"].iter(),
            true,
            true,
        );
        let document = DocumentCookies {
            jar: Arc::clone(&jar),
            url: origin.clone(),
        };
        document.set("id=script; Domain=example.test; Secure; Path=/; Max-Age=3600");
        assert_eq!(jar.request_header(&origin, true, true), "id=protected");
        let insecure = Url::parse("http://example.test/").unwrap();
        jar.receive(
            &insecure,
            ["id=insecure; Domain=example.test; Path=/; Max-Age=3600"].iter(),
            true,
            true,
        );
        assert_eq!(jar.request_header(&origin, true, true), "id=protected");
        assert_eq!(document.get(), "");
    }

    #[test]
    fn persistent_cookies_preserve_policy_and_never_save_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cookies.sqlite3");
        let url = Url::parse("https://example.test/account/").unwrap();
        let jar = CookieJar::persistent(&path).unwrap();
        jar.receive(
            &url,
            [
                "session=secret; Path=/",
                "auth=token; Max-Age=3600; Secure; HttpOnly; SameSite=Strict; Path=/",
            ]
            .iter(),
            true,
            true,
        );
        jar.flush().unwrap();
        let restored = CookieJar::persistent(&path).unwrap();
        assert_eq!(restored.request_header(&url, true, false), "auth=token");
        assert_eq!(restored.request_header(&url, false, false), "");
        assert_eq!(
            DocumentCookies {
                jar: restored.clone(),
                url: url.clone()
            }
            .get(),
            ""
        );
        let insecure = Url::parse("http://example.test/account/").unwrap();
        assert_eq!(restored.request_header(&insecure, true, true), "");
        restored.clear_since(0).unwrap();
        assert_eq!(
            CookieJar::persistent(&path)
                .unwrap()
                .request_header(&url, true, true),
            ""
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn deletion_and_expiry_survive_reload_without_extending_max_age() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cookies.sqlite3");
        let url = Url::parse("https://example.test/").unwrap();
        let jar = CookieJar::persistent(&path).unwrap();
        jar.receive(
            &url,
            ["a=1; Max-Age=3600", "b=2; Max-Age=3600"].iter(),
            true,
            true,
        );
        jar.flush().unwrap();
        jar.receive(&url, ["a=; Max-Age=0"].iter(), true, true);
        jar.flush().unwrap();
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE cookies SET expires=1 WHERE name='b'", [])
            .unwrap();
        assert_eq!(
            CookieJar::persistent(&path)
                .unwrap()
                .request_header(&url, true, true),
            ""
        );
    }
}
