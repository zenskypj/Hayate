use std::sync::Arc;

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
    pub storage: Option<super::storage::Local>,
}

pub(super) struct ExtensionContent {
    pub id: Arc<str>,
    pub manifest: Arc<str>,
    pub groups: Vec<StyleGroup>,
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

pub(super) struct MatchPattern {
    scheme: Option<String>,
    host: Option<String>,
    subdomains: bool,
    path: Regex,
}

impl MatchPattern {
    pub fn parse(pattern: &str) -> Option<Self> {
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

    pub fn matches_host(&self, url: &Url) -> bool {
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

    fn matches(&self, url: &Url) -> bool {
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
