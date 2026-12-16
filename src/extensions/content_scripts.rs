use std::{collections::HashMap, sync::Arc};

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use url::{Position, Url};

use super::Package;
use crate::css::{Stylesheet, parse_isolated_stylesheet};

pub(super) struct StyleGroup {
    include: Vec<MatchPattern>,
    exclude: Vec<MatchPattern>,
    include_globs: Vec<Regex>,
    exclude_globs: Vec<Regex>,
    sheets: Vec<Arc<Stylesheet>>,
    scripts: Vec<Arc<str>>,
    when: RunAt,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunAt {
    DocumentStart,
    DocumentEnd,
    #[default]
    DocumentIdle,
}

pub(crate) struct ContentScripts {
    pub id: Arc<str>,
    pub manifest: Arc<str>,
    pub scripts: Vec<(RunAt, Arc<str>)>,
    pub background: Vec<(Option<crate::html::NodeId>, Arc<str>)>,
    pub modules: Option<Arc<BackgroundModules>>,
    pub storage: Option<super::storage::Local>,
}

#[derive(Default)]
pub(crate) struct BackgroundModules {
    pub files: Arc<HashMap<String, Arc<str>>>,
    pub entries: Vec<(String, Arc<str>)>,
    pub page_html: Option<String>,
}

pub(super) struct ExtensionContent {
    pub id: Arc<str>,
    pub manifest: Arc<str>,
    pub groups: Vec<StyleGroup>,
    pub background: Vec<(Option<crate::html::NodeId>, Arc<str>)>,
    pub modules: Option<Arc<BackgroundModules>>,
    pub storage: Option<super::storage::Local>,
}

#[derive(Deserialize)]
struct Group {
    matches: Vec<String>,
    #[serde(default)]
    exclude_matches: Vec<String>,
    #[serde(default)]
    include_globs: Vec<String>,
    #[serde(default)]
    exclude_globs: Vec<String>,
    #[serde(default)]
    css: Vec<String>,
    css_origin: Option<String>,
    #[serde(default)]
    js: Vec<String>,
    run_at: Option<RunAt>,
    world: Option<String>,
}

pub(super) fn background_scripts(
    package: &mut Package,
    manifest: &Value,
    remaining: &mut u64,
) -> Vec<(Option<crate::html::NodeId>, Arc<str>)> {
    let background = &manifest["background"];
    if background["type"].as_str() == Some("module") {
        return Vec::new();
    }
    let scripts = if let Some(scripts) = background["scripts"].as_array() {
        scripts.iter().collect::<Vec<_>>()
    } else if background["service_worker"].is_string() {
        vec![&background["service_worker"]]
    } else if let Some(page) = background["page"].as_str() {
        let Ok(html) = package.read(page, *remaining) else {
            return Vec::new();
        };
        *remaining = remaining.saturating_sub(html.len() as u64);
        let document = crate::html::parse(&html);
        let mut scripts = Vec::new();
        for (id, node) in document.walk(crate::html::Document::ROOT) {
            if node.namespace() != Some(crate::html::Namespace::Html)
                || node.name() != Some("script")
            {
                continue;
            }
            if node
                .attribute("type")
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("module"))
            {
                continue;
            }
            match node.attribute("src") {
                Some(src) => {
                    let name = src.trim();
                    if !name.is_empty() {
                        let Ok(source) = package.read(name, *remaining) else {
                            continue;
                        };
                        *remaining = remaining.saturating_sub(source.len() as u64);
                        scripts.push((Some(id), Arc::from(source)));
                    }
                }
                None => {
                    let source = document.text_content(id);
                    if !source.trim().is_empty() {
                        *remaining = remaining.saturating_sub(source.len() as u64);
                        scripts.push((Some(id), Arc::from(source)));
                    }
                }
            }
        }
        return scripts;
    } else {
        return Vec::new();
    };
    scripts
        .iter()
        .take(64)
        .filter_map(|script| {
            if *remaining == 0 {
                return None;
            }
            let name = script.as_str()?.trim_start_matches('/');
            let source = package.read(name, *remaining).ok()?;
            *remaining -= source.len() as u64;
            Some((None, Arc::from(source)))
        })
        .collect()
}

pub(super) fn background_modules(
    package: &mut Package,
    manifest: &Value,
    remaining: &mut u64,
) -> Option<Arc<BackgroundModules>> {
    let background = &manifest["background"];
    let mut entries = Vec::new();
    let mut page_html = None;
    if let Some(page) = background["page"].as_str() {
        let html = package.read(page, 1024 * 1024).ok()?;
        let document = crate::html::parse(&html);
        page_html = Some(html);
        let mut inline = 0;
        for (id, node) in document.walk(crate::html::Document::ROOT) {
            if node.namespace() != Some(crate::html::Namespace::Html)
                || node.name() != Some("script")
                || !node
                    .attribute("type")
                    .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("module"))
            {
                continue;
            }
            if let Some(src) = node.attribute("src") {
                let name = src.trim().trim_start_matches('/').to_owned();
                let source = package.read(&name, *remaining).ok()?;
                *remaining = remaining.saturating_sub(source.len() as u64);
                entries.push((name, Arc::from(source)));
            } else {
                let source = document.text_content(id);
                let name = format!("__inline_{inline}.js");
                inline += 1;
                *remaining = remaining.saturating_sub(source.len() as u64);
                entries.push((name, Arc::from(source)));
            }
        }
    } else if background["type"].as_str() == Some("module")
        && let Some(worker) = background["service_worker"].as_str()
    {
        let name = worker.trim().trim_start_matches('/').to_owned();
        let source = package.read(&name, *remaining).ok()?;
        *remaining = remaining.saturating_sub(source.len() as u64);
        entries.push((name, Arc::from(source)));
    }
    if entries.is_empty() {
        return page_html.map(|html| {
            Arc::new(BackgroundModules {
                page_html: Some(html),
                ..Default::default()
            })
        });
    }
    let mut files = HashMap::new();
    for name in package.js_files() {
        if *remaining == 0 {
            break;
        }
        let Ok(source) = package.read(&name, *remaining) else {
            continue;
        };
        *remaining = remaining.saturating_sub(source.len() as u64);
        files.insert(name, Arc::from(source));
    }
    // Entry scripts, including inline modules with a synthetic URL, must
    // remain addressable even when they are not separate archive members.
    files.extend(entries.iter().cloned());
    Some(Arc::new(BackgroundModules {
        files: Arc::new(files),
        entries,
        page_html,
    }))
}

pub(super) fn load(
    package: &mut Package,
    manifest: &Value,
    remaining: &mut u64,
) -> Vec<StyleGroup> {
    let Some(groups) = manifest["content_scripts"].as_array() else {
        return Vec::new();
    };
    groups
        .iter()
        .take(128)
        .filter_map(|value| {
            let group = serde_json::from_value::<Group>(value.clone()).ok()?;
            let include = group
                .matches
                .iter()
                .map(|pattern| MatchPattern::parse(pattern))
                .collect::<Option<Vec<_>>>()?;
            let exclude = group
                .exclude_matches
                .iter()
                .map(|pattern| MatchPattern::parse(pattern))
                .collect::<Option<Vec<_>>>()?;
            let include_globs = group
                .include_globs
                .iter()
                .map(|pattern| glob(pattern, true))
                .collect::<Option<Vec<_>>>()?;
            let exclude_globs = group
                .exclude_globs
                .iter()
                .map(|pattern| glob(pattern, true))
                .collect::<Option<Vec<_>>>()?;
            if include.is_empty() {
                return None;
            }
            let mut sheets = Vec::new();
            let author_css = group
                .css_origin
                .as_deref()
                .is_none_or(|origin| origin.eq_ignore_ascii_case("author"));
            for css in group.css.iter().filter(|_| author_css).take(64) {
                if *remaining == 0 {
                    break;
                }
                let Ok(source) =
                    package.read(css.trim_start_matches('/'), (*remaining).min(512 * 1024))
                else {
                    continue;
                };
                *remaining -= source.len() as u64;
                if let Ok(sheet) = parse_isolated_stylesheet(&source) {
                    sheets.push(Arc::new(sheet));
                }
            }
            let isolated = group
                .world
                .as_deref()
                .is_none_or(|world| world == "ISOLATED");
            let mut scripts = Vec::new();
            for js in group.js.iter().filter(|_| isolated).take(64) {
                if *remaining == 0 {
                    break;
                }
                let Ok(source) =
                    package.read(js.trim_start_matches('/'), (*remaining).min(1024 * 1024))
                else {
                    continue;
                };
                *remaining -= source.len() as u64;
                if !source.is_empty() {
                    scripts.push(Arc::from(source));
                }
            }
            (!sheets.is_empty() || !scripts.is_empty()).then_some(StyleGroup {
                include,
                exclude,
                include_globs,
                exclude_globs,
                sheets,
                scripts,
                when: group.run_at.unwrap_or_default(),
            })
        })
        .collect()
}

impl StyleGroup {
    pub fn matches(&self, url: &Url) -> bool {
        let full = &url[..Position::AfterQuery];
        self.include.iter().any(|pattern| pattern.matches(url))
            && !self.exclude.iter().any(|pattern| pattern.matches(url))
            && (self.include_globs.is_empty()
                || self.include_globs.iter().any(|glob| glob.is_match(full)))
            && !self.exclude_globs.iter().any(|glob| glob.is_match(full))
    }

    pub fn sheets(&self) -> impl Iterator<Item = Arc<Stylesheet>> + '_ {
        self.sheets.iter().cloned()
    }

    pub fn scripts(&self) -> impl Iterator<Item = (RunAt, Arc<str>)> + '_ {
        self.scripts
            .iter()
            .cloned()
            .map(|script| (self.when, script))
    }
}

#[derive(Clone)]
pub(crate) struct MatchPattern {
    scheme: Option<String>,
    host: Option<String>,
    subdomains: bool,
    path: Regex,
}

impl MatchPattern {
    pub(crate) fn parse(pattern: &str) -> Option<Self> {
        if pattern == "<all_urls>" {
            return Some(Self {
                scheme: None,
                host: None,
                subdomains: true,
                path: glob("*", false)?,
            });
        }
        let (scheme, tail) = pattern.split_once("://")?;
        if !matches!(
            scheme,
            "*" | "http" | "https" | "file" | "ftp" | "ws" | "wss" | "data"
        ) {
            return None;
        }
        let at = tail.find('/')?;
        let (host, path) = tail.split_at(at);
        let (host, subdomains) = if host == "*" {
            (None, true)
        } else {
            let suffix = host.strip_prefix("*.");
            let host = suffix.unwrap_or(host);
            if host.is_empty() && scheme == "file" {
                (None, false)
            } else {
                (
                    Some(url::Host::parse(host).ok()?.to_string()),
                    suffix.is_some(),
                )
            }
        };
        Some(Self {
            scheme: (scheme != "*").then(|| scheme.to_owned()),
            host,
            subdomains,
            path: glob(path, false)?,
        })
    }

    pub(crate) fn matches_host(&self, url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https")
            && self
                .scheme
                .as_deref()
                .is_none_or(|scheme| url.scheme() == scheme)
            && url.host_str().is_some_and(|host| {
                self.host.as_deref().is_none_or(|pattern| {
                    host == pattern
                        || (self.subdomains
                            && host
                                .strip_suffix(pattern)
                                .is_some_and(|prefix| prefix.ends_with('.')))
                })
            })
    }

    pub(crate) fn matches(&self, url: &Url) -> bool {
        self.matches_host(url)
            && self
                .path
                .is_match(&url[Position::BeforePath..Position::AfterQuery])
    }
}

fn glob(pattern: &str, questions: bool) -> Option<Regex> {
    if pattern.len() > 2048 {
        return None;
    }
    let mut source = String::from(r"\A");
    for (index, literal) in pattern.split('*').enumerate() {
        if index != 0 {
            source.push_str(".*");
        }
        let literal = regex::escape(literal);
        if questions {
            source.push_str(&literal.replace(r"\?", "."));
        } else {
            source.push_str(&literal);
        }
    }
    source.push_str(r"\z");
    Regex::new(&source).ok()
}
