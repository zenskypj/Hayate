use super::{decorative_symbol, escape_markup, palette};
use crate::browser::settings::{
    AppearanceStyle, BookmarksBar, HORIZONTAL_TAB_WIDTHS, Platform, SearchEngine, Settings,
    TabBarPosition, Theme, VERTICAL_TAB_WIDTHS, ZOOM_STEPS,
};
use std::fmt::Write;
use url::Url;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Appearance,
    Tabs,
    Privacy,
    Language,
    Search,
    Browser,
}

impl Section {
    const ALL: [Self; 6] = [
        Self::Appearance,
        Self::Tabs,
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
            Self::Tabs => (
                "tabs",
                "タブとブックマーク",
                "タブやブックマークの表示場所と、バックグラウンドでの動作を設定します。",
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
                "AI サイドバー、拡張機能、保存した設定を管理します。",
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
                        .find(|section| section.key() == value)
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
        let colors = appearance_colors(settings.theme, settings.appearance_style);
        let preview = if self.setup && !self.setup_finished {
            setup_appearance_css()
        } else {
            String::new()
        };
        let mut nav = String::new();
        let searching = !self.search.is_empty();
        for section in Section::ALL {
            let (key, label, _, icon) = section.details();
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
        let (heading, summary) = if self.setup_finished {
            (
                "セットアップ完了",
                "設定からいつでもセットアップを開き直せます。".into(),
            )
        } else if self.setup {
            (
                "自分好みのブラウザにしよう",
                "項目を変えるとプレビューが更新されます。完了するとブラウザーに適用されます。"
                    .into(),
            )
        } else if self.confirm_reset {
            ("設定を初期化しますか？", "このプロファイルの配色、検索エンジン、タブなどの設定を既定値に戻します。ブックマークや閲覧履歴は保持します。".into())
        } else if searching {
            ("設定の検索結果", format!("「{query}」に一致する設定"))
        } else {
            (label, description.to_owned())
        };
        let groups = groups(
            self.draft.as_ref().unwrap_or(settings),
            self.draft_search_url.as_deref(),
        );
        let terms = self
            .search
            .split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let mut cards = String::new();
        let mut editable = false;
        for group in groups.iter().filter(|group| {
            if self.setup {
                return setup_step(group.id).is_some();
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
            if searching {
                let _ = write!(
                    marker,
                    r#"<a class="category-link" href="hayate:settings?section={}">{}</a>"#,
                    group.section.key(),
                    group.section.details().1
                );
            }
            if self.setup && group.id == "ai" {
                let _ = write!(
                    cards,
                    r#"<section data-setup-step="8" id="ai-intro"><p class="eyebrow">H A Y A T E　 A I</p>
                <h3 id="assist-title">アシスタント</h3>
                <div class="ai-example" id="assist-example">このページの要点を教えて　　↑</div>
                {}<p class="note" id="assist-note"></p></section>"#,
                    group.body
                );
                continue;
            }
            let step = if self.setup {
                format!(r#" data-setup-step="{}""#, setup_step(group.id).unwrap())
            } else {
                String::new()
            };
            let _ = write!(
                cards,
                r#"<section class="setting-card"{step} aria-labelledby="setting-group-{id}">{marker}
<h3 id="setting-group-{id}">{title}</h3><p class="description">{description}</p>{body}</section>"#,
                id = group.id,
                title = group.title,
                description = group.description,
                body = group.body,
            );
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
        if self.setup_finished {
            cards = r#"<div class="form-actions"><a class="action" href="hayate:home">始める</a><a class="action" href="hayate:settings">設定を開く</a></div>"#.into();
        } else if self.confirm_reset {
            cards = r#"<section class="setting-card reset-actions">
<a class="action" href="hayate:settings?section=browser">キャンセル</a>
<a class="action reset" href="hayate:settings?section=browser&amp;reset=1&amp;confirmed=1">設定を初期化する</a>
</section>"#.into();
        } else if editable {
            discard_prompt = format!(
                r#"<dialog id="settings-discard" aria-labelledby="settings-discard-title">
<h2 id="settings-discard-title">変更を破棄しますか？</h2>
<p>この画面で変更した設定はまだ保存されていません。</p>
<div class="reset-actions"><button type="button" id="settings-stay">編集を続ける</button>
<a class="action" id="settings-leave" href="hayate:settings">破棄して移動</a></div>
</dialog><script>{}</script>"#,
                include_str!("settings-navigation.js")
            );
            let guide = if self.setup {
                setup_guide(settings)
            } else {
                String::new()
            };
            let setup_fields = if self.setup {
                r#"<input type="hidden" name="setup" value="1"><input type="hidden" name="setup_done" value="1"><p id="setup-progress" role="status"></p>"#
            } else {
                ""
            };
            if self.setup {
                cards = format!(
                    r#"<div id="answer"><strong id="my-turn" aria-live="polite"></strong>{cards}</div>"#
                );
            }
            let actions = if self.setup {
                r#"<button type="button" id="setup-back" style="display:none">戻る</button><button type="button" id="setup-next" style="display:none">次へ</button><button type="submit" id="setup-save">設定を保存</button><a class="action" href="hayate:settings?setup=1&amp;setup_done=1">変更せずに終了</a>"#
            } else {
                r#"<button type="submit">変更を保存</button>"#
            };
            cards = format!(
                r#"<form id="settings-edit" class="setting-form" action="hayate:settings" method="get"{draft_marker}>
<input type="hidden" name="section" value="{}">
<input type="hidden" name="q" value="{query}">
<input type="hidden" name="save" value="1">
{setup_fields}{guide}{cards}<div class="form-actions">{actions}{}</div></form>"#,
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
        if self.setup && !self.setup_finished {
            let steps = include_str!("setup-navigation.js");
            let search_urls = serde_json::to_string(
                &SearchEngine::OPTIONS
                    .iter()
                    .map(|&(engine, name, _)| {
                        let settings = Settings {
                            search_engine: engine,
                            ..Settings::default()
                        };
                        (name, settings.search_url("Hayate ブラウザー").to_string())
                    })
                    .collect::<std::collections::BTreeMap<_, _>>(),
            )
            .unwrap();
            let preview = include_str!("setup-preview.html");
            cards = format!(
                r#"<div class="setup-content" id="journey" data-stage="0">{preview}{cards}</div><script>({steps})({search_urls})</script>"#
            );
        }
        if self.setup_finished && !settings.setup_character {
            cards = format!(r#"<div class="welcome"><h2>セットアップ完了</h2>{cards}</div>"#);
        } else if self.setup_finished {
            let face = guide_image(settings.assistant_avatar, 128);
            let name = escape_markup(&settings.assistant_name);
            cards = format!(
                r#"<div id="setup-finished" class="welcome">{face}<h2>準備完了！</h2><p>{name}です。よろしくね！</p>{cards}</div>"#
            );
        }
        let setup_class = if self.setup || self.setup_finished {
            "setup"
        } else if settings.theme == Theme::Dark {
            "preferences night"
        } else {
            "preferences"
        };
        format!(
            r#"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>設定</title>
<style>
html {{ --ui-font:{ui_font}; {colors} }}
{preview}
{stylesheet}
</style></head><body class="{setup_class}">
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

fn setup_appearance_css() -> String {
    let mut css = String::new();
    for (theme_key, theme) in [("light", Theme::Light), ("dark", Theme::Dark)] {
        for (style_key, style) in [
            ("modern", AppearanceStyle::Modern),
            ("classic", AppearanceStyle::Classic),
        ] {
            let colors = appearance_colors(theme, style);
            let _ = writeln!(
                css,
                r#"html[data-setup-appearance="{theme_key}-{style_key}"] {{ {colors} }}"#
            );
        }
    }
    css
}

fn guide_image(index: u8, size: u16) -> String {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(Settings::avatar(index));
    format!(r#"<img src="data:image/png;base64,{data}" width="{size}" height="{size}" alt="">"#)
}

fn setup_guide(settings: &Settings) -> String {
    let mut choices = String::new();
    for (index, species) in ["シマエナガ", "キツネ", "アザラシ"].into_iter().enumerate()
    {
        let image = guide_image(index as u8, 112);
        let _ = write!(
            choices,
            r#"<button type="button" class="companion" data-avatar="{index}" aria-pressed="{}">{image}<span>{species}</span></button>"#,
            index == settings.assistant_avatar as usize
        );
    }
    let name = escape_markup(&settings.assistant_name);
    let avatar = settings.assistant_avatar;
    let guide = if settings.setup_character { "1" } else { "0" };
    format!(
        r#"<section id="meet" data-setup-step="0">
    <p class="eyebrow">H A Y A T E　 /　 W E L C O M E</p>
    <h2>Hayate へようこそ</h2>
    <input id="setup_character" type="hidden" name="setup_character" value="{guide}">
    <div id="guide-switch"><button type="button" id="guided">キャラと一緒に</button><button type="button" id="plain">シンプル</button></div>
    <div id="guide-options"><p>誰と始める？</p>
    <div id="companions">{choices}</div>
    <input type="hidden" id="assistant_avatar" name="assistant_avatar" value="{avatar}">
    <div class="field" id="naming"><label for="assistant_name">案内役の名前</label><input id="assistant_name" name="assistant_name" value="{name}" maxlength="16" placeholder="ソラ"></div></div>
    </section><div id="guide-speech"><span id="guide-face"></span><div id="speech"><strong id="guide-name"></strong><h2 id="question"></h2></div></div>"#
    )
}

fn setup_step(group: &str) -> Option<usize> {
    match group {
        "theme" => Some(1),
        "ui-font" => Some(2),
        "zoom" => Some(3),
        "tab-position" | "tab-width" => Some(4),
        "address" => Some(5),
        "bookmarks" => Some(6),
        "engine" => Some(7),
        "ai" => Some(8),
        _ => None,
    }
}

struct Group {
    section: Section,
    id: &'static str,
    title: &'static str,
    description: &'static str,
    keywords: &'static str,
    body: String,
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

fn groups(settings: &Settings, draft_search_url: Option<&str>) -> Vec<Group> {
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
    let discard = select(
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
    );
    let limit = select(
        "tab_limit",
        "タブ数の上限",
        &choices([12, 32, 64, 128, 256].map(|limit| (limit, limit, settings.tab_limit == limit))),
    );
    let prewarm = select(
        "prewarm_tabs",
        "新規タブ用プロセスの事前起動",
        &choices([
            ("0", "無効", !settings.prewarm_tabs),
            ("1", "有効", settings.prewarm_tabs),
        ]),
    );
    let acceleration = select(
        "video_acceleration",
        "動画のハードウェアアクセラレーション",
        &choices([
            ("1", "有効", settings.video_acceleration),
            ("0", "無効", !settings.video_acceleration),
        ]),
    );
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
    let ai = format!("{ai}{send_key}{character}");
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

    vec![
        Group { section: Appearance, id: "theme", title: "カラーテーマ", description: "ツールバー、タブ、設定ページの配色を切り替えます。", keywords: "ライト ダーク 従来 旧テーマ classic 明るい 暗い コントラスト theme dark light", body: format!("{theme}{style}") },
        Group { section: Appearance, id: "ui-font", title: "ブラウザーの文字", description: "タブ、メニュー、設定画面などに使うフォントです。ウェブサイトの書体は変更しません。", keywords: "フォント ゴシック 書体 日本語 OS Google Fonts", body: format!(r#"{font}<div id="font-picker">{family}<div id="font-options"></div><p class="note" id="font-note"></p></div><p class="font-preview" id="font-preview">表示サンプル　あいうえお 漢字 Aa 123</p>"#) },
        Group { section: Appearance, id: "address", title: "アドレスバーの表示", description: "通常時の URL 欄に表示する範囲を選びます。入力時は URL 全体が表示されます。", keywords: "URL ホスト名 アドレスバー フル表示", body: address },
        Group { section: Appearance, id: "zoom", title: "既定のズーム", description: "新しく開くタブの表示倍率です。", keywords: "拡大 縮小 文字 サイズ zoom", body: zoom },
        Group { section: Tabs, id: "tab-position", title: "タブバーの位置", description: "タブをウィンドウの上、左、右のどこに並べるかを選びます。", keywords: "縦 横 vertical tabs", body: tabs },
        Group { section: Tabs, id: "tab-width", title: "タブの幅", description: "横置きと縦置きの幅を個別に設定できます。横置きのタブは、空きが少ないときに縮みます。", keywords: "横幅 縦タブ サイズ tab width", body: format!("{horizontal_width}{vertical_width}") },
        Group { section: Tabs, id: "bookmarks", title: "ブックマークバー", description: "表示する場所、項目間の余白、タイトルの幅を調整します。", keywords: "お気に入り 表示密度 コンパクト タイトル幅 bookmark", body: format!("{bookmark_bar}{bookmark_density}{bookmark_width}") },
        Group { section: Tabs, id: "memory", title: "タブの休止と上限", description: "タブの休止でメモリを節約します。入力中、音声再生中、通信中、フォーム送信で開いたタブは休止しません。", keywords: "メモリ 背景タブを休止するまで タブ数の上限 新規タブ 事前起動 discard memory prewarm", body: format!("{discard}{limit}{prewarm}") },
        Group { section: Privacy, id: "secure", title: "安全な接続と埋め込み", description: "通信を暗号化する設定と、外部 SNS の投稿をページに表示する設定です。", keywords: "https http ssl 暗号化 外部SNS social embeds がいぶ", body: format!("{https}{embeds}") },
        Group { section: Privacy, id: "data", title: "閲覧データ", description: "履歴、Cookie、キャッシュなどから消去する項目を選びます。", keywords: "削除 消去 履歴 Cookie キャッシュ データ ストレージ clear", body: r#"<a class="action" href="hayate:settings?clear_data=1">閲覧データを消去…</a>"#.into() },
        Group { section: Language, id: "locale", title: "言語と端末情報", description: "空欄ではシステム既定を使います。保存後にサイトを再読み込みすると反映されます。", keywords: "タイムゾーン 地域 サイトに提示する端末 UA ユーザーエージェント language locale time zone platform", body: format!("{language}{zone}{platform}") },
        Group { section: Search, id: "engine", title: "既定の検索エンジン", description: "ブラウザーの検索に使うサービスを選びます。", keywords: "DuckDuckGo Google Bing HeSearch POST GET カスタム 検索 URL search engine", body: format!(r#"{engine}{method}{custom}<p class="note">「カスタム」では HTTP または HTTPS の検索結果 URL を入力し、クエリーの値の検索語句を <code>%s</code> に置き換えてください。<code>%s</code> は1つだけ指定できます。例は入力欄に表示しています。空欄で保存すると DuckDuckGo に戻ります。</p>"#) },
        Group { section: Browser, id: "playback", title: "動画再生", description: "対応する GPU で動画をデコードします。利用できない場合は CPU で再生します。変更後は動画のページを再読み込みしてください。", keywords: "ハードウェアアクセラレーション GPU 動画 再生支援 VA-API DXVA video hardware acceleration", body: acceleration },
        Group { section: Browser, id: "setup", title: "セットアップ", description: "保存済みの設定を使って、外観・タブ・検索をまとめて調整します。", keywords: "初回 ウィザード onboarding setup", body: format!(r#"{guide_mode}<a class="action" href="hayate:settings?setup=1">セットアップを開く</a>"#) },
        Group { section: Browser, id: "ai", title: "アシスタント", description: "簡易アシストは端末内で指示を解析。AI 接続は不要です。", keywords: "AI chatgpt sidebar サイドパネル ローカル アバター キャラ オフライン", body: ai },
        Group { section: Browser, id: "persona",title:"キャラクター",description:"",keywords:"キャラ アバター 名前",body:format!("{avatar}{nickname}") },
        Group { section: Browser, id: "extensions", title: "拡張機能", description: "インストール済みの拡張機能を管理します。", keywords: "アドオン プラグイン extensions addons", body: r#"<a class="action" href="hayate:extensions">拡張機能を管理</a>"#.into() },
        Group { section: Browser, id: "reset", title: "設定の初期化", description: "このブラウザーの設定を既定値に戻します。", keywords: "リセット 初期化 既定値 設定 復元 reset", body: r#"<a class="action" href="hayate:settings?section=browser&amp;confirm_reset=1">設定を初期化…</a>"#.into() },
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::{browser::Network, js::Value};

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
        assert_eq!(
            page.resources().images.len(),
            3,
            "all portraits before input"
        );
        assert!(!page.has_pending_images());
        let result = page
            .scripts()
            .evaluate(
                r#"
                const theme = document.getElementById("theme");
                const style = document.getElementById("appearance_style");
                const colors = () => getComputedStyle(document.documentElement).backgroundColor;
                const choose = (control, value) => {
                    control.value = value;
                    control.dispatchEvent(new Event("change", {bubbles: true}));
                    return colors();
                };
                const colorsSeen = [colors(), choose(theme, "dark"), choose(style, "classic"),
                    choose(theme, "light"), choose(theme, "dark")];
                const byId = id => document.getElementById(id);
                const type = (id, value) => {
                    const input = byId(id);
                    input.value = value;
                    input.dispatchEvent(new Event("input", {bubbles: true}));
                };
                byId("plain").click();
                if (byId("setup_character").value !== "0" || byId("assistant_character").value !== "0") throw new Error("plain setup");
                byId("guided").click();
                byId("companions").querySelectorAll("button")[1].click();
                type("assistant_name","ユキ");
                byId("setup-next").click();
                choose(byId("zoom"), "125");
                choose(byId("ui_font"), "biz");
                const mini = byId("setup-preview-window");
                const bookmarks = byId("preview-bookmarks");
                const appearanceSeen = mini.style.fontFamily.includes("BIZ UDPGothic")
                    && byId("preview-page").style.fontSize === "20px";
                for(let i=0;i<3;i++) byId("setup-next").click();
                choose(byId("tab_bar_position"), "right");
                type("horizontal_tab_width", "250");
                type("vertical_tab_width", "300");
                choose(byId("show_full_url"), "1");
                choose(byId("bookmark_bar_compact"), "1");
                choose(byId("bookmark_label_width"), "36");
                choose(byId("bookmarks_bar"), "home");
                const regularPage = bookmarks.style.display === "none"
                    && byId("preview-address").textContent === "https://example.org/guide/start";
                byId("preview-home").click();
                const newTab = bookmarks.style.display === "flex"
                    && bookmarks.getAttribute("data-compact") === "1"
                    && bookmarks.style.getPropertyValue("--preview-bookmark-width") === "108px";
                const tabLayout = mini.getAttribute("data-position") === "right"
                    && mini.style.getPropertyValue("--preview-horizontal-width") === "95px"
                    && mini.style.getPropertyValue("--preview-vertical-width") === "90px";
                for(let i=0;i<3;i++) byId("setup-next").click();
                choose(byId("search_engine"), "hesearch");
                choose(byId("hesearch_method"), "post");
                const post = byId("preview-search-method").textContent.startsWith("POST")
                    && byId("preview-search-url").textContent === "https://makingsquare.com/";
                choose(byId("search_engine"), "custom");
                type("custom_search_url", "https://example.org/%s");
                const invalid = byId("preview-search-url").textContent.includes("%s");
                type("custom_search_url", "https://example.org/search?q=%s");
                const custom = byId("preview-search-url").textContent.startsWith("https://example.org/search?q=Hayate%20");
                byId("setup-next").click();
                byId("ai-intro").querySelectorAll(".reply-options button")[2].click();
                if (byId("ai_sidebar").value !== "2") throw new Error("local assist");
                byId("ai-intro").querySelectorAll(".reply-options button")[1].click();
                if (byId("ai_sidebar").value !== "1" || !byId("my-turn").textContent.includes("AI")) throw new Error("AI choice did not update");
                colorsSeen.concat(colors(), appearanceSeen, regularPage, newTab, tabLayout, post, invalid, custom).join("|");
            "#,
            )
            .unwrap();
        assert_eq!(
            result,
            Value::String(
                concat!(
                    "rgb(241, 246, 243)|rgb(20, 30, 27)|rgb(32, 33, 36)|",
                    "rgb(245, 247, 250)|rgb(32, 33, 36)|rgb(32, 33, 36)|true|true|true|true|true|true|true"
                )
                .into()
            )
        );
        let settings = Settings::load();
        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(settings.appearance_style, AppearanceStyle::Modern);
        assert!(!settings.setup_complete);

        let form = page.document().element_by_id("settings-edit").unwrap();
        let submitter = page.document().element_by_id("setup-save").unwrap();
        let submission = page
            .form_submission(form, Some(submitter))
            .unwrap()
            .unwrap();
        let finished = network.submit(submission, &cancel).unwrap();
        assert_eq!(finished.resources().images.len(), 1);
        assert!(
            finished
                .document()
                .text_content(crate::html::Document::ROOT)
                .contains("セットアップ完了")
        );
        let settings = Settings::load();
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.appearance_style, AppearanceStyle::Classic);
        assert!(settings.setup_complete);
        assert!(settings.ai_sidebar);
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
    }
}
