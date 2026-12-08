//! Browser settings stored in the profile directory.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub zoom: u16,
    pub language: Option<String>,
    pub time_zone: Option<String>,
    pub platform: Platform,
    pub social_embeds: bool,
    pub ai_sidebar: bool,
    pub bookmarks_bar: BookmarksBar,
    pub bookmark_bar_compact: bool,
    pub bookmark_label_width: u16,
    pub search_engine: SearchEngine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BookmarksBar {
    #[default]
    Home,
    Always,
    Never,
}

impl BookmarksBar {
    pub(crate) const OPTIONS: [(Self, &'static str, &'static str); 3] = [
        (Self::Home, "home", "新規タブのみ"),
        (Self::Always, "always", "常に表示"),
        (Self::Never, "never", "表示しない"),
    ];

    pub(crate) fn visible(self, home: bool) -> bool {
        self == Self::Always || self == Self::Home && home
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "1" => Some(Self::Always),
            "0" => Some(Self::Never),
            _ => Self::OPTIONS.iter().find(|(_, key, _)| *key == value).map(|(mode, _, _)| *mode),
        }
    }
}

impl<'de> Deserialize<'de> for BookmarksBar {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum SavedMode {
            Old(bool),
            Current(String),
        }
        Ok(match SavedMode::deserialize(deserializer)? {
            SavedMode::Old(true) => Self::Always,
            SavedMode::Old(false) => Self::Never,
            SavedMode::Current(mode) => Self::parse(&mode).unwrap_or_default(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
    YahooJapan,
}

impl SearchEngine {
    pub(crate) const OPTIONS: [(Self, &'static str, &'static str); 4] = [
        (Self::DuckDuckGo, "duckduckgo", "DuckDuckGo"),
        (Self::Google, "google", "Google"),
        (Self::Bing, "bing", "Bing"),
        (Self::YahooJapan, "yahoojapan", "Yahoo! JAPAN"),
    ];

    pub(crate) fn search(self, query: &str) -> url::Url {
        let (endpoint, key) = match self {
            Self::DuckDuckGo => ("https://duckduckgo.com/html/", "q"),
            Self::Google => ("https://www.google.com/search", "q"),
            Self::Bing => ("https://www.bing.com/search", "q"),
            Self::YahooJapan => ("https://search.yahoo.co.jp/search", "p"),
        };
        let mut url = url::Url::parse(endpoint).unwrap();
        url.query_pairs_mut().append_pair(key, query);
        url
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    #[default]
    System,
    Windows,
    Mac,
    Linux,
    Android,
    #[serde(rename = "android-tablet")]
    AndroidTablet,
    #[serde(rename = "iphone")]
    IPhone,
    #[serde(rename = "ipad")]
    IPad,
}

pub(crate) struct DeviceIdentity {
    pub user_agent: String,
    pub navigator_platform: &'static str,
    pub platform: &'static str,
    pub architecture: &'static str,
    pub bitness: &'static str,
    pub mobile: bool,
    pub vendor: &'static str,
    pub product_sub: &'static str,
    pub chromium_version: Option<String>,
}

impl DeviceIdentity {
    pub(crate) fn brands(&self, full_version: bool) -> [(&str, &str); 3] {
        let full = self.chromium_version.as_deref().unwrap_or_default();
        let version = if full_version { full } else { full.split('.').next().unwrap_or(full) };
        [("Chromium", version), ("Not_A Brand", if full_version { "24.0.0.0" } else { "24" }), ("Google Chrome", version)]
    }

    pub(crate) fn client_hints(&self, url: &url::Url) -> Option<[(&'static str, String); 3]> {
        if url.scheme() != "https" || self.chromium_version.is_none() {
            return None;
        }
        let brands = self.brands(false).map(|(brand, version)| format!("\"{brand}\";v=\"{version}\""));
        Some([
            ("sec-ch-ua", brands.join(", ")),
            ("sec-ch-ua-mobile", if self.mobile { "?1" } else { "?0" }.into()),
            ("sec-ch-ua-platform", format!("\"{}\"", self.platform)),
        ])
    }
}

impl Platform {
    pub(crate) const OPTIONS: [(Self, &'static str, &'static str); 8] = [
        (Self::System, "system", "自動（この端末）"),
        (Self::Windows, "windows", "Windows"),
        (Self::Mac, "mac", "macOS"),
        (Self::Linux, "linux", "Linux"),
        (Self::Android, "android", "Android スマートフォン"),
        (Self::AndroidTablet, "android-tablet", "Android タブレット"),
        (Self::IPhone, "iphone", "iPhone"),
        (Self::IPad, "ipad", "iPad"),
    ];

    fn system() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "android") {
            Self::Android
        } else if cfg!(target_os = "ios") {
            Self::IPhone
        } else {
            Self::Linux
        }
    }

    pub(crate) fn identity(self, base: &str) -> DeviceIdentity {
        let automatic = self == Self::System;
        let platform = if automatic { Self::system() } else { self };
        let arm = (automatic && cfg!(any(target_arch = "aarch64", target_arch = "arm")))
            || matches!(platform, Self::Android | Self::AndroidTablet | Self::IPhone | Self::IPad);
        let desktop_32 = automatic && cfg!(target_pointer_width = "32");
        let (ua_platform, navigator_platform, hint_platform) = match platform {
            Self::Windows if desktop_32 => ("Windows NT 10.0", "Win32", "Windows"),
            Self::Windows => ("Windows NT 10.0; Win64; x64", "Win32", "Windows"),
            Self::Mac => ("Macintosh; Intel Mac OS X 10_15_7", "MacIntel", "macOS"),
            Self::Linux if arm && desktop_32 => ("X11; Linux armv7l", "Linux armv7l", "Linux"),
            Self::Linux if arm => ("X11; Linux aarch64", "Linux aarch64", "Linux"),
            Self::Linux if desktop_32 => ("X11; Linux i686", "Linux i686", "Linux"),
            Self::Linux => ("X11; Linux x86_64", "Linux x86_64", "Linux"),
            Self::Android | Self::AndroidTablet => ("Linux; Android 10; K", "Linux armv8l", "Android"),
            Self::IPhone => ("iPhone; CPU iPhone OS 18_2 like Mac OS X", "iPhone", "iOS"),
            Self::IPad => ("iPad; CPU OS 18_2 like Mac OS X", "iPad", "iOS"),
            Self::System => unreachable!(),
        };
        let mut suffix = base
            .strip_prefix("Mozilla/5.0 (")
            .and_then(|value| value.split_once(") "))
            .map_or(base, |(_, suffix)| suffix)
            .to_owned();
        let firefox = suffix.contains("Firefox/");
        let apple_mobile = matches!(platform, Self::IPhone | Self::IPad) && !firefox;
        if apple_mobile {
            suffix = format!("AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1 Kaze/{}", env!("CARGO_PKG_VERSION"));
        } else if platform == Self::Android && !firefox {
            suffix = suffix.replace(" Safari/", " Mobile Safari/");
        }
        let ua_platform = match base.split_once("rv:").and_then(|(_, tail)| tail.split(')').next()) {
            Some(version) if firefox => std::borrow::Cow::Owned(format!("{ua_platform}; rv:{version}")),
            _ => std::borrow::Cow::Borrowed(ua_platform),
        };
        let chromium_version = suffix.split_once("Chrome/").and_then(|(_, tail)| tail.split_whitespace().next()).map(str::to_owned);
        DeviceIdentity {
            user_agent: format!("Mozilla/5.0 ({ua_platform}) {suffix}"),
            navigator_platform,
            platform: hint_platform,
            architecture: if arm { "arm" } else { "x86" },
            bitness: if desktop_32 { "32" } else { "64" },
            mobile: platform == Self::Android,
            vendor: if firefox { "" } else if apple_mobile { "Apple Computer, Inc." } else { "Google Inc." },
            product_sub: if firefox { "20100101" } else { "20030107" },
            chromium_version,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Light,
            zoom: 100,
            language: None,
            time_zone: None,
            platform: Platform::System,
            social_embeds: false,
            ai_sidebar: false,
            bookmarks_bar: BookmarksBar::Home,
            bookmark_bar_compact: false,
            bookmark_label_width: 24,
            search_engine: SearchEngine::default(),
        }
    }
}

pub const ZOOM_STEPS: [u16; 6] = [80, 90, 100, 110, 125, 150];

impl Settings {
    pub fn load() -> Self {
        let mut settings: Self = Self::path()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        settings.normalize();
        settings
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let temporary = path.with_extension("json.tmp");
            if fs::write(&temporary, bytes).is_ok() {
                let _ = fs::rename(&temporary, &path);
            }
        }
    }

    pub fn path() -> Option<PathBuf> {
        crate::desktop::page_profile_directory().map(|directory| directory.join("settings.json"))
    }

    pub fn apply_query(&mut self, query: &str) -> bool {
        let mut changed = false;
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "theme" => {
                    let theme = match value.as_ref() {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => continue,
                    };
                    changed |= self.theme != theme;
                    self.theme = theme;
                }
                "zoom" => {
                    let Ok(zoom) = value.parse::<u16>() else {
                        continue;
                    };
                    if !ZOOM_STEPS.contains(&zoom) {
                        continue;
                    }
                    changed |= self.zoom != zoom;
                    self.zoom = zoom;
                }
                "language" => {
                    let value = value.trim();
                    let next = language(value);
                    if value.is_empty() || next.is_some() {
                        changed |= self.language != next;
                        self.language = next;
                    }
                }
                "time_zone" => {
                    let value = value.trim();
                    let next = time_zone(value);
                    if value.is_empty() || next.is_some() {
                        changed |= self.time_zone != next;
                        self.time_zone = next;
                    }
                }
                "platform" => {
                    if let Some((platform, _, _)) =
                        Platform::OPTIONS.iter().find(|(_, key, _)| *key == value)
                    {
                        changed |= self.platform != *platform;
                        self.platform = *platform;
                    }
                }
                "ai_sidebar" if value == "0" || value == "1" => {
                    let enabled = value == "1";
                    changed |= self.ai_sidebar != enabled;
                    self.ai_sidebar = enabled;
                }
                "social_embeds" if value == "0" || value == "1" => {
                    let allow = value == "1";
                    changed |= self.social_embeds != allow;
                    self.social_embeds = allow;
                }
                "bookmarks_bar" => {
                    if let Some(mode) = BookmarksBar::parse(&value) {
                        changed |= self.bookmarks_bar != mode;
                        self.bookmarks_bar = mode;
                    }
                }
                "bookmark_bar_compact" if value == "0" || value == "1" => {
                    let compact = value == "1";
                    changed |= self.bookmark_bar_compact != compact;
                    self.bookmark_bar_compact = compact;
                }
                "bookmark_label_width" => {
                    if let Ok(width @ (16 | 24 | 36)) = value.parse::<u16>() {
                        changed |= self.bookmark_label_width != width;
                        self.bookmark_label_width = width;
                    }
                }
                "search_engine" => {
                    if let Some((engine, _, _)) =
                        SearchEngine::OPTIONS.iter().find(|(_, key, _)| *key == value)
                    {
                        changed |= self.search_engine != *engine;
                        self.search_engine = *engine;
                    }
                }
                "reset" if value == "1" => {
                    let defaults = Self::default();
                    changed |= *self != defaults;
                    *self = defaults;
                }
                _ => {}
            }
        }
        changed
    }

    fn normalize(&mut self) {
        if !ZOOM_STEPS.contains(&self.zoom) {
            self.zoom = 100;
        }
        self.language = self.language.as_deref().and_then(language);
        if !matches!(self.bookmark_label_width, 16 | 24 | 36) {
            self.bookmark_label_width = 24;
        }
        self.time_zone = self.time_zone.as_deref().and_then(time_zone);
    }

    pub(crate) fn preferred_language(&self) -> String {
        self.language
            .clone()
            .or_else(|| environment_language(|key| std::env::var(key).ok()))
            .or_else(system_language)
            .unwrap_or_else(|| "en-US".into())
    }

    pub(crate) fn accept_language(&self) -> String {
        let preferred = self.preferred_language();
        let primary = preferred.split('-').next().unwrap_or(&preferred);
        if primary == preferred {
            preferred
        } else {
            format!("{preferred},{primary};q=0.9")
        }
    }
}

fn environment_language(read: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| {
            let values = read(key)?;
            values.split(':').find_map(|value| {
                let tag = value.trim().split(['.', '@']).next()?.replace('_', "-");
                if tag.eq_ignore_ascii_case("c") || tag.eq_ignore_ascii_case("posix") {
                    return None;
                }
                language(&tag)
            })
        })
}

#[cfg(not(windows))]
fn system_language() -> Option<String> {
    None
}

#[cfg(windows)]
fn system_language() -> Option<String> {
    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(
            flags: u32,
            count: *mut u32,
            buffer: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn GetUserDefaultLocaleName(buffer: *mut u16, size: i32) -> i32;
    }
    const MUI_LANGUAGE_NAME: u32 = 0x8;
    let mut names = [0u16; 512];
    let mut size = names.len() as u32;
    let mut count = 0;
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size) } != 0
        && let Some(tag) = names.split(|&unit| unit == 0).find_map(|name| {
            language(&String::from_utf16(name).ok()?)
        })
    {
        return Some(tag);
    }
    let length = unsafe { GetUserDefaultLocaleName(names.as_mut_ptr(), names.len() as i32) };
    if length <= 1 {
        return None;
    }
    language(&String::from_utf16(&names[..length as usize - 1]).ok()?)
}

fn language(value: &str) -> Option<String> {
    if value.len() > 128 {
        return None;
    }
    let mut locale = value.parse::<icu_locale::Locale>().ok()?;
    icu_locale::LocaleCanonicalizer::new_extended().canonicalize(&mut locale);
    Some(locale.to_string())
}

fn time_zone(value: &str) -> Option<String> {
    if value.len() > 128 || value.is_empty() {
        return None;
    }
    let zone = jiff::tz::TimeZone::get(value).ok()?;
    zone.iana_name()
        .map(str::to_owned)
        .or_else(|| value.eq_ignore_ascii_case("UTC").then(|| "UTC".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_sidebar_requires_opt_in_on_old_profiles_and_can_be_disabled() {
        let mut settings: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(!settings.ai_sidebar);
        assert!(!settings.apply_query("ai_sidebar=invalid"));
        assert!(settings.apply_query("ai_sidebar=1"));
        assert!(settings.ai_sidebar);
        let options = serde_json::to_string(&settings).unwrap();
        assert!(serde_json::from_str::<Settings>(&options).unwrap().ai_sidebar);
        assert!(settings.apply_query("ai_sidebar=0"));
        assert!(!settings.ai_sidebar);
    }

    #[test]
    fn language_preferences_skip_invariant_locales_and_send_base_fallbacks() {
        let selected = environment_language(|key| match key {
            "LANGUAGE" => Some("C:ja_JP.UTF-8:en".into()),
            "LC_ALL" => Some("C.UTF-8".into()),
            "LANG" => Some("en_US.UTF-8".into()),
            _ => None,
        });
        assert_eq!(selected.as_deref(), Some("ja-JP"));
        let selected = environment_language(|key| match key {
            "LC_ALL" => Some("C.UTF-8".into()),
            "LC_MESSAGES" => Some("POSIX".into()),
            "LANG" => Some("ja_JP.UTF-8".into()),
            _ => None,
        });
        assert_eq!(selected.as_deref(), Some("ja-JP"));
        let settings = Settings { language: Some("ja-JP".into()), ..Settings::default() };
        assert_eq!(settings.accept_language(), "ja-JP,ja;q=0.9");
    }

    #[test]
    fn bookmark_bar_modes_preserve_old_profiles_and_new_defaults() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert!(defaults.bookmarks_bar.visible(true));
        assert!(!defaults.bookmarks_bar.visible(false));
        let legacy: Settings = serde_json::from_str(r#"{"bookmarks_bar":true}"#).unwrap();
        assert!(legacy.bookmarks_bar.visible(false));
        let mut legacy: Settings = serde_json::from_str(r#"{"bookmarks_bar":false}"#).unwrap();
        assert!(!legacy.bookmarks_bar.visible(true));
        assert!(legacy.apply_query("bookmarks_bar=home&bookmark_bar_compact=1&bookmark_label_width=36"));
        assert_eq!(legacy.bookmarks_bar, BookmarksBar::Home);
        assert!(legacy.bookmark_bar_compact);
        assert_eq!(legacy.bookmark_label_width, 36);
        assert_eq!(serde_json::from_str::<Settings>(&serde_json::to_string(&legacy).unwrap()).unwrap(), legacy);
    }

    #[test]
    fn device_options_round_trip_and_generate_consistent_client_hints() {
        let mut settings = Settings::default();
        let product = concat!(" Kaze/", env!("CARGO_PKG_VERSION"));
        let secure = url::Url::parse("https://example.test/").unwrap();
        let insecure = url::Url::parse("http://example.test/").unwrap();
        for (choice, ua, navigator, hints) in [
            ("windows", "Windows NT", "Win32", Some(("Windows", "?0"))),
            ("mac", "Macintosh", "MacIntel", Some(("macOS", "?0"))),
            ("linux", "Linux x86_64", "Linux x86_64", Some(("Linux", "?0"))),
            ("android", "Mobile Safari", "Linux armv8l", Some(("Android", "?1"))),
            ("android-tablet", "Android 10; K", "Linux armv8l", Some(("Android", "?0"))),
            ("iphone", "iPhone", "iPhone", None),
            ("ipad", "iPad", "iPad", None),
        ] {
            assert!(settings.apply_query(&format!("platform={choice}")));
            let saved = serde_json::to_string(&settings).unwrap();
            let loaded: Settings = serde_json::from_str(&saved).unwrap();
            assert_eq!(settings, loaded);
            let identity = loaded.platform.identity(crate::browser::USER_AGENT);
            assert!(identity.user_agent.contains(ua), "{}", identity.user_agent);
            assert!(identity.user_agent.ends_with(product), "{}", identity.user_agent);
            assert_eq!(identity.navigator_platform, navigator);
            if let Some((platform, mobile)) = hints {
                let headers = identity.client_hints(&secure).unwrap();
                assert_eq!(headers[2].1, format!("\"{platform}\""));
                assert_eq!(headers[1].1, mobile);
            } else {
                assert!(identity.client_hints(&secure).is_none());
            }
            assert!(identity.client_hints(&insecure).is_none());
            if choice == "android-tablet" {
                assert!(!identity.user_agent.contains(" Mobile "));
            }
        }
        assert!(settings.apply_query("platform=system"));
        let identity = settings.platform.identity(crate::browser::USER_AGENT);
        assert!(identity.user_agent.ends_with(product), "{}", identity.user_agent);
        assert_eq!(identity.platform, Platform::system().identity(crate::browser::USER_AGENT).platform);
    }

    #[test]
    fn queries_update_only_supported_values() {
        let mut settings = Settings::default();
        assert!(settings.apply_query("theme=dark&zoom=110"));
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.zoom, 110);
        assert!(!settings.apply_query("theme=dark&zoom=110"));
        assert!(!settings.apply_query("theme=blue&zoom=113&zoom=abc"));
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.zoom, 110);
        assert!(settings.apply_query("reset=1"));
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn web_preferences_validate_values_and_keep_old_profiles_readable() {
        let mut settings: Settings =
            serde_json::from_str(r#"{"theme":"dark","zoom":125}"#).unwrap();
        assert!(!settings.social_embeds && settings.time_zone.is_none());
        assert!(settings.apply_query(
            "language=ja-jp&time_zone=America%2FNew_York&platform=windows&social_embeds=1"
        ));
        assert_eq!(settings.language.as_deref(), Some("ja-JP"));
        assert_eq!(settings.time_zone.as_deref(), Some("America/New_York"));
        assert_eq!(settings.platform, Platform::Windows);
        assert!(settings.social_embeds);
        assert!(!settings.apply_query(
            "language=j%0Aa&time_zone=Unknown%2FZone&platform=invalid&social_embeds=yes"
        ));
        assert!(settings.apply_query("language=&time_zone=&platform=system&social_embeds=0"));
        assert_eq!(settings.language, None);
        assert_eq!(settings.time_zone, None);
        assert!(!settings.social_embeds);
    }
}
