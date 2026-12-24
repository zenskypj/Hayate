//! HTTPS-only navigation policy. An HTTP exception requires a fresh token
//! from the browser-generated warning page; there is no silent downgrade.
use super::Page;
use crate::hash::HashSet;
use std::sync::Mutex;
use url::{Host, Url};

#[derive(Default)]
pub(super) struct Policy {
    exceptions: Mutex<HashSet<String>>,
    pending: Mutex<Option<(String, Url)>>,
}

pub(super) fn local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => {
            name.eq_ignore_ascii_case("localhost") || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        None => false,
    }
}

pub(super) fn internal(url: &Url) -> bool {
    url.scheme() == "hayate"
        && matches!(url.path(), "https-warning" | "https-continue" | "tls-error")
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Policy {
    pub(super) fn upgrade(&self, url: &mut Url, enabled: bool) -> Option<Url> {
        if !enabled || url.scheme() != "http" || local(url) {
            return None;
        }
        if self
            .exceptions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&url.origin().ascii_serialization())
        {
            return None;
        }
        let original = url.clone();
        url.set_scheme("https").ok()?;
        Some(original)
    }

    pub(super) fn continue_url(&self, url: &Url, source: Option<&Url>) -> Option<Url> {
        if url.scheme() != "hayate" || url.path() != "https-continue" {
            return None;
        }
        let token = url
            .query_pairs()
            .find_map(|(name, value)| (name == "token").then(|| value.into_owned()))?;
        let source = source?;
        if source.scheme() != "hayate"
            || source.path() != "https-warning"
            || source.query() != Some(&format!("token={token}"))
        {
            return None;
        }
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending
            .as_ref()
            .is_none_or(|(expected, _)| *expected != token)
        {
            return None;
        }
        let (_, target) = pending.take()?;
        self.exceptions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(target.origin().ascii_serialization());
        Some(target)
    }

    pub(super) fn warning(&self, target: Url, detail: &str) -> Result<Page, super::LoadError> {
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| super::LoadError::Budget)?;
        let token = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        *self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((token.clone(), target.clone()));
        let markup = crate::ui_format!(
            r#"<!doctype html><html lang="ja"><meta charset="utf-8"><title>安全な接続を確認できません</title>
            <style>body{{font:18px sans-serif;max-width:750px;margin:60px auto;padding:24px}}a{{display:inline-block;padding:16px}}</style>
            <h1>安全な接続を確認できません</h1><p>{}</p><p>HTTPS のみモードで接続できませんでした。HTTP では入力した情報を第三者が読み取る可能性があります。</p>
            <p>{}</p><a href="hayate:home">戻る</a><a href="hayate:https-continue?token={token}">このサイトに HTTP で続行する</a>
            <p>この許可は現在のタブのセッションだけで有効です。フォームの POST 内容は再送信しません。</p></html>"#,
            r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Unable to verify a secure connection</title>
            <style>body{{font:18px sans-serif;max-width:750px;margin:60px auto;padding:24px}}a{{display:inline-block;padding:16px}}</style>
            <h1>Unable to verify a secure connection</h1><p>{}</p><p>HTTPS-only mode could not connect. Others may be able to read information you enter over HTTP.</p>
            <p>{}</p><a href="hayate:home">Back</a><a href="hayate:https-continue?token={token}">Continue to this site over HTTP</a>
            <p>Applies only to this tab for this session. Form data sent by POST will not be resubmitted.</p></html>"#,
            escape(target.as_str()),
            escape(detail)
        );
        Ok(Page::internal(
            Url::parse(&format!("hayate:https-warning?token={token}")).unwrap(),
            markup,
        ))
    }
}

pub(super) fn tls_error(target: &Url, detail: &str) -> Page {
    Page::internal(
        Url::parse("hayate:tls-error").unwrap(),
        crate::ui_format!(
            "<!doctype html><html lang=ja><meta charset=utf-8><title>TLS 接続エラー</title><h1>安全な接続を確立できません</h1><p>{}</p><p>{}</p><p>証明書の検証を省略して接続することはできません。</p><a href=\"hayate:home\">新しいタブへ</a></html>",
            "<!doctype html><html lang=en><meta charset=utf-8><title>TLS connection error</title><h1>Unable to establish a secure connection</h1><p>{}</p><p>{}</p><p>You cannot bypass certificate verification.</p><a href=\"hayate:home\">Go to a new tab</a></html>",
            escape(target.as_str()),
            escape(detail)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_http_upgrades_but_local_addresses_do_not() {
        let policy = Policy::default();
        for value in [
            "http://localhost/",
            "http://127.0.0.1/",
            "http://192.168.1.2/",
            "http://[::1]/",
        ] {
            let mut url = Url::parse(value).unwrap();
            assert!(policy.upgrade(&mut url, true).is_none());
            assert_eq!(url.scheme(), "http");
        }
        let mut url = Url::parse("http://example.test/path?q=1").unwrap();
        assert!(policy.upgrade(&mut url, true).is_some());
        assert_eq!(url.as_str(), "https://example.test/path?q=1");
    }
    #[test]
    fn warning_exception_requires_matching_source_and_single_use_token() {
        let policy = Policy::default();
        let target = Url::parse("http://example.test/").unwrap();
        let page = policy.warning(target.clone(), "offline").unwrap();
        let mut continuation = page.url().clone();
        continuation.set_path("https-continue");
        assert!(policy.continue_url(&continuation, None).is_none());
        assert!(policy.continue_url(&continuation, Some(&target)).is_none());
        assert_eq!(
            policy.continue_url(&continuation, Some(page.url())),
            Some(target.clone())
        );
        assert!(
            policy
                .continue_url(&continuation, Some(page.url()))
                .is_none()
        );
        assert!(policy.upgrade(&mut target.clone(), true).is_none());
    }

    #[test]
    fn a_new_tab_does_not_inherit_http_exceptions() {
        let network = super::super::Network::default();
        let target = Url::parse("http://example.test/").unwrap();
        let warning = network.https.warning(target.clone(), "offline").unwrap();
        let mut continuation = warning.url().clone();
        continuation.set_path("https-continue");
        assert_eq!(
            network
                .https
                .continue_url(&continuation, Some(warning.url())),
            Some(target.clone())
        );
        assert!(network.https.upgrade(&mut target.clone(), true).is_none());
        assert!(
            network
                .new_tab()
                .https
                .upgrade(&mut target.clone(), true)
                .is_some()
        );
    }
}
