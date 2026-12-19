//! Preserve current and pinned tabs, even if a duplicate precedes them.
use super::*;
use std::collections::HashSet;
fn duplicates(pages: &[(&str, bool)], active: usize) -> Vec<usize> {
    let protected = |i: usize| i == active || pages[i].1;
    let mut kept: HashSet<_> = pages
        .iter()
        .enumerate()
        .filter(|(i, _)| protected(*i))
        .map(|(_, p)| p.0)
        .collect();
    pages
        .iter()
        .enumerate()
        .filter_map(|(i, &(url, _))| {
            (!protected(i)
                && (url.starts_with("https://") || url.starts_with("http://"))
                && !kept.insert(url))
            .then_some(i)
        })
        .collect()
}

pub(super) fn targets(tabs: &[Tab], active: usize, kind: Intent) -> Vec<usize> {
    match kind {
        KeepPinned => tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (i != active && !t.organization.pinned).then_some(i))
            .collect(),
        Dedup => duplicates(
            &tabs
                .iter()
                .map(|t| (t.committed.as_str(), t.organization.pinned))
                .collect::<Vec<_>>(),
            active,
        ),
        _ => vec![],
    }
}
pub(super) fn host(tab: &Tab) -> Option<String> {
    url::Url::parse(&tab.committed)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .and_then(|u| u.host_str().map(str::to_owned))
}

#[test]
fn never_remove_last_or_protected_copies() {
    let pages = [
        ("https://a", false),
        ("https://b", false),
        ("https://a", true),
        ("https://b", false),
        ("https://b", true),
        ("https://c", false),
        ("https://c", false),
        ("about:blank", false),
        ("about:blank", false),
        ("https://c#a", false),
    ];
    assert_eq!(duplicates(&pages, 3), vec![0, 1, 6]);
    assert_eq!(duplicates(&pages, 0), vec![1, 3, 6]);
}
