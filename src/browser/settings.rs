//! Browser settings stored in the profile directory.

mod modules;
pub(crate) use modules::presets;
pub use modules::{ModuleSelection, Modules};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SinglePageLinks {
    #[default]
    Current,
    Window,
    Block,
}

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceStyle {
    #[default]
    Modern,
    Classic,
}

/// The interface language is separate from the optional web content override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLanguage {
    #[default]
    System,
    Ja,
    En,
}

impl UiLanguage {
    fn parse(key: &str) -> Option<Self> {
        match key {
            "system" => Some(Self::System),
            "ja" => Some(Self::Ja),
            "en" => Some(Self::En),
            _ => None,
        }
    }

    fn english(self, device: Option<&str>) -> bool {
        match self {
            Self::Ja => false,
            Self::En => true,
            Self::System => !device.is_some_and(|tag| {
                tag.split('-')
                    .next()
                    .is_some_and(|code| code.eq_ignore_ascii_case("ja"))
            }),
        }
    }

    fn use_english(self) -> bool {
        // Unit tests use a deterministic device locale, including on CI.
        if cfg!(test) {
            return self.english(Some("ja-JP"));
        }
        static DEVICE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let device = DEVICE.get_or_init(|| {
            #[cfg(windows)]
            {
                system_language().or_else(|| environment_language(|key| std::env::var(key).ok()))
            }
            #[cfg(not(windows))]
            {
                environment_language(|key| std::env::var(key).ok()).or_else(system_language)
            }
        });
        self.english(device.as_deref())
    }

    pub(crate) fn activate(self) {
        crate::ui::set_english(self.use_english());
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub modules: Modules,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_modules: Option<ModuleSelection>,
    pub single_page_links: SinglePageLinks,
    pub theme: Theme,
    pub ui_font: crate::fonts::ui::UiFont,
    pub appearance_style: AppearanceStyle,
    pub show_full_url: bool,
    pub tab_bar_position: TabBarPosition,
    pub horizontal_tab_width: u16,
    pub vertical_tab_width: u16,
    pub assistant_width: u16,
    pub zoom: u16,
    pub ui_language: UiLanguage,
    pub language: Option<String>,
    pub time_zone: Option<String>,
    pub platform: Platform,
    pub social_embeds: bool,
    pub https_only: bool,
    pub video_acceleration: bool,
    pub tab_limit: u16,
    pub prewarm_tabs: bool,
    pub discard_after_minutes: u16,
    pub ai_sidebar: bool,
    pub local_assist: bool,
    pub assistant_ctrl_enter: bool,
    pub setup_character: bool,
    pub assistant_character: bool,
    pub assistant_name: String,
    pub assistant_avatar: u8,
    pub bookmarks_bar: BookmarksBar,
    pub bookmark_bar_compact: bool,
    pub bookmark_label_width: u16,
    pub search_engine: SearchEngine,
    pub hesearch_post: bool,
    pub setup_complete: bool,
    pub custom_search_url: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabBarPosition {
    #[default]
    Top,
    Left,
    Right,
}

impl TabBarPosition {
    pub(crate) fn options() -> [(Self, &'static str, &'static str); 3] {
        crate::ui!(
            [
                (Self::Top, "top", "上（横置き）"),
                (Self::Left, "left", "左（縦置き）"),
                (Self::Right, "right", "右（縦置き）"),
            ],
            [
                (Self::Top, "top", "Top (horizontal)"),
                (Self::Left, "left", "Left (vertical)"),
                (Self::Right, "right", "Right (vertical)"),
            ]
        )
    }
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
    pub(crate) fn options() -> [(Self, &'static str, &'static str); 3] {
        crate::ui!(
            [
                (Self::Home, "home", "新規タブのみ"),
                (Self::Always, "always", "常に表示"),
                (Self::Never, "never", "表示しない"),
            ],
            [
                (Self::Home, "home", "New tabs only"),
                (Self::Always, "always", "Always"),
                (Self::Never, "never", "Never"),
            ]
        )
    }

    pub(crate) fn visible(self, home: bool) -> bool {
        self == Self::Always || self == Self::Home && home
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "1" => Some(Self::Always),
            "0" => Some(Self::Never),
            _ => Self::options()
                .iter()
                .find(|(_, key, _)| *key == value)
                .map(|(mode, _, _)| *mode),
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
    Brave,
    Ecosia,
    Wikipedia,
    HeSearch,
    Custom,
}

impl SearchEngine {
    pub(crate) fn label(self) -> &'static str {
        Self::options()
            .iter()
            .find(|option| option.0 == self)
            .unwrap()
            .2
    }

    pub(crate) fn options() -> [(Self, &'static str, &'static str); 9] {
        crate::ui!(
            [
                (Self::DuckDuckGo, "duckduckgo", "DuckDuckGo"),
                (Self::Google, "google", "Google"),
                (Self::Bing, "bing", "Bing"),
                (Self::YahooJapan, "yahoojapan", "Yahoo! JAPAN"),
                (Self::Brave, "brave", "Brave Search"),
                (Self::Ecosia, "ecosia", "Ecosia"),
                (Self::Wikipedia, "wikipedia", "Wikipedia（日本語）"),
                (Self::HeSearch, "hesearch", "HeSearch"),
                (Self::Custom, "custom", "カスタム"),
            ],
            [
                (Self::DuckDuckGo, "duckduckgo", "DuckDuckGo"),
                (Self::Google, "google", "Google"),
                (Self::Bing, "bing", "Bing"),
                (Self::YahooJapan, "yahoojapan", "Yahoo! JAPAN"),
                (Self::Brave, "brave", "Brave Search"),
                (Self::Ecosia, "ecosia", "Ecosia"),
                (Self::Wikipedia, "wikipedia", "Wikipedia (Japanese)"),
                (Self::HeSearch, "hesearch", "HeSearch"),
                (Self::Custom, "custom", "Custom"),
            ]
        )
    }

    fn search(self, query: &str) -> url::Url {
        let (endpoint, key) = match self {
            Self::DuckDuckGo | Self::Custom => ("https://duckduckgo.com/html/", "q"),
            Self::Google => ("https://www.google.com/search", "q"),
            Self::Bing => ("https://www.bing.com/search", "q"),
            Self::YahooJapan => ("https://search.yahoo.co.jp/search", "p"),
            Self::Brave => ("https://search.brave.com/search", "q"),
            Self::Ecosia => ("https://www.ecosia.org/search", "q"),
            Self::HeSearch => ("https://makingsquare.com/", "q"),
            Self::Wikipedia => ("https://ja.wikipedia.org/w/index.php", "search"),
        };
        let mut url = url::Url::parse(endpoint).unwrap();
        url.query_pairs_mut().append_pair(key, query);
        url
    }
}

// A placeholder is supported only inside a query parameter value, so search
// terms cannot change the scheme, authority, path, fragment, or parameter names.
pub(super) fn custom_search_template(value: &str) -> Option<String> {
    let value = value.trim();
    if value.len() > 4096
        || value.matches("%s").count() != 1
        || value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return None;
    }
    let url = url::Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.query()?.split('&').any(|pair| {
            pair.split_once('=')
                .is_some_and(|(_, value)| value.contains("%s"))
        })
    {
        return None;
    }
    Some(url.into())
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
        let version = if full_version {
            full
        } else {
            full.split('.').next().unwrap_or(full)
        };
        [
            ("Chromium", version),
            ("Not_A Brand", if full_version { "24.0.0.0" } else { "24" }),
            ("Google Chrome", version),
        ]
    }

    pub(crate) fn client_hints(&self, url: &url::Url) -> Option<[(&'static str, String); 3]> {
        if url.scheme() != "https" || self.chromium_version.is_none() {
            return None;
        }
        let brands = self
            .brands(false)
            .map(|(brand, version)| format!("\"{brand}\";v=\"{version}\""));
        Some([
            ("sec-ch-ua", brands.join(", ")),
            (
                "sec-ch-ua-mobile",
                if self.mobile { "?1" } else { "?0" }.into(),
            ),
            ("sec-ch-ua-platform", format!("\"{}\"", self.platform)),
        ])
    }
}

impl Platform {
    pub(crate) fn options() -> [(Self, &'static str, &'static str); 8] {
        crate::ui!(
            [
                (Self::System, "system", "自動（この端末）"),
                (Self::Windows, "windows", "Windows"),
                (Self::Mac, "mac", "macOS"),
                (Self::Linux, "linux", "Linux"),
                (Self::Android, "android", "Android スマートフォン"),
                (Self::AndroidTablet, "android-tablet", "Android タブレット"),
                (Self::IPhone, "iphone", "iPhone"),
                (Self::IPad, "ipad", "iPad"),
            ],
            [
                (Self::System, "system", "Automatic (this device)"),
                (Self::Windows, "windows", "Windows"),
                (Self::Mac, "mac", "macOS"),
                (Self::Linux, "linux", "Linux"),
                (Self::Android, "android", "Android phone"),
                (Self::AndroidTablet, "android-tablet", "Android tablet"),
                (Self::IPhone, "iphone", "iPhone"),
                (Self::IPad, "ipad", "iPad"),
            ]
        )
    }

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
            || matches!(
                platform,
                Self::Android | Self::AndroidTablet | Self::IPhone | Self::IPad
            );
        let desktop_32 = automatic && cfg!(target_pointer_width = "32");
        let (ua_platform, navigator_platform, hint_platform) = match platform {
            Self::Windows if desktop_32 => ("Windows NT 10.0", "Win32", "Windows"),
            Self::Windows => ("Windows NT 10.0; Win64; x64", "Win32", "Windows"),
            Self::Mac => ("Macintosh; Intel Mac OS X 10_15_7", "MacIntel", "macOS"),
            Self::Linux if arm && desktop_32 => ("X11; Linux armv7l", "Linux armv7l", "Linux"),
            Self::Linux if arm => ("X11; Linux aarch64", "Linux aarch64", "Linux"),
            Self::Linux if desktop_32 => ("X11; Linux i686", "Linux i686", "Linux"),
            Self::Linux => ("X11; Linux x86_64", "Linux x86_64", "Linux"),
            Self::Android | Self::AndroidTablet => {
                ("Linux; Android 10; K", "Linux armv8l", "Android")
            }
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
            suffix = format!(
                "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1 Hayate/{}",
                env!("CARGO_PKG_VERSION")
            );
        } else if platform == Self::Android && !firefox {
            suffix = suffix.replace(" Safari/", " Mobile Safari/");
        }
        let ua_platform = match base
            .split_once("rv:")
            .and_then(|(_, tail)| tail.split(')').next())
        {
            Some(version) if firefox => {
                std::borrow::Cow::Owned(format!("{ua_platform}; rv:{version}"))
            }
            _ => std::borrow::Cow::Borrowed(ua_platform),
        };
        let chromium_version = suffix
            .split_once("Chrome/")
            .and_then(|(_, tail)| tail.split_whitespace().next())
            .map(str::to_owned);
        DeviceIdentity {
            user_agent: format!("Mozilla/5.0 ({ua_platform}) {suffix}"),
            navigator_platform,
            platform: hint_platform,
            architecture: if arm { "arm" } else { "x86" },
            bitness: if desktop_32 { "32" } else { "64" },
            mobile: platform == Self::Android,
            vendor: if firefox {
                ""
            } else if apple_mobile {
                "Apple Computer, Inc."
            } else {
                "Google Inc."
            },
            product_sub: if firefox { "20100101" } else { "20030107" },
            chromium_version,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Light,
            ui_font: Default::default(),
            appearance_style: AppearanceStyle::Modern,
            show_full_url: false,
            tab_bar_position: TabBarPosition::Top,
            horizontal_tab_width: 180,
            vertical_tab_width: 240,
            assistant_width: 380,
            zoom: 100,
            ui_language: UiLanguage::System,
            language: None,
            time_zone: None,
            platform: Platform::System,
            social_embeds: false,
            https_only: false,
            video_acceleration: true,
            tab_limit: 64,
            modules: Modules::default(),
            previous_modules: None,
            single_page_links: SinglePageLinks::Current,
            prewarm_tabs: true,
            discard_after_minutes: 0,
            ai_sidebar: false,
            local_assist: false,
            assistant_ctrl_enter: false,
            setup_character: true,
            assistant_character: true,
            assistant_name: crate::ui!("ソラ", "Sora").into(),
            assistant_avatar: 0,
            bookmarks_bar: BookmarksBar::Home,
            bookmark_bar_compact: false,
            bookmark_label_width: 24,
            search_engine: SearchEngine::default(),
            hesearch_post: false,
            setup_complete: false,
            custom_search_url: None,
        }
    }
}

pub const ZOOM_STEPS: [u16; 6] = [80, 90, 100, 110, 125, 150];
pub(crate) const HORIZONTAL_TAB_WIDTHS: std::ops::RangeInclusive<u16> = 120..=420;
pub(crate) const VERTICAL_TAB_WIDTHS: std::ops::RangeInclusive<u16> = 160..=480;

impl Settings {
    pub fn load() -> Self {
        let mut settings: Self = Self::path()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_else(|| Self {
                assistant_name: String::new(),
                ..Self::default()
            });
        settings.ui_language.activate();
        settings.normalize();
        if crate::desktop::is_private() {
            settings.theme = Theme::Dark;
            settings.ai_sidebar = false;
        }
        settings
    }

    pub fn save(&self) {
        let _ = self.try_save();
    }

    pub(crate) fn try_save(&self) -> std::io::Result<()> {
        let path =
            Self::path().ok_or_else(|| std::io::Error::other("settings path unavailable"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)?;
        let directory = path
            .parent()
            .ok_or_else(|| std::io::Error::other("settings directory unavailable"))?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        std::io::Write::write_all(&mut temporary, &bytes)?;
        temporary.persist(path).map_err(|error| error.error)?;
        self.ui_language.activate();
        Ok(())
    }

    pub fn path() -> Option<PathBuf> {
        crate::desktop::page_profile_directory().map(|directory| directory.join("settings.json"))
    }

    pub(super) fn save_edit(query: &str) -> Result<Option<ModuleSelection>, &'static str> {
        let mut settings = Self::load();
        let mut custom = false;
        let mut font = false;
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            let value = value.trim();
            let valid = match key.as_ref() {
                "reset" | "setup_done" | "confirmed" | "preset" => false,
                "horizontal_tab_width" => value
                    .parse()
                    .is_ok_and(|n| HORIZONTAL_TAB_WIDTHS.contains(&n)),
                "vertical_tab_width" => value
                    .parse()
                    .is_ok_and(|n| VERTICAL_TAB_WIDTHS.contains(&n)),
                "ui_language" => UiLanguage::parse(value).is_some(),
                "language" => value.is_empty() || language(value).is_some(),
                "time_zone" => value.is_empty() || time_zone(value).is_some(),
                "custom_search_url" => value.is_empty() || custom_search_template(value).is_some(),
                "search_engine" => {
                    custom = value == "custom";
                    true
                }
                "ui_font" => {
                    font = true;
                    true
                }
                _ => true,
            };
            if !valid {
                return Err(crate::ui!(
                    "入力内容を確認してください。変更は未保存です。",
                    "Check your input. Changes have not been saved."
                ));
            }
        }
        let changed = settings.apply_query(query);
        if custom && settings.custom_search_url.is_none() {
            return Err(crate::ui!(
                "検索 URL に %s を含めてください。",
                "Include %s in the search URL."
            ));
        }
        if font {
            settings.ui_font.prepare()?;
        }
        if changed {
            settings.try_save().map_err(|_| {
                crate::ui!("設定を保存できませんでした。", "Could not save settings.")
            })?;
        }
        Ok(settings.previous_modules)
    }

    pub fn apply_query(&mut self, query: &str) -> bool {
        let previous = self.clone();
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                key if key.starts_with("module_") => self.modules.set(key, &value),
                "ui_font"
                    if matches!(
                        value.as_ref(),
                        "noto" | "system" | "local" | "google" | "biz" | "line"
                    ) =>
                {
                    self.ui_font.source = if value == "noto" {
                        String::new()
                    } else {
                        value.into_owned()
                    };
                }
                "ui_font_family" => self.ui_font.family = value.trim().chars().take(96).collect(),
                "theme" => {
                    let theme = match value.as_ref() {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => continue,
                    };
                    self.theme = theme;
                }
                "appearance_style" => {
                    self.appearance_style = match value.as_ref() {
                        "modern" => AppearanceStyle::Modern,
                        "classic" => AppearanceStyle::Classic,
                        _ => continue,
                    };
                }
                "show_full_url" => {
                    self.show_full_url = match value.as_ref() {
                        "0" => false,
                        "1" => true,
                        _ => continue,
                    };
                }
                "tab_bar_position" => {
                    if let Some((position, _, _)) = TabBarPosition::options()
                        .iter()
                        .find(|(_, key, _)| *key == value)
                    {
                        self.tab_bar_position = *position;
                    }
                }
                "horizontal_tab_width" => {
                    if let Ok(width) = value.parse()
                        && HORIZONTAL_TAB_WIDTHS.contains(&width)
                    {
                        self.horizontal_tab_width = width;
                    }
                }
                "vertical_tab_width" => {
                    if let Ok(width) = value.parse()
                        && VERTICAL_TAB_WIDTHS.contains(&width)
                    {
                        self.vertical_tab_width = width;
                    }
                }
                "zoom" => {
                    let Ok(zoom) = value.parse::<u16>() else {
                        continue;
                    };
                    if !ZOOM_STEPS.contains(&zoom) {
                        continue;
                    }
                    self.zoom = zoom;
                }
                "ui_language" => {
                    if let Some(language) = UiLanguage::parse(&value) {
                        self.ui_language = language;
                    }
                }
                "language" => {
                    let value = value.trim();
                    let next = language(value);
                    if value.is_empty() || next.is_some() {
                        self.language = next;
                    }
                }
                "time_zone" => {
                    let value = value.trim();
                    let next = time_zone(value);
                    if value.is_empty() || next.is_some() {
                        self.time_zone = next;
                    }
                }
                "platform" => {
                    if let Some((platform, _, _)) =
                        Platform::options().iter().find(|(_, key, _)| *key == value)
                    {
                        self.platform = *platform;
                    }
                }
                "assistant_width" => {
                    if let Ok(width @ 290..=520) = value.parse() {
                        self.assistant_width = width;
                    }
                }
                "assistant_name" => self.assistant_name = value.into_owned(),
                "assistant_avatar" => {
                    if let Ok(avatar @ 0..=2) = value.parse() {
                        self.assistant_avatar = avatar;
                    }
                }
                "ai_sidebar" if matches!(value.as_ref(), "0" | "1" | "2") => {
                    self.ai_sidebar = value != "0";
                    self.local_assist = value == "2";
                }
                "assistant_ctrl_enter" if matches!(value.as_ref(), "0" | "1") => {
                    self.assistant_ctrl_enter = value == "1"
                }
                "setup_character" if matches!(value.as_ref(), "0" | "1") => {
                    self.setup_character = value == "1"
                }
                "assistant_character" if matches!(value.as_ref(), "0" | "1") => {
                    self.assistant_character = value == "1"
                }
                "video_acceleration" if matches!(value.as_ref(), "0" | "1") => {
                    self.video_acceleration = value == "1"
                }
                "https_only" if value == "0" || value == "1" => self.https_only = value == "1",
                "single_page_links" => match value.as_ref() {
                    "current" => self.single_page_links = SinglePageLinks::Current,
                    "window" => self.single_page_links = SinglePageLinks::Window,
                    "block" => self.single_page_links = SinglePageLinks::Block,
                    _ => {}
                },
                "prewarm_tabs" if value == "0" || value == "1" => self.prewarm_tabs = value == "1",
                "tab_limit" => {
                    if let Ok(limit) = value.parse::<u16>() {
                        self.tab_limit = limit;
                    }
                }
                "discard_after_minutes" => {
                    if let Ok(minutes) = value.parse::<u16>() {
                        self.discard_after_minutes = minutes;
                    }
                }
                "social_embeds" if value == "0" || value == "1" => {
                    let allow = value == "1";
                    self.social_embeds = allow;
                }
                "bookmarks_bar" => {
                    if let Some(mode) = BookmarksBar::parse(&value) {
                        self.bookmarks_bar = mode;
                    }
                }
                "bookmark_bar_compact" if value == "0" || value == "1" => {
                    let compact = value == "1";
                    self.bookmark_bar_compact = compact;
                }
                "bookmark_label_width" => {
                    if let Ok(width @ (16 | 24 | 36)) = value.parse::<u16>() {
                        self.bookmark_label_width = width;
                    }
                }
                "hesearch_method" if matches!(value.as_ref(), "get" | "post") => {
                    self.hesearch_post = value == "post"
                }
                "setup_done" if value == "1" => self.setup_complete = true,
                "search_engine" => {
                    if let Some((engine, _, _)) = SearchEngine::options()
                        .iter()
                        .find(|(_, key, _)| *key == value)
                    {
                        self.search_engine = *engine;
                    }
                }
                "custom_search_url" => {
                    let value = value.trim();
                    let next = custom_search_template(value);
                    if value.is_empty() || next.is_some() {
                        self.custom_search_url = next;
                    }
                }
                "reset" if value == "1" => {
                    let defaults = Self {
                        setup_complete: self.setup_complete,
                        ..Self::default()
                    };
                    *self = defaults;
                }
                _ => {}
            }
        }
        // Presets override submitted selectors regardless of form order.
        if let Some((_, preset)) =
            url::form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "preset")
        {
            self.apply_module_preset(&preset);
        }
        // Validate the pair after reading every field: form order must not
        // affect whether a newly configured custom provider can be selected.
        self.normalize();
        if !previous.setup_complete
            && previous.ui_language != self.ui_language
            && matches!(self.assistant_name.as_str(), "Sora" | "ソラ")
            && !url::form_urlencoded::parse(query.as_bytes()).any(|(k, _)| k == "assistant_name")
        {
            self.assistant_name = if self.ui_language.use_english() {
                "Sora"
            } else {
                "ソラ"
            }
            .into();
        }
        if self.module_selection() != previous.module_selection()
            && !url::form_urlencoded::parse(query.as_bytes()).any(|(k, v)| k == "reset" && v == "1")
        {
            self.previous_modules = Some(previous.module_selection());
        }
        *self != previous
    }

    pub(crate) fn avatar(index: u8) -> &'static [u8] {
        match index {
            1 => include_bytes!("../assets/guide-1.png"),
            2 => include_bytes!("../assets/guide-2.png"),
            _ => include_bytes!("../assets/guide-0.png"),
        }
    }

    fn normalize(&mut self) {
        self.assistant_avatar = self.assistant_avatar.min(2);
        self.assistant_name = self
            .assistant_name
            .trim()
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(16)
            .collect();
        if self.assistant_name.is_empty() {
            self.assistant_name = crate::ui!("ソラ", "Sora").into();
        }
        if !matches!(self.ui_font.key(), "local" | "google") {
            self.ui_font.family.clear();
        }
        self.tab_limit = self.tab_limit.clamp(12, 256);
        if !HORIZONTAL_TAB_WIDTHS.contains(&self.horizontal_tab_width) {
            self.horizontal_tab_width = 180;
        }
        self.assistant_width = self.assistant_width.clamp(290, 520);
        if !VERTICAL_TAB_WIDTHS.contains(&self.vertical_tab_width) {
            self.vertical_tab_width = 240;
        }
        if !matches!(self.discard_after_minutes, 0 | 5 | 15 | 30 | 60) {
            self.discard_after_minutes = 0;
        }
        if !ZOOM_STEPS.contains(&self.zoom) {
            self.zoom = 100;
        }
        self.language = self.language.as_deref().and_then(language);
        if !matches!(self.bookmark_label_width, 16 | 24 | 36) {
            self.bookmark_label_width = 24;
        }
        self.time_zone = self.time_zone.as_deref().and_then(time_zone);
        self.custom_search_url = self
            .custom_search_url
            .as_deref()
            .and_then(custom_search_template);
        if self.search_engine == SearchEngine::Custom && self.custom_search_url.is_none() {
            self.search_engine = SearchEngine::default();
        }
    }

    pub(crate) fn search_url(&self, query: &str) -> url::Url {
        if self.search_engine == SearchEngine::Custom
            && let Some(template) = self
                .custom_search_url
                .as_deref()
                .and_then(custom_search_template)
        {
            let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
            if let Ok(url) = url::Url::parse(&template.replace("%s", &encoded)) {
                return url;
            }
        }
        self.search_engine.search(query)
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

#[cfg(test)]
#[test]
fn horizontal_and_vertical_tab_widths_are_saved_independently() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(
        (settings.horizontal_tab_width, settings.vertical_tab_width),
        (180, 240)
    );
    assert!(settings.apply_query("horizontal_tab_width=280&vertical_tab_width=180"));
    assert!(!settings.apply_query("horizontal_tab_width=0&vertical_tab_width=900"));
    let saved = serde_json::to_vec(&settings).unwrap();
    let restored: Settings = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        (restored.horizontal_tab_width, restored.vertical_tab_width),
        (280, 180)
    );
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
    if unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size)
    } != 0
        && let Some(tag) = names
            .split(|&unit| unit == 0)
            .find_map(|name| language(&String::from_utf16(name).ok()?))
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
    #[test]
    fn interface_language_preserves_web_preferences_and_profile_data() {
        let mut prefs: Settings =
            serde_json::from_str(r#"{"language":"fr-FR","assistant_name":"そら"}"#).unwrap();
        assert_eq!(prefs.ui_language, UiLanguage::System);
        assert!(!UiLanguage::System.english(Some("ja-JP")));
        assert!(!UiLanguage::System.english(Some("JA")));
        assert!(UiLanguage::System.english(Some("en-US")));
        assert!(UiLanguage::System.english(Some("fr-FR")));
        assert!(UiLanguage::System.english(None));
        assert!(!UiLanguage::Ja.english(Some("en-GB")));
        assert!(UiLanguage::En.english(Some("ja-JP")));
        assert!(prefs.apply_query("ui_language=en"));
        assert_eq!(prefs.ui_language, UiLanguage::En);
        assert_eq!(prefs.preferred_language(), "fr-FR");
        assert_eq!(prefs.assistant_name, "そら");
        assert!(!prefs.apply_query("ui_language=unexpected"));
        assert_eq!(
            serde_json::from_str::<Settings>(&serde_json::to_string(&prefs).unwrap()).unwrap(),
            prefs
        );
    }

    #[test]
    fn video_acceleration_persists_and_supports_old_profiles() {
        let mut s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.video_acceleration);
        assert!(s.apply_query("video_acceleration=0"));
        assert!(!s.apply_query("video_acceleration=unknown"));
        let mut saved: Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(!saved.video_acceleration);
        assert!(saved.apply_query("video_acceleration=1"));
        assert!(saved.video_acceleration);
    }

    #[test]
    fn appearance_style_is_independent_of_light_and_dark() {
        let mut settings: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(settings.appearance_style, AppearanceStyle::Modern);
        assert!(settings.apply_query("appearance_style=classic"));
        assert_eq!(settings.theme, Theme::Dark);
        assert!(settings.apply_query("theme=light"));
        assert_eq!(settings.appearance_style, AppearanceStyle::Classic);
        assert!(!settings.apply_query("appearance_style=unknown"));
    }

    use super::*;

    fn search_query(template: &str) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("search_engine", "custom")
            .append_pair("custom_search_url", template)
            .finish()
    }

    #[test]
    fn custom_search_preserves_unicode_and_cannot_inject_url_components() {
        let mut settings = Settings::default();
        assert!(settings.apply_query(&search_query(
            "https://search.example/search?lang=ja&q=%s#results"
        )));
        let query = "猫 と 鳥 &admin=1#fragment? / + %s 😀\0";
        let url = settings.search_url(query);
        assert_eq!(url.origin().ascii_serialization(), "https://search.example");
        assert_eq!(url.path(), "/search");
        assert_eq!(url.fragment(), Some("results"));
        assert_eq!(
            url.query_pairs().collect::<Vec<_>>(),
            vec![("lang".into(), "ja".into()), ("q".into(), query.into())]
        );
        assert!(!url.as_str().contains('\0'));
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored.search_url(query), url);
    }

    #[test]
    fn custom_search_settings_are_independent_of_form_field_order() {
        let template = "http://localhost:8080/search?term=prefix:%s:suffix&view=all";
        let mut first = Settings::default();
        assert!(first.apply_query(&search_query(template)));
        let reverse = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("custom_search_url", template)
            .append_pair("search_engine", "custom")
            .finish();
        let mut second = Settings::default();
        assert!(second.apply_query(&reverse));
        assert_eq!(first, second);
        assert!(!second.apply_query(&reverse));
        assert_eq!(
            second.search_url("a+b & c").query_pairs().next().unwrap().1,
            "prefix:a+b & c:suffix"
        );
    }

    #[test]
    fn invalid_custom_search_templates_do_not_replace_a_working_provider() {
        let mut settings = Settings::default();
        settings.apply_query(&search_query("https://search.example/?q=%s"));
        let saved = settings.clone();
        for template in [
            "javascript:alert('%s')",
            "data:text/plain,%s",
            "file:///tmp/search?q=%s",
            "https://user:password@search.example/?q=%s",
            "https://search.example/?q=missing",
            "https://search.example/?q=%s&other=%s",
            "https://search.example/%s?q=%25s",
            "https://search.example/?%s=value",
            "https://search.example/?q=fixed#%s",
            "https://search.example/\n?q=%s",
            "https://search.example/path with spaces?q=%s",
            "https://search.example\\other/?q=%s",
        ] {
            assert!(!settings.apply_query(&search_query(template)), "{template}");
            assert_eq!(settings, saved, "{template}");
        }
        let oversized = format!("https://search.example/?q=%s&x={}", "a".repeat(4096));
        assert!(!settings.apply_query(&search_query(&oversized)));
        assert_eq!(settings, saved);
    }

    #[test]
    fn clearing_or_invalid_saved_custom_search_falls_back_to_the_default() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.search_engine, SearchEngine::DuckDuckGo);
        assert!(settings.custom_search_url.is_none());
        assert!(!settings.apply_query("search_engine=custom"));
        assert!(settings.apply_query(&search_query("https://search.example/?q=%s")));
        assert!(settings.apply_query("custom_search_url="));
        assert_eq!(settings.search_engine, SearchEngine::DuckDuckGo);
        assert!(settings.custom_search_url.is_none());
        assert_eq!(
            settings.search_url("cat").host_str(),
            Some("duckduckgo.com")
        );

        settings.search_engine = SearchEngine::Custom;
        settings.custom_search_url = Some("javascript:alert('%s')".into());
        // Public Settings fields and manually edited JSON also pass through
        // validation when used, even before load() normalizes the profile.
        assert_eq!(
            settings.search_url("cat").host_str(),
            Some("duckduckgo.com")
        );
        settings.normalize();
        assert_eq!(settings, Settings::default());
        settings.apply_query(&search_query("https://search.example/?q=%s"));
        assert!(settings.apply_query("reset=1"));
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn tab_bar_position_defaults_to_top_and_persists_both_sides() {
        let mut settings: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(settings.tab_bar_position, TabBarPosition::Top);
        for (position, value, _) in TabBarPosition::options().into_iter().skip(1) {
            assert!(settings.apply_query(&format!("tab_bar_position={value}")));
            let saved = serde_json::to_string(&settings).unwrap();
            let restored: Settings = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored.tab_bar_position, position);
        }
        assert!(!settings.apply_query("tab_bar_position=invalid"));
        assert!(settings.apply_query("tab_bar_position=top"));
        assert_eq!(settings.tab_bar_position, TabBarPosition::Top);
    }

    #[test]
    fn ai_sidebar_requires_opt_in_on_old_profiles_and_can_be_disabled() {
        let mut settings: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(!settings.ai_sidebar);
        assert!(!settings.apply_query("ai_sidebar=invalid"));
        assert!(settings.apply_query("ai_sidebar=1"));
        assert!(settings.ai_sidebar);
        let options = serde_json::to_string(&settings).unwrap();
        assert!(
            serde_json::from_str::<Settings>(&options)
                .unwrap()
                .ai_sidebar
        );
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
        let settings = Settings {
            language: Some("ja-JP".into()),
            ..Settings::default()
        };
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
        assert!(
            legacy.apply_query("bookmarks_bar=home&bookmark_bar_compact=1&bookmark_label_width=36")
        );
        assert_eq!(legacy.bookmarks_bar, BookmarksBar::Home);
        assert!(legacy.bookmark_bar_compact);
        assert_eq!(legacy.bookmark_label_width, 36);
        assert_eq!(
            serde_json::from_str::<Settings>(&serde_json::to_string(&legacy).unwrap()).unwrap(),
            legacy
        );
    }

    #[test]
    fn device_options_round_trip_and_generate_consistent_client_hints() {
        let mut settings = Settings::default();
        let product = concat!(" Hayate/", env!("CARGO_PKG_VERSION"));
        let secure = url::Url::parse("https://example.test/").unwrap();
        let insecure = url::Url::parse("http://example.test/").unwrap();
        for (choice, ua, navigator, hints) in [
            ("windows", "Windows NT", "Win32", Some(("Windows", "?0"))),
            ("mac", "Macintosh", "MacIntel", Some(("macOS", "?0"))),
            (
                "linux",
                "Linux x86_64",
                "Linux x86_64",
                Some(("Linux", "?0")),
            ),
            (
                "android",
                "Mobile Safari",
                "Linux armv8l",
                Some(("Android", "?1")),
            ),
            (
                "android-tablet",
                "Android 10; K",
                "Linux armv8l",
                Some(("Android", "?0")),
            ),
            ("iphone", "iPhone", "iPhone", None),
            ("ipad", "iPad", "iPad", None),
        ] {
            assert!(settings.apply_query(&format!("platform={choice}")));
            let saved = serde_json::to_string(&settings).unwrap();
            let loaded: Settings = serde_json::from_str(&saved).unwrap();
            assert_eq!(settings, loaded);
            let identity = loaded.platform.identity(crate::browser::USER_AGENT);
            assert!(identity.user_agent.contains(ua), "{}", identity.user_agent);
            assert!(
                identity.user_agent.ends_with(product),
                "{}",
                identity.user_agent
            );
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
        assert!(
            identity.user_agent.ends_with(product),
            "{}",
            identity.user_agent
        );
        assert_eq!(
            identity.platform,
            Platform::system()
                .identity(crate::browser::USER_AGENT)
                .platform
        );
    }

    #[test]
    fn queries_update_only_supported_values() {
        let mut settings = Settings::default();
        assert!(!settings.assistant_ctrl_enter);
        assert!(settings.apply_query("assistant_ctrl_enter=1"));
        assert!(settings.assistant_ctrl_enter);
        assert!(settings.apply_query("assistant_ctrl_enter=0"));
        assert!(!settings.assistant_ctrl_enter);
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

#[test]
fn assistant_modes_are_independent_and_default_to_off() {
    let mut prefs: Settings = serde_json::from_str("{}").unwrap();
    assert!(!prefs.ai_sidebar && !prefs.local_assist);
    assert!(prefs.apply_query("ai_sidebar=2&setup_character=0&assistant_character=1"));
    assert!(
        prefs.ai_sidebar
            && prefs.local_assist
            && !prefs.setup_character
            && prefs.assistant_character
    );
    let mut prefs: Settings =
        serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    assert!(prefs.apply_query("ai_sidebar=1&assistant_character=0"));
    assert!(prefs.ai_sidebar && !prefs.local_assist && !prefs.assistant_character);
    assert!(prefs.apply_query("ai_sidebar=0"));
    assert!(!prefs.ai_sidebar);
}
