//! Profile-local credentials. SQLite stores only authenticated ciphertext and key envelopes.

use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    path::Path,
    time::Duration,
};

use ring::{aead, pbkdf2};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

const ITERATIONS: u32 = 600_000;
const MIN_MASTER_LENGTH: usize = 12;
const FORMAT: i64 = 1;

pub(super) type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Credential {
    pub origin: String,
    pub name: String,
    pub login: String,
    pub password: String,
}

impl Drop for Credential {
    fn drop(&mut self) {
        self.name.zeroize();
        self.login.zeroize();
        self.password.zeroize();
    }
}

pub(super) fn https_origin(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    (url.scheme() == "https")
        .then(|| web_origin(&url))
        .flatten()
}

pub(super) fn storage_origin(address: &str) -> Option<String> {
    web_origin(&url::Url::parse(address).ok()?)
}

fn web_origin(url: &url::Url) -> Option<String> {
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.origin().ascii_serialization())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ImportReport {
    pub added: usize,
    pub duplicates: usize,
    pub conflicts: usize,
}

pub(super) struct Vault(Connection);

pub(super) struct DeviceSlot {
    pub id: Vec<u8>,
    pub salt: [u8; 32],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
}

pub(super) struct Unlocked<'a> {
    db: &'a Connection,
    key: Zeroizing<[u8; 32]>,
}

pub(super) struct Item {
    pub id: [u8; 16],
    nonce: [u8; 12],
    pub credential: Credential,
}

impl Vault {
    pub fn open(path: &Path) -> Result<Self> {
        crate::browser::storage::open_profile(path).map_err(|error| error.to_string())?;
        let connection = Connection::open(path).map_err(db_error)?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(db_error)?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS master_key (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 format INTEGER NOT NULL,
                 iterations INTEGER NOT NULL,
                 salt BLOB NOT NULL,
                 nonce BLOB NOT NULL,
                 ciphertext BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS device_key (
                 platform TEXT PRIMARY KEY NOT NULL,
                 credential_id BLOB NOT NULL,
                 salt BLOB NOT NULL,
                 nonce BLOB NOT NULL,
                 ciphertext BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS credentials (
                 id BLOB PRIMARY KEY NOT NULL,
                 nonce BLOB NOT NULL UNIQUE,
                 ciphertext BLOB NOT NULL
             );",
            )
            .map_err(db_error)?;
        Ok(Self(connection))
    }

    pub fn device(&self, platform: &str) -> Result<Option<DeviceSlot>> {
        self.0
            .query_row(
                "SELECT credential_id, salt, nonce, ciphertext FROM device_key WHERE platform = ?1",
                [platform],
                |row| {
                    Ok(DeviceSlot {
                        id: row.get(0)?,
                        salt: row.get(1)?,
                        nonce: row.get(2)?,
                        ciphertext: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(db_error)
    }

    pub fn unlock_device(&self, slot: DeviceSlot, secret: &[u8; 32]) -> Result<Unlocked<'_>> {
        if slot.id.is_empty() || slot.id.len() > 1024 || slot.ciphertext.len() != 48 {
            return Err(crate::ui!(
                "認証器の登録情報を読み込めません。",
                "Could not read authenticator registration."
            )
            .into());
        }
        let plaintext = unseal(secret, b"kaze:device:v1", slot.nonce, slot.ciphertext)?;
        let mut key = Zeroizing::new([0; 32]);
        key.copy_from_slice(&plaintext);
        Ok(Unlocked { db: &self.0, key })
    }

    pub fn initialized(&self) -> Result<bool> {
        self.0
            .query_row("SELECT EXISTS (SELECT 1 FROM master_key)", [], |row| {
                row.get(0)
            })
            .map_err(db_error)
    }

    pub fn initialize(&self, password: &str) -> Result<Unlocked<'_>> {
        if password.chars().count() < MIN_MASTER_LENGTH {
            return Err(crate::ui!(
                "マスターパスワードは12文字以上にしてください。",
                "Use at least 12 characters for your master password."
            )
            .into());
        }
        let salt = random::<16>()?;
        let mut key = Zeroizing::new([0; 32]);
        getrandom::getrandom(&mut *key).map_err(|_| {
            crate::ui!(
                "暗号用乱数を取得できません。",
                "Secure randomness unavailable."
            )
        })?;
        let wrapping_key = derive(password, &salt, ITERATIONS);
        let (nonce, ciphertext) = seal(&wrapping_key, b"kaze:master:v1", &*key)?;
        self.0
            .execute(
                "INSERT INTO master_key VALUES (1, ?1, ?2, ?3, ?4, ?5)",
                params![FORMAT, ITERATIONS, salt, nonce, ciphertext],
            )
            .map_err(db_error)?;
        Ok(Unlocked { db: &self.0, key })
    }

    pub fn unlock(&self, password: &str) -> Result<Unlocked<'_>> {
        let (format, iterations, salt, nonce, ciphertext) = self
            .0
            .query_row(
                "SELECT format, iterations, salt, nonce, ciphertext FROM master_key WHERE id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, [u8; 16]>(2)?,
                        row.get::<_, [u8; 12]>(3)?,
                        row.get::<_, Vec<u8>>(4)?,
                    ))
                },
            )
            .map_err(db_error)?;
        if format != FORMAT
            || !(ITERATIONS..=2_000_000).contains(&iterations)
            || ciphertext.len() != 48
        {
            return Err(crate::ui!(
                "保管庫の暗号形式を読み込めません。",
                "Unrecognized vault encryption format."
            )
            .into());
        }
        let wrapping_key = derive(password, &salt, iterations);
        let plaintext =
            unseal(&wrapping_key, b"kaze:master:v1", nonce, ciphertext).map_err(|_| {
                crate::ui!(
                    "マスターパスワードで解除できませんでした。",
                    "Could not unlock with this master password."
                )
            })?;
        let mut key = Zeroizing::new([0; 32]);
        key.copy_from_slice(&plaintext);
        Ok(Unlocked { db: &self.0, key })
    }
}

impl Unlocked<'_> {
    pub fn register_device(
        &self,
        platform: &str,
        id: &[u8],
        salt: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<()> {
        if id.is_empty() || id.len() > 1024 {
            return Err(crate::ui!(
                "認証器の資格情報 ID が無効です。",
                "Invalid authenticator credential ID."
            )
            .into());
        }
        let (nonce, ciphertext) = seal(secret, b"kaze:device:v1", &*self.key)?;
        self.db
            .execute(
                "INSERT INTO device_key VALUES (?1, ?2, ?3, ?4, ?5)",
                params![platform, id, salt, nonce, ciphertext],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn remove_device(&self, platform: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM device_key WHERE platform = ?1", [platform])
            .map_err(db_error)?;
        Ok(())
    }

    pub fn items(&self) -> Result<Vec<Item>> {
        let mut query = self
            .db
            .prepare("SELECT id, nonce, ciphertext FROM credentials")
            .map_err(db_error)?;
        let mut rows = query.query([]).map_err(db_error)?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().map_err(db_error)? {
            let id: [u8; 16] = row.get(0).map_err(db_error)?;
            let nonce = row.get(1).map_err(db_error)?;
            let plaintext = unseal(&self.key, &id, nonce, row.get(2).map_err(db_error)?)?;
            let credential = serde_json::from_slice(&plaintext).map_err(|_| {
                crate::ui!("保存項目を読み込めません。", "Could not read saved login.")
            })?;
            result.push(Item {
                id,
                nonce,
                credential,
            });
        }
        result.sort_by(|a, b| {
            let a = &a.credential;
            let b = &b.credential;
            (&a.origin, &a.name, &a.login).cmp(&(&b.origin, &b.name, &b.login))
        });
        Ok(result)
    }

    pub fn save(&self, item: Option<&Item>, credential: &Credential) -> Result<()> {
        if storage_origin(&credential.origin).as_deref() != Some(&credential.origin)
            || credential.password.is_empty()
            || credential.password.len() > 65_536
            || credential.login.len() > 4096
            || credential.name.len() > 4096
            || [&credential.login, &credential.password, &credential.name]
                .iter()
                .any(|value| value.contains('\0'))
        {
            return Err(crate::ui!(
                "HTTP または HTTPS のサイトと有効なパスワードを入力してください。",
                "Enter an HTTP or HTTPS site and a valid password."
            )
            .into());
        }
        let id = match item {
            Some(item) => item.id,
            None => random()?,
        };
        let plaintext = Zeroizing::new(serde_json::to_vec(credential).map_err(|_| {
            crate::ui!(
                "保存項目を変換できません。",
                "Could not convert saved login."
            )
        })?);
        let (nonce, ciphertext) = seal(&self.key, &id, &plaintext)?;
        let changed = match item {
            Some(item) => self.db.execute(
                "UPDATE credentials SET nonce = ?1, ciphertext = ?2 WHERE id = ?3 AND nonce = ?4",
                params![nonce, ciphertext, id, item.nonce],
            ),
            None => self.db.execute(
                "INSERT INTO credentials VALUES (?1, ?2, ?3)",
                params![id, nonce, ciphertext],
            ),
        }
        .map_err(db_error)?;
        check_changed(changed)
    }

    pub fn preview_import(&self, incoming: &[Credential]) -> Result<ImportReport> {
        Ok(import_plan(&self.items()?, incoming, false).1)
    }

    pub fn import(&self, incoming: &[Credential], keep_conflicts: bool) -> Result<ImportReport> {
        let transaction = Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(db_error)?;
        // Check again under the write lock so two browser windows cannot import the same record.
        let existing = self.items()?;
        let (add, report) = import_plan(&existing, incoming, keep_conflicts);
        for entry in add {
            self.save(None, entry)?;
        }
        transaction.commit().map_err(db_error)?;
        Ok(report)
    }

    pub fn delete(&self, item: &Item) -> Result<()> {
        check_changed(
            self.db
                .execute(
                    "DELETE FROM credentials WHERE id = ?1 AND nonce = ?2",
                    params![item.id, item.nonce],
                )
                .map_err(db_error)?,
        )
    }
}

fn import_plan<'a>(
    existing: &[Item],
    incoming: &'a [Credential],
    keep_conflicts: bool,
) -> (Vec<&'a Credential>, ImportReport) {
    let mut accounts = HashMap::<(&str, &str), HashSet<&str>>::new();
    for item in existing {
        let credential = &item.credential;
        accounts
            .entry((&credential.origin, &credential.login))
            .or_default()
            .insert(&credential.password);
    }
    let mut add = Vec::new();
    let mut report = ImportReport::default();
    for credential in incoming {
        let passwords = accounts
            .entry((&credential.origin, &credential.login))
            .or_default();
        let has_other_password = !passwords.is_empty();
        if !passwords.insert(&credential.password) {
            report.duplicates += 1;
            continue;
        }
        if has_other_password {
            report.conflicts += 1;
            if !keep_conflicts {
                continue;
            }
        }
        add.push(credential);
    }
    report.added = add.len();
    (add, report)
}

fn check_changed(changed: usize) -> Result<()> {
    if changed == 1 {
        Ok(())
    } else {
        Err(crate::ui!(
            "別のウィンドウで変更されました。一覧を更新してください。",
            "Changed in another window. Refresh the list."
        )
        .into())
    }
}

fn db_error(_: rusqlite::Error) -> String {
    crate::ui!(
        "保管庫のデータベースを読み書きできません。",
        "Could not access the vault database."
    )
    .into()
}

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| {
        crate::ui!(
            "暗号用乱数を取得できません。",
            "Secure randomness unavailable."
        )
    })?;
    Ok(bytes)
}

fn derive(password: &str, salt: &[u8], iterations: u32) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(iterations).unwrap(),
        salt,
        password.as_bytes(),
        &mut *key,
    );
    key
}

fn cipher(key: &[u8; 32]) -> aead::LessSafeKey {
    aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, key).unwrap())
}

fn seal(key: &[u8; 32], context: &[u8], plaintext: &[u8]) -> Result<([u8; 12], Vec<u8>)> {
    let nonce = random()?;
    let mut ciphertext = Zeroizing::new(plaintext.to_vec());
    cipher(key)
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(context),
            &mut *ciphertext,
        )
        .map_err(|_| crate::ui!("保管庫を暗号化できません。", "Could not encrypt the vault."))?;
    Ok((nonce, std::mem::take(&mut *ciphertext)))
}

fn unseal(
    key: &[u8; 32],
    context: &[u8],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(ciphertext);
    let size = cipher(key)
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(context),
            &mut bytes,
        )
        .map_err(|_| {
            crate::ui!(
                "保管庫の暗号化データを確認できません。",
                "Could not verify the encrypted vault data."
            )
        })?
        .len();
    bytes.truncate(size);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_registration_wraps_the_same_vault_key_and_can_be_removed() {
        let directory = tempfile::tempdir().unwrap();
        let vault = Vault::open(&directory.path().join("vault.sqlite3")).unwrap();
        let unlocked = vault.initialize("another long master password").unwrap();
        unlocked
            .save(
                None,
                &Credential {
                    origin: "https://example.test".into(),
                    name: String::new(),
                    login: String::new(),
                    password: "site password".into(),
                },
            )
            .unwrap();
        let id = [3; 32];
        let salt = [4; 32];
        let secret = [5; 32];
        unlocked
            .register_device("test", &id, &salt, &secret)
            .unwrap();
        let slot = vault.device("test").unwrap().unwrap();
        assert_eq!(slot.id.as_slice(), &id);
        assert_eq!(slot.salt, salt);
        assert!(vault.unlock_device(slot, &[6; 32]).is_err());
        let slot = vault.device("test").unwrap().unwrap();
        let unlocked = vault.unlock_device(slot, &secret).unwrap();
        assert_eq!(
            unlocked.items().unwrap()[0].credential.password,
            "site password"
        );
        unlocked.remove_device("test").unwrap();
        assert!(vault.device("test").unwrap().is_none());
        assert_eq!(
            vault
                .unlock("another long master password")
                .unwrap()
                .items()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn import_preserves_or_skips_conflicts_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(&dir.path().join("vault.sqlite3")).unwrap();
        let unlocked = vault.initialize("long test password 88").unwrap();
        let old = Credential {
            origin: "https://example.test".into(),
            name: String::new(),
            login: "a".into(),
            password: "original".into(),
        };
        unlocked.save(None, &old).unwrap();
        let mut conflict = old.clone();
        conflict.password = "new".into();
        let mut second = old.clone();
        second.origin = "http://other.example".into();
        let entries = [old, conflict.clone(), conflict, second];
        assert_eq!(
            unlocked.preview_import(&entries).unwrap(),
            ImportReport {
                added: 1,
                duplicates: 2,
                conflicts: 1
            }
        );
        assert_eq!(unlocked.items().unwrap().len(), 1);
        assert_eq!(unlocked.import(&entries, false).unwrap().added, 1);
        assert_eq!(unlocked.import(&entries, true).unwrap().added, 1);
        assert_eq!(unlocked.import(&entries, true).unwrap().added, 0);
        let items = unlocked.items().unwrap();
        let passwords = items
            .iter()
            .map(|item| item.credential.password.as_str())
            .collect::<Vec<_>>();
        assert_eq!(passwords.len(), 3);
        assert!(passwords.contains(&"original"));
        assert!(passwords.contains(&"new"));
        assert!(
            items
                .iter()
                .any(|item| item.credential.origin == "http://other.example")
        );
        assert!(https_origin("http://other.example").is_none());
    }

    #[test]
    fn password_only_can_gain_an_id_and_the_vault_requires_the_master_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.sqlite3");
        let mut credential = Credential {
            origin: "https://private.example".into(),
            name: String::new(),
            login: String::new(),
            password: "secret-value-153".into(),
        };
        {
            let vault = Vault::open(&path).unwrap();
            assert!(!vault.initialized().unwrap());
            let unlocked = vault.initialize("a long master password").unwrap();
            unlocked.save(None, &credential).unwrap();
            let item = unlocked.items().unwrap().pop().unwrap();
            assert!(item.credential.login.is_empty());
            credential.login = "alice@example.test".into();
            unlocked.save(Some(&item), &credential).unwrap();
            assert!(unlocked.delete(&item).is_err());
            assert!(vault.initialize("another master password").is_err());
        }
        let data = std::fs::read(&path).unwrap();
        for private in [&credential.origin, &credential.login, &credential.password] {
            assert!(
                !data
                    .windows(private.len())
                    .any(|window| window == private.as_bytes())
            );
        }
        let vault = Vault::open(&path).unwrap();
        assert!(vault.unlock("wrong").is_err());
        let unlocked = vault.unlock("a long master password").unwrap();
        let saved = unlocked.items().unwrap().pop().unwrap();
        assert_eq!(saved.credential.login, credential.login);
        assert_eq!(saved.credential.password, credential.password);
        unlocked.delete(&saved).unwrap();
        assert!(unlocked.items().unwrap().is_empty());
    }
}
