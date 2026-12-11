use super::{decorative_symbol, escape_markup, palette};
use crate::browser::settings::{
    AppearanceStyle, BookmarksBar, Platform, SearchEngine, Settings, TabBarPosition, Theme,
    ZOOM_STEPS,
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
                "ブラウザーの配色と、ページを開いたときの表示倍率を調整します。",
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
}

impl SettingsView {
    pub(in crate::browser) fn from_url(url: &Url) -> Self {
        let mut view = Self {
            section: Section::default(),
            search: String::new(),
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
        }
    }

    pub(in crate::browser) fn set_url(&self, url: &mut Url) {
        url.set_query(None);
        if self.section != Section::default() || !self.search.is_empty() {
            let mut query = url.query_pairs_mut();
            if self.section != Section::default() {
                query.append_pair("section", self.section.key());
            }
            if !self.search.is_empty() {
                query.append_pair("q", &self.search);
            }
        }
    }

    pub(in crate::browser) fn html(&self, settings: &Settings) -> String {
        let surface = palette(settings.theme);
        let (background, text, muted, panel, line, field, accent, on_accent, link, selected, hover) =
            if settings.appearance_style == AppearanceStyle::Classic {
                if settings.theme == Theme::Dark {
                    (
                        "#202124", "#f1f3f4", "#c0c8d0", "#292a2d", "#53575d", "#8b929c",
                        "#a3c9ff", "#17283a", "#a3c9ff", "#273f5b", "#3c4856",
                    )
                } else {
                    (
                        "#f5f7fa", "#202124", "#4b5563", "#ffffff", "#cbd3dd", "#75879b",
                        "#1959aa", "#ffffff", "#17549e", "#e4eefc", "#edf2f8",
                    )
                }
            } else if settings.theme == Theme::Dark {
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
            } else {
                (
                    "#f1f6f3", "#182a24", "#425b51", "#ffffff", "#c9d8d0", "#718a7e", "#176d58",
                    "#ffffff", "#12604e", "#dceddf", "#e9f3ed",
                )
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
        let (heading, summary) = if searching {
            ("設定の検索結果", format!("「{query}」に一致する設定"))
        } else {
            (label, description.to_owned())
        };
        let groups = groups(settings);
        let terms = self
            .search
            .split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let mut cards = String::new();
        for group in groups.iter().filter(|group| {
            if !searching {
                return group.section == self.section;
            }
            let haystack = format!(
                "{} {} {} {}",
                group.section.details().1,
                group.title,
                group.description,
                group.keywords
            )
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        }) {
            let mut marker = String::new();
            if searching {
                let _ = write!(
                    marker,
                    r#"<a class="category-link" href="hayate:settings?section={}">{}</a>"#,
                    group.section.key(),
                    group.section.details().1
                );
            }
            let _ = write!(
                cards,
                r#"<section class="setting-card" aria-labelledby="{id}">{marker}
<h3 id="{id}">{title}</h3><p class="description">{description}</p>{body}</section>"#,
                id = group.id,
                title = group.title,
                description = group.description,
                body = group.body,
            );
        }
        if cards.is_empty() {
            cards.push_str(r#"<section class="setting-card"><h3>一致する設定がありません</h3><p class="description">別の言葉で検索するか、カテゴリから設定を選んでください。</p><a class="action" href="hayate:settings">外観を表示</a></section>"#);
        }
        let icon = decorative_symbol(include_str!("../../assets/material-symbols/search.svg"));
        let stylesheet = include_str!("settings.css");
        format!(
            r#"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>設定</title>
<style>
html {{ --background:{background}; --text:{text}; --muted:{muted}; --panel:{panel}; --line:{line}; --field:{field};
        --accent:{accent}; --on-accent:{on_accent}; --link:{link}; --selected:{selected}; --hover:{hover} }}
{stylesheet}
</style></head><body>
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
    {cards}
  </main>
</div></body></html>"#
        )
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

fn options(
    section: Section,
    name: &str,
    choices: impl IntoIterator<Item = (&'static str, &'static str, bool)>,
) -> String {
    let mut html = String::from(r#"<div class="options">"#);
    for (value, label, selected) in choices {
        let state = if selected {
            r#" class="selected" aria-current="true""#
        } else {
            ""
        };
        let check = if selected {
            r#"<span class="check" aria-hidden="true">✓</span>"#
        } else {
            ""
        };
        let _ = write!(
            html,
            r#"<a{state} href="hayate:settings?section={}&amp;{name}={value}">{check}{label}</a>"#,
            section.key()
        );
    }
    html.push_str("</div>");
    html
}

fn choices(
    options: impl IntoIterator<Item = (impl std::fmt::Display, impl std::fmt::Display, bool)>,
) -> String {
    let mut html = String::new();
    for (value, label, selected) in options {
        let selected = if selected { " selected" } else { "" };
        let _ = write!(
            html,
            r#"<option value="{value}"{selected}>{label}</option>"#
        );
    }
    html
}

fn select(name: &str, label: &str, options: &str) -> String {
    format!(
        r#"<div class="field"><label for="{name}">{label}</label><select id="{name}" name="{name}">{options}</select></div>"#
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

fn form(section: Section, fields: &str) -> String {
    format!(
        r#"<form class="setting-form" action="hayate:settings" method="get"><input type="hidden" name="section" value="{}">
{fields}<div class="form-actions"><button type="submit">保存</button></div></form>"#,
        section.key()
    )
}

fn groups(settings: &Settings) -> Vec<Group> {
    use Section::*;
    let theme = options(
        Appearance,
        "theme",
        [
            ("light", "ライト", settings.theme == Theme::Light),
            ("dark", "ダーク", settings.theme == Theme::Dark),
        ],
    );
    let style = options(
        Appearance,
        "appearance_style",
        [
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
        ],
    );
    let address = options(
        Appearance,
        "show_full_url",
        [
            ("0", "ホスト名のみ", !settings.show_full_url),
            ("1", "常に URL 全体", settings.show_full_url),
        ],
    );
    let mut zoom = String::from(r#"<div class="options">"#);
    for step in ZOOM_STEPS {
        let (state, check) = if step == settings.zoom {
            (
                r#" class="selected" aria-current="true""#,
                r#"<span class="check" aria-hidden="true">✓</span>"#,
            )
        } else {
            ("", "")
        };
        let _ = write!(
            zoom,
            r#"<a{state} href="hayate:settings?section=appearance&amp;zoom={step}">{check}{step}%</a>"#
        );
    }
    zoom.push_str("</div>");
    let tabs = options(
        Tabs,
        "tab_bar_position",
        TabBarPosition::OPTIONS
            .iter()
            .map(|&(position, key, label)| (key, label, settings.tab_bar_position == position)),
    );
    let bookmark_bar = options(
        Tabs,
        "bookmarks_bar",
        BookmarksBar::OPTIONS
            .iter()
            .map(|&(mode, key, label)| (key, label, settings.bookmarks_bar == mode)),
    );
    let bookmark_density = options(
        Tabs,
        "bookmark_bar_compact",
        [
            ("0", "標準", !settings.bookmark_bar_compact),
            ("1", "コンパクト", settings.bookmark_bar_compact),
        ],
    );
    let bookmark_width = options(
        Tabs,
        "bookmark_label_width",
        [
            ("16", "短め", settings.bookmark_label_width == 16),
            ("24", "標準", settings.bookmark_label_width == 24),
            ("36", "長め", settings.bookmark_label_width == 36),
        ],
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
    let https = select(
        "https_only",
        "HTTPS のみモード",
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
    let custom = input(
        "custom_search_url",
        "カスタム検索 URL",
        settings.custom_search_url.as_deref().unwrap_or(""),
        "https://example.com/search?q=%s",
        4096,
    );
    let ai = options(
        Browser,
        "ai_sidebar",
        [
            ("0", "表示しない", !settings.ai_sidebar),
            ("1", "表示する", settings.ai_sidebar),
        ],
    );

    vec![
        Group { section: Appearance, id: "theme", title: "カラーテーマ", description: "ツールバー、タブ、設定ページの配色を切り替えます。", keywords: "ライト ダーク 従来 旧テーマ classic 明るい 暗い コントラスト theme dark light", body: format!("<h4>配色モード</h4>{theme}<h4>外観スタイル</h4>{style}") },
        Group { section: Appearance, id: "address", title: "アドレスバーの表示", description: "通常時の URL 欄に表示する範囲を選びます。入力時は URL 全体が表示されます。", keywords: "URL ホスト名 アドレスバー フル表示", body: address },
        Group { section: Appearance, id: "zoom", title: "既定のズーム", description: "新しく開くタブの表示倍率です。", keywords: "拡大 縮小 文字 サイズ zoom", body: zoom },
        Group { section: Tabs, id: "tab-position", title: "タブバーの位置", description: "タブをウィンドウの上、左、右のどこに並べるかを選びます。", keywords: "縦 横 vertical tabs", body: tabs },
        Group { section: Tabs, id: "bookmarks", title: "ブックマークバー", description: "表示する場所、項目間の余白、タイトルの幅を調整します。", keywords: "お気に入り 表示密度 コンパクト タイトル幅 bookmark", body: format!("<h4>表示する場所</h4>{bookmark_bar}<h4>表示密度</h4>{bookmark_density}<h4>タイトル幅</h4>{bookmark_width}") },
        Group { section: Tabs, id: "memory", title: "タブの休止と上限", description: "タブの休止でメモリを節約します。フォーム編集中、音声再生中、通信中、POST で開いたタブは休止しません。", keywords: "メモリ 背景タブを休止するまで タブ数の上限 新規タブ 事前起動 discard memory prewarm", body: form(Tabs, &format!("{discard}{limit}{prewarm}")) },
        Group { section: Privacy, id: "secure", title: "安全な接続と埋め込み", description: "HTTPS 接続を優先し、外部 SNS のコンテンツをページ内に表示するかを選びます。", keywords: "https http ssl 暗号化 外部SNS social embeds がいぶ", body: form(Privacy, &format!("{https}{embeds}")) },
        Group { section: Privacy, id: "data", title: "閲覧データ", description: "履歴、Cookie、キャッシュなどから消去する項目を選びます。", keywords: "削除 消去 履歴 Cookie キャッシュ データ ストレージ clear", body: r#"<a class="action" href="hayate:settings?clear_data=1">閲覧データを消去…</a>"#.into() },
        Group { section: Language, id: "locale", title: "言語と端末情報", description: "空欄ではシステム既定を使います。保存後にサイトを再読み込みすると反映されます。", keywords: "タイムゾーン 地域 サイトに提示する端末 UA ユーザーエージェント language locale time zone platform", body: form(Language, &format!("{language}{zone}{platform}")) },
        Group { section: Search, id: "engine", title: "既定の検索エンジン", description: "ブラウザーの検索に使うサービスを選びます。", keywords: "DuckDuckGo Google Bing カスタム 検索 URL search engine", body: form(Search, &format!(r#"{engine}{custom}<p class="note">「カスタム」では HTTP または HTTPS の検索結果 URL を入力し、クエリーの値の検索語句を <code>%s</code> に置き換えてください。<code>%s</code> は1つだけ指定できます。空欄で保存すると DuckDuckGo に戻ります。</p>"#)) },
        Group { section: Browser, id: "ai", title: "AI サイドバー", description: "ツールバーに AI サイドバーを開くボタンを表示します。", keywords: "AI chatgpt sidebar サイドパネル", body: ai },
        Group { section: Browser, id: "extensions", title: "拡張機能", description: "インストール済みの拡張機能を管理します。", keywords: "アドオン プラグイン extensions addons", body: r#"<a class="action" href="hayate:extensions">拡張機能を管理</a>"#.into() },
        Group { section: Browser, id: "reset", title: "設定の初期化", description: "このプロファイルのブラウザー設定を既定値に戻します。", keywords: "リセット 初期化 既定値 設定 復元 reset", body: r#"<a class="action" href="hayate:settings?section=browser&amp;reset=1">設定を初期化</a>"#.into() },
    ]
}
