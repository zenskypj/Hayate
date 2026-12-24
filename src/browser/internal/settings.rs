use super::{decorative_symbol, escape_markup, palette};
use crate::browser::settings::{
    AppearanceStyle, BookmarksBar, HORIZONTAL_TAB_WIDTHS, Platform, SearchEngine, Settings,
    TabBarPosition, Theme, VERTICAL_TAB_WIDTHS, ZOOM_STEPS,
};
use std::fmt::Write;
use url::Url;

#[path = "setup.rs"]
mod setup;
#[path = "store.rs"]
mod store;
pub(in crate::browser) use store::module_store;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Appearance,
    Modules,
    ModuleSettings,
    Privacy,
    Language,
    Search,
    Games,
    Browser,
}

impl Section {
    const ALL: [Self; 8] = [
        Self::Appearance,
        Self::Modules,
        Self::ModuleSettings,
        Self::Privacy,
        Self::Language,
        Self::Search,
        Self::Games,
        Self::Browser,
    ];

    fn details(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Appearance => (
                "appearance",
                crate::ui!("外観", "Appearance"),
                crate::ui!(
                    "ブラウザーの配色や文字、ページの表示倍率を調整します。",
                    "Adjust colors, fonts and page zoom."
                ),
                include_str!("../../assets/material-symbols/settings.svg"),
            ),
            Self::Modules => (
                "modules",
                crate::ui!("モジュールストア", "Module Store"),
                crate::ui!(
                    "同梱機能を選んで使えます。",
                    "Choose which built-in features to use."
                ),
                include_str!("../../assets/material-symbols/extension.svg"),
            ),
            // Keep the former tab preferences URL for existing bookmarks.
            Self::ModuleSettings => (
                "tabs",
                crate::ui!("モジュール設定", "Module settings"),
                crate::ui!(
                    "オンにした機能ごとに、表示や動作を調整できます。",
                    "Customize how enabled features look and work."
                ),
                include_str!("../../assets/material-symbols/tab.svg"),
            ),
            Self::Privacy => (
                "privacy",
                crate::ui!("プライバシーと接続", "Privacy and connections"),
                crate::ui!(
                    "安全な接続、外部サイトの埋め込み、閲覧データを管理します。",
                    "Manage secure connections, embedded content and browsing data."
                ),
                include_str!("../../assets/material-symbols/lock.svg"),
            ),
            Self::Language => (
                "language",
                crate::ui!("言語と地域", "Language and region"),
                crate::ui!(
                    "ウェブサイトに伝える言語、タイムゾーン、端末情報を設定します。",
                    "Choose the interface language and the information websites see."
                ),
                include_str!("../../assets/material-symbols/language.svg"),
            ),
            Self::Search => (
                "search",
                crate::ui!("検索", "Search"),
                crate::ui!(
                    "アドレスバーや新しいタブから検索するときに使うサービスを設定します。",
                    "Choose how to search from the address bar and new tabs."
                ),
                include_str!("../../assets/material-symbols/search.svg"),
            ),
            Self::Games => (
                "games",
                crate::ui!("ゲーム", "Games"),
                crate::ui!("オフラインでも遊べます。", "Play even when offline."),
                r#"<svg viewBox="0 0 24 24"><path d="M2 3 23 12 2 21 5 13 16 12 5 11Z"/></svg>"#,
            ),
            Self::Browser => (
                "browser",
                crate::ui!("ブラウザー機能", "Browser features"),
                crate::ui!(
                    "リンクの開き方、セットアップ、設定の初期化を管理します。",
                    "Choose how links open, run setup or reset preferences."
                ),
                include_str!("../../assets/material-symbols/extension.svg"),
            ),
        }
    }

    fn key(self) -> &'static str {
        self.details().0
    }
}

pub(in crate::browser) struct SettingsView {
    section: Section,
    search: String,
    confirm_reset: bool,
    pub(in crate::browser) setup: bool,
    pub(in crate::browser) setup_finished: bool,
    pub(in crate::browser) feedback: Option<&'static str>,
    pub(in crate::browser) draft: Option<Settings>,
    pub(in crate::browser) draft_search_url: Option<String>,
}

impl SettingsView {
    pub(in crate::browser) fn from_url(url: &Url) -> Self {
        let mut view = Self {
            section: Section::default(),
            search: String::new(),
            confirm_reset: false,
            setup: false,
            setup_finished: false,
            feedback: None,
            draft: None,
            draft_search_url: None,
        };
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "section" => {
                    if let Some(section) = Section::ALL
                        .into_iter()
                        .find(|section| *section != Section::Modules && section.key() == value)
                    {
                        view.section = section;
                    }
                }
                "setup" => view.setup = value == "1",
                "confirm_reset" => view.confirm_reset = value == "1",
                "q" => view.search = value.trim().chars().take(120).collect(),
                _ => {}
            }
        }
        view
    }

    pub(in crate::browser) fn for_privacy() -> Self {
        Self {
            section: Section::Privacy,
            search: String::new(),
            confirm_reset: false,
            setup: false,
            setup_finished: false,
            feedback: None,
            draft: None,
            draft_search_url: None,
        }
    }

    pub(in crate::browser) fn set_url(&self, url: &mut Url) {
        url.set_query(None);
        if self.section != Section::default()
            || !self.search.is_empty()
            || self.confirm_reset
            || self.setup
        {
            let mut query = url.query_pairs_mut();
            if self.section != Section::default() {
                query.append_pair("section", self.section.key());
            }
            if self.setup {
                query.append_pair("setup", "1");
            }
            if self.confirm_reset {
                query.append_pair("confirm_reset", "1");
            }
            if !self.search.is_empty() {
                query.append_pair("q", &self.search);
            }
        }
    }

    pub(in crate::browser) fn html(&self, settings: &Settings) -> String {
        if self.setup {
            return setup::html(self, settings);
        }
        let colors = appearance_colors(settings.theme, settings.appearance_style);
        let mut nav = String::new();
        let searching = !self.search.is_empty();
        for section in Section::ALL {
            let (key, label, _, icon) = section.details();
            if section == Section::Modules {
                let _ = write!(
                    nav,
                    r#"<a class="store-link" href="hayate:modules">{}<span>{label}</span>{}</a>"#,
                    decorative_symbol(icon),
                    decorative_symbol(include_str!(
                        "../../assets/material-symbols/chevron_right.svg"
                    ))
                );
                continue;
            }
            let selected = if section == self.section && !searching {
                r#" aria-current="page""#
            } else {
                ""
            };
            let icon = decorative_symbol(icon);
            let _ = write!(
                nav,
                r#"<a href="hayate:settings?section={key}"{selected}>{icon}<span>{label}</span></a>"#
            );
        }
        let query = escape_markup(&self.search);
        let (_, label, description, _) = self.section.details();
        let (heading, summary) = if self.confirm_reset {
            (crate::ui!("設定を初期化しますか？", "Reset settings?"), crate::ui!("このプロファイルの配色、検索エンジン、タブなどの設定を既定値に戻します。ブックマークや閲覧履歴は保持します。", "This resets colors, search, tabs and other settings in this profile. Bookmarks and history are kept.").into())
        } else if searching {
            (
                crate::ui!("設定の検索結果", "Settings search results"),
                crate::ui_format!("「{query}」に一致する設定", "Settings matching “{query}”"),
            )
        } else {
            (label, description.to_owned())
        };
        let terms = self
            .search
            .split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let current = self.draft.as_ref().unwrap_or(settings);
        let groups = groups(current, self.draft_search_url.as_deref(), &terms);
        let mut cards = String::new();
        let mut editable = false;
        for group in groups.iter().filter(|group| {
            if group.section == Section::ModuleSettings && !group.enabled(current) {
                return false;
            }
            if !searching {
                return group.section == self.section;
            }
            let haystack = format!(
                "{} {} {} {} {}",
                group.section.details().1,
                group.title,
                group.description,
                group.keywords,
                crate::html::parse(&group.body).text_content(crate::html::Document::ROOT)
            )
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        }) {
            editable |= group.body.contains("<select ") || group.body.contains("<input ");

            let mut marker = String::new();
            if group.section == Section::Modules {
                marker = crate::ui!(r#"<a class="category-link" href="hayate:modules">モジュールストアを開く　›</a>"#, r#"<a class="category-link" href="hayate:modules">Open Module Store ›</a>"#).into();
            } else if group.section == Section::ModuleSettings && !searching {
                let _ = crate::ui_write!(
                    marker,
                    r#"<a class="category-link" href="hayate:modules#about-{}">ストアで見る　›</a>"#,
                    r#"<a class="category-link" href="hayate:modules#about-{}">View in store ›</a>"#,
                    group.id
                );
            } else if searching {
                let _ = write!(
                    marker,
                    r#"<a class="category-link" href="hayate:settings?section={}">{}</a>"#,
                    group.section.key(),
                    group.section.details().1
                );
            }
            let _ = write!(
                cards,
                r#"<section class="setting-card" aria-labelledby="setting-group-{id}">{marker}
<h3 id="setting-group-{id}">{title}</h3><p class="description">{description}</p>{body}</section>"#,
                id = group.id,
                title = group.title,
                description = group.description,
                body = group.body,
            );
        }
        if !searching && self.section == Section::ModuleSettings {
            let mut other = String::new();
            for (name, label, on) in current.modules.entries() {
                if !on || groups.iter().any(|group| group.id == name) {
                    continue;
                }
                let label = label.split('（').next().unwrap_or(label);
                let href = match name {
                    "module_search" | "module_home_search" => {
                        "hayate:settings?section=search".to_owned()
                    }
                    "module_zoom" => {
                        "hayate:settings?section=appearance#setting-group-zoom".to_owned()
                    }
                    _ => format!("hayate:modules#about-{name}"),
                };
                let _ = write!(
                    other,
                    r#"<a class="module-result" href="{href}">{label}　›</a>"#
                );
            }
            if !other.is_empty() {
                let _ = crate::ui_write!(
                    cards,
                    r#"<section class="setting-card"><h3>その他の有効なモジュール</h3><p class="description">機能を選ぶと、設定またはストアの詳細を開きます。</p><div class="active-modules">{other}</div></section>"#,
                    r#"<section class="setting-card"><h3>Other active modules</h3><p class="description">Select a feature to open its settings or store details.</p><div class="active-modules">{other}</div></section>"#
                );
            }
            if cards.is_empty() {
                cards.push_str(crate::ui!(r#"<section class="setting-card"><h3>設定できるモジュールがありません</h3><p class="description">ストアで使いたい機能をオンにしてください。</p><a class="action" href="hayate:modules">モジュールストアを開く</a></section>"#, r#"<section class="setting-card"><h3>No modules to configure</h3><p class="description">Turn on features in the Module Store.</p><a class="action" href="hayate:modules">Open Module Store</a></section>"#));
            }
        }
        if cards.is_empty() {
            cards.push_str(crate::ui!(r#"<section class="setting-card"><h3>一致する設定がありません</h3><p class="description">別の言葉で検索するか、カテゴリから設定を選んでください。</p><a class="action" href="hayate:settings">外観を表示</a></section>"#, r#"<section class="setting-card"><h3>No matching settings</h3><p class="description">Try another search or choose a category.</p><a class="action" href="hayate:settings">Show appearance</a></section>"#));
        }
        let mut feedback = self.feedback.map_or_else(String::new, |message| {
            format!(r#"<p class="feedback" role="status">{message}</p>"#)
        });
        let draft_marker = if self.draft.is_some() {
            " data-unsaved"
        } else {
            ""
        };
        let mut discard_prompt = String::new();
        if self.confirm_reset {
            cards = crate::ui!(r#"<section class="setting-card reset-actions">
<a class="action" href="hayate:settings?section=browser">キャンセル</a>
<a class="action reset" href="hayate:settings?section=browser&amp;reset=1&amp;confirmed=1">設定を初期化する</a>
</section>"#, r#"<section class="setting-card reset-actions">
<a class="action" href="hayate:settings?section=browser">Cancel</a>
<a class="action reset" href="hayate:settings?section=browser&amp;reset=1&amp;confirmed=1">Reset settings</a>
</section>"#).into();
        } else if editable {
            discard_prompt = settings_navigation();
            cards = format!(
                r#"<form id="settings-edit" class="setting-form" action="hayate:settings" method="get"{draft_marker}>
<input type="hidden" name="section" value="{}">
<input type="hidden" name="q" value="{query}">
<input type="hidden" name="save" value="1">
<p id="save-status" class="feedback" role="alert" hidden></p>
{cards}<div class="form-actions">{}</div></form>"#,
                self.section.key(),
                std::mem::take(&mut feedback)
            );
        }
        let icon = decorative_symbol(include_str!("../../assets/material-symbols/search.svg"));
        let stylesheet = include_str!("settings.css");
        let ui_font = settings.ui_font.css(false);
        if cards.contains("id=\"ui_font\"") {
            let local = serde_json::to_string(crate::fonts::installed_names()).unwrap();
            let google = serde_json::to_string(&crate::fonts::ui::google_names()).unwrap();
            let script = crate::ui!(
                include_str!("font-picker.js"),
                include_str!(concat!(env!("OUT_DIR"), "/font-picker.js"))
            );
            let _ = write!(cards, "<script>({script})({local},{google})</script>");
        }
        let body_class = if settings.theme == Theme::Dark {
            "preferences night"
        } else {
            "preferences"
        };
        crate::ui_format!(
            r#"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>設定</title>
<style>
html {{ --ui-font:{ui_font}; {colors} }}
{stylesheet}
</style></head><body class="{body_class}">
<header class="settings-header">
  <div class="header-inner">
    <h1>設定</h1>
    <form class="search" role="search" action="hayate:settings" method="get">
      {icon}<input id="settings-query" name="q" type="search" aria-label="設定を検索" value="{query}" maxlength="120" placeholder="設定を検索">
      <button type="submit">検索</button>
    </form>
  </div>
</header>
<div class="workspace">
  <aside>
    <nav aria-label="設定のカテゴリ">{nav}</nav>
    <a class="licenses" href="hayate:licenses">オープンソースライセンス</a>
  </aside>
  <main>
    <header class="category-header"><h2>{heading}</h2><p>{summary}</p></header>
    {feedback}
    {cards}
  </main>
</div>{discard_prompt}</body></html>"#,
            r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Settings</title>
<style>
html {{ --ui-font:{ui_font}; {colors} }}
{stylesheet}
</style></head><body class="{body_class}">
<header class="settings-header">
  <div class="header-inner">
    <h1>Settings</h1>
    <form class="search" role="search" action="hayate:settings" method="get">
      {icon}<input id="settings-query" name="q" type="search" aria-label="Search settings" value="{query}" maxlength="120" placeholder="Search settings">
      <button type="submit">Search</button>
    </form>
  </div>
</header>
<div class="workspace">
  <aside>
    <nav aria-label="Settings categories">{nav}</nav>
    <a class="licenses" href="hayate:licenses">Open source licenses</a>
  </aside>
  <main>
    <header class="category-header"><h2>{heading}</h2><p>{summary}</p></header>
    {feedback}
    {cards}
  </main>
</div>{discard_prompt}</body></html>"#
        )
    }
}

impl crate::browser::Page {
    pub(in crate::browser) fn update_settings_style(&mut self, settings: &Settings) {
        let style = format!(
            "--ui-font:{}; {}",
            settings.ui_font.css(false),
            appearance_colors(settings.theme, settings.appearance_style)
        );
        let _ = self.scripts().evaluate(&format!(
            "document.documentElement.setAttribute('style',{}); document.body.classList.toggle('night',{});",
            serde_json::to_string(&style).unwrap(), settings.theme == Theme::Dark));
    }
}

fn settings_navigation() -> String {
    crate::ui_format!(
        r#"<dialog id="settings-discard" aria-labelledby="settings-discard-title">
<h2 id="settings-discard-title">変更を破棄しますか？</h2>
<p>この画面で変更した設定はまだ保存されていません。</p>
<div class="reset-actions"><button type="button" id="settings-stay">編集を続ける</button>
<a class="action" id="settings-leave" href="hayate:settings">破棄して移動</a></div>
</dialog><script>{}</script>"#,
        r#"<dialog id="settings-discard" aria-labelledby="settings-discard-title">
<h2 id="settings-discard-title">Discard changes?</h2>
<p>Your changes on this screen have not been saved.</p>
<div class="reset-actions"><button type="button" id="settings-stay">Keep editing</button>
<a class="action" id="settings-leave" href="hayate:settings">Discard and leave</a></div>
</dialog><script>{}</script>"#,
        include_str!("settings-navigation.js")
    )
}

fn appearance_colors(theme: Theme, style: AppearanceStyle) -> String {
    let (background, text, muted, panel, line, field, accent, on_accent, link, selected, hover) =
        match (theme, style) {
            (Theme::Dark, AppearanceStyle::Classic) => (
                "#202124", "#f1f3f4", "#c0c8d0", "#292a2d", "#53575d", "#8b929c", "#a3c9ff",
                "#17283a", "#a3c9ff", "#273f5b", "#3c4856",
            ),
            (Theme::Light, AppearanceStyle::Classic) => (
                "#f5f7fa", "#202124", "#4b5563", "#ffffff", "#cbd3dd", "#75879b", "#1959aa",
                "#ffffff", "#17549e", "#e4eefc", "#edf2f8",
            ),
            (Theme::Dark, AppearanceStyle::Modern) => {
                let surface = palette(theme);
                (
                    surface.background,
                    surface.text,
                    surface.muted,
                    surface.panel,
                    surface.border,
                    "#859f94",
                    surface.accent,
                    "#13231e",
                    surface.accent,
                    surface.selected,
                    surface.hover,
                )
            }
            (Theme::Light, AppearanceStyle::Modern) => (
                "#f1f6f3", "#182a24", "#425b51", "#ffffff", "#c9d8d0", "#718a7e", "#176d58",
                "#ffffff", "#12604e", "#dceddf", "#e9f3ed",
            ),
        };
    format!(
        "--background:{background}; --text:{text}; --muted:{muted}; --panel:{panel}; --line:{line}; \
         --field:{field}; --accent:{accent}; --on-accent:{on_accent}; --link:{link}; \
         --selected:{selected}; --hover:{hover};"
    )
}

struct Group {
    section: Section,
    id: &'static str,
    title: &'static str,
    description: &'static str,
    keywords: &'static str,
    body: String,
}

impl Group {
    // Filter only in the preferences view. Setup needs every control so that
    // switching presets can enable a module partway through the wizard.
    fn enabled(&self, settings: &Settings) -> bool {
        match self.id {
            "ai_sidebar" => settings.ai_sidebar,
            id => settings
                .modules
                .entries()
                .any(|(name, _, on)| name == id && on),
        }
    }
}

fn choices(
    options: impl IntoIterator<Item = (impl std::fmt::Display, impl std::fmt::Display, bool)>,
) -> String {
    let mut html = String::new();
    for (value, label, selected) in options {
        let selected = if selected { " selected" } else { "" };
        let _ = write!(
            html,
            "<option value=\"{value}\"{selected}>{label}</option>\n"
        );
    }
    html
}

fn select(name: &str, label: &str, options: &str) -> String {
    format!(
        r#"<div class="field"><label for="{name}">{label}</label><select id="{name}" name="{name}">{options}</select></div>"#
    )
}

fn tab_width_input(
    name: &str,
    label: &str,
    width: u16,
    limits: std::ops::RangeInclusive<u16>,
) -> String {
    format!(
        r#"<div class="field"><label for="{name}">{label}</label><input type="number" id="{name}" name="{name}" min="{}" max="{}" value="{width}" required></div>"#,
        limits.start(),
        limits.end(),
    )
}

fn input(name: &str, label: &str, value: &str, placeholder: &str, limit: u16) -> String {
    let value = escape_markup(value);
    let placeholder = escape_markup(placeholder);
    format!(
        r#"<div class="field"><label for="{name}">{label}</label>
<input type="text" id="{name}" name="{name}" value="{value}" maxlength="{limit}" placeholder="{placeholder}"></div>"#
    )
}

use crate::browser::settings::SinglePageLinks;
fn links_field(settings: &Settings) -> String {
    select(
        "single_page_links",
        crate::ui!("単一ページでのリンク先", "Links in single-page mode"),
        &choices([
            (
                "current",
                crate::ui!("現在のページで開く", "Open in the current page"),
                settings.single_page_links == SinglePageLinks::Current,
            ),
            (
                "window",
                crate::ui!("別ウィンドウで開く", "Open in a new window"),
                settings.single_page_links == SinglePageLinks::Window,
            ),
            (
                "block",
                crate::ui!("開かない", "Do not open"),
                settings.single_page_links == SinglePageLinks::Block,
            ),
        ]),
    )
}

fn discard_field(settings: &Settings) -> String {
    select(
        "discard_after_minutes",
        crate::ui!("背景タブを休止するまで", "Suspend background tabs after"),
        &choices(
            [
                (0, crate::ui!("無効", "Off")),
                (5, crate::ui!("5 分", "5 minutes")),
                (15, crate::ui!("15 分", "15 minutes")),
                (30, crate::ui!("30 分", "30 minutes")),
                (60, crate::ui!("60 分", "60 minutes")),
            ]
            .map(|(minutes, label)| (minutes, label, settings.discard_after_minutes == minutes)),
        ),
    )
}

fn prewarm_field(settings: &Settings) -> String {
    select(
        "prewarm_tabs",
        crate::ui!(
            "新規タブ用プロセスの事前起動",
            "Preload a process for new tabs"
        ),
        &choices([
            ("0", crate::ui!("無効", "Off"), !settings.prewarm_tabs),
            ("1", crate::ui!("有効", "On"), settings.prewarm_tabs),
        ]),
    )
}

fn acceleration_field(settings: &Settings) -> String {
    select(
        "video_acceleration",
        crate::ui!(
            "動画のハードウェアアクセラレーション",
            "Hardware video acceleration"
        ),
        &choices([
            ("1", crate::ui!("有効", "On"), settings.video_acceleration),
            ("0", crate::ui!("無効", "Off"), !settings.video_acceleration),
        ]),
    )
}

fn groups(settings: &Settings, draft_search_url: Option<&str>, terms: &[String]) -> Vec<Group> {
    use Section::*;
    let source = settings.ui_font.key();
    let font = select(
        "ui_font",
        crate::ui!("UI フォント", "Interface font"),
        &choices([
            (
                "noto",
                crate::ui!("Noto Sans JP（既定）", "Noto Sans JP (default)"),
                source == "noto",
            ),
            ("biz", "BIZ UDPGothic", source == "biz"),
            ("line", "LINE Seed JP", source == "line"),
            (
                "system",
                crate::ui!("OS の標準フォント", "System font"),
                source == "system",
            ),
            (
                "local",
                crate::ui!("端末のフォントから選ぶ", "Choose a local font"),
                source == "local",
            ),
            (
                "google",
                crate::ui!("Google Fonts から取得", "Get a font from Google Fonts"),
                source == "google",
            ),
        ]),
    );
    let family = input(
        "ui_font_family",
        crate::ui!("フォント名", "Font name"),
        &settings.ui_font.family,
        crate::ui!("書体名を入力して検索", "Type to find a font"),
        96,
    );
    let theme = select(
        "theme",
        crate::ui!("配色モード", "Color mode"),
        &choices([
            (
                "light",
                crate::ui!("ライト", "Light"),
                settings.theme == Theme::Light,
            ),
            (
                "dark",
                crate::ui!("ダーク", "Dark"),
                settings.theme == Theme::Dark,
            ),
        ]),
    );
    let style = select(
        "appearance_style",
        crate::ui!("外観スタイル", "Appearance style"),
        &choices([
            (
                "modern",
                crate::ui!("標準", "Default"),
                settings.appearance_style == AppearanceStyle::Modern,
            ),
            (
                "classic",
                crate::ui!("従来", "Classic"),
                settings.appearance_style == AppearanceStyle::Classic,
            ),
        ]),
    );
    let address = select(
        "show_full_url",
        crate::ui!("URL の表示範囲", "Address display"),
        &choices([
            (
                "0",
                crate::ui!("ホスト名のみ", "Host only"),
                !settings.show_full_url,
            ),
            (
                "1",
                crate::ui!("常に URL 全体", "Always show full URL"),
                settings.show_full_url,
            ),
        ]),
    );
    let zoom = select(
        "zoom",
        crate::ui!("既定のズーム", "Default zoom"),
        &choices(
            ZOOM_STEPS
                .into_iter()
                .map(|step| (step, format!("{step}%"), step == settings.zoom)),
        ),
    );
    let links = links_field(settings);
    let tabs = select(
        "tab_bar_position",
        crate::ui!("タブバーの位置", "Tab bar position"),
        &choices(
            TabBarPosition::options()
                .iter()
                .map(|&(position, key, label)| (key, label, settings.tab_bar_position == position)),
        ),
    );
    let horizontal_width = tab_width_input(
        "horizontal_tab_width",
        crate::ui!("横置きのタブ幅 (px)", "Horizontal tab width (px)"),
        settings.horizontal_tab_width,
        HORIZONTAL_TAB_WIDTHS,
    );
    let vertical_width = tab_width_input(
        "vertical_tab_width",
        crate::ui!("縦置きのタブバーの幅 (px)", "Vertical tab bar width (px)"),
        settings.vertical_tab_width,
        VERTICAL_TAB_WIDTHS,
    );
    let bookmark_bar = select(
        "bookmarks_bar",
        crate::ui!("表示する場所", "Show on"),
        &choices(
            BookmarksBar::options()
                .iter()
                .map(|&(mode, key, label)| (key, label, settings.bookmarks_bar == mode)),
        ),
    );
    let bookmark_density = select(
        "bookmark_bar_compact",
        crate::ui!("表示密度", "Density"),
        &choices([
            (
                "0",
                crate::ui!("標準", "Default"),
                !settings.bookmark_bar_compact,
            ),
            (
                "1",
                crate::ui!("コンパクト", "Compact"),
                settings.bookmark_bar_compact,
            ),
        ]),
    );
    let bookmark_width = select(
        "bookmark_label_width",
        crate::ui!("タイトルの幅", "Title width"),
        &choices([
            (
                "16",
                crate::ui!("短め", "Short"),
                settings.bookmark_label_width == 16,
            ),
            (
                "24",
                crate::ui!("標準", "Default"),
                settings.bookmark_label_width == 24,
            ),
            (
                "36",
                crate::ui!("長め", "Long"),
                settings.bookmark_label_width == 36,
            ),
        ]),
    );
    let discard = discard_field(settings);
    let limit = select(
        "tab_limit",
        crate::ui!("タブ数の上限", "Tab limit"),
        &choices([12, 32, 64, 128, 256].map(|limit| (limit, limit, settings.tab_limit == limit))),
    );
    let prewarm = prewarm_field(settings);
    let acceleration = acceleration_field(settings);
    let https = select(
        "https_only",
        crate::ui!(
            "暗号化された接続を使う（HTTPS）",
            "Use encrypted connections (HTTPS)"
        ),
        &choices([
            ("0", crate::ui!("無効", "Off"), !settings.https_only),
            ("1", crate::ui!("有効", "On"), settings.https_only),
        ]),
    );
    let embeds = select(
        "social_embeds",
        crate::ui!("外部 SNS からの埋め込み", "Embedded social posts"),
        &choices([
            (
                "0",
                crate::ui!("許可しない", "Block"),
                !settings.social_embeds,
            ),
            ("1", crate::ui!("許可する", "Allow"), settings.social_embeds),
        ]),
    );
    use crate::browser::settings::UiLanguage;
    let interface = select(
        "ui_language",
        crate::ui!("表示言語 / Language", "Language"),
        &choices([
            (
                "system",
                crate::ui!("端末に従う", "Use device language"),
                settings.ui_language == UiLanguage::System,
            ),
            ("ja", "日本語", settings.ui_language == UiLanguage::Ja),
            ("en", "English", settings.ui_language == UiLanguage::En),
        ]),
    );
    let language = input(
        "language",
        crate::ui!("サイトに提示する言語", "Language reported to websites"),
        settings.language.as_deref().unwrap_or(""),
        &settings.preferred_language(),
        128,
    );
    let zone = input(
        "time_zone",
        crate::ui!("タイムゾーン", "Time zone"),
        settings.time_zone.as_deref().unwrap_or(""),
        "Asia/Tokyo",
        128,
    );
    let platform = select(
        "platform",
        crate::ui!("サイトに提示する端末", "Device reported to websites"),
        &choices(
            Platform::options()
                .iter()
                .map(|&(platform, value, label)| (value, label, settings.platform == platform)),
        ),
    );
    let engine = select(
        "search_engine",
        crate::ui!("既定の検索エンジン", "Default search engine"),
        &choices(
            SearchEngine::options()
                .iter()
                .map(|&(engine, value, label)| (value, label, settings.search_engine == engine)),
        ),
    );
    let method = select(
        "hesearch_method",
        crate::ui!("HeSearch の検索方式", "HeSearch method"),
        &choices([
            (
                "get",
                crate::ui!("GET（公式の検索結果ページ）", "GET (official results page)"),
                !settings.hesearch_post,
            ),
            (
                "post",
                crate::ui!(
                    "POST（検索語を URL に含めない）",
                    "POST (keep search terms out of the URL)"
                ),
                settings.hesearch_post,
            ),
        ]),
    );
    let custom = input(
        "custom_search_url",
        crate::ui!("カスタム検索 URL", "Custom search URL"),
        draft_search_url
            .or(settings.custom_search_url.as_deref())
            .unwrap_or(""),
        "https://example.com/search?q=%s",
        4096,
    );
    let ai = select(
        "ai_sidebar",
        crate::ui!("アシスト", "Assistant"),
        &choices([
            ("0", crate::ui!("使わない", "Off"), !settings.ai_sidebar),
            ("1", "AI", settings.ai_sidebar && !settings.local_assist),
            (
                "2",
                crate::ui!("簡易アシスト（端末内）", "Simple Assist (on device)"),
                settings.ai_sidebar && settings.local_assist,
            ),
        ]),
    );
    let character = select(
        "assistant_character",
        crate::ui!("サイドバーの表示", "Sidebar appearance"),
        &choices([
            (
                "1",
                crate::ui!("キャラあり", "Show avatar"),
                settings.assistant_character,
            ),
            (
                "0",
                crate::ui!("アバターなし", "Hide avatar"),
                !settings.assistant_character,
            ),
        ]),
    );
    let send_key = select(
        "assistant_ctrl_enter",
        crate::ui!("アシストの送信キー", "Send shortcut"),
        &choices([
            (
                "0",
                crate::ui!(
                    "Enter で送信、Shift+Enter で改行",
                    "Enter to send, Shift+Enter for a new line"
                ),
                !settings.assistant_ctrl_enter,
            ),
            (
                "1",
                crate::ui!(
                    "Ctrl+Enter で送信、Enter で改行",
                    "Ctrl+Enter to send, Enter for a new line"
                ),
                settings.assistant_ctrl_enter,
            ),
        ]),
    );
    let ai = format!("{ai}{send_key}");
    let guide_mode = select(
        "setup_character",
        crate::ui!("セットアップ", "Setup"),
        &choices([
            (
                "1",
                crate::ui!("キャラと一緒に", "With a guide"),
                settings.setup_character,
            ),
            (
                "0",
                crate::ui!("シンプル", "Simple"),
                !settings.setup_character,
            ),
        ]),
    );
    let avatar = select(
        "assistant_avatar",
        crate::ui!("キャラクター", "Guide"),
        &choices([
            (
                "0",
                crate::ui!("シマエナガ", "Long-tailed tit"),
                settings.assistant_avatar == 0,
            ),
            (
                "1",
                crate::ui!("キツネ", "Fox"),
                settings.assistant_avatar == 1,
            ),
            (
                "2",
                crate::ui!("アザラシ", "Seal"),
                settings.assistant_avatar == 2,
            ),
        ]),
    );
    let nickname = input(
        "assistant_name",
        crate::ui!("名前", "Name"),
        &settings.assistant_name,
        crate::ui!("ソラ", "Sora"),
        16,
    );

    let mut module_fields = String::new();
    if !terms.is_empty() {
        for (name, label, _) in settings.modules.entries() {
            let text = label.to_lowercase();
            if !terms.iter().all(|term| text.contains(term)) {
                continue;
            }
            let _ = write!(
                module_fields,
                r#"<a class="module-result" href="hayate:modules#about-{name}">{label}</a> "#
            );
        }
    }
    vec![
        Group { section: Modules, id: "modules", title: crate::ui!("モジュール", "Modules"), description: crate::ui!("機能ごとの詳細とシステム要件を確認できます。", "Check feature details and system requirements."), keywords: crate::ui!("モジュール 最小 標準", "modules minimal default"), body: module_fields },
        Group { section: Appearance, id: "theme", title: crate::ui!("カラーテーマ", "Color theme"), description: crate::ui!("ツールバー、タブ、設定ページの配色を切り替えます。", "Change the colors of the toolbar, tabs and settings."), keywords: crate::ui!("ライト ダーク 従来 旧テーマ classic 明るい 暗い コントラスト theme dark light", "classic contrast theme dark light"), body: format!("{theme}{style}") },
        Group { section: Appearance, id: "ui-font", title: crate::ui!("ブラウザーの文字", "Browser font"), description: crate::ui!("タブ、メニュー、設定画面などに使うフォントです。ウェブサイトの書体は変更しません。", "Change the font for tabs, menus and settings. Website fonts stay the same."), keywords: crate::ui!("フォント ゴシック 書体 日本語 OS Google Fonts", "font typeface OS Google Fonts"), body: crate::ui_format!(r#"{font}<div id="font-picker">{family}<div id="font-options"></div><p class="note" id="font-note"></p></div><p class="font-preview" id="font-preview">表示サンプル　あいうえお 漢字 Aa 123</p>"#, r#"{font}<div id="font-picker">{family}<div id="font-options"></div><p class="note" id="font-note"></p></div><p class="font-preview" id="font-preview">Sample text Aa Bb Cc 123</p>"#) },
        Group { section: Appearance, id: "address", title: crate::ui!("アドレスバーの表示", "Address bar"), description: crate::ui!("通常時の URL 欄に表示する範囲を選びます。入力時は URL 全体が表示されます。", "Choose how much of the URL you see. Editing always shows the full address."), keywords: crate::ui!("URL ホスト名 アドレスバー フル表示", "URL host address bar full"), body: address },
        Group { section: Appearance, id: "zoom", title: crate::ui!("既定のズーム", "Default zoom"), description: crate::ui!("新しく開くタブの表示倍率です。", "Set the zoom level for new tabs."), keywords: crate::ui!("拡大 縮小 文字 サイズ zoom", "zoom in out size text"), body: zoom },
        Group { section: Browser, id: "new-links", title: crate::ui!("新規タブを指定したリンク", "Links that open a new tab"), description: crate::ui!("タブがオンなら新規タブで開きます。オフのときだけ次の設定を使います。別ウィンドウを選ぶ場合は「追加ウィンドウ」もオンにしてください。", "With tabs enabled, links open in a new tab. Otherwise this setting applies. To open another window, enable Additional windows too."), keywords: "target _blank href", body: links },
        Group { section: ModuleSettings, id: "module_tabs", title: crate::ui!("タブバーと複数タブ", "Tab bar and multiple tabs"), description: crate::ui!("上に横並び、左または右に縦並びで表示します。横置きと縦置きの幅は別々に調整できます。", "Show tabs across the top or down either side. Adjust horizontal and vertical widths separately."), keywords: crate::ui!("タブの幅 横幅 縦タブ サイズ vertical tab width メモリ 休止 事前起動 discard memory prewarm", "size vertical tab width memory suspend discard prewarm"), body: format!("{tabs}{horizontal_width}{vertical_width}{limit}{discard}{prewarm}") },
        Group { section: ModuleSettings, id: "module_bookmarks", title: crate::ui!("ブックマークバー", "Bookmarks bar"), description: crate::ui!("表示する場所、項目間の余白、タイトルの幅を調整します。", "Choose where bookmarks appear and adjust spacing and title width."), keywords: crate::ui!("お気に入り 表示密度 コンパクト タイトル幅 bookmark", "favorites density compact title width bookmark"), body: format!("{bookmark_bar}{bookmark_density}{bookmark_width}") },
        Group { section: Privacy, id: "secure", title: crate::ui!("安全な接続と埋め込み", "Secure connections and embeds"), description: crate::ui!("通信を暗号化する設定と、外部 SNS の投稿をページに表示する設定です。", "Control encryption and whether pages can embed social posts."), keywords: crate::ui!("https http ssl 暗号化 外部SNS social embeds がいぶ", "https http ssl encryption social embeds"), body: format!("{https}{embeds}") },
        Group { section: Privacy, id: "data", title: crate::ui!("閲覧データ", "Browsing data"), description: crate::ui!("履歴、Cookie、キャッシュなどから消去する項目を選びます。", "Choose which history, cookies, cache and other data to clear."), keywords: crate::ui!("削除 消去 履歴 Cookie キャッシュ データ ストレージ clear", "delete remove history cookies cache data storage clear"), body: crate::ui!(r#"<a class="action" href="hayate:settings?clear_data=1">閲覧データを消去…</a>"#, r#"<a class="action" href="hayate:settings?clear_data=1">Clear browsing data…</a>"#).into() },
        Group { section: Language, id: "interface", title: crate::ui!("表示言語", "Interface language"), description: crate::ui!("開いているすべてのウィンドウに反映するには、Hayate を再起動してください。サイトに提示する言語は変わりません。", "Restart Hayate to update all open windows. This does not change the language reported to websites."), keywords: "English 日本語 language", body: interface },
        Group { section: Language, id: "locale", title: crate::ui!("言語と端末情報", "Language and device information"), description: crate::ui!("空欄ではシステム既定を使います。保存後にサイトを再読み込みすると反映されます。", "Leave fields blank for system defaults. Reload sites after saving to apply changes."), keywords: crate::ui!("タイムゾーン 地域 サイトに提示する端末 UA ユーザーエージェント language locale time zone platform", "region UA user agent language locale time zone platform"), body: format!("{language}{zone}{platform}") },
        Group { section: Search, id: "engine", title: crate::ui!("既定の検索エンジン", "Default search engine"), description: crate::ui!("ブラウザーの検索に使うサービスを選びます。", "Choose a service for web searches."), keywords: crate::ui!("DuckDuckGo Google Bing HeSearch POST GET カスタム 検索 URL search engine", "DuckDuckGo Google Bing HeSearch POST GET custom URL search engine"), body: crate::ui_format!(r#"{engine}{method}{custom}<p class="note">「カスタム」では HTTP または HTTPS の検索結果 URL を入力し、クエリーの値の検索語句を <code>%s</code> に置き換えてください。<code>%s</code> は1つだけ指定できます。例は入力欄に表示しています。空欄で保存すると DuckDuckGo に戻ります。</p>"#, r#"{engine}{method}{custom}<p class="note">For a custom engine, enter an HTTP or HTTPS results URL and replace the search term in the query value with <code>%s</code> .<code>%s</code>  must appear exactly once. See the example in the field. Leave blank to use DuckDuckGo.</p>"#) },
        Group { section: ModuleSettings, id: "module_video", title: crate::ui!("動画再生", "Video playback"), description: crate::ui!("対応する GPU で動画をデコードします。利用できない場合は CPU で再生します。再生中の動画は現在の位置から再開します。", "Decode video with a supported GPU or fall back to the CPU. Playback resumes at the current position."), keywords: crate::ui!("ハードウェアアクセラレーション GPU 動画 再生支援 VA-API DXVA video hardware acceleration", "GPU VA-API DXVA playback video hardware acceleration"), body: acceleration },
        Group {
            section: Games,
            id: "flight",
            title: "Hayate Flight",
            description: crate::ui!("紙飛行機で雷雲をかわし、金色のリングをくぐろう。", "Fly through golden rings and dodge storm clouds."),
            keywords: "ゲーム オフライン 紙飛行機 game offline",
            body: crate::ui!(r#"<a class="action" href="hayate:flight">プレイする</a>"#, r#"<a class="action" href="hayate:flight">Play</a>"#).into(),
        },
        Group { section: Browser, id: "setup", title: crate::ui!("セットアップ", "Setup"), description: crate::ui!("保存済みの設定を使って、外観・タブ・検索をまとめて調整します。", "Run setup with your saved preferences to adjust appearance, tabs and search."), keywords: crate::ui!("初回 ウィザード onboarding setup", "first run wizard onboarding setup"), body: crate::ui_format!(r#"{guide_mode}<a class="action" href="hayate:settings?setup=1">セットアップを開く</a>"#, r#"{guide_mode}<a class="action" href="hayate:settings?setup=1">Open setup</a>"#) },
        Group { section: ModuleSettings, id: "ai_sidebar", title: crate::ui!("アシスタント", "Assistant"), description: crate::ui!("簡易アシストは端末内で指示を解析。AI 接続は不要です。", "Simple Assist processes commands on this device without an AI connection."), keywords: crate::ui!("AI chatgpt sidebar サイドパネル ローカル アバター キャラ オフライン", "AI chatgpt sidebar local offline avatar character"), body: ai },
        Group { section: ModuleSettings, id: "module_character",title:crate::ui!("案内キャラクター", "Guide character"),description:crate::ui!("キャラクターの見た目や名前、サイドバーでの表示を選びます。", "Choose a guide, name it and control its visibility in the sidebar."),keywords:crate::ui!("キャラ アバター 名前", "character avatar name"),body:format!("{character}{avatar}{nickname}") },
        Group { section: ModuleSettings, id: "module_extensions", title: crate::ui!("拡張機能", "Extensions"), description: crate::ui!("インストール済みの拡張機能を管理します。", "Manage installed extensions."), keywords: crate::ui!("アドオン プラグイン extensions addons", "plugins extensions add-ons addons"), body: crate::ui!(r#"<a class="action" href="hayate:extensions">拡張機能を管理</a>"#, r#"<a class="action" href="hayate:extensions">Manage extensions</a>"#).into() },
        Group { section: Browser, id: "reset", title: crate::ui!("設定の初期化", "Reset settings"), description: crate::ui!("このブラウザーの設定を既定値に戻します。", "Restore browser settings to their defaults."), keywords: crate::ui!("リセット 初期化 既定値 設定 復元 reset", "reset defaults restore preferences"), body: crate::ui!(r#"<a class="action" href="hayate:settings?section=browser&amp;confirm_reset=1">設定を初期化…</a>"#, r#"<a class="action" href="hayate:settings?section=browser&amp;confirm_reset=1">Reset settings…</a>"#).into() },
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::{browser::Network, js::Value};

    #[test]
    fn module_preferences_follow_enabled_features() {
        let view = SettingsView::from_url(&Url::parse("hayate:settings?section=tabs").unwrap());
        let mut settings = Settings::default();
        settings.apply_module_preset("minimal");
        let empty = view.html(&settings);
        assert!(empty.contains("設定できるモジュールがありません"));
        assert!(!empty.contains("id=\"tab_bar_position\""));
        settings.modules.tabs = true;
        settings.tab_bar_position = TabBarPosition::Left;
        let html = view.html(&settings);
        assert!(html.contains("<h2>モジュール設定</h2>"));
        assert!(html.contains("value=\"left\" selected"));
        assert!(html.contains("hayate:modules#about-module_tabs"));
        assert!(!html.contains("id=\"video_acceleration\""));
        settings.modules.video = true;
        assert!(view.html(&settings).contains("id=\"video_acceleration\""));
    }

    #[test]
    fn auto_save_preserves_other_fields_and_restores_sets() {
        const CHILD: &str = "HAYATE_TEST_AUTO_SAVE";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            assert!(std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","browser::internal::settings::tests::auto_save_preserves_other_fields_and_restores_sets"])
                .env(CHILD,"1").env_remove("KAZE_PRIVATE").env_remove("KAZE_PROFILE")
                .env("XDG_DATA_HOME",profile.path()).env("LOCALAPPDATA",profile.path())
                .status().unwrap().success());
            return;
        }
        let network = Network::default().with_interactive_loading();
        let mut page = network
            .load(
                Url::parse("hayate:settings?section=modules").unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
        let mut settings = Settings::load();
        settings.zoom = 125;
        settings.try_save().unwrap();
        let original = settings.module_selection();
        let choose = |page: &mut crate::browser::Page, id: &str, value: &str| {
            let select = page.document().element_by_id(id).unwrap();
            let option = crate::html::forms::select_options(page.document(), select)
                .into_iter()
                .find(|node| page.document().node(*node).attribute("value") == Some(value))
                .unwrap();
            page.scripts().choose_option(select, option).unwrap();
            assert!(page.settings_changed());
            page.autosave_settings();
            assert!(!page.settings_changed(), "{:?}", page.scripts().errors());
        };
        let mut prefs = network
            .load(
                Url::parse("hayate:settings?section=tabs").unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
        let mut language = network
            .load(
                Url::parse("hayate:settings?section=language").unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
        choose(&mut language, "ui_language", "en");
        let en = Settings::load();
        assert!(crate::ui::english());
        network.sync_preferences(Some(&mut language), &std::sync::Arc::new(en.clone()));
        for (url, expected) in [
            ("hayate:settings?section=language", "Interface language"),
            ("hayate:settings?setup=1", "Welcome to <span>Hayate</span>"),
            ("hayate:settings?section=browser", "Open setup"),
        ] {
            let html = SettingsView::from_url(&Url::parse(url).unwrap()).html(&en);
            assert!(html.contains(expected), "{url}");
            assert!(html.contains(r#"lang="en""#));
            assert!(!html.contains("端末に従う"));
        }
        let store = module_store(&en, None);
        assert!(store.contains("Module Store") && !store.contains("すべての機能"));
        choose(&mut language, "ui_language", "ja");
        assert!(!crate::ui::english());
        assert_eq!(Settings::load().zoom, 125);
        choose(&mut prefs, "tab_bar_position", "left");
        assert_eq!(Settings::load().tab_bar_position, TabBarPosition::Left);
        choose(&mut page, "sets", "minimal");
        assert!(!Settings::load().modules.video);
        network.sync_preferences(Some(&mut prefs), &std::sync::Arc::new(Settings::load()));
        assert!(prefs.document().element_by_id("tab_bar_position").is_none());
        choose(&mut page, "sets", "previous");
        assert_eq!(Settings::load().module_selection(), original);
        network.sync_preferences(Some(&mut prefs), &std::sync::Arc::new(Settings::load()));
        assert!(prefs.document().element_by_id("tab_bar_position").is_some());
        assert_eq!(Settings::load().tab_bar_position, TabBarPosition::Left);
        choose(
            &mut page,
            "module_video",
            if settings.modules.video { "0" } else { "1" },
        );
        assert_ne!(Settings::load().modules.video, settings.modules.video);
        assert_eq!(Settings::load().zoom, 125);
        assert!(Settings::save_edit("horizontal_tab_width=2").is_err());
        assert!(Settings::save_edit("reset=1").is_err());

        // Keep the process-wide media preference isolated in this child.
        let mut site = crate::browser::Page::internal(
            Url::parse("https://example.org/").unwrap(),
            "<style>html {background:white} @media (prefers-color-scheme: dark) { html {background:black} }</style><body>Test</body>".into(),
        );
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let mut background = |theme| {
            settings.theme = theme;
            network.sync_preferences(Some(&mut site), &std::sync::Arc::new(settings.clone()));
            site.layout(crate::css::Viewport::default(), &mut measure)
                .background
        };
        assert_ne!(background(Theme::Light), background(Theme::Dark));
    }

    #[test]
    fn setup_previews_each_step_then_saves_on_completion() {
        const CHILD: &str = "HAYATE_TEST_SETUP_APPEARANCE";
        if std::env::var_os(CHILD).is_none() {
            for lang in ["ja", "en"] {
                let profile = tempfile::tempdir().unwrap();
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "browser::internal::settings::tests::setup_previews_each_step_then_saves_on_completion",
                ])
                .env(CHILD, lang)
                .env_remove("KAZE_PRIVATE")
                .env("XDG_DATA_HOME", profile.path())
                .env("LOCALAPPDATA", profile.path())
                .status()
                .unwrap();
                assert!(status.success());
            }
            return;
        }

        let network = Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let url = Url::parse("hayate:settings?setup=1").unwrap();
        let initial = network.load(url, &cancel).unwrap();
        let language = std::env::var(CHILD).unwrap();
        let link = initial
            .document()
            .walk(crate::html::Document::ROOT)
            .find(|(_, node)| {
                node.attribute("href")
                    .is_some_and(|h| h.ends_with(&format!("ui_language={language}")))
            })
            .map(|(id, _)| initial.link(id).unwrap())
            .unwrap();
        let mut page = network.navigate_from(link, initial.url(), &cancel).unwrap();
        assert_eq!(crate::ui::english(), language == "en");
        assert!(!Settings::load().setup_complete);
        assert_eq!(Settings::load().assistant_name, crate::ui!("ソラ", "Sora"));
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
        assert!(!page.has_pending_images());
        assert!(!page.settings_changed());
        let logos: Vec<_> = page
            .document()
            .walk(crate::html::Document::ROOT)
            .filter(|(_, node)| node.attribute("data-art") == Some("logo"))
            .map(|(id, _)| &page.resources().images[&id])
            .collect();
        assert!(logos.len() >= 2);
        assert!(std::sync::Arc::ptr_eq(logos[0], logos[1]));
        page.scripts()
            .evaluate(
                r#"
            for (const id of ['touch','touch-b','touch-c','flight','glow']) {
                if (!(hayateSounds[id].byteLength > 44)) throw new Error('missing audio '+id);
            }
        "#,
            )
            .unwrap();
        // Drive the real controls. Split at the asynchronous font check.
        let result = page.scripts().evaluate(r#"
            root.classList.add('still');
            const pick=(k,v)=>$('[data-key="'+k+'"][data-value="'+v+'"]').click();
            const type=(id,value)=>{
             const node=$(id);
             node.value=value;
             node.dispatchEvent(new Event('input',{bubbles:true}));
            };
            const onward=n=>{ if(step!==n)throw new Error('expected '+n+', got '+step); $('#next').click(); };
            $('#start').click();
            $('#alone').click();
            if (step!==2 || $('h2 img') || prefs.setup_character) throw new Error('plain');
            $('#back').click();
            pick('assistant_avatar',1);
            type('#name','ユキ');
            onward(1);
            pick('theme','dark');
            pick('appearance_style','classic');
            onward(2);
            pick('font','biz');
            if(!$('#sample').style.fontFamily.includes('BIZ UDPGothic'))throw new Error('font');
            $('#next').click();
        "#).unwrap();
        assert_eq!(result, Value::Undefined);
        network.refresh_assets(&mut page, &cancel);
        assert!(
            page.document()
                .walk(crate::html::Document::ROOT)
                .any(|(id, node)| node.attribute("data-art") == Some("avatar-1")
                    && page.resources().images.contains_key(&id))
        );
        assert!(page.settings_changed());
        let result = page.scripts().evaluate(r#"
            pick('zoom',125);
            onward(4);
            pick('tab_bar_position','right');
            type('[data-number=horizontal_tab_width]','250');
            type('[data-number=vertical_tab_width]','300');
            if($('#window').style.getPropertyValue('--tab-width')!=='105px')throw new Error('tab width');
            onward(5);
            pick('show_full_url',true);
            if($('#address').textContent!=='https://example.org/guide/start')throw new Error('URL');
            onward(6);
            pick('bookmarks_bar','always');
            pick('bookmark_bar_compact',true);
            pick('bookmark_label_width',36);
            if($('#marks').hidden || !$('#marks').classList.contains('compact'))throw new Error('bookmarks');
            onward(7);
            type('#choice-search_engine','hesearch');
            pick('hesearch_post',true);
            if(!$('#request').textContent.startsWith('POST'))throw new Error('POST');
            type('#choice-search_engine','custom');
            type('#template','https://example.org/%s');
            onward(8);
            if(step!==8 || $('#feedback').hidden) throw new Error('invalid custom search');
            type('#template','https://example.org/search?q=%s');
            onward(8);
            pick('ai','local');
            pick('assistant_ctrl_enter',true);
            type('[data-number=assistant_width]','411');
            onward(9);
            pick('tab_limit',128);
            onward(10);
            pick('https_only',true);
            onward(11);
            type('#language','ja-jp');
            type('#time_zone','Asia/Tokyo');
            onward(12);
            pick('module_set','minimal');
            if(prefs.modules.tabs || prefs.ai_sidebar || prefs.prewarm_tabs)throw new Error('minimal');
            pick('module_set','full');
            if(!prefs.modules.split || !prefs.local_assist)throw new Error('full');
            pick('module_set','custom');
            onward(13);
            if(step!==14 || $('#review').children.length!==13)throw new Error('review '+step+' '+$('#feedback').textContent);
            $('#save').click();
            step
        "#).unwrap();
        assert_eq!(result, Value::Number(14.0));
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
        let settings = Settings::load();
        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(settings.appearance_style, AppearanceStyle::Modern);
        assert!(!settings.setup_complete);

        let submission = page
            .take_scripted_form_submission(&settings)
            .unwrap()
            .unwrap();
        let finished = network.submit(submission, &cancel).unwrap();
        let done = finished.document().element_by_id("done").unwrap();
        assert!(finished.document().node(done).attribute("hidden").is_none());
        assert_eq!(finished.url().query(), Some("setup=1"));
        let settings = Settings::load();
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.appearance_style, AppearanceStyle::Classic);
        assert!(settings.setup_complete);
        assert!(settings.ai_sidebar && settings.local_assist && settings.assistant_ctrl_enter);
        assert_eq!(settings.assistant_width, 411);
        assert!(settings.https_only && settings.show_full_url && settings.bookmark_bar_compact);
        assert_eq!(settings.tab_limit, 128);
        assert_eq!(settings.language.as_deref(), Some("ja-JP"));
        assert_eq!(settings.time_zone.as_deref(), Some("Asia/Tokyo"));
        assert_eq!(settings.assistant_avatar, 1);
        assert_eq!(settings.assistant_name, "ユキ");
        assert_eq!(crate::ui::english(), language == "en");
        assert_eq!(settings.zoom, 125);
        assert_eq!(settings.tab_bar_position, TabBarPosition::Right);
        assert_eq!(settings.horizontal_tab_width, 250);
        assert_eq!(settings.vertical_tab_width, 300);
        assert_eq!(settings.search_engine, SearchEngine::Custom);
        assert_eq!(
            settings.custom_search_url.as_deref(),
            Some("https://example.org/search?q=%s")
        );

        // Reopening the wizard starts from the saved profile. Skipping must
        // discard edits, including ones made before returning to the welcome.
        let mut reopened = network.load(finished.url().clone(), &cancel).unwrap();
        assert_eq!(
            reopened
                .scripts()
                .evaluate(
                    "prefs.theme==='dark' && prefs.assistant_width===411 && !$('#welcome').hidden"
                )
                .unwrap(),
            Value::Boolean(true)
        );
        reopened
            .scripts()
            .evaluate("prefs.theme='light';builtin.track()")
            .unwrap();
        let skip = reopened.document().element_by_id("skip").unwrap();
        let target = reopened.link(skip).unwrap();
        let skipped = network
            .navigate_from(target, reopened.url(), &cancel)
            .unwrap();
        assert_eq!(Settings::load().theme, Theme::Dark);
        let done = skipped.document().element_by_id("done").unwrap();
        assert!(skipped.document().node(done).attribute("hidden").is_none());
    }
}

#[test]
fn module_store_is_reachable_without_optional_modules() {
    let mut settings = Settings::default();
    settings.apply_query("preset=minimal");
    let html = module_store(&settings, None);
    assert!(html.contains("モジュールストア") && html.contains("value=\"standard\""));
    assert!(html.contains("value=\"previous\""));
    for (field, _, _) in settings.modules.entries() {
        assert_eq!(html.matches(&format!("name=\"{field}\"")).count(), 1);
    }
}
