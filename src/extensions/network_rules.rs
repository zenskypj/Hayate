//! Static declarativeNetRequest rules for enabled, verified store extensions.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aho_corasick::AhoCorasick;
use regex::bytes::{Regex, RegexBuilder};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::{
    Package,
    content_scripts::{self, ContentScripts, ExtensionContent, MatchPattern},
    registry,
};

const MAX_STATIC_RULES: usize = 30_000;
const MAX_PROFILE_RULES: usize = 120_000;
const MAX_RULESET_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct ProfileRules {
    path: PathBuf,
    cache: Mutex<Cache>,
    disabled: std::sync::atomic::AtomicBool,
}

#[derive(Default)]
struct Cache {
    packages: Vec<registry::EnabledPackage>,
    rules: Arc<Rules>,
    checked: Option<Instant>,
    preferences: Option<super::ublock::Preferences>,
}

impl ProfileRules {
    pub fn new(profile: &Path) -> Self {
        Self {
            path: profile.join("extensions/registry.sqlite3"),
            ..Self::default()
        }
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.disabled
            .store(!enabled, std::sync::atomic::Ordering::Release);
        if !enabled && let Ok(mut cache) = self.cache.lock() {
            *cache = Cache::default();
        }
    }

    pub(crate) fn profile_directory(&self) -> Option<&Path> {
        if self.disabled.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        self.path.parent()?.parent()
    }

    pub fn snapshot(&self, refresh: bool) -> Arc<Rules> {
        let Ok(mut cache) = self.cache.lock() else {
            return Arc::default();
        };
        if self.profile_directory().is_none() {
            return Arc::default();
        }
        if !refresh
            && cache
                .checked
                .is_some_and(|checked| checked.elapsed() < Duration::from_millis(250))
        {
            return cache.rules.clone();
        }
        if !self.path.is_file() {
            *cache = Cache::default();
        } else if let Err(error) = self.reload(&mut cache) {
            eprintln!("Hayate extension rules: {error}");
            *cache = Cache::default();
        }
        cache.checked = Some(Instant::now());
        cache.rules.clone()
    }

    /// Reads a packaged resource for `hayate-extension://<host>/<path>`.
    pub(crate) fn read_resource(&self, host: &str, path: &str) -> Option<(String, Vec<u8>)> {
        self.profile_directory()?;
        let path = path.trim_start_matches('/');
        if path.is_empty() || path.split('/').any(|part| part == "..") {
            return None;
        }
        let mut db =
            Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        db.busy_timeout(std::time::Duration::from_secs(2)).ok()?;
        let tx = db.transaction().ok()?;
        let packages = registry::read_enabled(&tx).ok()?;
        for package in packages {
            if crate::extensions::extension_host(&package.id) != host {
                continue;
            }
            let mut archive = package.open(&tx).ok()?;
            let bytes = archive.resource(path, 32 * 1024 * 1024).ok()?;
            let mime = if path.ends_with(".json") {
                "application/json"
            } else if path.ends_with(".txt") || path.ends_with(".list") || path.ends_with(".dat") {
                "text/plain"
            } else if path.ends_with(".css") {
                "text/css"
            } else if path.ends_with(".html") {
                "text/html"
            } else {
                "application/octet-stream"
            };
            return Some((mime.to_owned(), bytes));
        }
        None
    }

    fn reload(&self, cache: &mut Cache) -> rusqlite::Result<()> {
        let mut db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_secs(2))?;
        let tx = db.transaction()?;
        let packages = registry::read_enabled(&tx)?;
        let preferences = super::ublock::Preferences::read(&tx, &packages)?;
        if packages == cache.packages && cache.preferences == preferences {
            return Ok(());
        }
        let mut lists = None;
        let mut network = Vec::new();
        let mut content = Vec::new();
        let mut remaining = MAX_PROFILE_RULES;
        let mut content_bytes = 8 * 1024 * 1024;
        for package in &packages {
            let mut archive = match package.open(&tx) {
                Ok(archive) => archive,
                Err(error) => {
                    eprintln!("Hayate extension package: {error}");
                    continue;
                }
            };
            let Ok(manifest) = archive.manifest() else {
                continue;
            };
            if let Some(prefs) = &preferences
                && lists.is_none()
            {
                lists = super::ublock::Lists::load(package, &mut archive, &manifest, prefs);
                // This package's lists are handled natively. Starting its JS
                // compiler again for each document exhausts the realm budget
                // and can persist an incomplete filter cache.
                if lists.is_some() {
                    continue;
                }
            }
            if remaining != 0 {
                let compiled =
                    Ruleset::from_package(&mut archive, &manifest, remaining.min(MAX_STATIC_RULES));
                remaining -= compiled.rules.len();
                if !compiled.rules.is_empty() {
                    network.push(compiled);
                }
            }
            if content_bytes != 0 {
                let groups = content_scripts::load(&mut archive, &manifest, &mut content_bytes);
                let background = content_scripts::background_scripts(
                    &mut archive,
                    &manifest,
                    &mut content_bytes,
                );
                let mut module_bytes = 16 * 1024 * 1024;
                let modules =
                    content_scripts::background_modules(&mut archive, &manifest, &mut module_bytes);
                if !groups.is_empty() || !background.is_empty() || modules.is_some() {
                    content.push(ExtensionContent {
                        id: Arc::from(package.id.as_str()),
                        manifest: Arc::from(manifest.to_string()),
                        groups,
                        background,
                        modules,
                        storage: manifest["permissions"]
                            .as_array()
                            .is_some_and(|permissions| {
                                permissions
                                    .iter()
                                    .any(|permission| permission.as_str() == Some("storage"))
                            })
                            .then(|| {
                                super::storage::Local::new(
                                    self.path.clone(),
                                    package.store.clone(),
                                    package.id.clone(),
                                )
                            }),
                    });
                }
            }
        }
        *cache = Cache {
            packages,
            preferences,
            rules: Arc::new(Rules {
                network,
                content,
                lists,
            }),
            checked: None,
        };
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Rules {
    lists: Option<super::ublock::Lists>,
    network: Vec<Ruleset>,
    content: Vec<ExtensionContent>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub(crate) enum Kind {
    #[serde(rename = "main_frame")]
    MainFrame,
    #[serde(rename = "sub_frame")]
    SubFrame,
    #[serde(rename = "stylesheet")]
    Stylesheet,
    #[serde(rename = "script")]
    Script,
    #[serde(rename = "image")]
    Image,
    #[serde(rename = "font")]
    Font,
    #[serde(rename = "media")]
    Media,
    #[serde(rename = "xmlhttprequest")]
    Fetch,
    #[serde(other)]
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Decision {
    Pass,
    Block,
    Upgrade,
}

impl Rules {
    pub(crate) fn update_cosmetic_styles(
        &self,
        url: &Url,
        document: &crate::html::Document,
        assets: &mut crate::resources::Resources,
    ) {
        let selectors = match &self.lists {
            Some(lists) if !restricted_extension_page(url) => lists.selectors(url, document),
            _ if assets.hidden_selectors.is_empty() => return,
            _ => Vec::new(),
        };
        if selectors == assets.hidden_selectors {
            return;
        }
        let mut styles = self.content_styles(url);
        if !selectors.is_empty() {
            let mut css = String::new();
            for selector in &selectors {
                css.push_str(selector);
                css.push_str("{display:none!important}\n");
            }
            if let Ok(sheet) = crate::css::parse_isolated_stylesheet(&css) {
                styles.push(Arc::new(sheet));
            }
        }
        assets.extension_styles = styles;
        assets.hidden_selectors = selectors;
    }

    pub fn content_styles(&self, url: &Url) -> Vec<Arc<crate::css::Stylesheet>> {
        if restricted_extension_page(url) {
            return Vec::new();
        }
        self.content
            .iter()
            .flat_map(|extension| &extension.groups)
            .filter(|group| group.matches(url))
            .flat_map(|group| group.sheets())
            .collect()
    }

    pub fn content_scripts(&self, url: &Url) -> Vec<ContentScripts> {
        if restricted_extension_page(url) {
            return Vec::new();
        }
        self.content
            .iter()
            .filter_map(|extension| {
                let scripts = extension
                    .groups
                    .iter()
                    .filter(|group| group.matches(url))
                    .flat_map(|group| group.scripts())
                    .collect::<Vec<_>>();
                (!scripts.is_empty()
                    || !extension.background.is_empty()
                    || extension.modules.is_some())
                .then(|| ContentScripts {
                    id: extension.id.clone(),
                    manifest: extension.manifest.clone(),
                    scripts,
                    background: extension.background.clone(),
                    modules: extension.modules.clone(),
                    storage: extension.storage.clone(),
                })
            })
            .take(16)
            .collect()
    }

    pub fn decide(&self, url: &Url, source: Option<&Url>, kind: Kind, method: &str) -> Decision {
        if restricted_extension_page(url) || source.is_some_and(restricted_extension_page) {
            return Decision::Pass;
        }
        #[cfg(target_os = "android")]
        if let Some(source) = source
            && crate::android::PROTECT.load(std::sync::atomic::Ordering::Relaxed)
        {
            static FILTER: std::sync::LazyLock<super::ublock::Lists> =
                std::sync::LazyLock::new(super::ublock::Lists::mobile);
            if FILTER.blocks(url, source, kind, method) {
                crate::android::BLOCKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Decision::Block;
            }
        }
        if let (Some(lists), Some(source)) = (&self.lists, source)
            && lists.blocks(url, source, kind, method)
        {
            return Decision::Block;
        }
        if self.network.is_empty() {
            return Decision::Pass;
        }
        let Some(host) = url.host_str() else {
            return Decision::Pass;
        };
        let source_host = source.and_then(Url::host_str);
        let request = Request {
            url: &url[..url::Position::AfterQuery],
            target: url,
            source,
            host,
            source_host,
            first_party: source_host.is_some_and(|source| site(source) == site(host)),
            http: url.scheme() == "http",
            kind,
            method,
        };
        let mut result = Decision::Pass;
        for rules in &self.network {
            match rules.decide(&request) {
                Decision::Block => return Decision::Block,
                Decision::Upgrade => result = Decision::Upgrade,
                Decision::Pass => {}
            }
        }
        result
    }
}

fn site(host: &str) -> &str {
    psl::domain_str(host).unwrap_or(host)
}

fn restricted_extension_page(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some(
            "addons.mozilla.org"
                | "chromewebstore.google.com"
                | "accounts.firefox.com"
                | "api.accounts.firefox.com"
                | "oauth.accounts.firefox.com"
                | "profile.accounts.firefox.com"
                | "accounts-static.cdn.mozilla.net"
                | "content.cdn.mozilla.net"
                | "discovery.addons.mozilla.org"
                | "input.mozilla.org"
                | "install.mozilla.org"
                | "support.mozilla.org"
                | "sync.services.mozilla.com"
        )
    ) || (url.host_str() == Some("chrome.google.com") && url.path().starts_with("/webstore"))
}

struct Request<'a> {
    url: &'a str,
    target: &'a Url,
    source: Option<&'a Url>,
    host: &'a str,
    source_host: Option<&'a str>,
    first_party: bool,
    http: bool,
    kind: Kind,
    method: &'a str,
}

#[derive(Default)]
struct Ruleset {
    rules: Vec<Rule>,
    literals: Option<AhoCorasick>,
    by_literal: Vec<Vec<usize>>,
    by_domain: HashMap<String, Vec<usize>>,
    unindexed: Vec<usize>,
    host_permissions: Option<Vec<MatchPattern>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleResource {
    enabled: bool,
    path: String,
}

impl Ruleset {
    fn from_package(package: &mut Package, manifest: &Value, limit: usize) -> Self {
        let Some(permissions) = manifest["permissions"].as_array() else {
            return Self::default();
        };
        let implicit = permissions
            .iter()
            .any(|permission| permission == "declarativeNetRequest");
        let access = permissions
            .iter()
            .any(|permission| permission == "declarativeNetRequestWithHostAccess");
        if !implicit && !access {
            return Self::default();
        }
        let host_permissions = (!implicit).then(|| {
            manifest["host_permissions"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(permissions)
                .filter_map(Value::as_str)
                .filter_map(MatchPattern::parse)
                .collect()
        });
        if host_permissions.as_ref().is_some_and(Vec::is_empty) {
            return Self::default();
        }
        let Ok(resources) = serde_json::from_value::<Vec<RuleResource>>(
            manifest["declarative_net_request"]["rule_resources"].clone(),
        ) else {
            return Self::default();
        };
        let mut rules = Vec::new();
        let mut remaining_bytes = MAX_RULESET_BYTES;
        for resource in resources
            .into_iter()
            .filter(|resource| resource.enabled)
            .take(50)
        {
            if rules.len() >= limit || remaining_bytes == 0 {
                break;
            }
            let path = resource.path.trim_start_matches('/');
            let Ok(json) = package.read(path, remaining_bytes) else {
                continue;
            };
            remaining_bytes -= json.len() as u64;
            let Ok(items) = serde_json::from_str::<Vec<Value>>(&json) else {
                continue;
            };
            rules.extend(
                items
                    .into_iter()
                    .filter_map(Rule::parse)
                    .take(limit - rules.len()),
            );
        }
        let mut result = Self::index(rules);
        result.host_permissions = host_permissions;
        result
    }

    fn index(rules: Vec<Rule>) -> Self {
        let mut result = Self {
            rules,
            ..Self::default()
        };
        let mut literals = HashMap::<String, usize>::new();
        for (id, rule) in result.rules.iter().enumerate() {
            if let Some(literal) = &rule.literal {
                let index = *literals
                    .entry(literal.to_ascii_lowercase())
                    .or_insert_with(|| {
                        result.by_literal.push(Vec::new());
                        result.by_literal.len() - 1
                    });
                result.by_literal[index].push(id);
            } else if let Some(domains) = &rule.condition.request_domains {
                for domain in domains {
                    result.by_domain.entry(domain.clone()).or_default().push(id);
                }
            } else {
                result.unindexed.push(id);
            }
        }
        let mut patterns = vec![String::new(); literals.len()];
        for (pattern, index) in literals {
            patterns[index] = pattern;
        }
        if !patterns.is_empty() {
            match AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build(patterns)
            {
                Ok(index) => result.literals = Some(index),
                Err(_) => result
                    .unindexed
                    .extend(result.by_literal.iter().flatten().copied()),
            }
        }
        result
    }

    fn decide(&self, request: &Request<'_>) -> Decision {
        if let Some(hosts) = &self.host_permissions {
            let allowed = |url: &Url| hosts.iter().any(|pattern| pattern.matches_host(url));
            if !allowed(request.target)
                || (request.kind != Kind::MainFrame && !request.source.is_some_and(allowed))
            {
                return Decision::Pass;
            }
        }
        let mut best = (0, Action::Allow);
        let mut consider = |id: usize| {
            let rule = &self.rules[id];
            let priority = (rule.priority, rule.action);
            if priority > best && rule.matches(request) {
                best = priority;
            }
        };
        self.unindexed.iter().copied().for_each(&mut consider);
        for domain in domains(request.host) {
            if let Some(ids) = self.by_domain.get(domain) {
                ids.iter().copied().for_each(&mut consider);
            }
        }
        if let Some(index) = &self.literals {
            for matched in index.find_overlapping_iter(request.url.as_bytes()) {
                self.by_literal[matched.pattern().as_usize()]
                    .iter()
                    .copied()
                    .for_each(&mut consider);
            }
        }
        match best.1 {
            Action::Block => Decision::Block,
            Action::Upgrade => Decision::Upgrade,
            Action::Allow => Decision::Pass,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
enum Action {
    #[serde(rename = "upgradeScheme")]
    Upgrade,
    #[serde(rename = "block")]
    Block,
    #[serde(rename = "allow")]
    Allow,
}

#[derive(Deserialize)]
struct RuleAction {
    #[serde(rename = "type")]
    kind: Action,
}

#[derive(Deserialize)]
struct StaticRule {
    priority: Option<u32>,
    action: RuleAction,
    condition: Condition,
}

struct Rule {
    priority: u32,
    action: Action,
    condition: Condition,
    filter: Option<Regex>,
    literal: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Condition {
    url_filter: Option<String>,
    regex_filter: Option<String>,
    is_url_filter_case_sensitive: Option<bool>,
    request_domains: Option<HashSet<String>>,
    excluded_request_domains: Option<HashSet<String>>,
    #[serde(alias = "domains")]
    initiator_domains: Option<HashSet<String>>,
    #[serde(alias = "excludedDomains")]
    excluded_initiator_domains: Option<HashSet<String>>,
    domain_type: Option<Party>,
    resource_types: Option<Vec<Kind>>,
    excluded_resource_types: Option<Vec<Kind>>,
    request_methods: Option<Vec<String>>,
    excluded_request_methods: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Party {
    FirstParty,
    ThirdParty,
}

impl Rule {
    fn parse(input: Value) -> Option<Self> {
        let StaticRule {
            priority,
            action,
            condition,
        } = serde_json::from_value(input).ok()?;
        let sensitive = condition.is_url_filter_case_sensitive.unwrap_or(false);
        let (filter, literal) = match (&condition.url_filter, &condition.regex_filter) {
            (Some(pattern), None) => {
                let (expression, literal) = url_filter(pattern)?;
                (Some(regex(&expression, sensitive)?), literal)
            }
            (None, Some(expression)) => (Some(regex(expression, sensitive)?), None),
            (None, None) => (None, None),
            _ => return None,
        };
        let priority = priority.unwrap_or(1);
        (priority > 0).then_some(Self {
            priority,
            action: action.kind,
            condition,
            filter,
            literal,
        })
    }

    fn matches(&self, request: &Request<'_>) -> bool {
        let condition = &self.condition;
        let kind = request.kind;
        (self.action != Action::Upgrade || request.http)
            && condition.resource_types.as_ref().map_or(
                kind != Kind::MainFrame || condition.excluded_resource_types.is_some(),
                |types| types.contains(&kind),
            )
            && condition
                .excluded_resource_types
                .as_ref()
                .is_none_or(|types| !types.contains(&kind))
            && domain_filter(
                Some(request.host),
                &condition.request_domains,
                &condition.excluded_request_domains,
            )
            && domain_filter(
                request.source_host,
                &condition.initiator_domains,
                &condition.excluded_initiator_domains,
            )
            && condition
                .domain_type
                .as_ref()
                .is_none_or(|party| matches!(party, Party::FirstParty) == request.first_party)
            && condition.request_methods.as_ref().is_none_or(|methods| {
                methods
                    .iter()
                    .any(|method| method.eq_ignore_ascii_case(request.method))
            })
            && condition
                .excluded_request_methods
                .as_ref()
                .is_none_or(|methods| {
                    methods
                        .iter()
                        .all(|method| !method.eq_ignore_ascii_case(request.method))
                })
            && self
                .filter
                .as_ref()
                .is_none_or(|filter| filter.is_match(request.url.as_bytes()))
    }
}

fn domains(host: &str) -> impl Iterator<Item = &str> {
    std::iter::once(host).chain(host.match_indices('.').map(|(index, _)| &host[index + 1..]))
}

fn domain_filter(
    host: Option<&str>,
    include: &Option<HashSet<String>>,
    exclude: &Option<HashSet<String>>,
) -> bool {
    let matches = |list: &HashSet<String>| {
        host.is_some_and(|host| domains(host).any(|candidate| list.contains(candidate)))
    };
    include.as_ref().is_none_or(matches) && !exclude.as_ref().is_some_and(matches)
}

fn regex(expression: &str, sensitive: bool) -> Option<Regex> {
    if expression.len() > 8192 || !expression.is_ascii() {
        return None;
    }
    RegexBuilder::new(expression)
        .case_insensitive(!sensitive)
        .unicode(false)
        .size_limit(128 * 1024)
        .dfa_size_limit(32 * 1024)
        .build()
        .ok()
}

fn url_filter(pattern: &str) -> Option<(String, Option<String>)> {
    if pattern.is_empty() || pattern.len() > 2048 || !pattern.is_ascii() {
        return None;
    }
    let (start, pattern) = if let Some(pattern) = pattern.strip_prefix("||") {
        if pattern.starts_with('*') {
            return None;
        }
        (r"\Ahttps?://(?:[^/?#:@]+\.)?", pattern)
    } else if let Some(pattern) = pattern.strip_prefix('|') {
        (r"\A", pattern)
    } else {
        ("", pattern)
    };
    let (pattern, end) = pattern
        .strip_suffix('|')
        .map_or((pattern, ""), |pattern| (pattern, r"\z"));
    if pattern.contains('|') {
        return None;
    }
    let mut expression = String::from(start);
    for ch in pattern.chars() {
        match ch {
            '*' => expression.push_str(".*"),
            '^' => expression.push_str(r"(?:[^a-zA-Z0-9_.%\-]|\z)"),
            '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '$' | '\\' => {
                expression.push('\\');
                expression.push(ch);
            }
            _ => expression.push(ch),
        }
    }
    expression.push_str(end);
    let literal = pattern
        .split(['*', '^'])
        .max_by_key(|part| part.len())
        .filter(|part| !part.is_empty())
        .map(str::to_owned);
    Some((expression, literal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matching_respects_extension_priority_domain_and_resource_type() {
        let parse = |rules: Vec<Value>| {
            Ruleset::index(
                rules
                    .into_iter()
                    .map(|value| Rule::parse(value).unwrap())
                    .collect(),
            )
        };
        let mut rules = Rules {
            lists: None,
            network: vec![parse(vec![
                json!({"action":{"type":"block"},"condition":{"urlFilter":"||example.test^","resourceTypes":["script"]}}),
                json!({"action":{"type":"allow"},"condition":{"urlFilter":"|https://cdn.example.test/important.js|"}}),
                json!({"action":{"type":"upgradeScheme"},"condition":{"requestDomains":["example.test"],"resourceTypes":["image"]}}),
            ])],
            content: Vec::new(),
        };
        let decision = |rules: &Rules, text: &str, kind| {
            rules.decide(&Url::parse(text).unwrap(), None, kind, "GET")
        };
        assert_eq!(
            decision(&rules, "https://cdn.example.test/ad.js", Kind::Script),
            Decision::Block
        );
        assert_eq!(
            decision(
                &rules,
                "https://cdn.example.test/important.js",
                Kind::Script
            ),
            Decision::Pass
        );
        assert_eq!(
            decision(
                &rules,
                "https://cdn.example.test.fake.test/ad.js",
                Kind::Script
            ),
            Decision::Pass
        );
        assert_eq!(
            decision(&rules, "https://cdn.example.test/ad.js", Kind::MainFrame),
            Decision::Pass
        );
        assert_eq!(
            decision(&rules, "http://cdn.example.test/pixel", Kind::Image),
            Decision::Upgrade
        );
        rules.network.push(parse(vec![
            json!({"action":{"type":"block"},"condition":{"regexFilter":"important[.]js$"}}),
        ]));
        assert_eq!(
            decision(
                &rules,
                "https://cdn.example.test/important.js",
                Kind::Script
            ),
            Decision::Block
        );
    }
}

#[cfg(test)]
mod mv2_tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex, atomic::AtomicBool},
        thread,
    };

    use serde_json::json;
    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::super::registry::{Entry, Registry};
    use crate::browser::Network;

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, b'I', b'D',
        b'A', b'T', 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d,
        0xb4, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];

    fn package(manifest: serde_json::Value, files: &[(&str, &str)]) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut bytes);
            let options = SimpleFileOptions::default();
            zip.start_file("manifest.json", options).unwrap();
            zip.write_all(manifest.to_string().as_bytes()).unwrap();
            for (name, source) in files {
                zip.start_file(*name, options).unwrap();
                zip.write_all(source.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        bytes.into_inner()
    }

    #[test]
    fn packaged_lists_follow_extension_preferences_and_enable_state() {
        use super::{Decision, Kind, ProfileRules};
        use url::Url;

        let profile = tempfile::tempdir().unwrap();
        let mut registry = Registry::open(profile.path()).unwrap();
        let bytes = package(
            json!({
                "manifest_version": 2, "name": "Fixture", "version": "1.0",
                "permissions": ["webRequest", "webRequestBlocking", "<all_urls>"],
                "background": {"scripts": ["background.js"]}
            }),
            &[
                ("background.js", "throw new Error('duplicate compiler');"),
                (
                    "assets/assets.json",
                    r#"{
                    "default":{"content":"filters","contentURL":["https://example.test/filter","assets/a"]},
                    "extra":{"off":true,"content":"filters","contentURL":["assets/b"]}
                }"#,
                ),
                ("assets/a", "/banner.png$image"),
                ("assets/b", "/optional.png$image"),
            ],
        );
        registry
            .write(
                Entry {
                    store: "firefox".into(),
                    id: "uBlock0@raymondhill.net".into(),
                    name: "Fixture".into(),
                    version: "1.0".into(),
                    source: "https://addons.mozilla.org/".into(),
                    enabled: true,
                },
                &bytes,
                &AtomicBool::new(false),
            )
            .unwrap();
        let profile = ProfileRules::new(profile.path());
        let source = Url::parse("https://news.test/").unwrap();
        let check = |path: &str| {
            let rules = profile.snapshot(true);
            assert!(rules.content_scripts(&source).is_empty());
            rules.decide(
                &source.join(path).unwrap(),
                Some(&source),
                Kind::Image,
                "GET",
            )
        };
        assert_eq!(check("banner.png"), Decision::Block);
        profile.set_enabled(false);
        assert_eq!(check("banner.png"), Decision::Pass);
        assert!(profile.profile_directory().is_none());
        profile.set_enabled(true);
        assert_eq!(check("banner.png"), Decision::Block);
        assert_eq!(check("optional.png"), Decision::Pass);
        let db = rusqlite::Connection::open(&profile.path).unwrap();
        db.execute(r#"INSERT INTO extension_storage VALUES ('firefox','uBlock0@raymondhill.net','selectedFilterLists','["extra"]')"#, []).unwrap();
        assert_eq!(check("banner.png"), Decision::Pass);
        assert_eq!(check("optional.png"), Decision::Block);
        db.execute("UPDATE extensions SET enabled=0", []).unwrap();
        assert_eq!(check("optional.png"), Decision::Pass);
    }

    #[test]
    fn mv2_background_webrequest_blocks_a_subresource_before_it_is_sent() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 4096];
                let count = stream.read(&mut request).unwrap_or(0);
                let text = String::from_utf8_lossy(&request[..count]).to_string();
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
                seen.lock().unwrap().push(path.clone());
                let (mime, body) = if path.ends_with(".png") {
                    ("image/png", PNG.to_vec())
                } else {
                    (
                        "text/html",
                        b"<!doctype html><img id=ad src=/blocked.png><img id=ok src=/ok.png>"
                            .to_vec(),
                    )
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let profile = tempfile::tempdir().unwrap();
        let mut registry = Registry::open(profile.path()).unwrap();
        let manifest = json!({
            "manifest_version": 2,
            "name": "MV2 Blocker",
            "version": "1.0",
            "permissions": ["webRequest", "webRequestBlocking", "<all_urls>"],
            "background": {"scripts": ["background.js"]}
        });
        let background = r#"
            (async () => {
                const rules = await (await fetch(browser.runtime.getURL('rules.json'))).json();
                browser.webRequest.onBeforeRequest.addListener(
                    details => rules.block.some(path => details.url.endsWith(path))
                        ? {cancel: true} : undefined,
                    {urls: ['<all_urls>'], types: ['image']},
                    ['blocking']
                );
            })();
        "#;
        let bytes = package(
            manifest,
            &[
                ("background.js", background),
                ("rules.json", r#"{"block":["/blocked.png"]}"#),
            ],
        );
        registry
            .write(
                Entry {
                    store: "firefox".into(),
                    id: "mv2-blocker@test".into(),
                    name: "MV2 Blocker".into(),
                    version: "1.0".into(),
                    source: "https://example.test/".into(),
                    enabled: true,
                },
                &bytes,
                &AtomicBool::new(false),
            )
            .unwrap();

        let network = Network::default().with_extension_profile(profile.path());
        let url = crate::browser::address(&format!("http://{address}/")).expect("test URL");
        let mut page = network.load(url, &AtomicBool::new(false)).unwrap();
        page.render_layout(
            crate::css::Viewport::default(),
            &mut crate::raster::RasterMeasurer::new().unwrap(),
            1.0,
        );
        let seen = requests.lock().unwrap().clone();
        assert!(seen.iter().any(|path| path == "/ok.png"), "{seen:?}");
        assert!(
            !seen.iter().any(|path| path == "/blocked.png"),
            "webRequest did not block the image: {seen:?}"
        );
        let filter = page.scripts().extension_filter();
        let image = page.url().join("blocked.png").unwrap();
        let mut settings = crate::browser::settings::Settings::default();
        settings.modules.extensions = true;
        network.sync_preferences(Some(&mut page), &Arc::new(settings.clone()));
        assert!(filter.decide(&image, "image", "GET").is_some());
        settings.modules.extensions = false;
        network.sync_preferences(Some(&mut page), &Arc::new(settings.clone()));
        assert!(filter.is_empty());
        assert!(filter.decide(&image, "image", "GET").is_none());
        settings.modules.extensions = true;
        network.sync_preferences(Some(&mut page), &Arc::new(settings));
        assert!(filter.decide(&image, "image", "GET").is_some());
    }
}

#[cfg(test)]
mod ubo_smoke {
    use super::super::registry::{Entry, Registry};
    use std::sync::{Arc, Mutex, atomic::AtomicBool};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    #[ignore]
    fn ublock_background_starts_without_errors() {
        let Ok(bytes) = std::fs::read("/tmp/ublock-1.57.2.xpi") else {
            return;
        };
        let manifest =
            crate::extensions::manifest(std::path::Path::new("/tmp/ublock-1.57.2.xpi")).unwrap();
        let version = manifest["version"].as_str().unwrap_or("1.0").to_owned();
        let profile = tempfile::tempdir().unwrap();
        let mut registry = Registry::open(profile.path()).unwrap();
        registry
            .write(
                Entry {
                    store: "firefox".into(),
                    id: "uBlock0@raymondhill.net".into(),
                    name: "uBlock Origin".into(),
                    version,
                    source: "https://addons.mozilla.org/".into(),
                    enabled: true,
                },
                &bytes,
                &AtomicBool::new(false),
            )
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = Arc::clone(&log);
        thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 8192];
                let count = stream.read(&mut request).unwrap_or(0);
                let text = String::from_utf8_lossy(&request[..count]).to_string();
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
                seen.lock().unwrap().push(path.clone());
                let body = if path.ends_with(".png") {
                    vec![]
                } else {
                    b"<!doctype html><p>smoke</p>".to_vec()
                };
                let mime = if path.ends_with(".png") {
                    "image/png"
                } else {
                    "text/html"
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let network = crate::browser::Network::default().with_extension_profile(profile.path());
        let url = crate::browser::address(&format!("http://{address}/")).unwrap();
        let mut page = network.load(url, &AtomicBool::new(false)).unwrap();
        page.render_layout(
            crate::css::Viewport::default(),
            &mut crate::raster::RasterMeasurer::new().unwrap(),
            1.0,
        );
        let errors = page.scripts().errors();
        eprintln!("UBO ERRORS ({}):", errors.len());
        for error in errors.iter().take(20) {
            eprintln!("  {}", error.message);
        }
    }
}
