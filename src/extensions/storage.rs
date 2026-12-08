use std::{path::PathBuf, time::Duration};

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde_json::{Map, Value};

const QUOTA: u64 = 10 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct Local {
    database: PathBuf,
    store: String,
    id: String,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Operation {
    Get,
    Set,
    Remove,
    Clear,
}

impl Local {
    pub(crate) fn new(database: PathBuf, store: String, id: String) -> Self {
        Self {
            database,
            store,
            id,
        }
    }

    pub(crate) fn run(
        &self,
        operation: Operation,
        input: Value,
    ) -> Result<Option<Value>, &'static str> {
        self.apply(operation, input).map_err(|error| {
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) {
                "Extension storage quota exceeded"
            } else if matches!(error, rusqlite::Error::InvalidParameterName(_)) {
                "Invalid storage.local argument"
            } else {
                "Extension storage is unavailable"
            }
        })
    }

    fn apply(&self, operation: Operation, input: Value) -> rusqlite::Result<Option<Value>> {
        let mut db =
            Connection::open_with_flags(&self.database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_millis(750))?;
        let mode = if matches!(operation, Operation::Get) {
            TransactionBehavior::Deferred
        } else {
            TransactionBehavior::Immediate
        };
        let tx = db.transaction_with_behavior(mode)?;
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM extensions WHERE store=?1 AND id=?2 AND enabled=1)",
            params![self.store, self.id],
            |row| row.get(0),
        )?;
        if !active {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        let mut output = None;
        match operation {
            Operation::Get => {
                let keys = match &input {
                    Value::Null => None,
                    Value::Object(defaults) => Some(defaults.keys().map(String::as_str).collect()),
                    _ => Some(key_list(&input)?),
                };
                let mut values = match input {
                    Value::Object(ref defaults) => defaults.clone(),
                    _ => Map::new(),
                };
                let mut stmt = tx
                    .prepare("SELECT name,value FROM extension_storage WHERE store=?1 AND id=?2")?;
                let mut rows = stmt.query(params![self.store, self.id])?;
                while let Some(row) = rows.next()? {
                    let name: String = row.get(0)?;
                    if keys
                        .as_ref()
                        .is_none_or(|keys| keys.contains(&name.as_str()))
                    {
                        let value: String = row.get(1)?;
                        let value = serde_json::from_str(&value).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                1,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })?;
                        values.insert(name, value);
                    }
                }
                output = Some(Value::Object(values));
            }
            Operation::Set => {
                let Value::Object(values) = input else {
                    return Err(invalid_argument());
                };
                for (name, value) in values {
                    tx.execute(
                        "INSERT INTO extension_storage(store,id,name,value) VALUES (?1,?2,?3,?4)
                         ON CONFLICT(store,id,name) DO UPDATE SET value=excluded.value",
                        params![self.store, self.id, name, value.to_string()],
                    )?;
                }
                let used: i64 = tx.query_row(
                    "SELECT coalesce(sum(length(CAST(name AS BLOB))+length(CAST(value AS BLOB))),0)
                     FROM extension_storage WHERE store=?1 AND id=?2",
                    params![self.store, self.id],
                    |row| row.get(0),
                )?;
                if !(0..=QUOTA as i64).contains(&used) {
                    return Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
                        None,
                    ));
                }
            }
            Operation::Remove => {
                let mut stmt = tx.prepare(
                    "DELETE FROM extension_storage WHERE store=?1 AND id=?2 AND name=?3",
                )?;
                for name in key_list(&input)? {
                    stmt.execute(params![self.store, self.id, name])?;
                }
            }
            Operation::Clear => {
                tx.execute(
                    "DELETE FROM extension_storage WHERE store=?1 AND id=?2",
                    params![self.store, self.id],
                )?;
            }
        }
        tx.commit()?;
        Ok(output)
    }
}

fn invalid_argument() -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName("storage.local".into())
}

fn key_list(input: &Value) -> rusqlite::Result<Vec<&str>> {
    match input {
        Value::String(name) => Ok(vec![name]),
        Value::Array(keys) => keys
            .iter()
            .map(|key| key.as_str().ok_or_else(invalid_argument))
            .collect(),
        _ => Err(invalid_argument()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        extensions::registry::Registry,
        js::{Limits, Realm},
    };

    #[test]
    fn extension_storage_persists_across_realms_and_is_removed_on_uninstall() {
        let profile = tempfile::tempdir().unwrap();
        let mut registry = Registry::open(profile.path()).unwrap();
        let path = profile.path().join("extensions/registry.sqlite3");
        let db = Connection::open(&path).unwrap();
        for store in ["chrome", "firefox"] {
            db.execute(
                "INSERT INTO extensions(store,id,name,version,source,digest,package,enabled)
                 VALUES (?1,'sample','Sample','1','https://example.test/',X'',X'',1)",
                [store],
            )
            .unwrap();
        }
        let local = Local::new(path.clone(), "chrome".into(), "sample".into());
        let mut first = Realm::new(Limits::default());
        first.extension_context_with_storage("sample", "{}", Some(local.clone()));
        first
            .evaluate("chrome.storage.local.set({prefs: {count: 42}, temporary: true})")
            .unwrap();
        let mut second = Realm::new(Limits::default());
        second.extension_context_with_storage("sample", "{}", Some(local.clone()));
        second.evaluate("let result; browser.storage.local.get({prefs: null, missing: false}, value => { result = [value.prefs.count, value.missing].join(','); })").unwrap();
        assert_eq!(
            second.evaluate("result").unwrap(),
            crate::js::Value::String("42,false".into())
        );
        second
            .evaluate("chrome.storage.local.remove('temporary')")
            .unwrap();
        assert_eq!(
            local
                .run(Operation::Get, Value::String("temporary".into()))
                .unwrap(),
            Some(serde_json::json!({}))
        );
        let other_store = Local::new(path, "firefox".into(), "sample".into());
        assert_eq!(
            other_store.run(Operation::Get, Value::Null).unwrap(),
            Some(serde_json::json!({}))
        );
        registry.remove("chrome", "sample").unwrap();
        assert!(local.run(Operation::Get, Value::Null).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM extension_storage", [], |row| row
                .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
}
