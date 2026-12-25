//! Page loading and the document owned by a browsing context.
pub(crate) mod rtc_audio_io;

mod apps;
#[cfg(any(target_os = "linux", windows))]
mod audio_g711;
mod cache;
pub(crate) mod cookies;
pub(crate) mod download;
mod embed_policy;
mod encoding;
pub(crate) mod fetch;
mod flight;
pub(crate) mod frame_sandbox;
mod frames;
pub(crate) mod hesearch;
mod https;
mod images;
pub(crate) use images::picture_sources;
mod inline_frames;
mod internal;
mod interruptible;
pub(crate) mod svg_use;
pub(crate) use internal::escape_markup;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod clear_key;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod file_video;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod hls;
pub(crate) mod media_captions;
#[cfg(any(
    target_os = "android",
    windows,
    all(target_os = "linux", target_arch = "x86_64")
))]
mod media_file;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod media_source;
mod paint_resources;
pub(crate) mod permissions;
mod referrer;
#[cfg(any(target_os = "linux", windows))]
pub(crate) mod rtc;
#[cfg(any(target_os = "linux", windows))]
mod rtc_audio;
#[cfg(any(target_os = "linux", windows))]
pub(crate) mod rtc_document;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod rtc_linux_codec;
#[cfg(any(target_os = "linux", windows))]
mod rtc_managed;
#[cfg(any(target_os = "linux", windows))]
mod rtc_network;
#[cfg(any(target_os = "linux", windows))]
mod rtc_relay_runtime;
#[cfg(any(target_os = "linux", windows))]
mod rtc_tracks;
#[cfg(any(target_os = "linux", windows))]
mod rtc_video;
#[cfg(any(target_os = "linux", windows))]
pub(crate) mod rtc_wire;
pub(crate) mod script_policy;
pub mod settings;
mod social_embeds;
pub(crate) mod storage;
pub(crate) mod store;
mod stylesheets;
pub(crate) mod submission;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod video_decode;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod video_service;
mod web_fonts;

/// Connect a standalone CLI probe to the media service in its private temp directory.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn start_probe_media(directory: &tempfile::TempDir) -> std::io::Result<()> {
    video_service::start_probe_service(directory.path().to_path_buf())
}

pub(crate) use frames::FrameNavigation;
pub use submission::Submission;

use crate::hash::{HashMap, HashSet};
use std::{
    error::Error,
    fmt,
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use cookies::{CookieJar, DocumentCookies, Site};
use encoding::Media;
pub(crate) use encoding::{decode_mime_text, document_url, set_document_query};
use encoding_rs::{Encoding, UTF_8};
use script_policy::{ScriptAttributes, ScriptDigests, ScriptPolicy};
use settings::{Settings, Theme};
use url::{Host, Url};

use crate::{
    extensions::network_rules::{Decision, Kind as RuleKind, ProfileRules, Rules},
    html::{Document, Namespace, NodeId},
    js::{Limits, ParserResources, ScriptPage},
    resources::{RasterImage, Resources, StylesheetResource},
};

pub(crate) const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Hayate/",
    env!("CARGO_PKG_VERSION")
);

const HOME: &str = "hayate:home";
const SETTINGS_PAGE: &str = "settings";
const LICENSES_PAGE: &str = "licenses";
const EXTENSIONS_PAGE: &str = "extensions";

#[derive(Debug)]
pub enum LoadError {
    InvalidAddress,
    UnsupportedScheme,
    UnsupportedMedia(String),
    InvalidXhtml(String),
    Network(ureq::Error),
    HttpsOnly(Url, String),
    Redirect,
    UnsupportedForm,
    Extension(String),
    MixedContent,
    BlockedFrame,
    #[cfg(any(
        target_os = "android",
        windows,
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    BlockedMedia,
    BlockedByExtension,
    BlockedScript,
    Budget,
    Cancelled,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAddress => f.write_str(crate::ui!("URL が無効です。", "Invalid URL.")),
            Self::UnsupportedScheme => f.write_str(crate::ui!(
                "HTTP と HTTPS の URL を入力してください。",
                "Enter an HTTP or HTTPS URL."
            )),
            Self::UnsupportedMedia(media) => crate::ui_write!(
                f,
                "この形式は表示できません。{media}",
                "Unsupported format: {media}"
            ),
            Self::InvalidXhtml(message) | Self::Extension(message) => f.write_str(message),
            Self::Network(error) => crate::ui_write!(
                f,
                "接続に失敗しました。{error}",
                "Connection failed: {error}"
            ),
            Self::HttpsOnly(_, error) => crate::ui_write!(
                f,
                "HTTPS で接続できません。{error}",
                "HTTPS connection failed: {error}"
            ),
            Self::Redirect => f.write_str(crate::ui!(
                "リダイレクトに失敗しました。",
                "Redirect failed."
            )),
            Self::UnsupportedForm => f.write_str(crate::ui!(
                "このフォームの形式または送信先には対応していません。",
                "Unsupported form format or destination."
            )),
            Self::MixedContent => f.write_str(crate::ui!(
                "HTTPS ページから安全でないリソースへの接続が要求されました。",
                "An HTTPS page requested an insecure resource."
            )),
            Self::BlockedFrame => f.write_str(crate::ui!(
                "このページはフレーム内に表示できません。",
                "This page cannot be displayed in a frame."
            )),
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            Self::BlockedMedia => f.write_str(crate::ui!(
                "ページのポリシーによって動画がブロックされました。",
                "Page policy blocked the video."
            )),
            Self::BlockedByExtension => f.write_str(crate::ui!(
                "拡張機能がこの接続をブロックしました。",
                "An extension blocked this connection."
            )),
            Self::BlockedScript => f.write_str(crate::ui!(
                "スクリプトの読み込みがセキュリティポリシーで拒否されました。",
                "Security policy blocked the script."
            )),
            Self::Budget => f.write_str(crate::ui!(
                "読み込みの時間またはサイズが上限に達しました。",
                "Load time or size limit reached."
            )),
            Self::Cancelled => {
                f.write_str(crate::ui!("読み込みを停止しました。", "Loading stopped."))
            }
        }
    }
}

impl Error for LoadError {}

impl LoadError {
    // Transport messages and parser errors can include credentials or page content.
    pub(crate) fn diagnostic(&self) -> String {
        match self {
            Self::Network(ureq::Error::Io(e)) => {
                format!("IO {:?} os={:?}", e.kind(), e.raw_os_error())
            }
            Self::Network(ureq::Error::Timeout(stage)) => format!("timeout {stage:?}"),
            Self::Network(ureq::Error::HostNotFound) => "DNS host not found".into(),
            Self::Network(ureq::Error::ConnectionFailed) => "connection failed".into(),
            Self::Network(ureq::Error::Protocol(_)) => "HTTP protocol error".into(),
            Self::Network(ureq::Error::Tls(_) | ureq::Error::Rustls(_)) => "TLS error".into(),
            Self::Network(_) => "transport error".into(),
            Self::InvalidAddress => "invalid address or rejected response".into(),
            Self::HttpsOnly(..) => "HTTPS upgrade failed".into(),
            Self::UnsupportedMedia(_) => "unsupported media".into(),
            Self::InvalidXhtml(_) => "invalid XHTML".into(),
            Self::Extension(_) => "extension error".into(),
            _ => self.to_string(),
        }
    }
}

impl From<ureq::Error> for LoadError {
    fn from(error: ureq::Error) -> Self {
        Self::Network(error)
    }
}

#[cfg(test)]
mod branding_tests {
    #[test]
    fn legacy_internal_addresses_use_the_new_scheme_and_existing_allowlist() {
        for old in [
            "kaze:home",
            "KAZE:licenses",
            "kaze:settings?section=privacy",
        ] {
            let new = format!("hayate:{}", &old[5..]);
            assert_eq!(super::address(old).unwrap(), super::address(&new).unwrap());
        }
        assert!(super::address("kaze:unknown").is_err());
    }
}

pub fn address(input: &str) -> Result<Url, LoadError> {
    address_with_search(input, &Settings::default())
}

pub(crate) fn address_with_search(input: &str, preferences: &Settings) -> Result<Url, LoadError> {
    resolve_address(input, |query| preferences.search_url(query)).map(|(url, _)| url)
}

pub(crate) fn resolve_address(
    input: &str,
    search: impl FnOnce(&str) -> Url,
) -> Result<(Url, Option<&str>), LoadError> {
    let input = input.trim();
    if input.is_empty() || input == HOME {
        return Ok((home_url(), None));
    }
    if let Some(query) = input.strip_prefix('?') {
        let query = query.trim();
        return Ok((search(query), Some(query)));
    }
    let lower = input.to_ascii_lowercase();
    // Normalize legacy browser addresses only at the address input boundary.
    // The existing allowlist still validates the resulting internal URL.
    if lower.starts_with("kaze:") {
        let input = format!("hayate:{}", &input[5..]);
        return validate(Url::parse(&input).map_err(|_| LoadError::InvalidAddress)?)
            .map(|url| (url, None));
    }
    if lower.starts_with("hayate:") {
        return validate(Url::parse(input).map_err(|_| LoadError::InvalidAddress)?)
            .map(|url| (url, None));
    }
    if lower.starts_with("http:") || lower.starts_with("https:") {
        return validate(Url::parse(input).map_err(|_| LoadError::InvalidAddress)?)
            .map(|url| (url, None));
    }
    let candidate = input.split(['/', '?', '#']).next().unwrap_or("");
    let host_label = candidate
        .strip_prefix('[')
        .map(|candidate| candidate.split(']').next().unwrap_or(""))
        .unwrap_or_else(|| candidate.split(':').next().unwrap_or(""));
    let looks_local = host_label.eq_ignore_ascii_case("localhost")
        || host_label.parse::<std::net::IpAddr>().is_ok();
    if !input.chars().any(char::is_whitespace)
        && (looks_local || host_label.contains('.'))
        && !candidate.contains('@')
    {
        let scheme = if looks_local { "http" } else { "https" };
        if let Ok(url) = Url::parse(&format!("{scheme}://{input}")) {
            return validate(url).map(|url| (url, None));
        }
    }
    if let Ok(url) = Url::parse(input) {
        return validate(url).map(|url| (url, None));
    }
    Ok((search(input), Some(input)))
}

fn home_url() -> Url {
    Url::parse(HOME).unwrap()
}

fn is_settings(url: &Url) -> bool {
    url.scheme() == "hayate" && url.path() == SETTINGS_PAGE
}

fn is_module_store(url: &Url) -> bool {
    url.scheme() == "hayate" && url.cannot_be_a_base() && url.path() == "modules"
}

fn is_preferences_page(url: &Url) -> bool {
    is_settings(url) || is_module_store(url)
}

fn is_licenses(url: &Url) -> bool {
    url.scheme() == "hayate" && url.path() == LICENSES_PAGE
}

fn is_extensions(url: &Url) -> bool {
    url.scheme() == "hayate" && url.path() == EXTENSIONS_PAGE
}

fn validate(url: Url) -> Result<Url, LoadError> {
    if url.as_str() == HOME
        || url.as_str() == flight::URL
        || is_preferences_page(&url)
        || is_licenses(&url)
        || is_extensions(&url)
        || apps::is_manager(&url)
    {
        return Ok(url);
    }
    if https::internal(&url) {
        return Ok(url);
    }
    if !matches!(url.scheme(), "http" | "https") {
        return Err(LoadError::UnsupportedScheme);
    }
    if url.host().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(LoadError::InvalidAddress);
    }
    Ok(url)
}

pub(crate) fn resource_address(base: &Url, reference: &str) -> Option<Url> {
    let url = validate(base.join(reference).ok()?).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

fn navigation_address(base: &Url, reference: &str) -> Option<Url> {
    validate(base.join(reference).ok()?).ok()
}

fn apply_extension_rules(
    rules: &Rules,
    url: &mut Url,
    source: Option<&Url>,
    kind: RuleKind,
    method: &str,
) -> Result<(), LoadError> {
    match rules.decide(url, source, kind, method) {
        Decision::Block => Err(LoadError::BlockedByExtension),
        Decision::Upgrade => {
            url.set_scheme("https")
                .map_err(|_| LoadError::InvalidAddress)?;
            if rules.decide(url, source, kind, method) == Decision::Block {
                return Err(LoadError::BlockedByExtension);
            }
            Ok(())
        }
        Decision::Pass => Ok(()),
    }
}

pub(crate) fn document_base(document: &Document, url: &Url) -> Url {
    document
        .walk(Document::ROOT)
        .find_map(|(_, node)| {
            (node.namespace() == Some(Namespace::Html) && node.name() == Some("base"))
                .then(|| node.attribute("href"))
                .flatten()
        })
        .and_then(|href| resource_address(url, href))
        .unwrap_or_else(|| url.clone())
}

pub struct Page {
    url: Url,
    // Keep the JS realm out of by-value navigation results and nested loads.
    document: Box<ScriptPage>,
    resources: Resources,
    status: Option<u16>,
    posted: bool,
    encoding: &'static Encoding,
    html_source: Option<Arc<[u8]>>,
    viewport: crate::css::Viewport,
    asset_sources: HashMap<NodeId, AssetSource>,
    lazy_image_bounds: HashMap<NodeId, crate::layout::Rect>,
    lazy_images_stopped: bool,
    pending_images: Option<images::PendingImages>,
    pending_fonts: Option<web_fonts::PendingFonts>,
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    video: file_video::Playback,
    paint_resources: Option<paint_resources::PaintResources>,
    frames: Option<frames::Frames>,
    inline_frames: inline_frames::InlineFrames,
    frame_ancestors: Vec<Url>,
    frame_sources: embed_policy::SourceLists,
    #[cfg(any(
        target_os = "android",
        windows,
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    media_sources: embed_policy::SourceLists,
    inert_frame: bool,
    frame_restrictions: frame_sandbox::Restrictions,
    image_referrer: referrer::Policy,
    preferences: Arc<Settings>,
    social_posts: HashSet<(NodeId, Url)>,
}

impl Page {
    pub(crate) fn site_permission_delay(&self) -> Option<Duration> {
        self.document.site_permission_delay()
    }

    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn rtc_data_bridge_active(&self) -> bool {
        self.document.rtc_data_bridge_active()
    }
    pub(crate) fn has_site_permission_requests(&self) -> bool {
        self.document.has_site_permission_requests()
    }

    fn settings(mut url: Url, trusted: bool) -> Self {
        let mut view = internal::SettingsView::from_url(&url);
        let mut settings = Settings::load();
        if trusted {
            let reset = url.query_pairs().any(|(key, _)| key == "reset");
            let confirmed = url
                .query_pairs()
                .any(|(key, value)| key == "confirmed" && value == "1");
            let submitted = url
                .query_pairs()
                .any(|(key, value)| key == "save" && value == "1");
            let invalid_search = url.query_pairs().find_map(|(key, value)| {
                (key == "custom_search_url"
                    && !value.trim().is_empty()
                    && settings::custom_search_template(value.trim()).is_none())
                .then(|| value.chars().take(4096).collect::<String>())
            });
            if (!reset || confirmed)
                && let Some(query) = url.query()
            {
                let mut updated = settings.clone();
                let changed = updated.apply_query(query);
                if let Some(invalid_search) = invalid_search {
                    if url
                        .query_pairs()
                        .any(|(key, value)| key == "search_engine" && value == "custom")
                    {
                        updated.search_engine = settings::SearchEngine::Custom;
                    }
                    view.draft = Some(updated);
                    view.draft_search_url = Some(invalid_search);
                    view.feedback = Some(crate::ui!(
                        "カスタム検索 URL の形式を確認してください。入力した設定は未保存です。",
                        "Check the custom search URL. Your edits have not been saved."
                    ));
                } else if (updated.ui_font != settings.ui_font
                    || (submitted && url.query_pairs().any(|(k, _)| k == "ui_font")))
                    && let Err(message) = updated.ui_font.prepare()
                {
                    view.draft = Some(updated);
                    view.feedback = Some(message);
                } else if changed {
                    match updated.try_save() {
                        Ok(()) => {
                            settings = updated;
                            view.feedback = Some(if reset {
                                crate::ui!("設定を初期化しました。", "Settings reset.")
                            } else {
                                crate::ui!("変更を保存しました。", "Changes saved.")
                            });
                        }
                        Err(_) => {
                            if submitted {
                                view.draft = Some(updated);
                            }
                            view.feedback = Some(crate::ui!(
                                "設定を保存できませんでした。",
                                "Could not save settings."
                            ));
                        }
                    }
                } else if reset {
                    view.feedback = Some(crate::ui!(
                        "設定はすでに既定値です。",
                        "Settings are already at their defaults."
                    ));
                } else if submitted {
                    view.feedback = Some(crate::ui!(
                        "保存する変更はありません。",
                        "No changes to save."
                    ));
                }
            }
        }
        view.setup_finished = trusted
            && url
                .query_pairs()
                .any(|(k, v)| k == "setup_done" && v == "1")
            && view.setup
            && view.draft.is_none()
            && settings.setup_complete;
        if view.setup_finished && !url.query_pairs().any(|(k, v)| k == "save" && v == "1") {
            view.feedback = Some(crate::ui!(
                "設定の「ブラウザー機能」からいつでもセットアップを開けます。",
                "You can reopen setup under Browser features in Settings."
            ));
        }
        view.set_url(&mut url);
        let mut page = Self::internal(url, view.html(&settings));
        page.preferences = Arc::new(settings);
        page
    }

    pub(crate) fn is_setup(&self) -> bool {
        is_settings(&self.url) && self.document().element_by_id("onboarding").is_some()
    }

    fn apply_preferences(&mut self, network: &Network, settings: &Arc<Settings>) -> bool {
        let old = std::mem::replace(&mut self.preferences, settings.clone());
        let language_changed = old.ui_language != settings.ui_language;
        let appearance = language_changed
            || old.theme != settings.theme
            || old.appearance_style != settings.appearance_style
            || old.ui_font != settings.ui_font;
        // A store in another tab can change which module controls exist.
        // Leave unfinished edits and validation errors intact.
        if is_preferences_page(&self.url)
            && !self.is_setup()
            && (language_changed
                || (self.url.query() == Some("section=tabs")
                    && (old.modules != settings.modules || old.ai_sidebar != settings.ai_sidebar)))
            && !self.settings_changed()
        {
            let html = if is_module_store(&self.url) {
                internal::module_store(settings, self.url.fragment())
            } else {
                internal::SettingsView::from_url(&self.url).html(settings)
            };
            let mut page = Self::internal(self.url.clone(), html);
            page.preferences = settings.clone();
            page.set_viewport(self.viewport);
            *self = page;
            return true;
        }
        if appearance && is_preferences_page(&self.url) && !self.is_setup() {
            self.update_settings_style(settings);
        }
        if self.url.as_str() == HOME
            && !self.forms().has_unsaved_changes()
            && self.forms().focus.is_none()
            && (appearance
                || old.modules.wallpaper != settings.modules.wallpaper
                || old.modules.frequent != settings.modules.frequent
                || old.modules.home_search != settings.modules.home_search
                || old.search_engine != settings.search_engine)
        {
            let mut home = Self::home(settings.clone());
            home.set_viewport(self.viewport);
            *self = home;
            return true;
        }
        if old.theme != settings.theme {
            self.document.invalidate_color_scheme();
        }
        self.document.update_fetch_preferences(settings.clone());
        let mut redraw =
            old.theme != settings.theme || (appearance && is_preferences_page(&self.url));
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        {
            redraw |= self.update_playback(network, &old);
        }
        if old.modules.extensions != settings.modules.extensions
            && !self.inert_frame
            && matches!(self.url.scheme(), "http" | "https")
        {
            let rules = network.extension_rules(true);
            self.resources.extension_styles = rules.content_styles(&self.url);
            self.resources.hidden_selectors.clear();
            self.document
                .replace_extensions(rules.content_scripts(&self.url), settings.clone());
            rules.update_cosmetic_styles(&self.url, self.document.document(), &mut self.resources);
            self.document.set_resources(&self.resources);
            redraw = true;
        }
        if let Some(frames) = &mut self.frames {
            redraw |= frames.apply_preferences(network, settings);
        }
        redraw |= self.inline_frames.apply_preferences(settings);
        if redraw {
            self.paint_resources = None;
        }
        redraw
    }

    pub(crate) fn autosave_settings(&mut self) {
        if !is_preferences_page(&self.url) {
            return;
        }
        let doc = self.document();
        let Some(form) = doc.element_by_id("settings-edit") else {
            return;
        };
        let Some(query) = doc.node(form).attribute("data-save") else {
            return;
        };
        if self.is_setup() {
            return;
        }
        let result = Settings::save_edit(query);
        let (error, previous) = match result {
            Ok(previous) => (None, previous),
            Err(message) => (Some(message), None),
        };
        let _ = self.scripts().evaluate(&format!(
            "window.settingsSaved({}, {})",
            serde_json::to_string(&error).unwrap(),
            serde_json::to_string(&previous).unwrap()
        ));
    }

    pub(crate) fn settings_changed(&self) -> bool {
        use crate::html::forms;
        if !is_preferences_page(&self.url) {
            return false;
        }
        let doc = self.document();
        let Some(form) = doc.element_by_id("settings-edit") else {
            return false;
        };
        if doc.node(form).attribute("data-unsaved").is_some() {
            return true;
        }
        if doc.node(form).attribute("data-auto").is_some() {
            return doc.node(form).attribute("data-dirty").is_some()
                || doc.node(form).attribute("data-save").is_some();
        }
        if !self.forms().has_unsaved_changes() {
            return false;
        }
        forms::listed_controls(doc, form).any(|id| {
            let node = doc.node(id);
            if forms::is_html(node, "select") {
                let options = forms::select_options(doc, id);
                self.forms().selection(doc, id, &options)
                    != forms::initially_selected(doc, id, &options)
            } else {
                forms::input(node) == Some(forms::Input::Text)
                    && self.forms().value(doc, id) != node.attribute("value").unwrap_or("")
            }
        })
    }

    pub(crate) fn settings_discards_dialog_open(&self) -> bool {
        is_preferences_page(&self.url)
            && self
                .document()
                .element_by_id("settings-discard")
                .is_some_and(|id| self.document().node(id).attribute("open").is_some())
    }

    fn internal(url: Url, source: String) -> Self {
        let mut limits = Limits::default();
        // Only trusted preference pages initialize the entire built-in catalog.
        if is_preferences_page(&url) {
            limits.steps *= 4;
        }
        let mut document = ScriptPage::parse(&source, limits);
        document.set_location(&url);
        Self {
            url,
            document: Box::new(document),
            resources: Resources::default(),
            status: None,
            posted: false,
            encoding: UTF_8,
            html_source: None,
            viewport: crate::css::Viewport::default(),
            asset_sources: HashMap::default(),
            lazy_image_bounds: HashMap::default(),
            lazy_images_stopped: false,
            pending_images: None,
            pending_fonts: None,
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            video: Default::default(),
            paint_resources: None,
            frames: None,
            inline_frames: Default::default(),
            frame_ancestors: Vec::new(),
            frame_sources: Default::default(),
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            media_sources: Default::default(),
            inert_frame: false,
            frame_restrictions: Default::default(),
            image_referrer: Default::default(),
            preferences: Arc::default(),
            social_posts: HashSet::default(),
        }
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    pub(crate) fn script_url(&self) -> &Url {
        self.document.location()
    }

    pub(crate) fn set_history_url(&mut self, url: Url) {
        self.url = url;
    }

    pub(crate) fn restore_history(
        &mut self,
        seed: &crate::js::history::Seed,
        popstate: bool,
        hashchange: bool,
    ) {
        self.set_history_url(seed.url.clone());
        self.document.restore_history(seed, popstate, hashchange);
    }

    /// Apply page-script URL changes when hosted without a tab's session history.
    pub fn sync_script_url(&mut self) {
        for change in self.document.take_history_changes() {
            use crate::js::history::Change;
            match change {
                Change::Push { url, .. } | Change::Replace { url, .. } => self.set_history_url(url),
                Change::Traverse(_) => {}
            }
        }
    }
    // Bubble past a panel at its limit to the nearest ancestor that can move.
    pub(crate) fn scroll_target(
        &self,
        layout: &crate::layout::LayoutPage,
        regions: &crate::hash::HashMap<NodeId, [f64; 2]>,
        x: f64,
        y: f64,
        delta: [f64; 2],
    ) -> Option<(NodeId, [f64; 2])> {
        let hit = layout
            .node_at(x, y)
            .or_else(|| layout.scrollbar_at(x, y).map(|hit| hit.node))?;
        std::iter::once(hit)
            .chain(crate::html::forms::ancestors(self.document(), hit))
            .find_map(|id| {
                let maximum = *regions.get(&id)?;
                let current = self.element_scroll(id);
                let next = [0, 1].map(|axis| {
                    if maximum[axis] > 0. {
                        (current[axis] + delta[axis]).clamp(0., maximum[axis])
                    } else {
                        current[axis]
                    }
                });
                (next != current).then_some((id, next))
            })
    }

    pub(crate) fn element_scroll(&self, node: NodeId) -> [f64; 2] {
        self.document.element_scroll(node)
    }

    pub fn document(&self) -> &Document {
        self.document.document()
    }
    pub(crate) fn html_source_preview(&self) -> Option<String> {
        const PREVIEW_BYTES: usize = 512 * 1024;
        let bytes = self.html_source.as_deref()?;
        let truncated = bytes.len() > PREVIEW_BYTES;
        let (text, _, _) = self
            .encoding
            .decode(&bytes[..bytes.len().min(PREVIEW_BYTES)]);
        let mut text = text.into_owned();
        if truncated && cfg!(target_os = "android") {
            text.push_str("\n\n[プレビューはここまでです。「HTML を保存」で全文を保存できます。]");
        } else if truncated {
            text.push_str(crate::ui!(
                "\n\n[プレビューはここまでです。Ctrl+S で全文を保存できます。]",
                "\n\n[End of preview. Press Ctrl+S to save the full text.]"
            ));
        }
        Some(text)
    }

    pub(crate) fn save_html_source(&self) -> Option<download::Download> {
        let bytes = self.html_source.clone()?;
        let mut name = download::filename(&self.url, None, None);
        if !name.to_ascii_lowercase().ends_with(".html")
            && !name.to_ascii_lowercase().ends_with(".htm")
        {
            name.push_str(".html");
        }
        Some(download::Download::from_bytes(name, bytes))
    }

    pub fn next_timer_delay(&self) -> Option<Duration> {
        self.document.next_timer_delay()
    }

    pub(crate) fn observes_intersections(&self) -> bool {
        self.pending_images.is_some() || self.document.observes_intersections()
    }

    pub(crate) fn intersection_sample_delay(&self) -> Option<Duration> {
        self.document.intersection_sample_delay()
    }

    pub fn has_pending_fetch(&self) -> bool {
        self.document.has_pending_fetch()
    }

    pub(crate) fn has_pending_images(&self) -> bool {
        self.pending_images.is_some()
            || self.pending_fonts.is_some()
            || self
                .paint_resources
                .as_ref()
                .is_some_and(|paint| paint.pending())
    }

    pub(crate) fn cancel_images(&mut self) {
        if let Some(paint) = &self.paint_resources {
            paint.cancel();
        }
        self.pending_images = None;
        self.lazy_images_stopped = true;
        self.lazy_image_bounds.clear();
        for (id, source) in &mut self.asset_sources {
            if let AssetSource::Image(_, _, mode @ ImageLoading::InRange) = source
                && !self.resources.images.contains_key(id)
            {
                *mode = ImageLoading::Deferred;
            }
        }
        if self.pending_fonts.take().is_some() {
            self.resources
                .attempted_fonts
                .retain(|key| self.resources.font_files.contains_key(key));
        }
    }

    pub(crate) fn poll_images(&mut self) -> (bool, bool, bool) {
        let (images_changed, images_finished) = self
            .pending_images
            .as_mut()
            .map_or((false, false), |batch| batch.poll(&mut self.resources));
        if images_finished {
            self.pending_images = None;
        }
        let (fonts_changed, fonts_finished) = self
            .pending_fonts
            .as_mut()
            .map_or((false, false), |batch| batch.poll(&mut self.resources));
        if fonts_finished {
            self.pending_fonts = None;
        }
        let (changed, finished) = (
            images_changed || fonts_changed,
            images_finished || fonts_finished,
        );
        if changed || finished {
            self.document.set_resources(&self.resources);
        }
        let painted = self
            .paint_resources
            .as_ref()
            .is_some_and(|paint| paint.poll());
        (changed, finished, painted)
    }

    // Background and mask bitmaps do not change box sizes. Nested scenes
    // need their own base URLs, so use the full frame compositor for them.
    pub(crate) fn repaint_bitmaps(&self, layout: &mut Arc<crate::layout::LayoutPage>) -> bool {
        if self.frames.is_some() || !self.inline_frames.is_empty() {
            return false;
        }
        let Some(paint) = &self.paint_resources else {
            return false;
        };
        paint.resolve(self.document(), &self.url, Arc::make_mut(layout));
        true
    }

    pub(crate) fn has_history_changes(&self) -> bool {
        self.document.has_history_changes()
    }

    pub(crate) fn viewport_left(&self) -> f64 {
        self.document.viewport_scroll_x()
    }

    pub fn scripts(&mut self) -> &mut ScriptPage {
        &mut self.document
    }
    fn scripts_have_navigation(&self) -> bool {
        self.document.has_navigation()
    }
    pub(crate) fn forms(&self) -> &crate::html::forms::FormState {
        self.document.forms()
    }
    pub(crate) fn set_viewport(&mut self, viewport: crate::css::Viewport) {
        self.set_viewports(viewport, Default::default());
    }

    pub(crate) fn set_viewports(
        &mut self,
        viewport: crate::css::Viewport,
        visual: crate::js::VisualViewport,
    ) {
        self.viewport = viewport;
        self.document.set_viewports(viewport, visual);
        if let Some(frames) = &mut self.frames {
            frames.set_viewport(viewport);
        }
    }

    pub fn layout(
        &self,
        viewport: crate::css::Viewport,
        measure: &mut impl crate::layout::TextMeasurer,
    ) -> crate::layout::LayoutPage {
        if let Some(frames) = &self.frames {
            return frames.layout(viewport, measure);
        }
        let mut layout = self.document.layout_for_paint(
            viewport,
            &self.resources,
            measure,
            !self.frame_ancestors.is_empty(),
        );
        if let Some(resources) = &self.paint_resources {
            resources.resolve(self.document(), &self.url, &mut layout);
        }
        self.inline_frames
            .paint(&mut layout, measure, &self.document);
        layout
    }
    /// Start the animation clock used by interactive rendering and live page probes.
    pub fn enable_css_animations(&mut self) {
        self.document.enable_css_animations();
    }

    /// Delay until the next CSS animation sample, including completion events.
    pub fn animation_frame_delay(&self) -> Option<std::time::Duration> {
        self.document
            .animation_frame_delay()
            .into_iter()
            .chain(self.inline_frames.animation_frame_delay())
            .min()
    }

    pub fn render_layout(
        &mut self,
        viewport: crate::css::Viewport,
        measure: &mut impl crate::layout::TextMeasurer,
        scale: f64,
    ) -> (crate::layout::LayoutPage, bool) {
        let (mut layout, retry) = self.layout_for_render(viewport, measure, scale);
        self.document.position_viewport(&mut layout, viewport);
        let visible = self
            .document
            .sample_viewport_intersections(&layout, viewport);
        let activated =
            self.resources.defer_images && self.activate_lazy_images(Some(&layout), visible);
        (layout, retry || activated)
    }

    pub(crate) fn layout_for_render(
        &mut self,
        viewport: crate::css::Viewport,
        measure: &mut impl crate::layout::TextMeasurer,
        scale: f64,
    ) -> (crate::layout::LayoutPage, bool) {
        if let Some(frames) = &self.frames {
            return (frames.layout(viewport, measure), false);
        }
        let revision = self.document.document().revision;
        let (mut layout, retry) = self.document.layout_before_scroll(
            viewport,
            &self.resources,
            measure,
            scale,
            !self.frame_ancestors.is_empty(),
        );
        let auto_size_changed = self.update_auto_sizes(&layout);
        if let Some(resources) = &self.paint_resources {
            resources.resolve(self.document(), &self.url, &mut layout);
        }
        let frame_retry = self.inline_frames.paint_for_render(
            &mut layout,
            measure,
            self.document.css_animations_enabled(),
            &self.document,
        );
        // The scrollable area of a frame is known only after its document
        // has been painted. Preserve its offset across later host reflows.
        self.document.apply_element_scroll(&mut layout);
        // Android applies this separately and uses the result for its recovery UI.
        #[cfg(not(target_os = "android"))]
        if self.frame_ancestors.is_empty() {
            crate::layout::search::compact(&mut layout, self.document(), &self.url);
        }
        (
            layout,
            retry
                || auto_size_changed
                || frame_retry
                || self.document.document().revision != revision,
        )
    }

    pub fn resources(&self) -> &Resources {
        &self.resources
    }
    pub fn status(&self) -> Option<u16> {
        self.status
    }
    pub(crate) fn was_posted(&self) -> bool {
        self.posted
    }

    pub(crate) fn editable_value(&self, id: NodeId) -> Option<(String, crate::html::forms::Input)> {
        use crate::html::forms::{self, Input};
        let doc = self.document();
        let kind = forms::input(doc.node(id))?;
        (matches!(kind, Input::Text | Input::Password | Input::Textarea)
            && doc.node(id).attribute("readonly").is_none()
            && !forms::disabled(doc, id))
        .then(|| (self.document.forms().value(doc, id).into_owned(), kind))
    }

    pub fn title(&self) -> String {
        let title = self.document().title(Document::ROOT);
        if title.is_empty() {
            self.url.host_str().unwrap_or("Hayate").to_owned()
        } else {
            title.chars().take(256).collect()
        }
    }

    pub fn link(&self, id: NodeId) -> Option<Url> {
        self.link_target(id).map(|link| link.url)
    }

    pub(crate) fn has_click_handler(&self, id: NodeId) -> bool {
        self.document.has_click_handler(id)
    }

    pub(crate) fn tab_icon(&self) -> Option<Vec<u8>> {
        self.resources.images.get(&Document::ROOT)?.tab_icon_rgba()
    }

    pub(crate) fn image_url(&self, id: NodeId) -> Option<Url> {
        if let Some(url) = self.resources.image_url(id) {
            return Some(url.clone());
        }
        let document = self.document();
        let node = document.node(id);
        if crate::html::forms::is_html(node, "img") {
            return images::image_address(
                &document_base(document, self.script_url()),
                node.attribute("src")?,
            );
        }
        None
    }

    pub(crate) fn link_target(&self, id: NodeId) -> Option<Link<'_>> {
        let document = self.document();
        std::iter::successors(Some(id), |&node| document.node(node).parent).find_map(|id| {
            let node = document.node(id);
            if node.namespace() != Some(Namespace::Html) || node.name() != Some("a") {
                return None;
            }
            let base = document_base(document, self.script_url());
            let href = node.attribute("href")?;
            let url = navigation_address(&base, href).or_else(|| {
                // Only a local document can offer a local link. The desktop
                // confirms the target before granting access to another file.
                let target = base.join(href).ok()?;
                (self.url.scheme() == "file"
                    && target.scheme() == "file"
                    && target.host().is_none())
                .then_some(target)
            })?;
            let target = node.attribute("target").or_else(|| {
                document.walk(Document::ROOT).find_map(|(_, candidate)| {
                    (candidate.namespace() == Some(Namespace::Html)
                        && candidate.name() == Some("base"))
                    .then(|| candidate.attribute("target"))
                    .flatten()
                })
            });
            Some(Link {
                url,
                download: node.attribute("download"),
                target,
                new_context: target.is_some_and(|name| {
                    name.eq_ignore_ascii_case("_blank") || name.contains(['\r', '\n', '\t', '<'])
                }),
            })
        })
    }
}

pub(crate) struct Link<'a> {
    pub url: Url,
    pub download: Option<&'a str>,
    pub target: Option<&'a str>,
    pub new_context: bool,
}

#[derive(Clone)]
pub struct Network {
    pub(crate) site_permissions: bool,
    script_limits: Limits,
    agents: Arc<Mutex<HttpAgents>>,
    cookies: Arc<CookieJar>,
    cache: Arc<cache::HttpCache>,
    https: Arc<https::Policy>,
    fetch_workers: Arc<AtomicUsize>,
    fetch_budget: Arc<fetch::FetchBudget>,
    local_storage: Arc<storage::Store>,
    session_storage: Arc<storage::Store>,
    storage_wake: Option<storage::Wake>,
    viewport: crate::css::Viewport,
    isolate_images: bool,
    isolate_stylesheets: bool,
    interactive: bool,
    progressive_images: bool,
    extension_rules: Option<Arc<ProfileRules>>,
    preferences: Option<Arc<Settings>>,
}

struct HttpAgents {
    proxied: ureq::Agent,
    direct: Option<ureq::Agent>,
}

impl Default for Network {
    fn default() -> Self {
        let config = || {
            ureq::Agent::config_builder()
                .user_agent(USER_AGENT)
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(4)))
        };
        Self {
            site_permissions: false,
            script_limits: Limits::for_browsing(),
            agents: Arc::new(Mutex::new(HttpAgents {
                proxied: config().build().into(),
                direct: Some(config().proxy(None).build().into()),
            })),
            cookies: Arc::default(),
            cache: Arc::default(),
            https: Arc::default(),
            fetch_workers: Arc::default(),
            fetch_budget: Arc::new(fetch::FetchBudget::new(fetch::TAB_FETCH_BODY_LIMIT)),
            local_storage: Arc::default(),
            session_storage: Arc::default(),
            storage_wake: None,
            viewport: crate::css::Viewport::default(),
            isolate_images: false,
            isolate_stylesheets: false,
            interactive: false,
            progressive_images: false,
            extension_rules: None,
            preferences: None,
        }
    }
}

impl Network {
    /// Extra object capacity for WPT documents only. Keep buffer limits and
    /// worker budgets independent of this setting.
    #[doc(hidden)]
    pub fn with_wpt_allocations(mut self) -> Self {
        self.script_limits.allocations = 16_000_000;
        self
    }

    /// Match the script budget to the timeout selected by the conformance runner.
    #[doc(hidden)]
    pub fn with_conformance_timeout(mut self, timeout: Duration) -> Self {
        self.script_limits.wall_clock = Some(timeout.min(Duration::from_secs(120)));
        self
    }

    /// Configure an isolated conformance client with only its local test CA.
    #[doc(hidden)]
    pub fn with_conformance_test_ca(mut self, pem: &[u8]) -> Result<Self, ureq::Error> {
        let cert = ureq::tls::Certificate::from_pem(pem)?;
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::new_with_certs(&[cert]))
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(4)))
            .proxy(None)
            .tls_config(tls)
            .build()
            .into();
        self.agents = Arc::new(Mutex::new(HttpAgents {
            proxied: agent,
            direct: None,
        }));
        Ok(self)
    }

    pub(crate) fn preferences(&self) -> Arc<Settings> {
        self.preferences
            .clone()
            .unwrap_or_else(|| Arc::new(Settings::load()))
    }

    pub(crate) fn clear_http_cache(&self) {
        self.cache.clear();
    }

    pub(crate) fn trim_idle_http_memory(&self) {
        self.cache.trim_to(4 * 1024 * 1024);
        let mut agents = self
            .agents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Request clones and streaming bodies own their connections. Replacing
        // the pools releases idle buffers without interrupting those requests.
        agents.proxied = agents.proxied.config().clone().into();
        if let Some(direct) = &mut agents.direct {
            *direct = direct.config().clone().into();
        }
    }

    pub(crate) fn clear_site_storage(&self, origin: &str) -> Result<(), storage::Failure> {
        self.local_storage.clear_origin(origin)?;
        self.session_storage.clear_origin(origin)
    }

    pub(crate) fn clear_site_cache(&self, origin: &str) {
        self.cache.remove_origin(origin);
    }

    pub(crate) fn clear_web_storage(&self, since: i64) -> Result<(), storage::Failure> {
        self.local_storage.clear_since(since)?;
        self.session_storage.clear_since(since)
    }

    pub(crate) fn with_cookies(mut self, cookies: Arc<CookieJar>) -> Self {
        self.cookies = cookies;
        self
    }

    pub(crate) fn with_local_storage(mut self, local_storage: Arc<storage::Store>) -> Self {
        self.local_storage = local_storage;
        self
    }

    pub fn with_storage_profile(path: std::path::PathBuf) -> Self {
        Self {
            local_storage: Arc::new(storage::Store::persistent(path)),
            ..Self::default()
        }
    }

    pub(crate) fn with_disabled_extensions(mut self, profile: &std::path::Path) -> Self {
        let rules = ProfileRules::new(profile);
        rules.set_enabled(false);
        self.extension_rules = Some(Arc::new(rules));
        self
    }

    pub(crate) fn sync_preferences(
        &self,
        page: Option<&mut Page>,
        settings: &Arc<Settings>,
    ) -> bool {
        if let Some(profile) = &self.extension_rules {
            profile.set_enabled(settings.modules.extensions);
        }
        crate::css::set_prefers_dark(matches!(settings.theme, Theme::Dark));
        page.is_some_and(|page| page.apply_preferences(self, settings))
    }

    pub fn with_extension_profile(mut self, profile: &std::path::Path) -> Self {
        if profile.join("extensions/registry.sqlite3").is_file()
            && let Err(error) = crate::extensions::registry::Registry::open(profile)
        {
            eprintln!("Hayate extension profile: {error}");
        }
        self.extension_rules = Some(Arc::new(ProfileRules::new(profile)));
        self
    }

    pub fn with_default_extension_profile(self) -> Self {
        match crate::desktop::page_profile_directory() {
            Some(profile) => self.with_extension_profile(&profile),
            None => self,
        }
    }

    pub(crate) fn extension_profile(&self) -> Option<&std::path::Path> {
        self.extension_rules
            .as_ref()
            .and_then(|rules| rules.profile_directory())
    }

    pub(crate) fn extension_resource(&self, url: &Url) -> Option<(String, Vec<u8>)> {
        if !matches!(url.scheme(), "moz-extension" | "hayate-extension") {
            return None;
        }
        self.extension_rules
            .as_ref()?
            .read_resource(url.host_str()?, url.path())
    }

    fn extension_rules(&self, refresh: bool) -> Arc<Rules> {
        self.extension_rules
            .as_ref()
            .map_or_else(Arc::default, |profile| profile.snapshot(refresh))
    }

    pub fn with_isolated_images(mut self) -> Self {
        self.isolate_images = true;
        self
    }

    pub fn with_isolated_processing(mut self) -> Self {
        self.isolate_stylesheets = true;
        self.with_isolated_images()
    }

    pub(crate) fn with_interactive_loading(mut self) -> Self {
        self.interactive = true;
        self.progressive_images = true;
        self
    }

    fn decode_image(&self, bytes: &[u8]) -> Option<RasterImage> {
        let start = Instant::now();
        crate::console_log::event(
            "decode",
            format_args!(
                "start bytes={} isolated={}",
                bytes.len(),
                self.isolate_images
            ),
        );
        let image = if self.isolate_images {
            RasterImage::decode_isolated(bytes)
        } else {
            RasterImage::decode(bytes)
        };
        crate::console_log::event(
            "decode",
            format_args!("ok={} {}ms", image.is_some(), start.elapsed().as_millis()),
        );
        image
    }

    #[cfg(target_os = "android")]
    pub(crate) fn mobile_preferences(mut self, desktop: bool, provider: Option<&str>) -> Self {
        let mut settings = Settings::load();
        if let Some((engine, _, _)) = settings::SearchEngine::options()
            .into_iter()
            .find(|(_, key, _)| Some(*key) == provider && *key != "custom")
        {
            settings.search_engine = engine;
        }
        settings.platform = if desktop {
            settings::Platform::Linux
        } else {
            settings::Platform::Android
        };
        settings.modules.extensions = true;
        self.preferences = Some(Arc::new(settings));
        self
    }

    pub fn with_viewport(&self, viewport: crate::css::Viewport) -> Self {
        Self {
            viewport,
            ..self.clone()
        }
    }

    pub fn new_tab(&self) -> Self {
        Self {
            session_storage: Arc::default(),
            https: Arc::default(),
            ..self.clone()
        }
    }

    pub(crate) fn set_storage_wake(&mut self, wake: storage::Wake) {
        self.storage_wake = Some(wake);
    }

    fn storage_areas(&self, url: &Url) -> (storage::Area, storage::Area) {
        let origin: Arc<str> = Arc::from(url.origin().ascii_serialization());
        let source: Arc<str> = Arc::from(url.as_str());
        let area = |store: &Arc<storage::Store>| {
            storage::Area::new(
                Arc::clone(store),
                Arc::clone(&origin),
                Arc::clone(&source),
                self.storage_wake.clone(),
            )
        };
        (area(&self.local_storage), area(&self.session_storage))
    }

    pub fn load(&self, url: Url, cancel: &AtomicBool) -> Result<Page, LoadError> {
        self.load_document(Browse::Address(url), false, None, cancel)
            .map(BrowseResult::page)
    }

    pub fn navigate_from(
        &self,
        url: Url,
        source: &Url,
        cancel: &AtomicBool,
    ) -> Result<Page, LoadError> {
        self.load_document(Browse::Link(url, source, None), false, None, cancel)
            .map(BrowseResult::page)
    }

    pub fn submit(&self, submission: Submission, cancel: &AtomicBool) -> Result<Page, LoadError> {
        self.load_document(Browse::Form(submission), false, None, cancel)
            .map(BrowseResult::page)
    }

    pub(crate) fn browse(
        &self,
        navigation: Browse<'_>,
        seed: Option<crate::js::history::Seed>,
        cancel: &AtomicBool,
    ) -> Result<BrowseResult, LoadError> {
        let retry = match &navigation {
            Browse::Address(url) | Browse::Link(url, _, None)
                if matches!(url.scheme(), "http" | "https") =>
            {
                Some(url.clone())
            }
            _ => None,
        };
        match self.load_document(navigation, true, seed, cancel) {
            Err(LoadError::Network(error))
                if retry.is_some()
                    && flight::connection_failure(&error)
                    && !cancel.load(Ordering::Relaxed) =>
            {
                let mut page = flight::page(self.preferences(), retry.as_ref());
                page.set_viewport(self.viewport);
                Ok(BrowseResult::Page(page))
            }
            result => result,
        }
    }

    fn load_frame(
        &self,
        url: Url,
        source: &Url,
        secure: bool,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<Page, LoadError> {
        if url.origin() != source.origin() {
            return Err(LoadError::BlockedFrame);
        }
        Self {
            progressive_images: false,
            ..self.clone()
        }
        .load_document(
            Browse::Frame(
                url,
                FrameLoad {
                    post: None,
                    source,
                    ancestors: vec![source.clone()],
                    policy: None,
                    secure,
                    deadline,
                    budget: None,
                    restrictions: Default::default(),
                    window: None,
                },
            ),
            false,
            None,
            cancel,
        )
        .map(BrowseResult::page)
    }

    fn inline_frame_network(
        &self,
        target: &Url,
        parent: &Url,
        viewport: crate::css::Viewport,
        inert: bool,
    ) -> Self {
        let mut network = self.with_viewport(viewport);
        network.progressive_images = false;
        if inert || target.origin() != parent.origin() {
            network.cookies = Arc::default();
            network.local_storage = Arc::default();
            network.session_storage = Arc::default();
            network.storage_wake = None;
        }
        network
    }

    fn inline_markup(&self, parent: &Page, markup: &str, cancel: &AtomicBool) -> Page {
        let url = document_base(parent.document(), &parent.url);
        let mut document = ScriptPage::from_document(
            crate::html::parse_srcdoc(markup),
            self.script_limits,
            None,
            self.storage_areas(&url),
        );
        document.set_location(&url);
        document.set_viewport(self.viewport);
        let mut ancestors = parent.frame_ancestors.clone();
        ancestors.push(parent.url.clone());
        let mut page = Page {
            url,
            document: Box::new(document),
            resources: Resources::default(),
            status: None,
            posted: false,
            encoding: UTF_8,
            html_source: None,
            viewport: self.viewport,
            asset_sources: HashMap::default(),
            lazy_image_bounds: HashMap::default(),
            lazy_images_stopped: false,
            pending_images: None,
            pending_fonts: None,
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            video: Default::default(),
            paint_resources: Some(paint_resources::PaintResources::new(self.clone())),
            frames: None,
            inline_frames: Default::default(),
            frame_ancestors: ancestors,
            frame_sources: parent.frame_sources.clone(),
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            media_sources: parent.media_sources.clone(),
            inert_frame: true,
            frame_restrictions: frame_sandbox::Restrictions::INERT,
            image_referrer: referrer::Policy::None,
            preferences: self.preferences(),
            social_posts: HashSet::default(),
        };
        self.refresh_assets(&mut page, cancel);
        page
    }

    fn load_document(
        &self,
        navigation: Browse<'_>,
        allow_downloads: bool,
        history: Option<crate::js::history::Seed>,
        cancel: &AtomicBool,
    ) -> Result<BrowseResult, LoadError> {
        if self.preferences.is_none() {
            let network = Self {
                preferences: Some(self.preferences()),
                ..self.clone()
            };
            return network.load_document(navigation, allow_downloads, history, cancel);
        }
        let navigation_started = Instant::now();
        crate::css::set_prefers_dark(matches!(self.preferences().theme, Theme::Dark));
        let mut local = None;
        let (url, post, secure, initiator, hint, frame) = match navigation {
            Browse::Local(url, data) => {
                local = Some(Opened::local(&url, data)?);
                (url, None, false, None, None, None)
            }
            Browse::Address(url) => (url, None, false, None, None, None),
            Browse::Link(url, source, hint) => (
                url,
                None,
                false,
                Some(source.clone()),
                hint.map(|name| (source.origin(), name)),
                None,
            ),
            Browse::Form(form) => (
                form.url,
                form.post,
                form.secure,
                Some(form.source),
                None,
                None,
            ),
            Browse::Frame(url, mut frame) => (
                url,
                frame.post.take(),
                frame.secure,
                Some(frame.source.clone()),
                None,
                Some(frame),
            ),
        };
        if frame.is_none() {
            crate::diagnostics::set_page_url(&url);
        }
        if url.scheme() == "hayate" && url.path() == "https-continue" {
            let target = self
                .https
                .continue_url(&url, initiator.as_ref())
                .ok_or(LoadError::InvalidAddress)?;
            return self.load_document(Browse::Address(target), allow_downloads, history, cancel);
        }
        let internal = |mut page: Page| {
            page.set_viewport(self.viewport);
            BrowseResult::Page(page)
        };
        if url.as_str() == HOME {
            return Ok(internal(Page::home(self.preferences())));
        }
        if url.as_str() == flight::URL {
            return Ok(internal(flight::page(self.preferences(), None)));
        }
        if is_module_store(&url) || (is_settings(&url) && url.query() == Some("section=modules")) {
            // Older bookmarks retain their detail fragment. Never interpret
            // store URL parameters as a settings submission.
            let mut store = Url::parse("hayate:modules").unwrap();
            store.set_fragment(url.fragment());
            let preferences = self.preferences();
            let html = internal::module_store(&preferences, store.fragment());
            let mut page = Page::internal(store, html);
            page.preferences = preferences;
            return Ok(internal(page));
        }
        if is_settings(&url) {
            if url.query() == Some("clear_data=1") {
                return Ok(internal(Page::internal(
                    url,
                    internal::SettingsView::for_privacy().html(&self.preferences()),
                )));
            }
            let mut page = Page::settings(url, initiator.as_ref().is_some_and(is_settings));
            page.set_viewport(self.viewport);
            // Keep binary resources out of the internal page source.
            if page.is_setup() {
                if self.preferences().modules.setup_sound {
                    page.install_setup_sounds();
                }
                page.refresh_setup_images();
            }
            return Ok(BrowseResult::Page(page));
        }
        if is_licenses(&url) {
            return Ok(internal(Page::internal(
                url,
                internal::licenses_html(&self.preferences()),
            )));
        }
        if is_extensions(&url) {
            if !self.preferences().modules.extensions {
                return Err(LoadError::UnsupportedMedia(
                    crate::ui!(
                        "設定で拡張機能を有効にしてください。",
                        "Enable extensions in Settings."
                    )
                    .into(),
                ));
            }
            let profile = self
                .extension_rules
                .as_ref()
                .and_then(|rules| rules.profile_directory());
            let trusted_source = initiator.as_ref().is_some_and(is_extensions);
            return Ok(internal(internal::extensions_page(
                url,
                profile,
                trusted_source,
            )));
        }
        if apps::is_manager(&url) {
            if !self.preferences().modules.site_apps {
                return Err(LoadError::UnsupportedMedia(
                    crate::ui!(
                        "設定でサイトアプリを有効にしてください。",
                        "Enable site apps in Settings."
                    )
                    .into(),
                ));
            }
            return Ok(internal(self.apps_page(url, initiator.as_ref(), cancel)));
        }
        if local.is_none() {
            validate(url.clone())?;
        }
        let mut loading = Load::new(self, cancel, initiator, true);
        if let Some(frame) = &frame {
            loading.deadline = loading.deadline.min(frame.deadline);
            loading.frame = Some(frame);
        } else {
            // Split bundles can import hundreds of chunks. Keep the shared
            // deadline and the smaller request limit for nested frames.
            loading.requests_left.store(256, Ordering::Relaxed);
        }
        let kind = if frame.is_some() {
            Kind::Frame
        } else {
            Kind::Document
        };
        let he_results = hesearch::matches_post(&url, post.as_ref());
        let attempted = url.clone();
        let fetch_started = Instant::now();
        let opened = match local.map_or_else(
            || loading.open(url, kind, secure, post, allow_downloads, None),
            Ok,
        ) {
            Ok(opened) => opened,
            Err(LoadError::HttpsOnly(target, error)) if frame.is_none() => {
                crate::diagnostics::record("load-error", "https-only");
                return self.https.warning(target, &error).map(internal);
            }
            Err(LoadError::Network(error))
                if frame.is_none()
                    && attempted.scheme() == "https"
                    && matches!(&error, ureq::Error::Tls(_) | ureq::Error::Rustls(_)) =>
            {
                crate::diagnostics::record("load-error", "tls");
                return Ok(internal(https::tls_error(&attempted, &error.to_string())));
            }
            Err(error) => {
                let kind = match &error {
                    LoadError::Cancelled => "cancelled",
                    LoadError::Budget => "budget",
                    LoadError::MixedContent => "mixed-content",
                    LoadError::BlockedFrame => "frame-policy",
                    LoadError::BlockedByExtension => "extension",
                    LoadError::BlockedScript => "script-policy",
                    LoadError::Redirect => "redirect",
                    LoadError::HttpsOnly(..) => "https-only",
                    _ => "network",
                };
                crate::diagnostics::record("load-error", kind);
                return Err(error);
            }
        };
        let response_started = Instant::now();
        if frame.as_ref().is_some_and(|frame| {
            !embed_policy::allows_embedding(opened.body.headers(), &opened.url, &frame.ancestors)
                || opened
                    .body
                    .headers()
                    .get("Content-Disposition")
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| download::disposition(value).0)
        }) {
            return Err(LoadError::BlockedFrame);
        }
        let frame_sources = embed_policy::SourceLists::frames(opened.body.headers());
        #[cfg(any(
            target_os = "android",
            windows,
            all(target_os = "linux", target_arch = "x86_64")
        ))]
        let media_sources = embed_policy::SourceLists::media(opened.body.headers());
        let script_policy = ScriptPolicy::from_headers(opened.body.headers());
        loading.image_referrer =
            referrer::Policy::from_headers(opened.body.headers()).unwrap_or_default();
        // The policy applies to the frame navigation, not to its own resources.
        loading.frame = None;
        if allow_downloads
            && opened.url.scheme() != "file"
            && !he_results
            && (200..300).contains(&opened.status)
            && !matches!(opened.status, 204..=206)
        {
            let (attachment, filename) = opened
                .body
                .headers()
                .get("Content-Disposition")
                .and_then(|value| value.to_str().ok())
                .map_or((false, None), download::disposition);
            let hint = hint
                .as_ref()
                .filter(|(origin, _)| *origin == opened.url.origin())
                .map(|(_, name)| name.as_str());
            let pdf_download =
                opened.media.mime == "application/pdf" && !self.preferences().modules.pdf;
            if attachment || hint.is_some() || !opened.media.is_displayable() || pdf_download {
                if !self.preferences().modules.downloads {
                    return Err(LoadError::UnsupportedMedia(
                        crate::ui!(
                            "設定のモジュールストアでダウンロードを有効にしてください。",
                            "Enable downloads in the Module Store under Settings."
                        )
                        .into(),
                    ));
                }
                let name = download::filename(&opened.url, filename, hint);
                return Ok(BrowseResult::Download(download::Download::new(
                    name,
                    opened.body.into_body(),
                )));
            }
        }
        let response = loading.read(kind, opened)?;
        if he_results {
            let settings = self.preferences();
            let markup = hesearch::results(&response, &settings);
            let mut page = Page::internal(response.url, markup);
            page.status = Some(response.status);
            page.posted = true;
            page.preferences = settings;
            return Ok(BrowseResult::Page(page));
        }
        let timing = crate::js::NavigationTiming {
            origin: navigation_started,
            fetch_start: fetch_started,
            response_start: response_started,
            response_end: Instant::now(),
        };
        let url = response.url;
        loading.site = Some(Site::of(&url));
        loading.initiator = Some(url.clone());
        let document_cookies = DocumentCookies {
            jar: Arc::clone(&self.cookies),
            url: url.clone(),
        };
        let status = Some(response.status);
        let mut resources = Resources::default();
        resources.svg_uses.policy = embed_policy::SourceLists::images(&response.headers);
        resources.extension_styles = loading.rules.content_styles(&url);
        let mut asset_sources = HashMap::default();
        let mut pending_images = None;
        let mut pending_fonts = None;
        let mut social_posts = HashSet::default();
        let scripted_html = response.media.mime == "text/html" || response.media.mime.is_empty();
        let xml = matches!(
            response.media.mime.as_str(),
            "application/xhtml+xml" | "application/xml" | "text/xml"
        );
        let scripted_document = scripted_html || xml;
        resources.defer_images =
            frame.is_none() && scripted_html && matches!(url.scheme(), "http" | "https");
        let frame_restrictions = frame
            .as_ref()
            .map_or_else(Default::default, |frame| frame.restrictions);
        let inert_frame = frame_restrictions.inert;
        let frame_preview = (inert_frame && response.status == 200)
            .then(|| social_embeds::frame_preview(&mut loading, &url))
            .flatten();
        let history = history.map(|mut seed| {
            if seed.url != url {
                seed.state = Default::default();
                seed.url.clone_from(&url);
            }
            seed
        });
        let (mut document, encoding) = if response.media.mime == "application/pdf" {
            if !self.preferences().modules.pdf {
                return Err(LoadError::UnsupportedMedia(
                    crate::ui!(
                        "設定で PDF ビューアを有効にしてください。",
                        "Enable the PDF viewer in Settings."
                    )
                    .into(),
                ));
            }
            let document = crate::pdf::open(&response.data, &mut resources)
                .map_err(|error| LoadError::UnsupportedMedia(format!("PDF: {error}")))?;
            (document, UTF_8)
        } else if response.media.mime.starts_with("image/") {
            let image = self
                .decode_image(&response.data)
                .ok_or_else(|| LoadError::UnsupportedMedia(response.media.mime.clone()))?;
            let document = ScriptPage::parse("<!doctype html><img id=resource>", Limits::default());
            let id = document.document().element_by_id("resource").unwrap();
            resources.images.insert(id, Arc::new(image));
            (document, UTF_8)
        } else if response.media.mime == "text/plain" {
            let value = response.media.text(&response.data, UTF_8);
            let mut html = String::from("<!doctype html><pre>\n");
            for ch in value.chars() {
                match ch {
                    '&' => html.push_str("&amp;"),
                    '<' => html.push_str("&lt;"),
                    '>' => html.push_str("&gt;"),
                    _ => html.push(ch),
                }
            }
            (ScriptPage::parse(&html, Limits::default()), UTF_8)
        } else if xml && inert_frame {
            let (source, encoding) = response
                .media
                .xhtml(&response.data)
                .map_err(|error| LoadError::InvalidXhtml(error.to_string()))?;
            let document = crate::html::parse_xhtml(&source)
                .map_err(|error| LoadError::InvalidXhtml(error.to_string()))?;
            loading.assets(
                &document,
                &url,
                encoding,
                &mut resources,
                &mut asset_sources,
                true,
                &mut pending_images,
                &mut pending_fonts,
            );
            (
                ScriptPage::from_document(
                    document,
                    self.script_limits,
                    Some(document_cookies),
                    self.storage_areas(&url),
                ),
                encoding,
            )
        } else if scripted_html && inert_frame {
            let (source, encoding) = frame_preview.map_or_else(
                || response.media.html(&response.data),
                |source| (source, UTF_8),
            );
            let document = crate::html::parse(&source);
            loading.assets(
                &document,
                &url,
                encoding,
                &mut resources,
                &mut asset_sources,
                true,
                &mut pending_images,
                &mut pending_fonts,
            );
            (
                ScriptPage::from_document(
                    document,
                    self.script_limits,
                    None,
                    self.storage_areas(&url),
                ),
                encoding,
            )
        } else if scripted_document {
            let (source, encoding) = if xml {
                response
                    .media
                    .xhtml(&response.data)
                    .map_err(|e| LoadError::InvalidXhtml(e.to_string()))?
            } else {
                let (text, encoding) = response.media.html(&response.data);
                (std::borrow::Cow::Owned(text), encoding)
            };
            let parsing = Instant::now();
            crate::console_log::event("html", format_args!("parse start {} bytes", source.len()));
            let mut document = ScriptPage::parse_markup_with_loader(
                &source,
                xml.then_some(response.media.mime.as_str()),
                self.script_limits,
                Some(document_cookies),
                Some((
                    fetch::FetchContext::new(
                        self.clone(),
                        url.clone(),
                        if response.posted {
                            USER_AGENT
                        } else {
                            store::user_agent(&url).unwrap_or(USER_AGENT)
                        },
                    ),
                    self.storage_areas(&url),
                )),
                self.viewport,
                PageResources {
                    timing: Some(timing),
                    policy: script_policy,
                    loading: &mut loading,
                    url: &url,
                    encoding,
                    assets: &mut resources,
                    sources: &mut asset_sources,
                    pending_fonts: &mut pending_fonts,
                    pending_images: &mut pending_images,
                    history: history.as_ref(),
                    frame: frame.as_ref().and_then(|frame| frame.window.as_ref()),
                    permissions_blocked: permissions::blocked_by_policy(&response.headers, &url),
                },
            )
            .map_err(|e| LoadError::InvalidXhtml(e.to_string()))?;
            crate::console_log::event(
                "html",
                format_args!("parsed in {}ms", parsing.elapsed().as_millis()),
            );
            social_embeds::refresh(&mut document, &url, &mut loading, &mut social_posts);
            loading.assets(
                document.document(),
                &url,
                encoding,
                &mut resources,
                &mut asset_sources,
                true,
                &mut pending_images,
                &mut pending_fonts,
            );
            (document, encoding)
        } else {
            return Err(LoadError::UnsupportedMedia(response.media.mime));
        };
        if xml && inert_frame {
            document.set_document_mime(&response.media.mime);
        }
        document.set_character_set(encoding.name());
        document.set_resources(&resources);
        document.set_viewport(self.viewport);
        if !scripted_document || inert_frame {
            document.set_location(&url);
            if let Some(seed) = &history {
                document.restore_history(seed, false, false);
            }
        }
        if let Some(window) = frame.as_ref().and_then(|frame| frame.window.clone())
            && (!scripted_document || inert_frame)
        {
            document.attach_frame_window(window, &url, inert_frame);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(LoadError::Cancelled);
        }
        let frames = if frame.is_none() {
            frames::Frames::load(self, document.document(), &url, loading.deadline, cancel)
        } else {
            None
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(LoadError::Cancelled);
        }
        let mut page = Page {
            url,
            document: Box::new(document),
            resources,
            status,
            posted: response.posted,
            encoding,
            html_source: (scripted_html && frame.is_none()).then(|| response.data.into()),
            viewport: self.viewport,
            asset_sources,
            lazy_image_bounds: HashMap::default(),
            lazy_images_stopped: false,
            pending_images,
            pending_fonts,
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            video: Default::default(),
            paint_resources: Some(paint_resources::PaintResources::new(self.clone())),
            frames,
            inline_frames: Default::default(),
            frame_ancestors: frame
                .as_ref()
                .map_or_else(Vec::new, |frame| frame.ancestors.clone()),
            frame_sources,
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            media_sources,
            inert_frame,
            frame_restrictions,
            image_referrer: loading.image_referrer,
            preferences: self.preferences(),
            social_posts,
        };
        if page.frames.is_none() {
            inline_frames::refresh(&mut page, self);
            let budget = std::cell::Cell::new(inline_frames::MAX_INLINE_FRAMES);
            let budget = frame.as_ref().map_or(Some(&budget), |frame| frame.budget);
            if let Some(budget) = budget
                && !self.progressive_images
            {
                let limit = if frame.is_some() { 2 } else { 6 };
                let deadline = loading
                    .deadline
                    .min(Instant::now() + Duration::from_secs(4));
                page.load_pending_frames(limit, deadline, budget, cancel);
            }
        }
        page.update_frame_load_state();
        Ok(BrowseResult::Page(page))
    }

    pub fn refresh_assets(&self, page: &mut Page, cancel: &AtomicBool) {
        // Home has only bundled resources. A network refresh would evict its local wallpaper.
        if page.url.as_str() == HOME {
            return;
        }
        if page.is_setup() {
            page.refresh_setup_images();
            return;
        }
        let mut network = self.with_viewport(page.viewport);
        network.preferences = Some(page.preferences.clone());
        let mut loading = Load::new(&network, cancel, Some(page.url.clone()), false);
        loading.filter = Some(page.document.extension_filter());
        loading.image_referrer = page.image_referrer;
        if !page.inert_frame {
            page.document.run_inserted_scripts(PageResources {
                timing: None,
                policy: ScriptPolicy::default(),
                loading: &mut loading,
                url: &page.url,
                encoding: page.encoding,
                assets: &mut page.resources,
                sources: &mut page.asset_sources,
                pending_fonts: &mut page.pending_fonts,
                pending_images: &mut page.pending_images,
                history: None,
                frame: None,
                permissions_blocked: Vec::new(),
            });
            social_embeds::refresh(
                &mut page.document,
                &page.url,
                &mut loading,
                &mut page.social_posts,
            );
        }
        loading.assets(
            page.document.document(),
            &page.url,
            page.encoding,
            &mut page.resources,
            &mut page.asset_sources,
            true,
            &mut page.pending_images,
            &mut page.pending_fonts,
        );
        page.document.set_resources(&page.resources);
        if page.frames.is_none() {
            inline_frames::refresh(page, &network);
            page.update_frame_load_state();
        }
    }

    fn agent(&self, url: &Url) -> ureq::Agent {
        let loopback = match url.host() {
            Some(Host::Ipv4(host)) => host.is_loopback(),
            Some(Host::Ipv6(host)) => host.is_loopback(),
            Some(Host::Domain(host)) => host == "localhost" || host.ends_with(".localhost"),
            None => false,
        };
        let agents = self
            .agents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if loopback && let Some(direct) = &agents.direct {
            direct.clone()
        } else {
            agents.proxied.clone()
        }
    }
}

pub(crate) enum Browse<'a> {
    Local(Url, &'a str),
    Address(Url),
    Link(Url, &'a Url, Option<String>),
    Form(Submission),
    Frame(Url, FrameLoad<'a>),
}

pub(crate) struct FrameLoad<'a> {
    post: Option<submission::Post>,
    source: &'a Url,
    ancestors: Vec<Url>,
    policy: Option<&'a embed_policy::SourceLists>,
    secure: bool,
    deadline: Instant,
    budget: Option<&'a std::cell::Cell<usize>>,
    restrictions: frame_sandbox::Restrictions,
    window: Option<crate::js::windows::FrameWindow>,
}

pub(crate) enum BrowseResult {
    Page(Page),
    Download(download::Download),
}

impl BrowseResult {
    fn page(self) -> Page {
        match self {
            Self::Page(page) => page,
            Self::Download(_) => unreachable!("downloads are disabled for document-only requests"),
        }
    }
}

struct PageResources<'a, 'b> {
    permissions_blocked: Vec<permissions::Kind>,
    timing: Option<crate::js::NavigationTiming>,
    policy: ScriptPolicy,
    history: Option<&'a crate::js::history::Seed>,
    frame: Option<&'a crate::js::windows::FrameWindow>,
    loading: &'a mut Load<'b>,
    url: &'a Url,
    encoding: &'static Encoding,
    assets: &'a mut Resources,
    sources: &'a mut HashMap<NodeId, AssetSource>,
    pending_fonts: &'a mut Option<web_fonts::PendingFonts>,
    pending_images: &'a mut Option<images::PendingImages>,
}

impl ParserResources for PageResources<'_, '_> {
    fn manages_frames(&self) -> bool {
        true
    }

    fn site_permissions(&self) -> bool {
        self.loading.network.site_permissions
            && self.frame.is_none()
            && self.loading.frame.is_none()
    }

    fn blocked_site_permissions(&self) -> Vec<permissions::Kind> {
        self.permissions_blocked.clone()
    }

    fn script_policy(&self) -> ScriptPolicy {
        self.policy.clone()
    }

    fn navigation_timing(&self) -> Option<crate::js::NavigationTiming> {
        self.timing
    }

    fn character_set(&self) -> &'static str {
        self.encoding.name()
    }

    fn frame_window(&self) -> Option<(crate::js::windows::FrameWindow, &Url)> {
        Some((self.frame?.clone(), self.url))
    }

    fn history_seed(&self) -> Option<&crate::js::history::Seed> {
        self.history
    }

    fn content_scripts(&self) -> Vec<crate::extensions::content_scripts::ContentScripts> {
        self.loading.rules.content_scripts(self.url)
    }

    fn attach_request_filter(&mut self, filter: crate::js::ExtensionRequestFilter) {
        self.loading.filter = Some(filter);
    }

    fn can_load_external_scripts(&self) -> bool {
        // Dynamically inserted external scripts can wait for the first
        // interactive frame. Parser-blocking scripts use the parser's fetch path.
        if self.timing.is_some()
            && self.loading.network.interactive
            && self.frame.is_none()
            && self.loading.frame.is_none()
            && self
                .loading
                .filter
                .as_ref()
                .is_none_or(|filter| filter.is_empty())
        {
            return false;
        }
        self.loading.requests_left.load(Ordering::Relaxed) != 0
            && self
                .loading
                .deadline
                .saturating_duration_since(Instant::now())
                >= Duration::from_millis(100)
    }

    fn load_cancelled(&self) -> bool {
        self.loading.cancel.load(Ordering::Relaxed) || Instant::now() >= self.loading.deadline
    }

    fn download_classic(
        &self,
        document: &Document,
        src: &str,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
        limit: usize,
    ) -> Option<crate::js::ScriptDownload> {
        let load = &self.loading;
        // Keep frame policies, extension callbacks and diagnostics on their owner.
        if !load.network.interactive
            || self.frame.is_some()
            || load.frame.is_some()
            || !self.can_prefetch_modules()
            || crate::diagnostics::enabled()
            || self.load_cancelled()
        {
            return None;
        }
        let address = validate(document_base(document, self.url).join(src).ok()?).ok()?;
        if !matches!(address.scheme(), "http" | "https") {
            return None;
        }
        let network = load.network.clone();
        let deadline = load.deadline;
        let requests_left = Arc::clone(&load.requests_left);
        let site = load.site.clone();
        let initiator = load.initiator.clone();
        let rules = Arc::clone(&load.rules);
        let image_referrer = load.image_referrer;
        let preferences = Arc::clone(&load.preferences);
        let document = self.url.clone();
        let encoding = self.encoding;
        let policy = policy.clone();
        let attributes = attributes.clone();
        crate::js::ScriptDownload::start(limit, move |cancel| {
            let mut loading = Load {
                network: &network,
                filter: None,
                deadline,
                cancel,
                requests_left,
                site,
                initiator,
                rules,
                #[cfg(any(
                    target_os = "android",
                    windows,
                    all(target_os = "linux", target_arch = "x86_64")
                ))]
                media_sources: None,
                frame: None,
                image_referrer,
                preferences,
            };
            loading.classic_script(address, &document, &policy, &attributes, encoding)
        })
    }

    fn script(
        &mut self,
        document: &Document,
        src: &str,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> Option<(String, Url)> {
        let base = document_base(document, self.url);
        let address = base.join(src).ok()?;
        if address.scheme() == "data" {
            // Local classic scripts still consume the document request budget
            // and must satisfy CSP, MIME and integrity checks before execution.
            if address.as_str().len() > 64 * 1024 * 1024
                || self.loading.cancel.load(Ordering::Relaxed)
                || Instant::now() >= self.loading.deadline
                || !policy.allows_external(self.url, &address, attributes)
            {
                return None;
            }
            self.loading
                .requests_left
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(1)
                })
                .ok()?;
            let data = data_url::DataUrl::process(address.as_str()).ok()?;
            let media = Media::parse(&data.mime_type().to_string());
            if !javascript_mime(&media.mime) {
                return None;
            }
            let (bytes, _) = data.decode_to_vec().ok()?;
            if !script_policy::integrity_matches(attributes.integrity.as_deref(), &bytes) {
                return None;
            }
            return Some((media.text(&bytes, self.encoding).into_owned(), address));
        }
        let address = validate(address).ok()?;
        if !matches!(address.scheme(), "http" | "https") {
            return None;
        }
        self.loading
            .classic_script(address, self.url, policy, attributes, self.encoding)
    }

    fn module_base(&self, document: &Document) -> Url {
        document_base(document, self.url)
    }

    fn can_prefetch_modules(&self) -> bool {
        // Background extension callbacks may observe and modify request order.
        self.loading
            .filter
            .as_ref()
            .is_none_or(|filter| filter.is_empty())
    }

    fn module_allowed(
        &self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> bool {
        policy.allows_external(self.url, url, attributes)
    }

    fn module_data(
        &mut self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
        kind: &str,
    ) -> Result<(Url, Vec<u8>, ScriptDigests), String> {
        let response = self
            .loading
            .fetch_script(url.clone(), Kind::Module, self.url, policy, attributes)
            .map_err(|error| error.to_string())?;
        let mime = response.media.mime.as_str();
        let accepted = match kind {
            "json" => matches!(mime, "application/json" | "text/json") || mime.ends_with("+json"),
            "text" | "bytes" => true,
            _ => false,
        };
        if !(200..300).contains(&response.status) || !accepted {
            return Err(format!(
                "expected a {kind} module, received HTTP {} ({mime})",
                response.status
            ));
        }
        Ok((
            response.url,
            response.data.to_vec(),
            ScriptDigests::new(&response.data),
        ))
    }

    fn module_source(
        &mut self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> Result<Option<Vec<u8>>, String> {
        let response = self
            .loading
            .fetch_script(url.clone(), Kind::Module, self.url, policy, attributes)
            .map_err(|error| error.to_string())?;
        if (200..300).contains(&response.status) {
            if response.media.mime == "application/wasm" {
                return Ok(Some(response.data.to_vec()));
            }
            if javascript_mime(&response.media.mime) {
                return Ok(None);
            }
        }
        Err(format!(
            "expected a module, received HTTP {} ({})",
            response.status, response.media.mime
        ))
    }

    fn module(
        &mut self,
        url: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> Result<(Url, String, ScriptDigests), String> {
        let response = self
            .loading
            .fetch_script(url.clone(), Kind::Module, self.url, policy, attributes)
            .map_err(|error| error.to_string())?;
        if !(200..300).contains(&response.status) || !javascript_mime(&response.media.mime) {
            return Err(format!(
                "expected a JavaScript module, received HTTP {} ({})",
                response.status, response.media.mime
            ));
        }
        let source = String::from_utf8_lossy(&response.data);
        Ok((
            response.url,
            source.trim_start_matches('\u{feff}').to_owned(),
            ScriptDigests::new(&response.data),
        ))
    }

    fn document_styles(&mut self, document: &Document) -> Resources {
        if !self.loading.network.progressive_images
            || is_settings(self.url)
            || !self.can_prefetch_modules()
        {
            return self.styles(document);
        }
        self.loading.assets(
            document,
            self.url,
            self.encoding,
            self.assets,
            self.sources,
            true,
            self.pending_images,
            self.pending_fonts,
        );
        self.assets.clone()
    }

    fn blocking_images(&mut self, document: &Document) -> Option<Resources> {
        if self.loading.network.progressive_images && !is_settings(self.url) {
            return None;
        }
        self.loading.assets(
            document,
            self.url,
            self.encoding,
            self.assets,
            self.sources,
            true,
            self.pending_images,
            self.pending_fonts,
        );
        Some(self.assets.clone())
    }

    fn styles(&mut self, document: &Document) -> Resources {
        // A parser-blocking script can flush linked CSS after the body has
        // already supplied images. Start the first progressive batch during
        // that wait. The final document pass reconciles any changed sources.
        if self.timing.is_some()
            && self.loading.network.interactive
            && self.loading.network.progressive_images
            && self.frame.is_none()
            && self.loading.frame.is_none()
            && self.pending_images.is_none()
            && !is_settings(self.url)
            && self.can_prefetch_modules()
            && document
                .walk(Document::ROOT)
                .any(|(_, node)| node.name() == Some("img"))
        {
            return self.document_styles(document);
        }
        self.loading.assets(
            document,
            self.url,
            self.encoding,
            self.assets,
            self.sources,
            false,
            &mut None,
            self.pending_fonts,
        );
        self.assets.clone()
    }
}

#[derive(Clone, PartialEq, Eq)]
enum AssetSource {
    Stylesheet(Url),
    InlineStyle { base: Url, text: Arc<str> },
    Image(Arc<[Url]>, referrer::Policy, ImageLoading),
    Background(Url, referrer::Policy),
}

impl AssetSource {
    fn same_resource(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Image(urls, policy, _), Self::Image(other_urls, other_policy, _)) => {
                urls == other_urls && policy == other_policy
            }
            _ => self == other,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImageLoading {
    Eager,
    Deferred,
    InRange,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Document,
    Frame,
    Stylesheet,
    Script,
    Module,
    Image,
    Mask,
    SvgUse,
    Manifest,
    Font,
    #[cfg(any(
        target_os = "android",
        windows,
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    Video,
}

/// `Sec-Fetch-Site`: how the initiator relates to the target origin.
pub(crate) fn fetch_site(initiator: Option<&Url>, target: &Url) -> &'static str {
    let Some(initiator) = initiator else {
        return "none";
    };
    if initiator.origin() == target.origin() {
        "same-origin"
    } else if Site::of(initiator).matches(target) {
        "same-site"
    } else {
        "cross-site"
    }
}

impl Kind {
    fn is_media(self) -> bool {
        #[cfg(any(
            target_os = "android",
            windows,
            all(target_os = "linux", target_arch = "x86_64")
        ))]
        if self == Self::Video {
            return true;
        }
        false
    }

    fn rule_kind(self) -> RuleKind {
        match self {
            Self::Document => RuleKind::MainFrame,
            Self::Frame => RuleKind::SubFrame,
            Self::Stylesheet => RuleKind::Stylesheet,
            Self::Script | Self::Module => RuleKind::Script,
            Self::Image | Self::Mask | Self::SvgUse => RuleKind::Image,
            Self::Manifest => RuleKind::Unsupported,
            Self::Font => RuleKind::Font,
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            Self::Video => RuleKind::Media,
        }
    }

    fn web_request_type(self) -> &'static str {
        match self {
            Self::Document => "main_frame",
            Self::Frame => "sub_frame",
            Self::Stylesheet => "stylesheet",
            Self::Script | Self::Module => "script",
            Self::Image | Self::Mask | Self::SvgUse => "image",
            Self::Manifest => "other",
            Self::Font => "font",
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            Self::Video => "media",
        }
    }

    /// `Sec-Fetch-Dest` for this resource type.
    fn fetch_dest(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Frame => "iframe",
            Self::Stylesheet => "style",
            Self::Script | Self::Module => "script",
            Self::Image | Self::Mask | Self::SvgUse => "image",
            Self::Manifest => "manifest",
            Self::Font => "font",
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            Self::Video => "video",
        }
    }

    /// `Sec-Fetch-Mode`; module scripts and CORS requests use `cors`.
    fn fetch_mode(self) -> &'static str {
        match self {
            Self::Document | Self::Frame => "navigate",
            Self::Module | Self::Mask | Self::Font => "cors",
            Self::SvgUse => "same-origin",
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            Self::Video => "cors",
            _ => "no-cors",
        }
    }

    fn accept(self) -> &'static str {
        match self {
            Self::Document | Self::Frame => {
                "text/html, application/xhtml+xml, text/plain;q=0.9, image/*;q=0.8, */*;q=0.5"
            }
            Self::Stylesheet => "text/css,*/*;q=0.1",
            Self::Script | Self::Module => "*/*",
            Self::Manifest => "application/manifest+json,application/json;q=0.9",
            Self::Font => "font/woff2,font/woff,font/ttf,font/otf,*/*;q=0.1",
            Self::Image | Self::Mask | Self::SvgUse => {
                "image/webp,image/png,image/jpeg,image/gif,image/svg+xml,image/*;q=0.8"
            }
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            Self::Video => {
                "video/*,audio/*,application/vnd.apple.mpegurl,application/x-mpegurl,application/ogg,text/vtt;q=0.9,*/*;q=0.1"
            }
        }
    }
}

#[derive(Clone, Copy)]
enum RequestPolicy<'a> {
    Script(&'a Url, &'a ScriptPolicy, &'a ScriptAttributes),
    SvgUse(&'a Url, &'a embed_policy::SourceLists),
}

struct Opened {
    url: Url,
    status: u16,
    media: Media,
    body: ureq::http::Response<ureq::Body>,
    posted: bool,
    cache_request: Option<cache::Request>,
}

impl Opened {
    fn local(url: &Url, encoded: &str) -> Result<Self, LoadError> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        if url.scheme() != "file" || url.host().is_some() {
            return Err(LoadError::InvalidAddress);
        }
        let path = url.to_file_path().map_err(|_| LoadError::InvalidAddress)?;
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mime = match extension.as_str() {
            "html" | "htm" => "text/html",
            "xhtml" | "xht" => "application/xhtml+xml",
            "txt" => "text/plain",
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "svg" => "image/svg+xml",
            _ => return Err(LoadError::UnsupportedMedia(extension)),
        };
        let data = STANDARD
            .decode(encoded)
            .map_err(|_| LoadError::InvalidAddress)?;
        Ok(Self {
            url: url.clone(),
            status: 200,
            media: Media::parse(mime),
            body: ureq::http::Response::new(ureq::Body::builder().data(data)),
            posted: false,
            cache_request: None,
        })
    }
}

struct Response {
    url: Url,
    headers: ureq::http::HeaderMap,
    status: u16,
    media: Media,
    data: Vec<u8>,
    posted: bool,
}

struct Load<'a> {
    network: &'a Network,
    filter: Option<crate::js::ExtensionRequestFilter>,
    deadline: Instant,
    cancel: &'a AtomicBool,
    requests_left: Arc<AtomicUsize>,
    site: Option<Site>,
    initiator: Option<Url>,
    rules: Arc<Rules>,
    frame: Option<&'a FrameLoad<'a>>,
    #[cfg(any(
        target_os = "android",
        windows,
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    media_sources: Option<&'a embed_policy::SourceLists>,
    image_referrer: referrer::Policy,
    preferences: Arc<Settings>,
}

impl<'a> Load<'a> {
    fn new(
        network: &'a Network,
        cancel: &'a AtomicBool,
        initiator: Option<Url>,
        refresh_rules: bool,
    ) -> Self {
        Self {
            network,
            filter: None,
            cancel,
            deadline: Instant::now() + Duration::from_secs(20),
            requests_left: Arc::new(AtomicUsize::new(64)),
            site: initiator.as_ref().map(Site::of),
            initiator,
            rules: network.extension_rules(refresh_rules),
            frame: None,
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            media_sources: None,
            image_referrer: referrer::Policy::None,
            preferences: network.preferences(),
        }
    }

    fn request_allowed(&self, url: &Url, request_type: &str, method: &str) -> bool {
        !matches!(
            self.filter
                .as_ref()
                .and_then(|filter| filter.decide(url, request_type, method)),
            Some(crate::js::RequestDecision::Cancel)
        )
    }

    fn fetch(&mut self, url: Url, kind: Kind, secure: bool) -> Result<Response, LoadError> {
        self.request(url, kind, secure, None)
    }

    fn request(
        &mut self,
        url: Url,
        kind: Kind,
        secure: bool,
        post: Option<submission::Post>,
    ) -> Result<Response, LoadError> {
        let opened = self.open(url, kind, secure, post, false, None)?;
        self.read(kind, opened)
    }

    fn classic_script(
        &mut self,
        address: Url,
        document: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
        encoding: &'static Encoding,
    ) -> Option<(String, Url)> {
        let response = self
            .fetch_script(address, Kind::Script, document, policy, attributes)
            .ok()?;
        if !(200..300).contains(&response.status)
            || !javascript_mime(&response.media.mime)
            || !script_policy::integrity_matches(attributes.integrity.as_deref(), &response.data)
        {
            return None;
        }
        Some((
            response.media.text(&response.data, encoding).into_owned(),
            response.url,
        ))
    }

    fn fetch_script(
        &mut self,
        url: Url,
        kind: Kind,
        document: &Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> Result<Response, LoadError> {
        let opened = self.open(
            url,
            kind,
            document.scheme() == "https",
            None,
            false,
            Some(RequestPolicy::Script(document, policy, attributes)),
        )?;
        self.read(kind, opened)
    }

    fn open(
        &mut self,
        url: Url,
        kind: Kind,
        secure: bool,
        post: Option<submission::Post>,
        allow_downloads: bool,
        policy: Option<RequestPolicy<'_>>,
    ) -> Result<Opened, LoadError> {
        let start = Instant::now();
        let target = crate::console_log::target(&url);
        let resource = kind.web_request_type();
        crate::console_log::event(
            "request",
            format_args!(
                "{resource} {} {target}",
                if post.is_some() { "POST" } else { "GET" }
            ),
        );
        self.open_inner(url, kind, secure, post, allow_downloads, policy)
            .inspect_err(|error| {
                crate::console_log::event(
                    "request failed",
                    format_args!(
                        "{resource} {target} {}ms {}",
                        start.elapsed().as_millis(),
                        error.diagnostic()
                    ),
                );
            })
    }

    fn open_inner(
        &mut self,
        mut url: Url,
        kind: Kind,
        secure: bool,
        mut post: Option<submission::Post>,
        allow_downloads: bool,
        policy: Option<RequestPolicy<'_>>,
    ) -> Result<Opened, LoadError> {
        let navigation = kind == Kind::Document;
        let mut same_site = true;
        let mut mask_origin = None;
        let mut image_referrer = self.image_referrer;
        for redirects in 0..=8 {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
            let method = if post.is_some() { "POST" } else { "GET" };
            if !navigation && let Some(filter) = &self.filter {
                match filter.decide(&url, kind.web_request_type(), method) {
                    Some(crate::js::RequestDecision::Cancel) => {
                        return Err(LoadError::BlockedByExtension);
                    }
                    Some(crate::js::RequestDecision::Redirect(target)) => {
                        url = target;
                        continue;
                    }
                    None => {}
                }
            }
            let https_original = if navigation || kind == Kind::Frame {
                self.network
                    .https
                    .upgrade(&mut url, self.preferences.https_only)
            } else {
                None
            };
            let transport_error = |error: ureq::Error| match &https_original {
                Some(original) => LoadError::HttpsOnly(original.clone(), error.to_string()),
                None => LoadError::Network(error),
            };
            apply_extension_rules(
                &self.rules,
                &mut url,
                self.initiator.as_ref(),
                kind.rule_kind(),
                method,
            )?;
            match policy {
                Some(RequestPolicy::Script(document, policy, attributes))
                    if !policy.allows_external(document, &url, attributes) =>
                {
                    return Err(LoadError::BlockedScript);
                }
                Some(RequestPolicy::SvgUse(document, policy))
                    if !matches!(url.scheme(), "http" | "https")
                        || url.origin() != document.origin()
                        || !policy.allows(document, &url) =>
                {
                    return Err(LoadError::InvalidAddress);
                }
                _ => {}
            }
            if !navigation
                && let Some(source) = self
                    .frame
                    .and_then(|frame| frame.ancestors.first())
                    .or(self.initiator.as_ref())
                && !social_embeds::permitted(self.preferences.social_embeds, source, &url)
            {
                return Err(LoadError::BlockedFrame);
            }
            if let Some(frame) = self.frame {
                if frame
                    .policy
                    .map_or(url.origin() != frame.source.origin(), |policy| {
                        !policy.allows(frame.ancestors.last().unwrap_or(frame.source), &url)
                    })
                    || frame.budget.is_some()
                        && frame.ancestors.iter().any(|ancestor| {
                            ancestor[..url::Position::AfterQuery]
                                == url[..url::Position::AfterQuery]
                        })
                {
                    return Err(LoadError::BlockedFrame);
                }
            }
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            if let Some(policy) = self.media_sources
                && let Some(source) = &self.initiator
                && !policy.allows(source, &url)
            {
                return Err(LoadError::BlockedMedia);
            }
            same_site &= self.site.as_ref().is_none_or(|site| site.matches(&url));
            let requires_cors = matches!(kind, Kind::Mask | Kind::Module | Kind::Font);
            #[cfg(any(
                target_os = "android",
                windows,
                all(target_os = "linux", target_arch = "x86_64")
            ))]
            let requires_cors = requires_cors || kind == Kind::Video;
            if (requires_cors
                || matches!(policy, Some(RequestPolicy::Script(_, _, attrs))
                    if attrs.integrity.as_deref().is_some_and(|metadata| !metadata.trim().is_empty())))
                && mask_origin.is_none()
                && let Some(source) = &self.initiator
                && source.origin() != url.origin()
            {
                mask_origin = Some(source.origin().ascii_serialization());
            }
            if secure && url.scheme() != "https" {
                return Err(LoadError::MixedContent);
            }
            if !matches!(url.scheme(), "http" | "https") {
                return Err(LoadError::UnsupportedScheme);
            }
            self.requests_left
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(1)
                })
                .map_err(|_| LoadError::Budget)?;
            let duration = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or(LoadError::Budget)?;
            let fetch_url = &url[..url::Position::AfterQuery];
            let agent = self.network.agent(&url);
            let agent_base = if navigation || kind == Kind::Frame {
                if post.is_none() {
                    store::user_agent(&url)
                } else {
                    None
                }
            } else {
                self.initiator.as_ref().and_then(store::user_agent)
            };
            let identity = self
                .preferences
                .platform
                .identity(agent_base.unwrap_or(USER_AGENT));
            let hints = identity.client_hints(&url);
            let language = self.preferences.accept_language();
            let timeout = Some(duration.min(Duration::from_secs(6)));
            let document_timeout = if kind.is_media() {
                None
            } else if allow_downloads {
                Some(Duration::from_secs(15 * 60))
            } else {
                timeout
            };
            let io_timeout = (allow_downloads || kind.is_media()).then_some(Duration::from_secs(6));
            let cookies = if mask_origin.is_some() {
                String::new()
            } else {
                self.network
                    .cookies
                    .request_header(&url, same_site, navigation && post.is_none())
            };
            let mut cache_headers = ureq::http::HeaderMap::new();
            for (name, value) in [
                ("accept", kind.accept()),
                ("accept-language", language.as_str()),
                ("user-agent", identity.user_agent.as_str()),
                ("sec-fetch-site", fetch_site(self.initiator.as_ref(), &url)),
                ("sec-fetch-mode", kind.fetch_mode()),
                ("sec-fetch-dest", kind.fetch_dest()),
            ] {
                if let Ok(value) = value.parse() {
                    cache_headers.insert(name, value);
                }
            }
            if !cookies.is_empty() {
                cache_headers.insert(
                    "cookie",
                    cookies.parse().map_err(|_| LoadError::InvalidAddress)?,
                );
            }
            if navigation && self.initiator.is_none() {
                cache_headers.insert("sec-fetch-user", "?1".parse().unwrap());
                cache_headers.insert("upgrade-insecure-requests", "1".parse().unwrap());
            }
            if let Some(origin) = &mask_origin {
                cache_headers.insert(
                    "origin",
                    origin.parse().map_err(|_| LoadError::InvalidAddress)?,
                );
            }
            if let Some(hints) = &hints {
                for (name, value) in hints {
                    cache_headers
                        .insert(*name, value.parse().map_err(|_| LoadError::InvalidAddress)?);
                }
            }
            if kind == Kind::Image
                && let Some(value) = self
                    .initiator
                    .as_ref()
                    .and_then(|from| image_referrer.header(from, &url))
            {
                cache_headers.insert(
                    "referer",
                    value.parse().map_err(|_| LoadError::InvalidAddress)?,
                );
            }
            let cache_request =
                cache::Request::new(&url, self.initiator.as_ref(), method, cache_headers);
            let started = Instant::now();
            crate::console_log::event(
                "http",
                format_args!(
                    "{method} {} hop={redirects} timeout={timeout:?}",
                    crate::console_log::target(&url)
                ),
            );
            let cached = if kind.is_media() {
                cache::Lookup::Miss
            } else {
                self.network.cache.lookup(&cache_request)
            };
            let mut from_cache = matches!(cached, cache::Lookup::Fresh(_));
            let mut response = if let cache::Lookup::Fresh(value) = &cached {
                value.response()
            } else if let Some(post) = &mut post {
                let mut request = agent
                    .post(fetch_url)
                    .config()
                    .timeout_global(document_timeout)
                    .timeout_recv_response(timeout)
                    .timeout_send_request(timeout)
                    .timeout_send_body(timeout)
                    .timeout_per_read(io_timeout)
                    .timeout_per_write(io_timeout)
                    .build()
                    .header("Accept", kind.accept())
                    .header("Accept-Language", &language)
                    .header("User-Agent", identity.user_agent.as_str())
                    .header("Sec-Fetch-Site", fetch_site(self.initiator.as_ref(), &url))
                    .header("Sec-Fetch-Mode", kind.fetch_mode())
                    .header("Sec-Fetch-Dest", kind.fetch_dest())
                    .header("Content-Type", post.content_type.as_str());
                if let Some(hints) = &hints {
                    for (name, value) in hints {
                        request = request.header(*name, value.as_str());
                    }
                }
                if navigation && self.initiator.is_none() {
                    request = request
                        .header("Sec-Fetch-User", "?1")
                        .header("Upgrade-Insecure-Requests", "1");
                }
                if !cookies.is_empty() {
                    request = request.header("Cookie", cookies.as_str());
                }
                let body = std::mem::take(&mut post.body);
                let (result, body) =
                    self.io(kind, move |_| (request.send(body.as_slice()), body))?;
                post.body = body;
                result.map_err(transport_error)?
            } else {
                let mut request = agent
                    .get(fetch_url)
                    .config()
                    .timeout_global(document_timeout)
                    .timeout_recv_response(timeout)
                    .timeout_send_request(timeout)
                    .timeout_send_body(timeout)
                    .timeout_per_read(io_timeout)
                    .timeout_per_write(io_timeout)
                    .build()
                    .header("Accept", kind.accept())
                    .header("Accept-Language", &language)
                    .header("User-Agent", identity.user_agent.as_str())
                    .header("Sec-Fetch-Site", fetch_site(self.initiator.as_ref(), &url))
                    .header("Sec-Fetch-Mode", kind.fetch_mode())
                    .header("Sec-Fetch-Dest", kind.fetch_dest());
                if let Some(hints) = &hints {
                    for (name, value) in hints {
                        request = request.header(*name, value.as_str());
                    }
                }
                if navigation && self.initiator.is_none() {
                    request = request
                        .header("Sec-Fetch-User", "?1")
                        .header("Upgrade-Insecure-Requests", "1");
                }
                if !cookies.is_empty() {
                    request = request.header("Cookie", cookies.as_str());
                }
                if let Some(origin) = &mask_origin {
                    request = request.header("Origin", origin.as_str());
                }
                if kind == Kind::Image
                    && let Some(value) = self
                        .initiator
                        .as_ref()
                        .and_then(|from| image_referrer.header(from, &url))
                {
                    request = request.header("Referer", value.as_str());
                }
                if let cache::Lookup::Stale(value) = &cached {
                    for (name, value) in value.validators() {
                        request = request.header(name, value);
                    }
                }
                self.io(kind, move |_| request.call())?
                    .map_err(transport_error)?
            };
            crate::console_log::event(
                "headers",
                format_args!(
                    "{} {} cache={from_cache} {}ms",
                    response.status().as_u16(),
                    crate::console_log::target(&url),
                    started.elapsed().as_millis()
                ),
            );
            if response.status().as_u16() == 304
                && let cache::Lookup::Stale(value) = &cached
            {
                response =
                    self.network
                        .cache
                        .revalidated(&cache_request, value, response.headers());
                from_cache = true;
            }
            if post.is_some() && (200..400).contains(&response.status().as_u16()) {
                self.network.cache.clear();
            }
            if let Some(origin) = &mask_origin {
                if !fetch::cors_allows(response.headers(), origin, false) {
                    return Err(LoadError::InvalidAddress);
                }
            } else {
                self.network.cookies.receive(
                    &url,
                    response
                        .headers()
                        .get_all("Set-Cookie")
                        .iter()
                        .filter_map(|value| value.to_str().ok()),
                    same_site,
                    navigation,
                );
            }
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = response.headers().get("Location")
            {
                if redirects == 8 || hesearch::matches_post(&url, post.as_ref()) {
                    return Err(LoadError::Redirect);
                }
                let location = location.to_str().map_err(|_| LoadError::Redirect)?;
                if let Some(policy) = referrer::Policy::from_headers(response.headers()) {
                    image_referrer = policy;
                }
                let mut next = resource_address(&url, location).ok_or(LoadError::Redirect)?;
                if navigation && !from_cache && matches!(status, 301 | 308) {
                    self.network
                        .cache
                        .store(&cache_request, status, response.headers(), &[]);
                }
                if mask_origin.is_some() && url.origin() != next.origin() {
                    mask_origin = Some("null".to_owned());
                }
                if next.fragment().is_none() {
                    next.set_fragment(url.fragment());
                }
                if matches!(status, 301 | 302 | 303) {
                    post = None;
                }
                same_site = same_site && Site::of(&url).matches(&next);
                url = next;
                continue;
            }
            if kind != Kind::Document && !(200..300).contains(&status) {
                return Err(LoadError::InvalidAddress);
            }
            let media = Media::parse(
                response
                    .headers()
                    .get("Content-Type")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or(""),
            );
            return Ok(Opened {
                url,
                status,
                media,
                body: response,
                posted: post.is_some(),
                cache_request: (!from_cache && post.is_none() && !kind.is_media())
                    .then_some(cache_request),
            });
        }
        Err(LoadError::Redirect)
    }

    fn read(&self, kind: Kind, opened: Opened) -> Result<Response, LoadError> {
        let start = Instant::now();
        let target = crate::console_log::target(&opened.url);
        let result = self.read_inner(kind, opened);
        match &result {
            Ok(response) => crate::console_log::event(
                "body",
                format_args!(
                    "{target} {} bytes {}ms",
                    response.data.len(),
                    start.elapsed().as_millis()
                ),
            ),
            Err(error) => crate::console_log::event(
                "body failed",
                format_args!(
                    "{target} {}ms {}",
                    start.elapsed().as_millis(),
                    error.diagnostic()
                ),
            ),
        }
        result
    }

    fn read_inner(&self, kind: Kind, mut opened: Opened) -> Result<Response, LoadError> {
        let deadline = self.deadline;
        let (opened, data) = self.io(kind, move |cancel| -> Result<_, LoadError> {
            let limit = if kind == Kind::SvgUse {
                svg_use::MAX_SPRITE_BYTES
            } else {
                64 * 1024 * 1024
            };
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            let limit = if kind.is_media() {
                video_service::MAX_SOURCE_BYTES
            } else {
                limit
            };
            let mut reader = opened.body.body_mut().as_reader();
            let mut data = Vec::new();
            let mut buffer = [0; 16 * 1024];
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(LoadError::Cancelled);
                }
                if !kind.is_media() && Instant::now() > deadline {
                    return Err(LoadError::Budget);
                }
                let read = reader.read(&mut buffer).map_err(ureq::Error::Io)?;
                if read == 0 {
                    break;
                }
                if read > limit - data.len() {
                    return Err(LoadError::Budget);
                }
                data.try_reserve(read)
                    .map_err(|error| ureq::Error::Io(std::io::Error::other(error)))?;
                data.extend_from_slice(&buffer[..read]);
            }
            Ok((opened, data))
        })??;
        let response_headers = opened.body.headers().clone();
        if let Some(request) = &opened.cache_request {
            self.network
                .cache
                .store(request, opened.status, &response_headers, &data);
        }
        Ok(Response {
            url: opened.url,
            headers: response_headers,
            status: opened.status,
            media: opened.media,
            data,
            posted: opened.posted,
        })
    }

    fn assets(
        &mut self,
        document: &Document,
        url: &Url,
        encoding: &'static Encoding,
        assets: &mut Resources,
        previous: &mut HashMap<NodeId, AssetSource>,
        load_images: bool,
        pending_images: &mut Option<images::PendingImages>,
        pending_fonts: &mut Option<web_fonts::PendingFonts>,
    ) {
        self.rules.update_cosmetic_styles(url, document, assets);
        assets.isolate_stylesheets = self.network.isolate_stylesheets;
        assets.isolate_images = self.network.isolate_images;
        let base = document_base(document, url);
        let secure = url.scheme() == "https";
        let referrer = document
            .walk(Document::ROOT)
            .filter_map(|(_, node)| {
                (node.name() == Some("meta")
                    && node.attribute("name")?.eq_ignore_ascii_case("referrer"))
                .then(|| node.attribute("content").and_then(referrer::Policy::parse))
                .flatten()
            })
            .last()
            .unwrap_or(self.image_referrer);
        let mut stylesheets = 0;
        let mut images = 0;
        // Rejected URLs don't enter the transport queue. Record them after
        // reconciling that queue so decode() and error events can settle.
        let mut unavailable = Vec::new();
        let image_base = Arc::new(base.clone());
        let mut pending = document
            .walk(Document::ROOT)
            .chain(document.script_images.iter().filter_map(|&id| {
                (!crate::html::forms::ancestors(document, id)
                    .any(|ancestor| ancestor == Document::ROOT))
                .then(|| (id, document.node(id)))
            }))
            .filter_map(|(id, node)| {
                if node.namespace() != Some(Namespace::Html) {
                    return None;
                }
                let css_type = || {
                    node.attribute("type").is_none_or(|value| {
                        value.is_empty() || value.eq_ignore_ascii_case("text/css")
                    })
                };
                if node.name() == Some("style") && css_type() {
                    return Some((
                        id,
                        AssetSource::InlineStyle {
                            base: base.clone(),
                            text: Arc::from(document.stylesheet_text(id)),
                        },
                    ));
                }
                let source = match node.name() {
                    Some("link")
                        if stylesheets < 128
                            && css_type()
                            && node.attribute("rel").is_some_and(|value| {
                                value
                                    .split_ascii_whitespace()
                                    .any(|word| word.eq_ignore_ascii_case("stylesheet"))
                            })
                            && node.attribute("disabled").is_none() =>
                    {
                        let href = node.attribute("href")?.trim();
                        if href.is_empty() {
                            return None;
                        }
                        let url = resource_address(&base, href)?;
                        stylesheets += 1;
                        AssetSource::Stylesheet(url)
                    }
                    Some("img" | "video" | "input")
                        if load_images
                            && images < 512
                            && (node.name() == Some("img")
                                || crate::html::forms::is_image_submitter(node)
                                || node.name() == Some("video")
                                    && node.attribute("poster").is_some()) =>
                    {
                        let generation = document.image_generation(id);
                        let request_base = assets
                            .image_requests
                            .get(&id)
                            .filter(|old| {
                                node.name() == Some("img") && old.generation == generation
                            })
                            .and_then(|old| old.base.clone())
                            .unwrap_or_else(|| Arc::clone(&image_base));
                        let mut request = images::sources(
                            document,
                            id,
                            &request_base,
                            self.network.viewport,
                            previous.get(&id),
                            assets
                                .image_requests
                                .get(&id)
                                .and_then(|old| old.auto_width),
                            |url| self.request_allowed(url, "image", "GET"),
                        );
                        request.base = Some(request_base);
                        request.generation = generation;
                        let urls = Arc::clone(&request.urls);
                        if urls.is_empty() {
                            if node.attribute("src").is_some()
                                || node
                                    .attribute("srcset")
                                    .is_some_and(|value| !value.is_empty())
                                || images::picture_sources(document, id, self.network.viewport)
                                    .next()
                                    .is_some()
                            {
                                unavailable.push(id);
                            }
                            return None;
                        }
                        if let Some(old) = assets.image_requests.get(&id)
                            && old.urls == urls
                        {
                            request.selected = old.selected;
                        }
                        assets.image_requests.insert(id, request);
                        images += 1;
                        let policy = node
                            .attribute("referrerpolicy")
                            .and_then(referrer::Policy::parse)
                            .unwrap_or(referrer);
                        let mode = if assets.defer_images
                            && node
                                .attribute("loading")
                                .is_some_and(|value| value.eq_ignore_ascii_case("lazy"))
                        {
                            match previous.get(&id) {
                                Some(AssetSource::Image(old_urls, old_policy, mode))
                                    if *old_policy == policy && *old_urls == urls =>
                                {
                                    *mode
                                }
                                _ => ImageLoading::Deferred,
                            }
                        } else {
                            ImageLoading::Eager
                        };
                        AssetSource::Image(urls, policy, mode)
                    }
                    Some("body") if load_images => {
                        let src = node.attribute("background")?.trim();
                        if src.is_empty() {
                            return None;
                        }
                        let url = resource_address(&base, src)?;
                        if !self.request_allowed(&url, "image", "GET") {
                            assets.failed_images.insert(id, std::time::Instant::now());
                            return None;
                        }
                        AssetSource::Background(url, referrer)
                    }
                    _ => return None,
                };
                Some((id, source))
            })
            .collect::<Vec<_>>();
        if load_images && self.network.progressive_images {
            let icons = images::tab_icon_sources(document, url, &base)
                .into_iter()
                .filter(|icon| self.request_allowed(icon, "image", "GET"))
                .collect::<Vec<_>>();
            if !icons.is_empty() {
                pending.push((
                    Document::ROOT,
                    AssetSource::Image(icons.into(), referrer::Policy::None, ImageLoading::Eager),
                ));
            }
        }
        // The cascade still follows document order. Reserve the request budget
        // for stylesheets before fetching images that precede them in the DOM.
        pending.sort_by_key(|(_, source)| {
            matches!(source, AssetSource::Image(..) | AssetSource::Background(..))
        });
        let mut current = pending.iter().cloned().collect::<HashMap<_, _>>();
        if !load_images {
            // Script-driven stylesheet refreshes must preserve the current image batch.
            // The next full asset pass will reconcile removed or changed image URLs.
            for (&id, source) in previous.iter() {
                if matches!(source, AssetSource::Image(..) | AssetSource::Background(..)) {
                    current.entry(id).or_insert_with(|| source.clone());
                }
            }
        }
        assets
            .styles
            .retain(|id, _| previous.get(id) == current.get(id) && current.contains_key(id));
        // A top-level image is represented by an img without a src attribute.
        let same_resource = |id| match (previous.get(&id), current.get(&id)) {
            (Some(old), Some(new)) => old.same_resource(new),
            (None, None) => true,
            _ => false,
        };
        assets.images.retain(|id, _| same_resource(*id));
        assets
            .image_requests
            .retain(|id, _| matches!(current.get(id), Some(AssetSource::Image(..))));
        assets
            .backgrounds
            .retain(|id, _| previous.get(id) == current.get(id) && current.contains_key(id));
        assets.failed_images.retain(|id, when| {
            same_resource(*id)
                && current.contains_key(id)
                && when.elapsed() < Duration::from_secs(10)
        });
        let now = Instant::now();
        assets
            .failed_images
            .extend(unavailable.into_iter().map(|id| (id, now)));
        // Start progressive image I/O before the blocking stylesheet joins.
        // The final pass reuses the batch if scripts left the sources intact.
        let progressive_images = self.network.progressive_images && !is_settings(url);
        if load_images
            && progressive_images
            && (pending_images.is_none() || image_sources_changed(previous, &current))
        {
            *pending_images = None;
            *pending_images = self.image_assets(
                pending.iter().map(|(id, source)| (id, source)),
                assets,
                secure,
            );
        }
        let mut sheets = HashMap::<Url, Option<StylesheetResource>>::default();
        for (&id, source) in &current {
            if let AssetSource::Stylesheet(url) = source
                && let Some(sheet) = assets.styles.get(&id)
            {
                sheets.insert(url.clone(), Some(sheet.clone()));
            }
        }
        self.parallel_stylesheets(document, &pending, &mut sheets, encoding, secure);
        for (id, source) in &pending {
            if self.cancel.load(Ordering::Relaxed) || self.deadline <= Instant::now() {
                break;
            }
            match source {
                AssetSource::Stylesheet(address) if !assets.styles.contains_key(id) => {
                    let sheet = sheets
                        .entry(address.clone())
                        .or_insert_with(|| self.load_stylesheet(address.clone(), encoding, secure));
                    if let Some(sheet) = sheet {
                        assets.styles.insert(*id, sheet.clone());
                    }
                }
                AssetSource::InlineStyle { base, text } if !assets.styles.contains_key(id) => {
                    if let Some(sheet) = self.inline_stylesheet(text, base, encoding, secure) {
                        assets.styles.insert(*id, sheet);
                    }
                }
                _ => {}
            }
        }
        // A parser stylesheet flush must not turn font-display: swap into
        // blocking I/O. Keep its worker alive through the final asset pass.
        let progressive = (self.network.progressive_images
            && self.filter.as_ref().is_none_or(|filter| filter.is_empty()))
        .then_some(pending_fonts);
        self.font_assets(document, url, assets, progressive);
        if load_images
            && !progressive_images
            && let Some(batch) = self.image_assets(
                pending.iter().map(|(id, source)| (id, source)),
                assets,
                secure,
            )
        {
            batch.wait(assets, self.cancel);
        }
        if load_images {
            assets.svg_uses.refresh(self, document, url, &base);
        }
        *previous = current;
    }

    fn image_assets<'b>(
        &self,
        pending: impl IntoIterator<Item = (&'b NodeId, &'b AssetSource)>,
        assets: &mut Resources,
        secure: bool,
    ) -> Option<images::PendingImages> {
        let mut existing_images = Vec::new();
        let destinations = pending
            .into_iter()
            .filter_map(|(id, source)| {
                let id = *id;
                if assets.failed_images.contains_key(&id) {
                    return None;
                }
                let (source, background) = match source {
                    AssetSource::Image(urls, policy, mode) if *mode != ImageLoading::Deferred => {
                        ((urls.as_ref(), *policy), false)
                    }
                    AssetSource::Background(url, policy) => {
                        ((std::slice::from_ref(url), *policy), true)
                    }
                    _ => return None,
                };
                let existing = if background {
                    assets.backgrounds.get(&id)
                } else {
                    assets.images.get(&id)
                };
                if let Some(image) = existing {
                    let choice = assets
                        .image_requests
                        .get(&id)
                        .map_or(0, |request| request.selected);
                    existing_images.push((source, (Arc::clone(image), choice)));
                    None
                } else {
                    Some((source, id, background))
                }
            })
            .collect::<Vec<_>>();
        // Skip hashing already loaded URLs when there is nothing to fetch.
        if destinations.is_empty() {
            return None;
        }
        let known = existing_images.into_iter().collect::<HashMap<_, _>>();
        let mut jobs = Vec::new();
        let mut by_urls = HashMap::default();
        for (source, id, background) in destinations {
            if let Some((image, choice)) = known.get(&source) {
                if let Some(request) = assets.image_requests.get_mut(&id) {
                    request.selected = *choice;
                }
                let assets = if background {
                    &mut assets.backgrounds
                } else {
                    &mut assets.images
                };
                assets.insert(id, Arc::clone(image));
                continue;
            }
            let index = *by_urls.entry(source).or_insert_with(|| {
                let index = jobs.len();
                jobs.push(((source.0.to_vec(), source.1), Vec::new()));
                index
            });
            jobs[index].1.push((id, background));
        }
        images::PendingImages::start(self, jobs, assets, secure)
    }
}

fn image_sources_changed(
    previous: &HashMap<NodeId, AssetSource>,
    current: &HashMap<NodeId, AssetSource>,
) -> bool {
    let changed = |a: &HashMap<_, _>, b: &HashMap<_, _>| {
        a.iter().any(|(id, source)| {
            matches!(source, AssetSource::Image(..) | AssetSource::Background(..))
                && b.get(id) != Some(source)
        })
    };
    changed(previous, current) || changed(current, previous)
}

fn javascript_mime(media: &str) -> bool {
    matches!(
        media,
        "text/javascript"
            | "application/javascript"
            | "application/ecmascript"
            | "text/ecmascript"
            | "application/x-javascript"
            | "application/x-ecmascript"
            | "text/x-javascript"
            | "text/x-ecmascript"
            | "text/jscript"
            | "text/livescript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
    )
}

#[cfg(test)]
mod loading_tests {
    use super::*;

    #[cfg(not(target_os = "android"))]
    #[test]
    fn desktop_google_overview_keeps_results_clickable_across_reflows() {
        let cards = "<section><i></i><i></i><i></i><i></i></section>".repeat(12);
        let html = format!(
            "<style>main{{margin-left:160px;width:640px}}section{{height:320px}}
             i{{display:block;width:95%;height:22px;border-radius:12px;background:blue;margin-bottom:8px}}
             i:last-child{{width:75%}}a{{display:block;height:48px}}</style>
             <main>{cards}<a id=result href='/next'>Result</a></main>"
        );
        let mut page = Page::internal(
            Url::parse("https://www.google.co.jp/search?q=test").unwrap(),
            html,
        );
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let link = page.document().element_by_id("result").unwrap();
        for width in [1920., 1280., 1920.] {
            let viewport = crate::css::Viewport {
                width,
                height: 900.,
            };
            let (layout, _) = page.render_layout(viewport, &mut measure, 1.);
            let rect = layout.box_rect(link).unwrap();
            assert!((320.0..340.).contains(&rect.y), "{rect:?}");
            assert_eq!(layout.node_at(rect.x + 4., rect.y + 40.), Some(link));
        }
        // A late script replaces the placeholders. The original DOM must
        // still be intact and the next frame must use the real answer height.
        page.scripts()
            .evaluate(
                "if (document.querySelectorAll('section').length !== 12) throw Error('lost cards');
             document.querySelectorAll('section').forEach(card => card.remove());
             const answer = document.createElement('div');
             answer.style.height = '92px';
             answer.textContent = 'Overview ready';
             document.querySelector('main').prepend(answer);",
            )
            .unwrap();
        let viewport = crate::css::Viewport {
            width: 1440.,
            height: 900.,
        };
        let (layout, _) = page.render_layout(viewport, &mut measure, 1.);
        let rect = layout.box_rect(link).unwrap();
        assert!((92.0..112.).contains(&rect.y), "{rect:?}");
        assert_eq!(layout.node_at(rect.x + 4., rect.y + 40.), Some(link));
        assert!(layout.fragments().any(|(_, f)| matches!(
            &f.kind, crate::layout::FragmentKind::Text(text) if text.text.contains("Overview")
        )));
    }

    #[test]
    fn custom_search_is_used_by_the_address_bar_and_home_form() {
        let settings = Arc::new(Settings {
            search_engine: settings::SearchEngine::Custom,
            custom_search_url: Some("https://search.example/search?lang=ja&query=%s".into()),
            ..Settings::default()
        });
        let address = address_with_search("猫 & 鳥", &settings).unwrap();
        assert_eq!(address.host_str(), Some("search.example"));
        assert_eq!(
            address.query_pairs().last().unwrap(),
            ("query".into(), "猫 & 鳥".into())
        );
        assert_eq!(address, settings.search_url("猫 & 鳥"));
        let mut home = Page::home(settings.clone());
        let form = home
            .document()
            .walk(Document::ROOT)
            .find(|(_, node)| crate::html::forms::is_html(node, "form"))
            .unwrap()
            .0;
        home.scripts()
            .evaluate("document.querySelector('input').value = '猫 & 鳥'")
            .unwrap();
        assert_eq!(
            home.form_submission(form, None).unwrap().unwrap().url(),
            &address
        );
        for input in [
            "https://example.org/path",
            "http://localhost:8765/",
            "hayate:settings",
        ] {
            assert_eq!(
                address_with_search(input, &settings).unwrap().as_str(),
                input
            );
        }
        assert_eq!(address_with_search("", &settings).unwrap().as_str(), HOME);
    }

    #[test]
    fn configured_search_provider_handles_queries_and_home_submissions() {
        use settings::SearchEngine::*;

        for (engine, host, key) in [
            (DuckDuckGo, "duckduckgo.com", "q"),
            (Google, "www.google.com", "q"),
            (Bing, "www.bing.com", "q"),
            (YahooJapan, "search.yahoo.co.jp", "p"),
            (Brave, "search.brave.com", "q"),
            (Ecosia, "www.ecosia.org", "q"),
            (Wikipedia, "ja.wikipedia.org", "search"),
        ] {
            let settings = Arc::new(Settings {
                search_engine: engine,
                ..Settings::default()
            });
            let address = address_with_search("猫 & 鳥", &settings).unwrap();
            assert_eq!(address.host_str(), Some(host));
            assert_eq!(
                address.query_pairs().next().unwrap(),
                (key.into(), "猫 & 鳥".into())
            );

            let mut home = Page::home(settings);
            let form = home
                .document()
                .walk(Document::ROOT)
                .find(|(_, node)| crate::html::forms::is_html(node, "form"))
                .unwrap()
                .0;
            home.scripts()
                .evaluate("document.querySelector('input').value = '猫 & 鳥'")
                .unwrap();
            assert_eq!(
                home.form_submission(form, None).unwrap().unwrap().url(),
                &address
            );
            home.scripts()
                .evaluate("document.querySelector('input').value = 'http://localhost:8765/'")
                .unwrap();
            assert_eq!(
                home.form_submission(form, None)
                    .unwrap()
                    .unwrap()
                    .url()
                    .as_str(),
                "http://localhost:8765/"
            );
        }
    }

    #[test]
    fn profile_identity_reaches_http_dom_and_workers_with_dst() {
        use crate::js::Value;
        use std::{io::Write, net::TcpListener};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let user_agent = settings::Platform::Windows.identity(USER_AGENT).user_agent;
        let expected_header = format!("\r\nuser-agent: {}\r\n", user_agent.to_ascii_lowercase());
        let server = std::thread::spawn(move || {
            for body in [
                "<!doctype html><script>fetch('/echo').then(r=>r.text()).then(r=>window.echo=r)</script>",
                "echo",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.extend(byte);
                }
                let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
                assert!(
                    request.contains("\r\naccept-language: ja-jp,ja;q=0.9\r\n"),
                    "{request}"
                );
                assert!(request.contains(&expected_header), "{request}");
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        let settings = Settings {
            language: Some("ja-JP".into()),
            time_zone: Some("America/New_York".into()),
            platform: settings::Platform::Windows,
            ..Default::default()
        };
        let network = Network {
            preferences: Some(Arc::new(settings)),
            ..Default::default()
        };
        let mut page = network.load(address, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            page.scripts().evaluate("navigator.userAgent").unwrap(),
            Value::String(user_agent.as_str().into()),
        );
        assert_eq!(
            page.scripts()
                .evaluate(
                    r#"
            const jan = new Date('2024-01-01T00:00:00Z');
            const jul = new Date('2024-07-01T00:00:00Z');
            const options = Intl.DateTimeFormat().resolvedOptions();
            navigator.language === 'ja-JP' && navigator.languages[0] === 'ja-JP' &&
            navigator.platform === 'Win32' && navigator.userAgent.includes('Windows NT') &&
            navigator.userAgentData.platform === 'Windows' && !navigator.userAgentData.mobile &&
            navigator.userAgentData.toJSON().platform === 'Windows' &&
            jan.getTimezoneOffset() === 300 && jul.getTimezoneOffset() === 240 &&
            new Date('2024-03-10T02:30:00').toISOString() === '2024-03-10T07:30:00.000Z' &&
            new Date(2024, 10, 3, 1, 30).toISOString() === '2024-11-03T05:30:00.000Z' &&
            options.locale === 'ja-JP' && options.timeZone === 'America/New_York' &&
            Intl.DateTimeFormat().format(jul) === '2024/6/30' &&
            Intl.DateTimeFormat(undefined, {timeZone:'UTC'}).format(jul) === '2024/7/1'
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
        page.scripts().evaluate(r#"
            var workerIdentity;
            const worker = new Worker(URL.createObjectURL(new Blob([
              "postMessage([navigator.language,navigator.platform,navigator.userAgentData.platform,new Date('2024-01-01T00:00:00Z').getTimezoneOffset()]); close();"
            ])));
            worker.onmessage = event => workerIdentity = event.data.join('/');
        "#).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            page.scripts().poll_timer();
            page.scripts().poll_fetch();
            if page
                .scripts()
                .evaluate(
                    "typeof echo !== 'undefined' && workerIdentity === 'ja-JP/Win32/Windows/300'",
                )
                .unwrap()
                == Value::Boolean(true)
            {
                break;
            }
            assert!(Instant::now() < deadline, "{:?}", page.scripts().errors());
            std::thread::sleep(Duration::from_millis(15));
        }
        server.join().unwrap();
    }

    #[test]
    fn progressive_linked_sheets_overlap_and_reuse_duplicate_urls() {
        use std::{io::Write, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.read(&mut [0; 4096]).unwrap();
            let body = "<!doctype html><link rel=stylesheet href=/a><link rel=stylesheet href=/b><link rel=stylesheet href=/a><p>test";
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            // Neither request may depend on the other response.
            let mut streams = Vec::new();
            while streams.len() < 2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0; 4096];
                let len = stream.read(&mut buf).unwrap();
                if buf[..len].starts_with(b"GET /favicon.ico ") {
                    write!(
                        stream,
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    continue;
                }
                streams.push((
                    String::from_utf8_lossy(&buf[..len])
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .to_owned(),
                    stream,
                ));
            }
            streams.sort_by_key(|(path, _)| path.clone());
            assert_eq!(streams[0].0, "/a");
            assert_eq!(streams[1].0, "/b");
            for (_, mut stream) in streams.into_iter().rev() {
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: 12\r\nConnection: close\r\n\r\np{{color:red}}").unwrap();
            }
        });
        let page = Network::default()
            .with_interactive_loading()
            .load(address, &AtomicBool::new(false))
            .unwrap();
        server.join().unwrap();
        assert_eq!(page.resources.styles.len(), 3);
        let mut sheets = page
            .document()
            .walk(Document::ROOT)
            .filter(|(_, node)| node.name() == Some("link"))
            .map(|(id, _)| &page.resources.styles[&id].sheet);
        assert!(Arc::ptr_eq(sheets.next().unwrap(), sheets.last().unwrap()));
    }

    #[test]
    fn repeated_link_uses_fresh_redirect_and_resolves_each_fragment() {
        use std::{io::Write, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            for path in ["/go", "/target", "/target"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut input = [0; 4096];
                let n = stream.read(&mut input).unwrap();
                assert!(String::from_utf8_lossy(&input[..n]).starts_with(&format!("GET {path} ")));
                let headers = if path == "/go" {
                    "301 Moved Permanently\r\nLocation: /target\r\nCache-Control: max-age=60"
                } else {
                    "200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store"
                };
                write!(
                    stream,
                    "HTTP/1.1 {headers}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                )
                .unwrap();
            }
        });
        let network = Network::default();
        for fragment in ["first", "second"] {
            let link = base.join(&format!("go#{fragment}")).unwrap();
            let page = network
                .browse(
                    Browse::Link(link, &base, None),
                    None,
                    &AtomicBool::new(false),
                )
                .unwrap()
                .page();
            assert_eq!(page.url().path(), "/target");
            assert_eq!(page.url().fragment(), Some(fragment));
        }
        server.join().unwrap();
    }

    // Both tests exercise the same bounded pool of script downloads.
    static SCRIPT_DOWNLOAD_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn async_script_allows_images_and_dom_ready_before_window_load() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::mpsc,
        };
        let _guard = SCRIPT_DOWNLOAD_TEST.lock().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let (release, wait) = mpsc::channel();
        let (seen, image) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut script = None;
            let mut requested = false;
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while script.is_none() || !requested {
                assert!(Instant::now() < deadline);
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut line = String::new();
                BufReader::new(&socket).read_line(&mut line).unwrap();
                match line.split_whitespace().nth(1).unwrap() {
                    "/" => {
                        let body = r#"<title>start</title><script>
                            document.addEventListener('DOMContentLoaded', () => document.title += 'D');
                            window.addEventListener('load', () => document.title += 'L');
                            </script><script async src='/async.js'></script><img src='/photo'>"#;
                        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                    }
                    "/async.js" => script = Some(socket),
                    path => {
                        if path == "/photo" {
                            requested = true;
                            seen.send(()).unwrap();
                        }
                        write!(socket, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    }
                }
            }
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            let body = "document.title += 'A'";
            write!(script.unwrap(), "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let network = Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let mut page = network.load(url, &cancel).unwrap();
        image.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(page.title(), "startD");
        release.send(()).unwrap();
        server.join().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while page.title() != "startDAL" {
            assert!(Instant::now() < deadline, "{}", page.title());
            if page.scripts().needs_script_resources() {
                network.refresh_assets(&mut page, &cancel);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn dynamic_async_scripts_overlap_and_do_not_block_refresh() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::mpsc,
        };
        let _guard = SCRIPT_DOWNLOAD_TEST.lock().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let (release, wait) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut slow = None;
            let mut fast = false;
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while slow.is_none() || !fast {
                assert!(Instant::now() < deadline);
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut line = String::new();
                BufReader::new(&socket).read_line(&mut line).unwrap();
                let (mime, body) = match line.split_whitespace().nth(1).unwrap() {
                    "/" => (
                        "text/html",
                        r#"<title>start</title><script>
                        window.addEventListener("load", () => document.title += "L");
                        for (const name of ["slow","fast"]) {
                            const s = document.createElement("script");
                            s.async = true;
                            s.src = "/" + name;
                            document.head.appendChild(s);
                        }
                    </script>"#,
                    ),
                    "/slow" => {
                        slow = Some(socket);
                        continue;
                    }
                    "/fast" => {
                        fast = true;
                        ("text/javascript", "document.title += 'F'")
                    }
                    _ => ("text/plain", ""),
                };
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            let body = "document.title += 'S'";
            write!(slow.unwrap(), "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        });
        let network = Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let mut page = network.load(url, &cancel).unwrap();
        for expected in ["startF", "startFSL"] {
            let deadline = Instant::now() + Duration::from_secs(5);
            while page.title() != expected {
                assert!(Instant::now() < deadline, "{}", page.title());
                if page.scripts().needs_script_resources() {
                    network.refresh_assets(&mut page, &cancel);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            if expected == "startF" {
                assert!(page.has_pending_fetch());
                release.send(()).unwrap();
            }
        }
        server.join().unwrap();
    }

    #[test]
    fn deferred_scripts_overlap_downloads_and_execute_in_document_order() {
        let _guard = SCRIPT_DOWNLOAD_TEST.lock().unwrap();
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut scripts = Vec::new();
            while scripts.len() < 2 {
                assert!(Instant::now() < deadline);
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = String::new();
                BufReader::new(&socket).read_line(&mut request).unwrap();
                let path = request.split_whitespace().nth(1).unwrap();
                if path == "/" {
                    let body = "<title>start</title><script defer src='/a.js'></script><script defer src='/b.js'></script>";
                    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                } else if matches!(path, "/a.js" | "/b.js") {
                    let first = path == "/a.js";
                    scripts.push(std::thread::spawn(move || {
                        let start = Instant::now();
                        std::thread::sleep(Duration::from_millis(if first { 240 } else { 120 }));
                        let body = if first { "document.title += 'A'" } else { "document.title += 'B'" };
                        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                        (start, Instant::now())
                    }));
                } else {
                    write!(
                        socket,
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                }
            }
            let (a, b) = scripts.remove(0).join().unwrap();
            let (c, d) = scripts.remove(0).join().unwrap();
            eprintln!("two downloads: {:?}", b.max(d) - a.min(c));
            a.max(c) < b.min(d)
        });
        let network = Network::default().with_interactive_loading();
        let start = Instant::now();
        let page = network.load(url, &AtomicBool::new(false)).unwrap();
        eprintln!("load: {:?}, title {:?}", start.elapsed(), page.title());
        assert!(server.join().unwrap(), "downloads did not overlap");
        assert_eq!(page.title(), "startAB");
    }

    #[test]
    fn interactive_load_presents_content_before_dynamic_external_scripts() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let _guard = SCRIPT_DOWNLOAD_TEST.lock().unwrap();
        let (sent, requested) = std::sync::mpsc::channel();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            for (path, mime, body) in [
                (
                    "/",
                    "text/html",
                    r#"<!doctype html><p id=article>Readable article</p><script>
                    var order = [];
                    document.addEventListener('DOMContentLoaded', () => order.push('ready'));
                    window.addEventListener('load', () => order.push('load'));
                    const script = document.createElement('script');
                    script.src = '/dynamic.js';
                    document.head.appendChild(script);
                </script>"#,
                ),
                ("/dynamic.js", "text/javascript", "order.push('script');"),
            ] {
                let mut stream = loop {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = String::new();
                    BufReader::new(&mut stream).read_line(&mut request).unwrap();
                    if request.starts_with("GET /favicon.ico ") {
                        write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .unwrap();
                        continue;
                    }
                    assert!(request.starts_with(&format!("GET {path} ")), "{request}");
                    if path == "/dynamic.js" {
                        sent.send(()).unwrap();
                    }
                    break stream;
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let network = Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let mut page = network.load(url, &cancel).unwrap();
        assert!(page.document().element_by_id("article").is_some());
        requested.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(page.has_pending_fetch());
        assert_eq!(
            page.scripts()
                .evaluate("document.readyState + ':' + order.join(',')")
                .unwrap(),
            crate::js::Value::String("interactive:ready".into()),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while !page.scripts().needs_script_resources() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        network.refresh_assets(&mut page, &cancel);
        assert_eq!(
            page.scripts()
                .evaluate("document.readyState + ':' + order.join(',')")
                .unwrap(),
            crate::js::Value::String("complete:ready,script,load".into()),
        );
        server.join().unwrap();
    }

    #[test]
    fn classic_data_scripts_require_allowed_source_mime_and_integrity() {
        use std::{io::Write, net::TcpListener};

        for (policy, expected) in [("data:", "loaded"), ("'self'", "initial")] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream.read(&mut [0; 4096]).unwrap();
                let body = r#"<!doctype html><title>initial</title>
                    <script src="data:text/javascript,document.title='loaded'"></script>
                    <script src="data:text/plain,document.title='wrong-mime'"></script>
                    <script integrity="sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
                        src="data:text/javascript,document.title='wrong-hash'"></script>"#;
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Security-Policy: script-src {policy}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            let page = Network::default()
                .load(url, &AtomicBool::new(false))
                .unwrap();
            server.join().unwrap();
            assert_eq!(page.title(), expected);
        }
    }

    #[test]
    fn parser_style_flush_keeps_swap_fonts_asynchronous() {
        use std::{io::Write, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.read(&mut [0; 4096]).unwrap();
            let body = r#"<!doctype html><style>
                @font-face {font-family:Probe;src:url(data:font/otf;base64,AA==);font-display:swap}
                p {font-family:Probe}
                </style><p>visible text</p><script>document.title='ready'</script>"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let page = Network::default()
            .with_interactive_loading()
            .load(url, &AtomicBool::new(false))
            .unwrap();
        server.join().unwrap();
        assert_eq!(page.title(), "ready");
        assert!(page.pending_fonts.is_some());
        assert_eq!(page.resources.attempted_fonts.len(), 1);
    }

    #[test]
    fn progressive_pages_apply_images_after_the_document_is_available() {
        use std::{io::Write, net::TcpListener};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            stream.read(&mut [0; 4096]).unwrap();
            let body = concat!(
                r#"<!doctype html><link rel="shortcut icon" href="data:image/svg+xml,"#,
                "%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='16'%20height='16'%3E",
                "%3Crect%20width='16'%20height='16'%20fill='red'/%3E%3C/svg%3E",
                r#""><img id="photo" src="data:image/svg+xml,"#,
                "%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='20'%20height='10'/%3E",
                r#""><div style="height:3000px"></div>"#,
                r#"<img id="deferred" loading="lazy" width="20" height="10" src="data:image/svg+xml,"#,
                "%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='20'%20height='10'/%3E",
                r#"">"#,
            );
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let cancel = AtomicBool::new(false);
        let network = Network::default().with_interactive_loading();
        let mut page = network.load(address, &cancel).unwrap();
        server.join().unwrap();
        let photo = page.document().element_by_id("photo").unwrap();
        assert!(page.has_pending_images());
        assert!(!page.resources.images.contains_key(&photo));

        let deadline = Instant::now() + Duration::from_secs(3);
        while page.has_pending_images() && Instant::now() < deadline {
            page.poll_images();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!page.has_pending_images());
        let image = &page.resources.images[&photo];
        assert_eq!((image.width, image.height), (20, 10));
        let icon = page.tab_icon().expect("declared favicon");
        assert_eq!(icon.len(), 16 * 16 * 4);
        assert_eq!(&icon[..4], &[255, 0, 0, 255]);

        let deferred = page.document().element_by_id("deferred").unwrap();
        let viewport = crate::css::Viewport::default();
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let layout = page.layout(viewport, &mut measure);
        page.prioritize_images(&network, Some(&layout), viewport, 0.0);
        assert!(!page.has_pending_images());
        assert!(!page.resources.images.contains_key(&deferred));
        assert_eq!(
            page.scripts()
                .evaluate("document.getElementById('deferred').complete")
                .unwrap(),
            crate::js::Value::Boolean(false),
        );

        page.prioritize_images(&network, None, viewport, 2500.0);
        assert!(page.has_pending_images());
        let deadline = Instant::now() + Duration::from_secs(3);
        while page.has_pending_images() && Instant::now() < deadline {
            page.poll_images();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(page.resources.images.contains_key(&deferred));
        assert_eq!(
            page.scripts()
                .evaluate("document.getElementById('deferred').complete")
                .unwrap(),
            crate::js::Value::Boolean(true),
        );
    }

    #[test]
    fn reads_a_document_past_the_previous_resource_budget() {
        let size = 21 * 1024 * 1024;
        let mut data = vec![b'a'; size];
        data[size - 1] = b'z';
        let network = Network::default();
        let cancel = AtomicBool::new(false);
        let load = Load::new(&network, &cancel, None, false);
        let opened = Opened {
            url: Url::parse("https://example.org/large").unwrap(),
            status: 200,
            media: Media::parse("text/html"),
            body: ureq::http::Response::new(ureq::Body::builder().data(data)),
            posted: false,
            cache_request: None,
        };
        let response = load.read(Kind::Document, opened).unwrap();
        assert_eq!(response.data.len(), size);
        assert_eq!(response.data.last(), Some(&b'z'));
    }

    #[test]
    fn idle_http_trim_allows_a_streaming_response_to_finish() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::mpsc,
            thread,
        };

        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
        let (send_body, wait_for_trim) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = socket.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\n")
                .unwrap();
            wait_for_trim.recv_timeout(Duration::from_secs(3)).unwrap();
            stream.write_all(b"payload").unwrap();
        });
        let network = Network::default();
        let mut response = network.agent(&url).get(url.as_str()).call().unwrap();
        network.trim_idle_http_memory();
        send_body.send(()).unwrap();
        assert_eq!(response.body_mut().read_to_string().unwrap(), "payload");
        server.join().unwrap();
    }

    #[test]
    fn caps_streamed_response_size_without_a_content_length() {
        let network = Network::default();
        let cancel = AtomicBool::new(false);
        let load = Load::new(&network, &cancel, None, false);
        let stream = std::io::repeat(b'x').take(65 * 1024 * 1024);
        let body = ureq::Body::builder().reader(stream);
        let response = load.read(
            Kind::Document,
            Opened {
                url: Url::parse("https://example.org/large").unwrap(),
                status: 200,
                media: Media::parse("text/html"),
                body: ureq::http::Response::new(body),
                posted: false,
                cache_request: None,
            },
        );
        assert!(matches!(response, Err(LoadError::Budget)));
    }

    #[test]
    fn wpt_only_increases_the_document_allocation_count() {
        let normal = Network::default().script_limits;
        let timeout = Duration::from_secs(100);
        let probe = Network::default().with_conformance_timeout(timeout);
        assert_eq!(normal.wall_clock, Some(Duration::from_secs(10)));
        assert_eq!(normal.allocations, 8_000_000);
        assert_eq!(probe.script_limits.allocations, normal.allocations);
        let wpt = probe.with_wpt_allocations().script_limits;
        assert_eq!(wpt.wall_clock, Some(timeout));
        assert_eq!(wpt.allocations, 16_000_000);
        assert_eq!(wpt.buffer_limit, Some(8_000_000));
        assert_eq!(wpt.buffer_limit, normal.buffer_limit);
    }

    #[test]
    fn parses_large_browser_scripts_with_execution_limits() {
        let mut source = String::from("<!doctype html><p id=result></p><script>/*");
        source.push_str(&" ".repeat(3 * 1024 * 1024));
        source.push_str("*/ document.querySelector('#result').textContent = 'loaded';</script>");
        let page = ScriptPage::parse(&source, Limits::for_browsing());
        assert!(page.errors().is_empty(), "{:?}", page.errors());
        let node = page.document().element_by_id("result").unwrap();
        assert_eq!(page.document().text_content(node), "loaded");
    }
}
