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
    Browser,
}

impl Section {
    const ALL: [Self; 7] = [
        Self::Appearance,
        Self::Modules,
        Self::ModuleSettings,
        Self::Privacy,
        Self::Language,
        Self::Search,
        Self::Browser,
    ];

    fn details(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Appearance => (
                "appearance",
                "外観",
                "ブラウザーの配色や文字、ページの表示倍率を調整します。",
                include_str!("../../assets/material-symbols/settings.svg"),
            ),
            Self::Modules => (
                "modules",
                "モジュールストア",
                "同梱機能を選んで使えます。",
                include_str!("../../assets/material-symbols/extension.svg"),
            ),
            // Keep the former tab preferences URL for existing bookmarks.
            Self::ModuleSettings => (
                "tabs",
                "モジュール設定",
                "オンにした機能ごとに、表示や動作を調整できます。",
                include_str!("../../assets/material-symbols/tab.svg"),
            ),
            Self::Privacy => (
                "privacy",
                "プライバシーと接続",
                "安全な接続、外部サイトの埋め込み、閲覧データを管理します。",
                include_str!("../../assets/material-symbols/lock.svg"),
            ),
            Self::Language => (
                "language",
                "言語と地域",
                "ウェブサイトに伝える言語、タイムゾーン、端末情報を設定します。",
                include_str!("../../assets/material-symbols/language.svg"),
            ),
            Self::Search => (
                "search",
                "検索",
                "アドレスバーや新しいタブから検索するときに使うサービスを設定します。",
                include_str!("../../assets/material-symbols/search.svg"),
            ),
            Self::Browser => (
                "browser",
                "ブラウザー機能",
                "リンクの開き方、セットアップ、設定の初期化を管理します。",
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
            ("設定を初期化しますか？", "このプロファイルの配色、検索エンジン、タブなどの設定を既定値に戻します。ブックマークや閲覧履歴は保持します。".into())
        } else if searching {
            ("設定の検索結果", format!("「{query}」に一致する設定"))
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
                marker = r#"<a class="category-link" href="hayate:modules">モジュールストアを開く　›</a>"#.into();
            } else if group.section == Section::ModuleSettings && !searching {
                let _ = write!(
                    marker,
                    r#"<a class="category-link" href="hayate:modules#about-{}">ストアで見る　›</a>"#,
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
                let _ = write!(
                    cards,
                    r#"<section class="setting-card"><h3>その他の有効なモジュール</h3><p class="description">機能を選ぶと、設定またはストアの詳細を開きます。</p><div class="active-modules">{other}</div></section>"#
                );
            }
            if cards.is_empty() {
                cards.push_str(r#"<section class="setting-card"><h3>設定できるモジュールがありません</h3><p class="description">ストアで使いたい機能をオンにしてください。</p><a class="action" href="hayate:modules">モジュールストアを開く</a></section>"#);
            }
        }
        if cards.is_empty() {
            cards.push_str(r#"<section class="setting-card"><h3>一致する設定がありません</h3><p class="description">別の言葉で検索するか、カテゴリから設定を選んでください。</p><a class="action" href="hayate:settings">外観を表示</a></section>"#);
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
            cards = r#"<section class="setting-card reset-actions">
<a class="action" href="hayate:settings?section=browser">キャンセル</a>
<a class="action reset" href="hayate:settings?section=browser&amp;reset=1&amp;confirmed=1">設定を初期化する</a>
</section>"#.into();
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
            let script = include_str!("font-picker.js");
            let _ = write!(cards, "<script>({script})({local},{google})</script>");
        }
        let body_class = if settings.theme == Theme::Dark {
            "preferences night"
        } else {
            "preferences"
        };
        format!(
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
    format!(
        r#"<dialog id="settings-discard" aria-labelledby="settings-discard-title">
<h2 id="settings-discard-title">変更を破棄しますか？</h2>
<p>この画面で変更した設定はまだ保存されていません。</p>
<div class="reset-actions"><button type="button" id="settings-stay">編集を続ける</button>
<a class="action" id="settings-leave" href="hayate:settings">破棄して移動</a></div>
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
        "単一ページでのリンク先",
        &choices([
            (
                "current",
                "現在のページで開く",
                settings.single_page_links == SinglePageLinks::Current,
            ),
            (
                "window",
                "別ウィンドウで開く",
                settings.single_page_links == SinglePageLinks::Window,
            ),
            (
                "block",
                "開かない",
                settings.single_page_links == SinglePageLinks::Block,
            ),
        ]),
    )
}

fn discard_field(settings: &Settings) -> String {
    select(
        "discard_after_minutes",
        "背景タブを休止するまで",
        &choices(
            [
                (0, "無効"),
                (5, "5 分"),
                (15, "15 分"),
                (30, "30 分"),
                (60, "60 分"),
            ]
            .map(|(minutes, label)| (minutes, label, settings.discard_after_minutes == minutes)),
        ),
    )
}

fn prewarm_field(settings: &Settings) -> String {
    select(
        "prewarm_tabs",
        "新規タブ用プロセスの事前起動",
        &choices([
            ("0", "無効", !settings.prewarm_tabs),
            ("1", "有効", settings.prewarm_tabs),
        ]),
    )
}

fn acceleration_field(settings: &Settings) -> String {
    select(
        "video_acceleration",
        "動画のハードウェアアクセラレーション",
        &choices([
            ("1", "有効", settings.video_acceleration),
            ("0", "無効", !settings.video_acceleration),
        ]),
    )
}

fn groups(settings: &Settings, draft_search_url: Option<&str>, terms: &[String]) -> Vec<Group> {
    use Section::*;
    let source = settings.ui_font.key();
    let font = select(
        "ui_font",
        "UI フォント",
        &choices([
            ("noto", "Noto Sans JP（既定）", source == "noto"),
            ("biz", "BIZ UDPGothic", source == "biz"),
            ("line", "LINE Seed JP", source == "line"),
            ("system", "OS の標準フォント", source == "system"),
            ("local", "端末のフォントから選ぶ", source == "local"),
            ("google", "Google Fonts から取得", source == "google"),
        ]),
    );
    let family = input(
        "ui_font_family",
        "フォント名",
        &settings.ui_font.family,
        "書体名を入力して検索",
        96,
    );
    let theme = select(
        "theme",
        "配色モード",
        &choices([
            ("light", "ライト", settings.theme == Theme::Light),
            ("dark", "ダーク", settings.theme == Theme::Dark),
        ]),
    );
    let style = select(
        "appearance_style",
        "外観スタイル",
        &choices([
            (
                "modern",
                "標準",
                settings.appearance_style == AppearanceStyle::Modern,
            ),
            (
                "classic",
                "従来",
                settings.appearance_style == AppearanceStyle::Classic,
            ),
        ]),
    );
    let address = select(
        "show_full_url",
        "URL の表示範囲",
        &choices([
            ("0", "ホスト名のみ", !settings.show_full_url),
            ("1", "常に URL 全体", settings.show_full_url),
        ]),
    );
    let zoom = select(
        "zoom",
        "既定のズーム",
        &choices(
            ZOOM_STEPS
                .into_iter()
                .map(|step| (step, format!("{step}%"), step == settings.zoom)),
        ),
    );
    let links = links_field(settings);
    let tabs = select(
        "tab_bar_position",
        "タブバーの位置",
        &choices(
            TabBarPosition::OPTIONS
                .iter()
                .map(|&(position, key, label)| (key, label, settings.tab_bar_position == position)),
        ),
    );
    let horizontal_width = tab_width_input(
        "horizontal_tab_width",
        "横置きのタブ幅 (px)",
        settings.horizontal_tab_width,
        HORIZONTAL_TAB_WIDTHS,
    );
    let vertical_width = tab_width_input(
        "vertical_tab_width",
        "縦置きのタブバーの幅 (px)",
        settings.vertical_tab_width,
        VERTICAL_TAB_WIDTHS,
    );
    let bookmark_bar = select(
        "bookmarks_bar",
        "表示する場所",
        &choices(
            BookmarksBar::OPTIONS
                .iter()
                .map(|&(mode, key, label)| (key, label, settings.bookmarks_bar == mode)),
        ),
    );
    let bookmark_density = select(
        "bookmark_bar_compact",
        "表示密度",
        &choices([
            ("0", "標準", !settings.bookmark_bar_compact),
            ("1", "コンパクト", settings.bookmark_bar_compact),
        ]),
    );
    let bookmark_width = select(
        "bookmark_label_width",
        "タイトルの幅",
        &choices([
            ("16", "短め", settings.bookmark_label_width == 16),
            ("24", "標準", settings.bookmark_label_width == 24),
            ("36", "長め", settings.bookmark_label_width == 36),
        ]),
    );
    let discard = discard_field(settings);
    let limit = select(
        "tab_limit",
        "タブ数の上限",
        &choices([12, 32, 64, 128, 256].map(|limit| (limit, limit, settings.tab_limit == limit))),
    );
    let prewarm = prewarm_field(settings);
    let acceleration = acceleration_field(settings);
    let https = select(
        "https_only",
        "暗号化された接続を使う（HTTPS）",
        &choices([
            ("0", "無効", !settings.https_only),
            ("1", "有効", settings.https_only),
        ]),
    );
    let embeds = select(
        "social_embeds",
        "外部 SNS からの埋め込み",
        &choices([
            ("0", "許可しない", !settings.social_embeds),
            ("1", "許可する", settings.social_embeds),
        ]),
    );
    let language = input(
        "language",
        "サイトに提示する言語",
        settings.language.as_deref().unwrap_or(""),
        &settings.preferred_language(),
        128,
    );
    let zone = input(
        "time_zone",
        "タイムゾーン",
        settings.time_zone.as_deref().unwrap_or(""),
        "Asia/Tokyo",
        128,
    );
    let platform = select(
        "platform",
        "サイトに提示する端末",
        &choices(
            Platform::OPTIONS
                .iter()
                .map(|&(platform, value, label)| (value, label, settings.platform == platform)),
        ),
    );
    let engine = select(
        "search_engine",
        "既定の検索エンジン",
        &choices(
            SearchEngine::OPTIONS
                .iter()
                .map(|&(engine, value, label)| (value, label, settings.search_engine == engine)),
        ),
    );
    let method = select(
        "hesearch_method",
        "HeSearch の検索方式",
        &choices([
            (
                "get",
                "GET（公式の検索結果ページ）",
                !settings.hesearch_post,
            ),
            (
                "post",
                "POST（検索語を URL に含めない）",
                settings.hesearch_post,
            ),
        ]),
    );
    let custom = input(
        "custom_search_url",
        "カスタム検索 URL",
        draft_search_url
            .or(settings.custom_search_url.as_deref())
            .unwrap_or(""),
        "https://example.com/search?q=%s",
        4096,
    );
    let ai = select(
        "ai_sidebar",
        "アシスト",
        &choices([
            ("0", "使わない", !settings.ai_sidebar),
            ("1", "AI", settings.ai_sidebar && !settings.local_assist),
            (
                "2",
                "簡易アシスト（端末内）",
                settings.ai_sidebar && settings.local_assist,
            ),
        ]),
    );
    let character = select(
        "assistant_character",
        "サイドバーの表示",
        &choices([
            ("1", "キャラあり", settings.assistant_character),
            ("0", "アバターなし", !settings.assistant_character),
        ]),
    );
    let send_key = select(
        "assistant_ctrl_enter",
        "アシストの送信キー",
        &choices([
            (
                "0",
                "Enter で送信、Shift+Enter で改行",
                !settings.assistant_ctrl_enter,
            ),
            (
                "1",
                "Ctrl+Enter で送信、Enter で改行",
                settings.assistant_ctrl_enter,
            ),
        ]),
    );
    let ai = format!("{ai}{send_key}");
    let guide_mode = select(
        "setup_character",
        "セットアップ",
        &choices([
            ("1", "キャラと一緒に", settings.setup_character),
            ("0", "シンプル", !settings.setup_character),
        ]),
    );
    let avatar = select(
        "assistant_avatar",
        "キャラクター",
        &choices([
            ("0", "シマエナガ", settings.assistant_avatar == 0),
            ("1", "キツネ", settings.assistant_avatar == 1),
            ("2", "アザラシ", settings.assistant_avatar == 2),
        ]),
    );
    let nickname = input(
        "assistant_name",
        "名前",
        &settings.assistant_name,
        "ソラ",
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
        Group { section: Modules, id: "modules", title: "モジュール", description: "機能ごとの詳細とシステム要件を確認できます。", keywords: "モジュール 最小 標準", body: module_fields },
        Group { section: Appearance, id: "theme", title: "カラーテーマ", description: "ツールバー、タブ、設定ページの配色を切り替えます。", keywords: "ライト ダーク 従来 旧テーマ classic 明るい 暗い コントラスト theme dark light", body: format!("{theme}{style}") },
        Group { section: Appearance, id: "ui-font", title: "ブラウザーの文字", description: "タブ、メニュー、設定画面などに使うフォントです。ウェブサイトの書体は変更しません。", keywords: "フォント ゴシック 書体 日本語 OS Google Fonts", body: format!(r#"{font}<div id="font-picker">{family}<div id="font-options"></div><p class="note" id="font-note"></p></div><p class="font-preview" id="font-preview">表示サンプル　あいうえお 漢字 Aa 123</p>"#) },
        Group { section: Appearance, id: "address", title: "アドレスバーの表示", description: "通常時の URL 欄に表示する範囲を選びます。入力時は URL 全体が表示されます。", keywords: "URL ホスト名 アドレスバー フル表示", body: address },
        Group { section: Appearance, id: "zoom", title: "既定のズーム", description: "新しく開くタブの表示倍率です。", keywords: "拡大 縮小 文字 サイズ zoom", body: zoom },
        Group { section: Browser, id: "new-links", title: "新規タブを指定したリンク", description: "タブがオンなら新規タブで開きます。オフのときだけ次の設定を使います。別ウィンドウを選ぶ場合は「追加ウィンドウ」もオンにしてください。", keywords: "target _blank href", body: links },
        Group { section: ModuleSettings, id: "module_tabs", title: "タブバーと複数タブ", description: "上に横並び、左または右に縦並びで表示します。横置きと縦置きの幅は別々に調整できます。", keywords: "タブの幅 横幅 縦タブ サイズ vertical tab width メモリ 休止 事前起動 discard memory prewarm", body: format!("{tabs}{horizontal_width}{vertical_width}{limit}{discard}{prewarm}") },
        Group { section: ModuleSettings, id: "module_bookmarks", title: "ブックマークバー", description: "表示する場所、項目間の余白、タイトルの幅を調整します。", keywords: "お気に入り 表示密度 コンパクト タイトル幅 bookmark", body: format!("{bookmark_bar}{bookmark_density}{bookmark_width}") },
        Group { section: Privacy, id: "secure", title: "安全な接続と埋め込み", description: "通信を暗号化する設定と、外部 SNS の投稿をページに表示する設定です。", keywords: "https http ssl 暗号化 外部SNS social embeds がいぶ", body: format!("{https}{embeds}") },
        Group { section: Privacy, id: "data", title: "閲覧データ", description: "履歴、Cookie、キャッシュなどから消去する項目を選びます。", keywords: "削除 消去 履歴 Cookie キャッシュ データ ストレージ clear", body: r#"<a class="action" href="hayate:settings?clear_data=1">閲覧データを消去…</a>"#.into() },
        Group { section: Language, id: "locale", title: "言語と端末情報", description: "空欄ではシステム既定を使います。保存後にサイトを再読み込みすると反映されます。", keywords: "タイムゾーン 地域 サイトに提示する端末 UA ユーザーエージェント language locale time zone platform", body: format!("{language}{zone}{platform}") },
        Group { section: Search, id: "engine", title: "既定の検索エンジン", description: "ブラウザーの検索に使うサービスを選びます。", keywords: "DuckDuckGo Google Bing HeSearch POST GET カスタム 検索 URL search engine", body: format!(r#"{engine}{method}{custom}<p class="note">「カスタム」では HTTP または HTTPS の検索結果 URL を入力し、クエリーの値の検索語句を <code>%s</code> に置き換えてください。<code>%s</code> は1つだけ指定できます。例は入力欄に表示しています。空欄で保存すると DuckDuckGo に戻ります。</p>"#) },
        Group { section: ModuleSettings, id: "module_video", title: "動画再生", description: "対応する GPU で動画をデコードします。利用できない場合は CPU で再生します。再生中の動画は現在の位置から再開します。", keywords: "ハードウェアアクセラレーション GPU 動画 再生支援 VA-API DXVA video hardware acceleration", body: acceleration },
        Group { section: Browser, id: "setup", title: "セットアップ", description: "保存済みの設定を使って、外観・タブ・検索をまとめて調整します。", keywords: "初回 ウィザード onboarding setup", body: format!(r#"{guide_mode}<a class="action" href="hayate:settings?setup=1">セットアップを開く</a>"#) },
        Group { section: ModuleSettings, id: "ai_sidebar", title: "アシスタント", description: "簡易アシストは端末内で指示を解析。AI 接続は不要です。", keywords: "AI chatgpt sidebar サイドパネル ローカル アバター キャラ オフライン", body: ai },
        Group { section: ModuleSettings, id: "module_character",title:"案内キャラクター",description:"キャラクターの見た目や名前、サイドバーでの表示を選びます。",keywords:"キャラ アバター 名前",body:format!("{character}{avatar}{nickname}") },
        Group { section: ModuleSettings, id: "module_extensions", title: "拡張機能", description: "インストール済みの拡張機能を管理します。", keywords: "アドオン プラグイン extensions addons", body: r#"<a class="action" href="hayate:extensions">拡張機能を管理</a>"#.into() },
        Group { section: Browser, id: "reset", title: "設定の初期化", description: "このブラウザーの設定を既定値に戻します。", keywords: "リセット 初期化 既定値 設定 復元 reset", body: r#"<a class="action" href="hayate:settings?section=browser&amp;confirm_reset=1">設定を初期化…</a>"#.into() },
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
            let profile = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "browser::internal::settings::tests::setup_previews_each_step_then_saves_on_completion",
                ])
                .env(CHILD, "1")
                .env_remove("KAZE_PRIVATE")
                .env("XDG_DATA_HOME", profile.path())
                .env("LOCALAPPDATA", profile.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let network = Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let url = Url::parse("hayate:settings?setup=1").unwrap();
        let mut page = network.load(url, &cancel).unwrap();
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
