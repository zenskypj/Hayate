//! Third-party social resource policy and script-free X post previews.

use std::collections::HashSet;

use serde::Deserialize;
use url::Url;

use super::{Kind, Load, internal::escape_markup};
use crate::{
    html::{Document, NodeId, forms},
    js::ScriptPage,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    X,
    Meta,
    Bluesky,
    Instagram,
    Pixiv,
    Reddit,
    Threads,
    TikTok,
}

fn provider(url: &Url) -> Option<Provider> {
    let host = url.host_str()?;
    let matches = |suffix: &str| {
        host == suffix
            || host
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.ends_with('.'))
    };
    [
        (Provider::X, &["x.com", "twitter.com", "twimg.com"][..]),
        (
            Provider::Meta,
            &["facebook.com", "facebook.net", "fbcdn.net"],
        ),
        (Provider::Instagram, &["instagram.com", "cdninstagram.com"]),
        (Provider::Threads, &["threads.net", "threads.com"]),
        (Provider::Bluesky, &["bsky.app", "bsky.social"]),
        (Provider::Pixiv, &["pixiv.net", "pximg.net"]),
        (
            Provider::Reddit,
            &[
                "reddit.com",
                "redditmedia.com",
                "redditstatic.com",
                "redd.it",
            ],
        ),
        (
            Provider::TikTok,
            &["tiktok.com", "tiktokcdn.com", "tiktokv.com"],
        ),
    ]
    .into_iter()
    .find_map(|(provider, domains)| {
        domains
            .iter()
            .any(|domain| matches(domain))
            .then_some(provider)
    })
}

pub(super) fn permitted(allow: bool, source: &Url, target: &Url) -> bool {
    allow || provider(target).is_none_or(|target| provider(source) == Some(target))
}

fn x_post(url: &Url) -> Option<&str> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(
            url.host_str(),
            Some("twitter.com" | "www.twitter.com" | "x.com" | "www.x.com" | "mobile.twitter.com")
        )
    {
        return None;
    }
    let parts = url.path_segments()?.collect::<Vec<_>>();
    let id = match parts.as_slice() {
        [_, "status", id, ..] | ["i", "web", "status", id, ..] => *id,
        _ => return None,
    };
    (!id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}

#[derive(Deserialize)]
struct Post {
    id_str: String,
    text: String,
    created_at: Option<String>,
    user: Author,
    #[serde(default, rename = "mediaDetails")]
    media: Vec<Media>,
}

#[derive(Deserialize)]
struct Author {
    name: String,
    screen_name: String,
}

#[derive(Deserialize)]
struct Media {
    media_url_https: String,
}

// X's public embedded-post client derives this request parameter from the post ID.
fn syndication_token(id: &str) -> Option<String> {
    let value = id.parse::<f64>().ok()? / 1e15 * std::f64::consts::PI;
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut integer = value.trunc() as u64;
    let mut fraction = value.fract();
    let mut tolerance = (value.next_up() - value) / 2.0;
    let mut fractional_digits = Vec::new();
    while fraction > 0.0 && fractional_digits.len() < 16 {
        fraction *= 36.0;
        tolerance *= 36.0;
        let digit = (fraction as usize).min(35);
        fractional_digits.push(digit);
        fraction -= digit as f64;
        if (fraction > 0.5 || (fraction == 0.5 && digit % 2 != 0)) && fraction + tolerance > 1.0 {
            while fractional_digits.last() == Some(&35) {
                fractional_digits.pop();
            }
            if let Some(last) = fractional_digits.last_mut() {
                *last += 1;
            } else {
                integer += 1;
            }
            break;
        }
        if fraction < tolerance {
            break;
        }
    }
    let mut integer_digits = Vec::new();
    while integer > 0 {
        integer_digits.push((integer % 36) as usize);
        integer /= 36;
    }
    let token: String = integer_digits
        .into_iter()
        .rev()
        .chain(fractional_digits)
        .filter(|&digit| digit != 0)
        .map(|digit| char::from(digits[digit]))
        .collect();
    (!token.is_empty()).then_some(token)
}

pub(super) fn frame_preview(loading: &mut Load<'_>, url: &Url) -> Option<String> {
    if !loading.preferences.social_embeds
        || !matches!(
            url.host_str(),
            Some("platform.twitter.com" | "platform.x.com")
        )
        || url.path() != "/embed/Tweet.html"
    {
        return None;
    }
    let id = url.query_pairs().find(|(key, _)| key == "id")?.1;
    let post = Url::parse(&format!("https://x.com/i/web/status/{id}")).ok()?;
    let preview = post_preview(loading, &post)?;
    Some(crate::ui_format!(
        r#"<!doctype html><meta charset="utf-8"><title>X の投稿</title>
      <body style="font:16px system-ui;color:#17232e;background:white;overflow-wrap:anywhere"><article>{preview}</article></body>"#,
        r#"<!doctype html><meta charset="utf-8"><title>Post on X</title>
      <body style="font:16px system-ui;color:#17232e;background:white;overflow-wrap:anywhere"><article>{preview}</article></body>"#
    ))
}

fn post_preview(loading: &mut Load<'_>, post: &Url) -> Option<String> {
    let id = x_post(post)?;
    if let Some(token) = syndication_token(id) {
        let mut endpoint = Url::parse("https://cdn.syndication.twimg.com/tweet-result").ok()?;
        endpoint
            .query_pairs_mut()
            .append_pair("id", id)
            .append_pair("token", &token);
        if let Ok(response) = loading.fetch(endpoint, Kind::Manifest, true)
            && response.status == 200
            && response.data.len() <= 512 * 1024
            && let Ok(data) = serde_json::from_slice::<Post>(&response.data)
            && data.id_str == id
        {
            let media = data.media.iter().take(4).filter_map(|media| {
                let url = Url::parse(&media.media_url_https).ok()?;
                (url.scheme() == "https" && url.host_str() == Some("pbs.twimg.com")
                    && url.path().starts_with("/media/")).then_some(url)
            }).map(|url| format!("<img src=\"{}\" alt=\"\" style=\"display:block;max-width:100%;height:auto;margin:8px 0\">", escape_markup(url.as_str())))
            .collect::<String>();
            let date = data
                .created_at
                .as_deref()
                .and_then(|value| value.get(..10))
                .unwrap_or("");
            return Some(format!(
                "<b>{}</b> <span>@{}</span><p style=\"white-space:pre-wrap\">{}</p>{media}{}",
                escape_markup(&data.user.name),
                escape_markup(&data.user.screen_name),
                escape_markup(&data.text),
                post_link(post, date)
            ));
        }
    }

    let mut endpoint = Url::parse("https://publish.x.com/oembed").ok()?;
    endpoint
        .query_pairs_mut()
        .append_pair("url", post.as_str())
        .append_pair("omit_script", "true");
    let response = loading.fetch(endpoint, Kind::Manifest, true).ok()?;
    if response.status != 200 || response.data.len() > 512 * 1024 {
        return None;
    }
    #[derive(Deserialize)]
    struct Embed {
        author_name: String,
        html: String,
    }
    let embed: Embed = serde_json::from_slice(&response.data).ok()?;
    let document = crate::html::parse(&embed.html);
    let quote = document
        .walk(Document::ROOT)
        .find(|(_, n)| forms::is_html(n, "blockquote"))?
        .0;
    Some(format!(
        "<b>{}</b><p style=\"white-space:pre-wrap\">{}</p>{}",
        escape_markup(&embed.author_name),
        escape_markup(&document.text_content(quote)),
        post_link(post, "")
    ))
}

fn post_link(post: &Url, date: &str) -> String {
    crate::ui_format!(
        "<a href=\"{}\">X で投稿を開く {}</a>",
        "<a href=\"{}\">Open post on X {}</a>",
        escape_markup(post.as_str()),
        escape_markup(date)
    )
}

pub(super) fn refresh(
    page: &mut ScriptPage,
    source: &Url,
    loading: &mut Load<'_>,
    attempted: &mut HashSet<(NodeId, Url)>,
) {
    if !loading.preferences.social_embeds || provider(source) == Some(Provider::X) {
        return;
    }
    let document = page.document();
    let posts = document
        .walk(Document::ROOT)
        .filter(|(_, node)| {
            forms::is_html(node, "blockquote")
                && node.attribute("class").is_some_and(|classes| {
                    classes
                        .split_ascii_whitespace()
                        .any(|class| class == "twitter-tweet")
                })
        })
        .enumerate()
        .filter_map(|(index, (node, _))| {
            let post = document.walk(node).find_map(|(_, child)| {
                if !forms::is_html(child, "a") {
                    return None;
                }
                let url = source.join(child.attribute("href")?).ok()?;
                x_post(&url)?;
                Some(url)
            })?;
            Some((index, node, post))
        })
        .take(24)
        .collect::<Vec<_>>();
    let remaining = 24usize.saturating_sub(attempted.len());
    for (index, node, post) in posts
        .into_iter()
        .filter(|(_, node, post)| !attempted.contains(&(*node, post.clone())))
        .take(remaining)
        .collect::<Vec<_>>()
    {
        if !attempted.insert((node, post.clone())) {
            continue;
        }
        let Some(html) = post_preview(loading, &post) else {
            continue;
        };
        let html = serde_json::to_string(&html).expect("serialize preview");
        let _ = page.evaluate(&format!(
            "(() => {{ const quote = document.querySelectorAll('blockquote.twitter-tweet')[{index}];
            if (!quote) return;
            quote.setAttribute('style', 'box-sizing:border-box;max-width:560px;margin:12px 0;padding:16px;border:1px solid #c6d4de;border-radius:8px;background:#fff;color:#17232e;overflow-wrap:anywhere');
            quote.innerHTML = {html};
            }})()"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn social_permission_applies_to_cross_site_embeds_and_cdn_hosts() {
        let page = Url::parse("https://example.org/article").unwrap();
        let social = Url::parse("https://platform.twitter.com/widgets.js").unwrap();
        let direct = Url::parse("https://x.com/account/status/42").unwrap();
        let image = Url::parse("https://pbs.twimg.com/media/example.jpg").unwrap();
        let unrelated = Url::parse("https://x.com.example.org/widgets.js").unwrap();
        assert!(!permitted(false, &page, &social));
        assert!(!permitted(false, &page, &image));
        assert!(permitted(true, &page, &social));
        assert!(permitted(false, &direct, &image));
        assert!(permitted(false, &page, &unrelated));
        assert_eq!(x_post(&direct), Some("42"));
        assert_eq!(x_post(&unrelated), None);
        assert_eq!(
            syndication_token("1997599996569612718").as_deref(),
            Some("4ubn8j8ijr9")
        );
    }
}
