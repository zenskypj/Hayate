//! HeSearch uses OpenSearch for GET and its first-party JSON endpoint for POST.

use serde::Deserialize;
use url::Url;

use super::{
    Response, home_url,
    internal::escape_markup,
    settings::{SearchEngine, Settings},
    submission::{Post, Submission},
};

const HOST: &str = "makingsquare.com";
const PATH: &str = "/api/search";
const JSON: &str = "application/json";

pub(crate) fn submission(settings: &Settings, query: &str) -> Option<Submission> {
    if settings.search_engine != SearchEngine::HeSearch || !settings.hesearch_post {
        return None;
    }
    let query: String = query.chars().take(2048).collect();
    let url = Url::parse("https://makingsquare.com/api/search").unwrap();
    Some(Submission {
        url,
        post: Some(Post {
            content_type: JSON.into(),
            body: serde_json::to_vec(&serde_json::json!({"q": query, "limit": 20})).ok()?,
        }),
        secure: true,
        source: home_url(),
    })
}

fn is_endpoint(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(HOST)
        && url.port().is_none()
        && url.path() == PATH
        && url.query().is_none()
}

pub(super) fn matches_post(url: &Url, post: Option<&Post>) -> bool {
    is_endpoint(url) && post.is_some_and(|post| post.content_type == JSON)
}

#[derive(Deserialize)]
struct Results {
    results: Vec<ResultItem>,
}

#[derive(Deserialize)]
struct ResultItem {
    url: String,
    title: String,
    #[serde(default)]
    snippet: Option<String>,
}

pub(super) fn results(response: &Response, settings: &Settings) -> String {
    use std::fmt::Write;
    let entries = (response.status == 200 && is_endpoint(&response.url))
        .then(|| serde_json::from_slice::<Results>(&response.data).ok())
        .flatten();
    let mut body = String::new();
    if let Some(entries) = entries {
        for item in entries.results.into_iter().take(20) {
            let Ok(url) = Url::parse(&item.url) else {
                continue;
            };
            if super::validate(url.clone()).is_err() || !matches!(url.scheme(), "http" | "https") {
                continue;
            }
            let address = escape_markup(url.as_str());
            let title = escape_markup(&item.title);
            let snippet = escape_markup(item.snippet.as_deref().unwrap_or(""));
            let _ = write!(
                body,
                r#"<article><h2><a href="{address}" rel="noreferrer">{title}</a></h2><small>{address}</small><p>{snippet}</p></article>"#
            );
        }
        if body.is_empty() {
            body.push_str(crate::ui!(
                "<p>検索結果がありません。</p>",
                "<p>No results found.</p>"
            ));
        }
    } else {
        body.push_str(crate::ui!(
            "<p>検索結果を取得できませんでした。接続を確認し、検索をやり直してください。</p>",
            "<p>Could not load results. Check your connection and try again.</p>"
        ));
    }
    let palette = super::internal::appearance_palette(settings);
    let font = settings.ui_font.css(false);
    crate::ui_format!(
        r#"<!doctype html><html lang="ja"><meta charset="utf-8"><meta name="referrer" content="no-referrer"><title>HeSearch の検索結果</title>
    <style>html{{background:{background};color:{text};font:16px/1.6 {font}}}main{{max-width:800px;margin:auto;padding:24px}}article{{border-bottom:1px solid {border};padding:12px 0;overflow-wrap:anywhere}}h2{{margin:0;font-size:19px}}p{{margin:6px 0}}a{{color:{accent}}}</style>
    <main><h1>HeSearch の検索結果</h1>{body}</main></html>"#,
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="referrer" content="no-referrer"><title>HeSearch results</title>
    <style>html{{background:{background};color:{text};font:16px/1.6 {font}}}main{{max-width:800px;margin:auto;padding:24px}}article{{border-bottom:1px solid {border};padding:12px 0;overflow-wrap:anywhere}}h2{{margin:0;font-size:19px}}p{{margin:6px 0}}a{{color:{accent}}}</style>
    <main><h1>HeSearch results</h1>{body}</main></html>"#,
        background = palette.background,
        text = palette.text,
        border = palette.border,
        accent = palette.accent
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hesearch_post_keeps_query_in_json_and_get_uses_opensearch() {
        let mut settings = Settings {
            search_engine: SearchEngine::HeSearch,
            ..Settings::default()
        };
        let term = "猫 & + 鳥";
        assert_eq!(
            settings.search_url(term).query_pairs().next().unwrap().1,
            term
        );
        assert!(submission(&settings, term).is_none());
        assert!(settings.apply_query("hesearch_method=post"));
        let request = submission(&settings, term).unwrap();
        assert_eq!(request.url.as_str(), "https://makingsquare.com/api/search");
        assert!(matches_post(&request.url, request.post.as_ref()));
        let post = request.post.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&post.body).unwrap()["q"],
            term
        );
    }
}
