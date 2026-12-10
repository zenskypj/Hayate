# Privacy, permissions and stored data

## Choose the right control

| Goal | Where to act | What to expect |
| --- | --- | --- |
| Start without the normal window's cookies or history | Ctrl+Shift+N | The private window uses memory-backed browsing data; tabs within that window can share same-origin localStorage. Other private windows and normal windows are separate. |
| Delete cookies for the current site | Open the site-information button beside the address | This asks the parent cookie store to remove the site's cookies, including persistent matches. It is not a full wipe of that site's storage. |
| Clear multiple kinds of data | Ctrl+Shift+Delete or **閲覧データを消去…** in settings | Choose history, cookies, Web Storage or HTTP cache. The available time ranges are one hour, 24 hours and all time for the first three; cache is cleared for all time. This does not erase the password vault or your downloaded files. |
| Reset the browser's preferences | **設定を初期化** in settings | Resets browser settings. Use the separate controls for saved browsing data and passwords. |
| Inspect or revoke a site permission | Address-bar site-information panel | Decisions are per origin; use the panel if a site stops prompting. |

Private mode does not hide your network activity from a site, search service or network operator. It suppresses session/settings persistence, diagnostic recording, the password vault, extensions and the AI sidebar. It does not delete files you explicitly save. Closing one private window does not close the others.

## Permission and HTTPS behavior

Notification, location, text clipboard and available capture controls are associated with an origin and the active document. The browser can display a notification internally; that is not a desktop Notification Center integration. GeoClue is used on supported Linux environments. Rich clipboard payloads and unsupported platform capabilities should not be assumed to work. Capture requires browser approval and has its own [media controls](webrtc.md).

HTTPS-only mode upgrades eligible public HTTP navigations. If the upgrade fails, the browser can ask whether to allow that origin in the tab. It does not relax certificate validation, apply to all localhost/local-IP cases or repeat a POST. The site indicator describes the connection; it does not attest that a site is trustworthy.

## Passwords and profile boundaries

Use the browser's password manager to unlock the vault, inspect saved entries or import an export you own. The vault uses authenticated encryption and supports a master password and supported OS/device authentication. Import accepts tabular exports and supported Bitwarden JSON, 1Password 1PUX and KeePass 2 XML; an arbitrary encrypted browser database is not an import format. Exports can contain plaintext credentials: avoid cloud or shared folders, review the entries before importing, and remove temporary export copies when no longer needed.

The parent owns the normal browsing library, saved sessions, passwords and cookies. Persistent cookies are **not encrypted**; session cookies stay in memory. Page-owned storage is separated under `page-data`. Cookie persistence or deletion in one running browser process does not imply real-time invalidation in independently running normal windows. Cross-worker Web Storage events are distinct from sharing the same underlying store. These boundaries are described in [Architecture](architecture.md), not a claim of complete site isolation.

Implementation: [site permissions](../src/desktop/site_ui.rs), [data controls](../src/desktop/data_ui.rs), [cookie storage](../src/browser/cookies), [password vault](../src/desktop/password_vault.rs), and [import](../src/desktop/password_import.rs).

---

[日本語](../docs-ja/privacy.md) · [Documentation index](README.md)
