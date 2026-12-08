//! The per-profile registry for verified store packages.

use std::{
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use super::{MAX_PACKAGE_BYTES, Package, invalid};

pub struct Registry {
    connection: Connection,
    directory: PathBuf,
}

#[derive(Debug)]
pub struct Entry {
    pub store: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub source: String,
    pub enabled: bool,
}

#[derive(Debug)]
pub enum InstallOutcome {
    Installed(Entry),
    Updated(Entry),
    Unchanged(Entry),
}

impl Registry {
    pub fn open_default() -> Result<Self, Box<dyn std::error::Error>> {
        let profile = crate::desktop::page_profile_directory()
            .ok_or_else(|| io::Error::other("Kaze のプロファイルを特定できません。"))?;
        Self::open(&profile)
    }

    pub fn open(profile: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let directory = profile.join("extensions");
        let database = directory.join("registry.sqlite3");
        crate::browser::storage::open_profile(&database)?;
        let mut connection = Connection::open(database)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS extensions (
                store TEXT NOT NULL CHECK (store IN ('chrome', 'firefox')),
                id TEXT NOT NULL,
                name TEXT NOT NULL,
                version TEXT NOT NULL,
                source TEXT NOT NULL,
                digest BLOB NOT NULL,
                package BLOB NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
                PRIMARY KEY (store, id)
             );",
        )?;
        let has_enabled = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('extensions') WHERE name = 'enabled')",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if !has_enabled {
            tx.execute_batch(
                "ALTER TABLE extensions ADD COLUMN enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1));",
            )?;
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS extension_storage (
                store TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL, value TEXT NOT NULL,
                PRIMARY KEY (store, id, name),
                FOREIGN KEY (store, id) REFERENCES extensions(store, id) ON DELETE CASCADE
             );",
        )?;
        tx.commit()?;
        Ok(Self {
            connection,
            directory,
        })
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn entries(&self) -> rusqlite::Result<Vec<Entry>> {
        let mut statement = self.connection.prepare(
            "SELECT store, id, name, version, source, enabled FROM extensions ORDER BY store, id",
        )?;
        statement
            .query_map([], |row| {
                Ok(Entry {
                    store: row.get(0)?,
                    id: row.get(1)?,
                    name: row.get(2)?,
                    version: row.get(3)?,
                    source: row.get(4)?,
                    enabled: row.get(5)?,
                })
            })?
            .collect()
    }

    pub fn set_enabled(&mut self, store: &str, id: &str, enabled: bool) -> rusqlite::Result<bool> {
        self.connection
            .execute(
                "UPDATE extensions SET enabled = ?3 WHERE store = ?1 AND id = ?2",
                params![store, id, enabled],
            )
            .map(|changed| changed != 0)
    }

    pub fn remove(&mut self, store: &str, id: &str) -> rusqlite::Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM extension_storage WHERE store=?1 AND id=?2",
            params![store, id],
        )?;
        let changed = tx.execute(
            "DELETE FROM extensions WHERE store=?1 AND id=?2",
            params![store, id],
        )?;
        tx.commit()?;
        Ok(changed != 0)
    }

    pub(crate) fn register_verified(
        &mut self,
        store: &str,
        id: &str,
        source: &str,
        package: tempfile::NamedTempFile,
        cancel: &AtomicBool,
    ) -> Result<InstallOutcome, Box<dyn std::error::Error>> {
        let mut archive = Package::open_archive(package.reopen()?)?;
        let Package::Archive(zip) = &mut archive else {
            unreachable!()
        };
        zip.validate_header_consistency()
            .map_err(io::Error::other)?;
        let manifest = archive.manifest()?;
        let name = manifest["name"].as_str().expect("validated manifest");
        let localized = name
            .strip_prefix("__MSG_")
            .and_then(|key| key.strip_suffix("__"))
            .and_then(|key| {
                let locale = manifest["default_locale"].as_str().filter(|locale| {
                    !locale.is_empty()
                        && locale
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                })?;
                let messages = archive
                    .read(
                        &format!("_locales/{locale}/messages.json"),
                        super::MAX_MANIFEST_BYTES,
                    )
                    .ok()?;
                let messages: serde_json::Value = serde_json::from_str(&messages).ok()?;
                messages
                    .as_object()?
                    .iter()
                    .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
                    .and_then(|(_, entry)| entry["message"].as_str())
                    .filter(|value| !value.trim().is_empty())
                    .map(str::to_owned)
            });
        let version = manifest["version"].as_str().expect("validated manifest");
        if store == "firefox" {
            for declared in [
                &manifest["browser_specific_settings"]["gecko"]["id"],
                &manifest["applications"]["gecko"]["id"],
            ] {
                if !declared.is_null() && declared.as_str() != Some(id) {
                    return Err(invalid(
                        "Firefox manifest ID does not match the verified store ID",
                    )
                    .into());
                }
            }
        }
        let mut bytes = Vec::new();
        package
            .reopen()?
            .take(MAX_PACKAGE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_PACKAGE_BYTES {
            return Err(invalid("extension package exceeds 64 MiB").into());
        }
        let entry = Entry {
            store: store.to_owned(),
            id: id.to_owned(),
            name: localized.unwrap_or_else(|| name.to_owned()),
            version: version.to_owned(),
            source: source.to_owned(),
            enabled: true,
        };
        let result = self.write(entry, &bytes, cancel)?;
        Ok(result)
    }

    pub(super) fn write(
        &mut self,
        mut entry: Entry,
        package: &[u8],
        cancel: &AtomicBool,
    ) -> Result<InstallOutcome, Box<dyn std::error::Error>> {
        let version = version_parts(&entry.store, &entry.version)?;
        let digest = Sha256::digest(package);
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: Option<(String, Vec<u8>, bool)> = tx
            .query_row(
                "SELECT version, digest, enabled FROM extensions WHERE store = ?1 AND id = ?2",
                params![entry.store, entry.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        check_cancelled(cancel)?;
        if let Some((old_version, old_digest, enabled)) = &previous {
            entry.enabled = *enabled;
            if version < version_parts(&entry.store, old_version)? {
                return Err(
                    invalid("the store package is older than the installed extension").into(),
                );
            }
            if digest.as_slice() == old_digest {
                return Ok(InstallOutcome::Unchanged(entry));
            }
        }
        tx.execute(
            "INSERT INTO extensions (store, id, name, version, source, digest, package, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (store, id) DO UPDATE SET
                 name = excluded.name, version = excluded.version, source = excluded.source,
                 digest = excluded.digest, package = excluded.package",
            params![
                entry.store,
                entry.id,
                entry.name,
                entry.version,
                entry.source,
                digest.as_slice(),
                package,
                entry.enabled,
            ],
        )?;
        check_cancelled(cancel)?;
        tx.commit()?;
        Ok(if previous.is_some() {
            InstallOutcome::Updated(entry)
        } else {
            InstallOutcome::Installed(entry)
        })
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct EnabledPackage {
    pub(super) store: String,
    pub(super) id: String,
    digest: Vec<u8>,
}

pub(super) fn read_enabled(
    tx: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<Vec<EnabledPackage>> {
    tx.prepare("SELECT store, id, digest FROM extensions WHERE enabled = 1 ORDER BY store, id")?
        .query_map([], |row| {
            Ok(EnabledPackage {
                store: row.get(0)?,
                id: row.get(1)?,
                digest: row.get(2)?,
            })
        })?
        .collect()
}

impl EnabledPackage {
    pub(super) fn open(&self, tx: &rusqlite::Transaction<'_>) -> io::Result<Package> {
        let bytes: Vec<u8> = tx
            .query_row(
                "SELECT package FROM extensions WHERE store = ?1 AND id = ?2 AND length(package) <= ?3",
                params![self.store, self.id, MAX_PACKAGE_BYTES as i64],
                |row| row.get(0),
            )
            .map_err(io::Error::other)?;
        if Sha256::digest(&bytes).as_slice() != self.digest {
            return Err(invalid("extension package digest has changed"));
        }
        let mut file = tempfile::tempfile()?;
        file.write_all(&bytes)?;
        file.rewind()?;
        Package::open_archive(file)
    }
}

fn check_cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "extension installation was cancelled",
        ));
    }
    Ok(())
}

fn version_parts(store: &str, version: &str) -> io::Result<[u32; 4]> {
    let limit = match store {
        "chrome" => 65535,
        "firefox" => 999_999_999,
        _ => return Err(invalid("unknown extension store")),
    };
    let mut parts = [0; 4];
    for (index, part) in version.split('.').enumerate() {
        if index >= parts.len()
            || part.is_empty()
            || (part.len() > 1 && part.starts_with('0'))
            || !part.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(invalid("invalid store extension version"));
        }
        parts[index] = part
            .parse::<u32>()
            .ok()
            .filter(|value| *value <= limit)
            .ok_or_else(|| invalid("invalid store extension version component"))?;
    }
    if store == "chrome" && parts == [0; 4] {
        return Err(invalid("Chrome extension version cannot be all zero"));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn entry(store: &str, version: &str) -> Entry {
        Entry {
            store: store.into(),
            id: "sample".into(),
            name: "Sample".into(),
            version: version.into(),
            source: "https://example.test/store/sample".into(),
            enabled: true,
        }
    }

    #[test]
    fn persists_updated_bytes_and_rejects_rollbacks_and_cancelled_updates() {
        let profile = tempfile::tempdir().unwrap();
        let mut registry = Registry::open(profile.path()).unwrap();
        let cancel = AtomicBool::new(false);
        for store in ["chrome", "firefox"] {
            assert!(matches!(
                registry.write(entry(store, "1.9"), b"first", &cancel),
                Ok(InstallOutcome::Installed(entry)) if entry.enabled
            ));
            assert!(registry.set_enabled(store, "sample", false).unwrap());
            assert!(matches!(
                registry.write(entry(store, "1.10"), b"second", &cancel),
                Ok(InstallOutcome::Updated(entry)) if !entry.enabled
            ));
            assert!(matches!(
                registry.write(entry(store, "1.10"), b"second", &cancel),
                Ok(InstallOutcome::Unchanged(_))
            ));
            assert!(
                registry
                    .write(entry(store, "1.9.99"), b"old", &cancel)
                    .is_err()
            );
        }
        let cancelled = AtomicBool::new(true);
        assert!(
            registry
                .write(entry("chrome", "2"), b"cancelled", &cancelled)
                .is_err()
        );
        drop(registry);
        let mut registry = Registry::open(profile.path()).unwrap();
        let entries = registry.entries().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry.version == "1.10"));
        assert!(entries.iter().all(|entry| !entry.enabled));
        let saved: Vec<u8> = registry
            .connection
            .query_row(
                "SELECT package FROM extensions WHERE store = 'chrome' AND id = 'sample'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, b"second");
        assert!(registry.remove("chrome", "sample").unwrap());
        assert!(!registry.remove("chrome", "sample").unwrap());
        assert_eq!(registry.entries().unwrap()[0].store, "firefox");
    }

    #[test]
    fn validates_signed_manifest_identity_before_replacing_a_package() {
        let profile = tempfile::tempdir().unwrap();
        let mut registry = Registry::open(profile.path()).unwrap();
        let cancel = AtomicBool::new(false);
        let package = tempfile::NamedTempFile::new_in(registry.directory()).unwrap();
        let mut archive = zip::ZipWriter::new(package);
        archive
            .start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(br#"{"manifest_version":3,"name":"__MSG_extensionName__","default_locale":"en","version":"1","browser_specific_settings":{"gecko":{"id":"sample"}}}"#).unwrap();
        archive
            .start_file(
                "_locales/en/messages.json",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive
            .write_all(br#"{"extensionname":{"message":"Localized Sample"}}"#)
            .unwrap();
        let package = archive.finish().unwrap();
        assert!(matches!(
            registry.register_verified(
                "firefox",
                "sample",
                "https://example.test/",
                package,
                &cancel
            ),
            Ok(InstallOutcome::Installed(_))
        ));
        let broken = tempfile::NamedTempFile::new_in(registry.directory()).unwrap();
        assert!(
            registry
                .register_verified(
                    "firefox",
                    "sample",
                    "https://example.test/",
                    broken,
                    &cancel
                )
                .is_err()
        );
        let wrong = tempfile::NamedTempFile::new_in(registry.directory()).unwrap();
        let mut archive = zip::ZipWriter::new(wrong);
        archive
            .start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(br#"{"manifest_version":3,"name":"Other","version":"2","browser_specific_settings":{"gecko":{"id":"other"}}}"#).unwrap();
        assert!(
            registry
                .register_verified(
                    "firefox",
                    "sample",
                    "https://example.test/",
                    archive.finish().unwrap(),
                    &cancel
                )
                .is_err()
        );
        let entries = registry.entries().unwrap();
        assert_eq!(entries[0].version, "1");
        assert_eq!(entries[0].name, "Localized Sample");
    }

    #[test]
    fn interprets_store_versions_as_numeric_tuple() {
        assert_eq!(
            version_parts("firefox", "1.2").unwrap(),
            version_parts("firefox", "1.2.0.0").unwrap()
        );
        assert!(version_parts("chrome", "1.2.65536").is_err());
        assert!(version_parts("chrome", "0.0").is_err());
        assert!(version_parts("firefox", "0.01").is_err());
        assert!(version_parts("firefox", "999999999.1").is_ok());
    }
}
