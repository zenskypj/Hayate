//! Resolve public extension-store listings to package downloads.

use std::{
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use url::Url;

use super::{
    LoadError, Network,
    download::{Download, StoreSignature},
};

const AMO_HOST: &str = "addons.mozilla.org";
const CHROME_HOST: &str = "chromewebstore.google.com";
const CHROME_UPDATE_HOST: &str = "clients2.google.com";
const CHROME_VERSION: &str = "149.0.0.0";
const MAX_PACKAGE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Store {
    Firefox,
    Chrome,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Listing {
    store: Store,
    id: String,
}

fn trusted_https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn store(url: &Url) -> Option<Store> {
    if !trusted_https(url) {
        return None;
    }
    match url.host_str()? {
        AMO_HOST => Some(Store::Firefox),
        CHROME_HOST => Some(Store::Chrome),
        "chrome.google.com" if url.path().starts_with("/webstore/") => Some(Store::Chrome),
        _ => None,
    }
}

pub(super) fn user_agent(url: &Url) -> Option<&'static str> {
    store(url).map(Store::user_agent)
}

impl Store {
    fn user_agent(self) -> &'static str {
        match self {
            Self::Firefox => {
                "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0"
            }
            Self::Chrome => concat!(
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) ",
                "Chrome/149.0.0.0 Safari/537.36"
            ),
        }
    }

    fn permits(self, url: &Url) -> bool {
        if !trusted_https(url) {
            return false;
        }
        match (self, url.host_str()) {
            (Self::Firefox, Some(AMO_HOST)) => url.path().starts_with("/firefox/downloads/"),
            (Self::Firefox, Some("addons.cdn.mozilla.net")) => true,
            (Self::Chrome, Some(CHROME_UPDATE_HOST)) => {
                url.path() == "/service/update2/crx" || url.path().starts_with("/crx/blobs/")
            }
            (Self::Chrome, Some("clients2.googleusercontent.com")) => {
                url.path().starts_with("/crx/blobs/")
            }
            _ => false,
        }
    }

    fn media(self) -> &'static str {
        match self {
            Self::Firefox => "application/x-xpinstall",
            Self::Chrome => "application/x-chrome-extension",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Firefox => "xpi",
            Self::Chrome => "crx",
        }
    }
}

impl Listing {
    pub(crate) fn parse(url: &Url) -> Option<Self> {
        let store = store(url)?;
        let segments = url
            .path()
            .trim_end_matches('/')
            .strip_prefix('/')?
            .split('/')
            .collect::<Vec<_>>();
        let id = match (store, url.host_str()?, segments.as_slice()) {
            (Store::Firefox, _, ["firefox", "addon", id]) => *id,
            (Store::Firefox, _, [locale, "firefox", "addon", id])
                if !locale.is_empty()
                    && locale
                        .bytes()
                        .all(|byte| byte.is_ascii_alphabetic() || byte == b'-') =>
            {
                *id
            }
            (Store::Chrome, CHROME_HOST, ["detail", id] | ["detail", _, id]) => *id,
            (Store::Chrome, "chrome.google.com", ["webstore", "detail", _, id]) => *id,
            _ => return None,
        };
        let valid = match store {
            Store::Firefox => {
                id.len() <= 128
                    && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                    && id.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    })
            }
            Store::Chrome => id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte)),
        };
        valid.then(|| Self {
            store,
            id: id.to_owned(),
        })
    }

    /// Recognises the package URLs that store pages link to, so a click on
    /// the site's own install button can start the install flow.
    pub(crate) fn from_download_url(url: &Url) -> Option<Self> {
        if !trusted_https(url) {
            return None;
        }
        match url.host_str()? {
            AMO_HOST => {
                let segments = url
                    .path()
                    .trim_end_matches('/')
                    .strip_prefix('/')?
                    .split('/')
                    .collect::<Vec<_>>();
                let slug = match segments.as_slice() {
                    ["firefox", "downloads", "latest", slug, ..] => *slug,
                    _ => return None,
                };
                Self::parse(&Url::parse(&format!("https://{AMO_HOST}/firefox/addon/{slug}/")).ok()?)
            }
            CHROME_UPDATE_HOST if url.path() == "/service/update2/crx" => {
                let id = url.query_pairs().find_map(|(key, value)| {
                    if key != "x" {
                        return None;
                    }
                    value
                        .split('&')
                        .find_map(|pair| pair.strip_prefix("id="))
                        .map(str::to_owned)
                })?;
                Self::parse(&Url::parse(&format!("https://{CHROME_HOST}/detail/{id}")).ok()?)
            }
            _ => None,
        }
    }

    /// A package download linked from a store page: the URL may be a plain
    /// file link (`file/<id>/name.xpi`, `crx/blobs/...`) that carries no
    /// listing ID, so fall back to the page that started the download.
    pub(crate) fn for_package_download(package: &Url, referrer: Option<&Url>) -> Option<Self> {
        if let Some(listing) = Self::from_download_url(package) {
            return Some(listing);
        }
        let trusted = matches!(
            package.host_str()?,
            AMO_HOST
                | "addons.cdn.mozilla.net"
                | CHROME_UPDATE_HOST
                | "clients2.googleusercontent.com"
        );
        if !trusted {
            return None;
        }
        referrer.and_then(Self::parse)
    }

    pub(crate) fn canonical_address(&self) -> String {
        match self.store {
            Store::Firefox => format!("https://{AMO_HOST}/firefox/addon/{}/", self.id),
            Store::Chrome => format!("https://{CHROME_HOST}/detail/{}", self.id),
        }
    }

    fn download_url(&self) -> Url {
        match self.store {
            Store::Firefox => Url::parse(&format!(
                "https://{AMO_HOST}/firefox/downloads/latest/{}/latest.xpi",
                self.id,
            ))
            .expect("validated Firefox add-on slug"),
            Store::Chrome => {
                let mut url =
                    Url::parse("https://clients2.google.com/service/update2/crx").unwrap();
                url.query_pairs_mut().extend_pairs([
                    ("response", "redirect"),
                    ("prod", "chromium"),
                    ("prodversion", CHROME_VERSION),
                    ("acceptformat", "crx3"),
                    ("x", &format!("id={}&uc", self.id)),
                ]);
                url
            }
        }
    }
}

impl Network {
    fn firefox_store_id(&self, slug: &str) -> Result<String, LoadError> {
        const LIMIT: u64 = 1024 * 1024;
        let url = Url::parse(&format!("https://{AMO_HOST}/api/v5/addons/addon/{slug}/"))
            .expect("validated Firefox add-on slug");
        let invalid = || {
            LoadError::Extension(
                crate::ui!(
                    "Firefox Add-ons の拡張 ID を確認できませんでした。",
                    "Could not verify the Firefox Add-ons extension ID."
                )
                .into(),
            )
        };
        let response = self
            .agent(&url)
            .get(url.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .header("Accept", "application/json")
            .call()?;
        if response.status().as_u16() != 200 {
            return Err(invalid());
        }
        let mut data = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|error| LoadError::Extension(error.to_string()))?;
        if data.len() as u64 > LIMIT {
            return Err(invalid());
        }
        let metadata: serde_json::Value = serde_json::from_slice(&data).map_err(|_| invalid())?;
        if !metadata["slug"]
            .as_str()
            .is_some_and(|actual| actual.eq_ignore_ascii_case(slug))
        {
            return Err(invalid());
        }
        metadata["guid"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 255 && !id.chars().any(char::is_control))
            .map(str::to_owned)
            .ok_or_else(invalid)
    }

    pub(crate) fn prepare_extension(
        &self,
        listing: Listing,
        cancel: &AtomicBool,
    ) -> Result<Download, LoadError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(LoadError::Cancelled);
        }
        let signature = match listing.store {
            Store::Chrome => StoreSignature::Chrome(listing.id.clone()),
            Store::Firefox => StoreSignature::Firefox(self.firefox_store_id(&listing.id)?),
        };
        let mut url = listing.download_url();
        for _ in 0..6 {
            if cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
            if !listing.store.permits(&url) {
                return Err(LoadError::Redirect);
            }
            let response = self
                .agent(&url)
                .get(url.as_str())
                .config()
                .timeout_global(Some(Duration::from_secs(15 * 60)))
                .timeout_recv_response(Some(Duration::from_secs(10)))
                .timeout_per_read(Some(Duration::from_secs(10)))
                .build()
                .header("User-Agent", listing.store.user_agent())
                .header("Accept", listing.store.media())
                .call()?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get("Location")
                    .and_then(|value| value.to_str().ok())
                    .ok_or(LoadError::Redirect)?;
                url = url.join(location).map_err(|_| LoadError::Redirect)?;
                continue;
            }
            let status = response.status().as_u16();
            if status != 200 {
                return Err(LoadError::Extension(crate::ui_format!(
                    "ストアから拡張機能を取得できませんでした (HTTP {status})。",
                    "Could not download the extension (HTTP {status})."
                )));
            }
            let media = response
                .headers()
                .get("Content-Type")
                .and_then(|value| value.to_str().ok())
                .map(|value| value.split(';').next().unwrap_or_default().trim())
                .unwrap_or_default();
            if !media.eq_ignore_ascii_case(listing.store.media()) {
                return Err(LoadError::Extension(
                    crate::ui!(
                        "ストアが拡張機能パッケージを返しませんでした。",
                        "The store did not return an extension package."
                    )
                    .into(),
                ));
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
            let name = format!("{}.{}", listing.id, listing.store.suffix());
            let download = Download::new(name, response.into_body()).with_limit(MAX_PACKAGE);
            return Ok(download.with_store_signature(signature));
        }
        Err(LoadError::Redirect)
    }

    pub fn prepare_extension_install(
        &self,
        url: &Url,
        registry: &mut crate::extensions::registry::Registry,
        cancel: &AtomicBool,
    ) -> Result<crate::extensions::registry::PreparedInstall, Box<dyn std::error::Error>> {
        let listing = Listing::parse(url).ok_or_else(listing_required)?;
        self.prepare_listing_install(listing, registry, cancel)
    }

    pub(crate) fn prepare_listing_install(
        &self,
        listing: Listing,
        registry: &mut crate::extensions::registry::Registry,
        cancel: &AtomicBool,
    ) -> Result<crate::extensions::registry::PreparedInstall, Box<dyn std::error::Error>> {
        let source = listing.canonical_address();
        let download = self.prepare_extension(listing, cancel)?;
        let (package, signature) = download.receive(registry.directory(), cancel, |_| {})?;
        let signature = signature.expect("store downloads always require verification");
        let (store, id) = match signature {
            StoreSignature::Chrome(id) => ("chrome", id),
            StoreSignature::Firefox(id) => ("firefox", id),
        };
        registry.prepare_verified(store, &id, &source, package, cancel)
    }

    pub fn download_extension(
        &self,
        url: &Url,
        path: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let listing = Listing::parse(url).ok_or_else(listing_required)?;
        self.prepare_extension(listing, cancel)?
            .save(path, false, cancel, |_| {})?;
        Ok(())
    }
}

fn listing_required() -> LoadError {
    LoadError::Extension(
        crate::ui!(
            "Firefox Add-ons または Chrome Web Store の拡張機能の詳細 URL を指定してください。",
            "Enter a Firefox Add-ons or Chrome Web Store listing URL."
        )
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_store_listings_without_forwarding_page_query_or_accepting_other_hosts() {
        let firefox =
            Url::parse("https://addons.mozilla.org/ja/firefox/addon/ublock-origin/?src=search")
                .unwrap();
        let listing = Listing::parse(&firefox).unwrap();
        assert_eq!(
            listing.download_url().as_str(),
            "https://addons.mozilla.org/firefox/downloads/latest/ublock-origin/latest.xpi"
        );
        assert!(user_agent(&firefox).unwrap().contains("Firefox/"));
        let chrome = Url::parse("https://chromewebstore.google.com/detail/ublock-origin-lite/ddkjiahejlhfcafbddmgiahcphecmpfh?hl=ja").unwrap();
        let listing = Listing::parse(&chrome).unwrap();
        let download = listing.download_url();
        assert!(listing.store.permits(&download));
        assert!(download.query_pairs().any(|(key, value)| key == "x" && value == "id=ddkjiahejlhfcafbddmgiahcphecmpfh&uc"));
        assert!(user_agent(&chrome).unwrap().contains("Chrome/"));
        for untrusted in [
            "http://addons.mozilla.org/firefox/addon/ublock-origin/",
            "https://addons.mozilla.org.example.com/firefox/addon/ublock-origin/",
            "https://addons.mozilla.org:444/firefox/addon/ublock-origin/",
            "https://addons.mozilla.org/firefox/addon/bad%2Fslug/",
            "https://chromewebstore.google.com/detail/name/not-an-id",
        ] {
            let url = Url::parse(untrusted).unwrap();
            assert!(Listing::parse(&url).is_none(), "{url}");
        }
        let wrong_redirect =
            Url::parse("https://googleusercontent.example.org/crx/blobs/file.crx").unwrap();
        assert!(!listing.store.permits(&wrong_redirect));
    }

    #[test]
    fn store_package_download_urls_resolve_to_listings() {
        let amo = Url::parse(
            "https://addons.mozilla.org/firefox/downloads/latest/ublock-origin/latest.xpi",
        )
        .unwrap();
        assert_eq!(
            Listing::from_download_url(&amo).map(|listing| listing.canonical_address()),
            Some("https://addons.mozilla.org/firefox/addon/ublock-origin/".into())
        );
        let id = "a".repeat(32);
        let chrome = Url::parse(&format!(
            "https://clients2.google.com/service/update2/crx?response=redirect&x=id%3D{id}%26uc"
        ))
        .unwrap();
        assert_eq!(
            Listing::from_download_url(&chrome).map(|listing| listing.canonical_address()),
            Some(format!("https://chromewebstore.google.com/detail/{id}"))
        );
        for rejected in [
            "https://addons.mozilla.org/firefox/downloads/file/123/addon.xpi",
            "https://clients2.googleusercontent.com/crx/blobs/abc",
            "https://example.com/addon.xpi",
            "http://addons.mozilla.org/firefox/downloads/latest/ublock-origin/latest.xpi",
        ] {
            assert!(
                Listing::from_download_url(&Url::parse(rejected).unwrap()).is_none(),
                "{rejected}"
            );
        }
    }

    #[test]
    fn package_downloads_fall_back_to_the_store_page() {
        let referrer =
            Url::parse("https://addons.mozilla.org/firefox/addon/ublock-origin/").unwrap();
        let file = Url::parse(
            "https://addons.mozilla.org/firefox/downloads/file/4500000/ublock_origin-1.60.xpi",
        )
        .unwrap();
        assert_eq!(
            Listing::for_package_download(&file, Some(&referrer))
                .map(|listing| listing.canonical_address()),
            Some("https://addons.mozilla.org/firefox/addon/ublock-origin/".into())
        );
        let store =
            Url::parse("https://chromewebstore.google.com/detail/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .unwrap();
        let blob =
            Url::parse("https://clients2.googleusercontent.com/crx/blobs/abc/extension_1_2.crx")
                .unwrap();
        assert_eq!(
            Listing::for_package_download(&blob, Some(&store))
                .map(|listing| listing.canonical_address()),
            Some(store.as_str().trim_end_matches('/').to_owned())
        );
        let other = Url::parse("https://example.com/addon.xpi").unwrap();
        assert!(Listing::for_package_download(&other, Some(&referrer)).is_none());
    }
}
