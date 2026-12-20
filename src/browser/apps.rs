use std::{fmt::Write, io::Read, path::Path, sync::atomic::AtomicBool};

use rusqlite::{Connection, params};
use serde::Deserialize;
use url::{Host, Url};

use super::{Kind, Load, Network, Page, document_base, internal, resource_address};
use crate::html::{Document, Namespace, Node};

const MANAGER: &str = "hayate:apps";
const MANIFEST_LIMIT: u64 = 512 * 1024;

pub(super) fn is_manager(url: &Url) -> bool {
    url.scheme() == "hayate" && url.path() == "apps"
}

fn secure_site(url: &Url) -> bool {
    url.scheme() == "https"
        || url.scheme() == "http"
            && match url.host() {
                Some(Host::Domain(host)) => host == "localhost",
                Some(Host::Ipv4(host)) => host.is_loopback(),
                Some(Host::Ipv6(host)) => host.is_loopback(),
                None => false,
            }
}

#[derive(Deserialize)]
struct Manifest {
    name: Option<String>,
    short_name: Option<String>,
    id: Option<String>,
    start_url: Option<String>,
    scope: Option<String>,
}

struct App {
    id: Url,
    name: String,
    start: Url,
    scope: Url,
}

impl App {
    fn from_manifest(bytes: &[u8], manifest_url: &Url, document: &Url) -> Option<Self> {
        let data: Manifest = serde_json::from_slice(bytes).ok()?;
        let name = [data.name, data.short_name]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty())?
            .trim()
            .chars()
            .take(256)
            .collect();
        let resolve = |base: &Url, path: &str| {
            resource_address(base, path).filter(|url| url.origin() == document.origin())
        };
        let start = data
            .start_url
            .as_deref()
            .and_then(|path| resolve(manifest_url, path))
            .unwrap_or_else(|| document.clone());
        let mut scope = data
            .scope
            .as_deref()
            .and_then(|path| resolve(manifest_url, path))
            .filter(|scope| start.path().starts_with(scope.path()))
            .or_else(|| start.join(".").ok())?;
        scope.set_query(None);
        scope.set_fragment(None);
        let origin_url = start.join("/").ok()?;
        let mut id = data
            .id
            .as_deref()
            .and_then(|path| resolve(&origin_url, path))
            .unwrap_or_else(|| start.clone());
        id.set_fragment(None);
        Some(Self {
            id,
            name,
            start,
            scope,
        })
    }
}

impl Network {
    fn site_app(&self, requested: &str, cancel: &AtomicBool) -> Option<App> {
        let requested = Url::parse(requested).ok()?;
        if !secure_site(&requested) {
            return None;
        }
        let page = self.load(requested, cancel).ok()?;
        let url = page.url();
        if !secure_site(url) || !page.status().is_some_and(|code| (200..300).contains(&code)) {
            return None;
        }
        let href = page
            .document()
            .walk(Document::ROOT)
            .map(|(_, node)| node)
            .find_map(manifest_href)?;
        let address = resource_address(&document_base(page.document(), url), href)?;
        if address.origin() != url.origin() {
            return None;
        }
        let mut load = Load::new(self, cancel, Some(url.clone()), false);
        let mut response = load
            .open(
                address,
                Kind::Manifest,
                url.scheme() == "https",
                None,
                false,
                None,
            )
            .ok()?;
        if response.url.origin() != url.origin() {
            return None;
        }
        let mut bytes = Vec::new();
        response
            .body
            .body_mut()
            .as_reader()
            .take(MANIFEST_LIMIT + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MANIFEST_LIMIT {
            return None;
        }
        App::from_manifest(&bytes, &response.url, url)
    }

    pub(super) fn apps_page(
        &self,
        mut url: Url,
        initiator: Option<&Url>,
        cancel: &AtomicBool,
    ) -> Page {
        let profile = self
            .extension_rules
            .as_ref()
            .and_then(|rules| rules.profile_directory());
        let parameter = |name| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        let mut notice = "";
        let mut entries = String::new();
        match profile.and_then(|profile| open(profile).ok()) {
            Some(database) => {
                if let Some(requested) = parameter("install").filter(|_| initiator.is_none()) {
                    notice = match self.site_app(&requested, cancel) {
                        Some(app) if save(&database, &app).is_ok() => {
                            crate::ui!("サイトアプリを追加しました。", "Site app added.")
                        }
                        Some(_) => crate::ui!(
                            "サイトアプリを保存できませんでした。",
                            "Could not save the site app."
                        ),
                        None => {
                            crate::ui!(
                                "このページから利用できるウェブアプリ マニフェストが見つかりませんでした。",
                                "No usable web app manifest was found on this page."
                            )
                        }
                    };
                }
                let trusted = initiator.is_some_and(is_manager);
                if let Some(id) = parameter("remove").filter(|_| trusted) {
                    notice = match database.execute("DELETE FROM apps WHERE id=?1", [id]) {
                        Ok(_) => crate::ui!("サイトアプリを削除しました。", "Site app removed."),
                        Err(_) => crate::ui!(
                            "サイトアプリを削除できませんでした。",
                            "Could not remove the site app."
                        ),
                    };
                }
                let confirmation = parameter("confirm").filter(|_| trusted);
                if list(&database, confirmation.as_deref(), &mut entries).is_err() {
                    notice = crate::ui!(
                        "サイトアプリの一覧を読み込めませんでした。",
                        "Could not load site apps."
                    );
                }
            }
            None => {
                notice = crate::ui!(
                    "サイトアプリのプロファイルを開けませんでした。",
                    "Could not open the site app profile."
                )
            }
        }
        if entries.is_empty() {
            entries.push_str(crate::ui!(
                "<p>追加されたサイトアプリはありません。</p>",
                "<p>No site apps installed.</p>"
            ));
        }
        let notice = if notice.is_empty() {
            String::new()
        } else {
            format!("<p role=\"status\">{notice}</p>")
        };
        url.set_query(None);
        Page::internal(url, internal::apps_html(&entries, &notice))
    }
}

fn manifest_href(node: &Node) -> Option<&str> {
    if node.namespace() != Some(Namespace::Html)
        || node.name() != Some("link")
        || !node
            .attribute("rel")?
            .split_ascii_whitespace()
            .any(|rel| rel.eq_ignore_ascii_case("manifest"))
    {
        return None;
    }
    node.attribute("href")
        .filter(|href| !href.trim().is_empty())
}

fn open(profile: &Path) -> Result<Connection, Box<dyn std::error::Error>> {
    let path = profile.join("apps.sqlite3");
    crate::browser::storage::open_profile(&path)?;
    let database = Connection::open(path)?;
    database.busy_timeout(std::time::Duration::from_secs(1))?;
    database.execute_batch("CREATE TABLE IF NOT EXISTS apps (
        id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, start_url TEXT NOT NULL, scope TEXT NOT NULL
    );")?;
    Ok(database)
}

fn save(database: &Connection, app: &App) -> rusqlite::Result<()> {
    database.execute(
        "INSERT INTO apps(id, name, start_url, scope) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,start_url=excluded.start_url,scope=excluded.scope",
        params![app.id.as_str(), app.name, app.start.as_str(), app.scope.as_str()],
    )?;
    Ok(())
}

fn list(database: &Connection, confirm: Option<&str>, output: &mut String) -> rusqlite::Result<()> {
    use internal::escape_markup as escape;
    let mut statement = database
        .prepare("SELECT id,name,start_url,scope FROM apps ORDER BY name COLLATE NOCASE, id")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (id, name, start, scope): (String, String, String, String) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        let Ok(start) = Url::parse(&start) else {
            continue;
        };
        if !secure_site(&start) {
            continue;
        }
        let name = escape(&name);
        let _ = crate::ui_write!(
            output,
            "<section><p><strong>{name}</strong></p><p>{}</p><p>範囲 {}</p>",
            "<section><p><strong>{name}</strong></p><p>{}</p><p>Scope: {}</p>",
            escape(start.as_str()),
            escape(&scope)
        );
        let mut action = Url::parse(MANAGER).unwrap();
        if confirm == Some(&id) {
            action.query_pairs_mut().append_pair("remove", &id);
            let _ = crate::ui_write!(
                output,
                r#"<p><a href="{}">削除する</a> · <a href="{MANAGER}">キャンセル</a></p>"#,
                r#"<p><a href="{}">Remove</a> · <a href="{MANAGER}">Cancel</a></p>"#,
                escape(action.as_str())
            );
        } else {
            action.query_pairs_mut().append_pair("confirm", &id);
            let _ = crate::ui_write!(
                output,
                r#"<p><a href="{}">開く</a> · <a href="{}">削除…</a></p>"#,
                r#"<p><a href="{}">Open</a> · <a href="{}">Remove…</a></p>"#,
                escape(start.as_str()),
                escape(action.as_str())
            );
        }
        output.push_str("</section>");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_keeps_identity_start_and_scope_on_the_installing_origin() {
        let document = Url::parse("https://example.test/catalog/index").unwrap();
        let manifest = document.join("/config/app.webmanifest").unwrap();
        let app = App::from_manifest(
            br#"{
            "name":"Example", "id":"apps/catalog#ignored", "start_url":"../catalog/home?view=app",
            "scope":"https://elsewhere.test/", "display":"standalone"
        }"#,
            &manifest,
            &document,
        )
        .unwrap();
        assert_eq!(app.id.as_str(), "https://example.test/apps/catalog");
        assert_eq!(
            app.start.as_str(),
            "https://example.test/catalog/home?view=app"
        );
        assert_eq!(app.scope.as_str(), "https://example.test/catalog/");
        let profile = tempfile::tempdir().unwrap();
        save(&open(profile.path()).unwrap(), &app).unwrap();
        let mut html = String::new();
        list(&open(profile.path()).unwrap(), None, &mut html).unwrap();
        assert!(html.contains("https://example.test/catalog/home?view=app"));
    }
}
