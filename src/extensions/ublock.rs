//! Network and cosmetic filtering from the lists bundled with an enabled
//! Firefox uBlock Origin package. No remote lists, scripts or redirects.
use std::collections::HashSet;

use adblock::{Engine, lists::FilterSet, request::Request};
use rusqlite::Transaction;
use serde_json::Value;
use url::Url;

use super::{Package, network_rules::Kind, registry::EnabledPackage};

const ID: &str = "uBlock0@raymondhill.net";

#[derive(Default, PartialEq, Eq)]
pub(super) struct Preferences {
    selected: Option<HashSet<String>>,
    trusted: Vec<String>,
    cosmetic_disabled: bool,
}

impl Preferences {
    pub(super) fn read(
        tx: &Transaction<'_>,
        packages: &[EnabledPackage],
    ) -> rusqlite::Result<Option<Self>> {
        if !packages.iter().any(|p| p.store == "firefox" && p.id == ID) {
            return Ok(None);
        }
        let mut query = tx.prepare(
            "SELECT name,value FROM extension_storage
            WHERE store='firefox' AND id=?1 AND name IN
            ('selectedFilterLists','netWhitelist','parseAllABPHideFilters')",
        )?;
        let mut rows = query.query([ID])?;
        let mut prefs = Self::default();
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let raw: String = row.get(1)?;
            match name.as_str() {
                "selectedFilterLists" => {
                    prefs.selected = Some(serde_json::from_str(&raw).unwrap_or_default())
                }
                "netWhitelist" => {
                    prefs.trusted = match serde_json::from_str(&raw) {
                        Ok(Value::Array(items)) => items
                            .into_iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect(),
                        Ok(Value::String(s)) => s.lines().map(str::to_owned).collect(),
                        _ => return Ok(None),
                    };
                }
                "parseAllABPHideFilters" => prefs.cosmetic_disabled = raw == "false",
                _ => {}
            }
        }
        Ok(Some(prefs))
    }
}

pub(super) struct Lists {
    engine: Engine,
    trusted: Vec<String>,
    cosmetic_disabled: bool,
}

impl Lists {
    #[cfg(target_os = "android")]
    pub(super) fn mobile() -> Self {
        let mut filters = FilterSet::new(false);
        filters.add_filter_list(
            include_str!("../android/filters.txt").into(),
            Default::default(),
        );
        Self {
            engine: Engine::new_with_filter_set(filters),
            trusted: Vec::new(),
            cosmetic_disabled: true,
        }
    }

    pub(super) fn load(
        package: &EnabledPackage,
        archive: &mut Package,
        manifest: &Value,
        prefs: &Preferences,
    ) -> Option<Self> {
        if package.store != "firefox" || package.id != ID {
            return None;
        }
        let permissions = manifest["permissions"].as_array()?;
        if !["webRequest", "webRequestBlocking", "<all_urls>"]
            .iter()
            .all(|&p| permissions.iter().any(|value| value == p))
        {
            return None;
        }
        let catalog: Value =
            serde_json::from_str(&archive.read("assets/assets.json", 1024 * 1024).ok()?).ok()?;
        let mut filters = FilterSet::new(false);
        let mut remaining = 32 * 1024 * 1024;
        let mut count = 0;
        for (key, entry) in catalog.as_object()? {
            if entry["content"] != "filters"
                || !prefs
                    .selected
                    .as_ref()
                    .map_or_else(|| entry["off"] != true, |selected| selected.contains(key))
            {
                continue;
            }
            let Some(text) = entry["contentURL"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|p| p.starts_with("assets/"))
                .find_map(|p| archive.read(p, remaining).ok())
            else {
                continue;
            };
            remaining -= text.len() as u64;
            filters.add_filter_list(text, Default::default());
            count += 1;
        }
        (count != 0).then(|| Self {
            engine: Engine::new_with_filter_set(filters),
            trusted: prefs.trusted.clone(),
            cosmetic_disabled: prefs.cosmetic_disabled,
        })
    }

    fn applies(&self, url: &Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        matches!(url.scheme(), "http" | "https")
            && !self.trusted.iter().any(|line| {
                let rule = line.trim();
                rule == "*"
                    || rule == host
                    || host.strip_suffix(rule).is_some_and(|p| p.ends_with('.'))
                    || rule == url.as_str()
                    || rule
                        .strip_suffix('*')
                        .is_some_and(|prefix| url.as_str().starts_with(prefix))
            })
    }

    pub(super) fn blocks(&self, target: &Url, source: &Url, kind: Kind, method: &str) -> bool {
        if !self.applies(source) || !matches!(target.scheme(), "http" | "https") {
            return false;
        }
        let ty = match kind {
            Kind::Script => "script",
            Kind::Image => "image",
            Kind::Font => "font",
            Kind::SubFrame => "subdocument",
            Kind::Stylesheet => "stylesheet",
            Kind::Media => "media",
            Kind::Fetch => "xmlhttprequest",
            Kind::MainFrame | Kind::Unsupported => return false,
        };
        Request::new(target.as_str(), source.as_str(), ty, method)
            .is_ok_and(|request| self.engine.check_network_request(&request).should_block())
    }

    pub(super) fn selectors(&self, url: &Url, document: &crate::html::Document) -> Vec<String> {
        if self.cosmetic_disabled || !self.applies(url) {
            return vec![];
        }
        let resources = self.engine.url_cosmetic_resources(url.as_str());
        let mut selectors = resources.hide_selectors;
        if !resources.generichide {
            let mut classes = HashSet::new();
            let mut ids = HashSet::new();
            for (_, node) in document.walk(crate::html::Document::ROOT) {
                if let Some(id) = node.attribute("id") {
                    ids.insert(id);
                }
                if let Some(names) = node.attribute("class") {
                    classes.extend(names.split_ascii_whitespace());
                }
            }
            selectors.extend(self.engine.hidden_class_id_selectors(
                classes,
                ids,
                &resources.exceptions,
            ));
        }
        let mut result: Vec<_> = selectors
            .into_iter()
            .filter(|s| !s.contains(['{', '}', '@']) && s.len() <= 512)
            .collect();
        result.sort_unstable();
        result.truncate(2048);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Lists {
        let mut filters = FilterSet::new(false);
        filters.add_filter_list(
            "/ads/banner.js$script\n@@||example.test/ads/banner.js$script\n##.ad-slot\nexample.test#@#.ad-slot\n".into(),
            Default::default(),
        );
        Lists {
            engine: Engine::new_with_filter_set(filters),
            trusted: vec!["trusted.test".to_owned()],
            cosmetic_disabled: false,
        }
    }

    #[test]
    fn list_filters_respect_type_exceptions_and_trusted_sites() {
        let lists = fixture();
        let source = Url::parse("https://news.test/").unwrap();
        let ad = Url::parse("https://cdn.test/ads/banner.js").unwrap();
        let excepted = Url::parse("https://example.test/ads/banner.js").unwrap();
        let trusted = Url::parse("https://sub.trusted.test/").unwrap();
        assert!(lists.blocks(&ad, &source, Kind::Script, "GET"));
        assert!(!lists.blocks(&ad, &trusted, Kind::Script, "GET"));
        assert!(!lists.blocks(&ad, &source, Kind::Image, "GET"));
        assert!(!lists.blocks(&excepted, &source, Kind::Script, "GET"));
        let document = crate::html::parse("<div class='other ad-slot'></div>");
        assert_eq!(lists.selectors(&source, &document), [".ad-slot"]);
        assert!(lists.selectors(&excepted, &document).is_empty());
        assert!(lists.selectors(&trusted, &document).is_empty());
    }
}
