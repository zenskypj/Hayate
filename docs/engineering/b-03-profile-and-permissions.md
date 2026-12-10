# B.3 Profiles, permissions and durable state

[日本語](../../docs-ja/engineering/b-03-profile-and-permissions.md) · [Documentation](../README.md)

A profile is a collection of state with different owners and lifetimes, not one database. “Clear data,” “close tab,” “revoke permission” and “lock vault” each address a different boundary. Before designing a test, ask: who can read or mutate this state, what is its key, when is the change durable, and who learns that the state changed?

| State | Key or scope | Ownership and lifetime |
| --- | --- | --- |
| Cookies | Cookie scope and storage rules | Parent-owned; persistent cookies are not encrypted; session cookies stay in memory |
| localStorage | Origin within the storage context | Normal profile has persistent backing; private window shares an in-memory context across its tabs |
| sessionStorage | Origin within the tab's session context | Separate from the localStorage database; test tab lifetime explicitly |
| Settings, site app/extension registry | Profile | Page-data has a separate filesystem grant; settings and data deletion are separate operations |
| Site permissions | Origin and permission kind | Parent may remember a decision; active requests still carry a document identity |
| Saved passwords | Parent password vault | Credential contents use authenticated encryption; locking the vault does not clear cookies |

See [data controls](../../src/desktop/data_ui.rs), [cookie storage](../../src/browser/cookies), [Web Storage](../../src/browser/storage.rs), and [settings and privacy for users](../privacy.md).

## Filesystem ownership and consistent migration

The non-Windows [profile migration](../../src/desktop/profile.rs) prepares a temporary directory beneath the profile, copies settings and takes SQLite snapshots of Web Storage, the extension registry and the site app database. It uses `VACUUM INTO` rather than blindly copying a SQLite main file: recent committed pages may sit in the write-ahead log (WAL). The snapshot can therefore contain committed data that a file-only copy might omit. The directory is renamed into place after preparation; the existing directory is checked rather than treated as an arbitrary redirect. This is one specific migration path, not a general guarantee that copying live profile directories yields a good backup. The `migration_copies_only_page_owned_data` test checks exclusion of cookie and password files as well as reuse of the new directory.

```text
normal profile
  parent-only state: cookies, library, sessions, password vault
  page-data: separate grant for page-owned persistence
private window
  in-memory browsing context -> tabs inside that window
  no connection to the normal profile's browsing data
```

Sharing storage and receiving change notifications are different. Another worker can read a value from the same backing store without having received a storage event. Another independently running normal browser process may still retain a cookie in memory after one process updates its own jar and disk. Test visibility, notifications, reload and restart separately. Private mode changes persistence and access to local browser features, not what an outside service or network can observe; it does not undo files the user explicitly saved.

## Worked example: quota before commit

For persistent localStorage, `set` counts (32 + 2 × (	ext{name units} + 	ext{value units})) bytes, with lengths measured in UTF-16 code units. The 5 MiB limit is per origin in that backing store. `é` as U+00E9 is one code unit; `😀` occupies two. An entry with the three-unit key `tag` and value `é😀` costs 44 accounting bytes, not 32 plus its UTF-8 length. Replacing it with a 100-unit value costs 238 bytes, so the transaction replaces the old 44-byte charge rather than adding both. It checks the aggregate under an immediate transaction and does not replace a row on quota failure. `quota_failure_preserves_the_existing_items` tests that invariant; `deletion_by_time_updates_live_areas_and_keeps_older_entries` tests a different operation.

## A decision is not an active capability

[`permissions.rs`](../../src/browser/permissions.rs) recognizes notification, geolocation, camera, microphone and text clipboard operations. The secure-origin helper checks HTTPS with a host or accepted HTTP loopback; operation/platform support and OS permission still matter. `Ask`, `Allow` and `Block` represent user decisions. [`site_ui.rs`](../../src/desktop/site_ui.rs) associates the decision with the origin/kind and checks that the request target belongs to the current document when prompting or doing sensitive work. An origin is scheme + host + port, not the whole URL; changing a path can preserve the origin while replacing the document. An asynchronous result from the earlier document must not be delivered as though it came from the later one. Geolocation is Linux-only here; notification output is not integration with the operating system's notification center.

## What the vault protects

[`password_vault.rs`](../../src/desktop/password_vault.rs) separates the key encrypting credentials from the key derived from the master password with PBKDF2-HMAC-SHA256 (600,000 rounds for this format). Supported device enrollment can wrap the same vault key through a separate slot. AES-256-GCM authenticates credential data with a record-specific context; decryption failure is not a recoverable plaintext row. That boundary does not encrypt persistent cookies or protect intentionally exported plaintext material. Tests cover adding/removing the device wrap, requiring the master password, and preserving entries during conflicting imports.

**Exercises.** (1) The user deletes cookies and finds localStorage intact. Explain the result without calling it a deletion failure. (2) Compare an already open tab, a new tab, a restarted browser and a distinct private window when verifying a state change. What does each observation test? (3) Can approval on one page safely deliver a pending device result after same-origin navigation? Answers: separate stores; in-memory state, context sharing, persistence and isolation, respectively; same-origin is not same-document, so no.
