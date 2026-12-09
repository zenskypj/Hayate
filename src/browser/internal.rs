//! Markup for bundled browser pages.

use super::settings::{Settings, TabBarPosition, Theme, ZOOM_STEPS};
use crate::extensions::registry::{Entry, Registry};
use std::{fmt::Write, path::Path};
use url::Url;

struct Palette {
    text: &'static str,
    muted: &'static str,
    background: &'static str,
    panel: &'static str,
    pill: &'static str,
    border: &'static str,
    hover: &'static str,
    accent: &'static str,
    selected: &'static str,
}

fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Light => Palette {
            text: "#202124",
            muted: "#5f6368",
            background: "#ffffff",
            panel: "#ffffff",
            pill: "#f1f3f4",
            border: "#dadce0",
            hover: "#f1f3f4",
            accent: "#1a73e8",
            selected: "#e8f0fe",
        },
        Theme::Dark => Palette {
            text: "#e8eaed",
            muted: "#9aa0a6",
            background: "#202124",
            panel: "#292a2d",
            pill: "#303134",
            border: "#3c4043",
            hover: "#3c4043",
            accent: "#8ab4f8",
            selected: "#1f3347",
        },
    }
}

fn decorative_symbol(svg: &str) -> String {
    svg.trim().replacen(
        "<svg ",
        "<svg aria-hidden=\"true\" fill=\"currentColor\" ",
        1,
    )
}

pub(super) fn home_html(theme: Theme) -> String {
    let palette = palette(theme);
    let Palette {
        text,
        muted,
        background,
        pill,
        border,
        hover,
        accent,
        ..
    } = palette;
    let on_accent = if theme == Theme::Dark {
        background
    } else {
        "#ffffff"
    };
    let search = decorative_symbol(include_str!("../assets/material-symbols/search.svg"));
    let website = decorative_symbol(include_str!("../assets/material-symbols/language.svg"));
    let wiki = decorative_symbol(include_str!("../assets/material-symbols/menu_book.svg"));
    let settings = decorative_symbol(include_str!("../assets/material-symbols/settings.svg"));
    format!(
        r#"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>新しいタブ</title>
<style>
html {{ background:{background}; color:{text}; font-family:"Noto Sans JP",system-ui,sans-serif }}
body {{ min-height:100vh; margin:0; display:flex; flex-direction:column; align-items:center;
        justify-content:center; gap:26px; padding:48px 24px; box-sizing:border-box }}
.logo {{ margin:0; font-size:72px; font-weight:700; letter-spacing:-.04em; white-space:nowrap }}
.logo em {{ font-style:normal; color:{accent} }}
.tagline {{ margin:-18px 0 0; max-width:100%; font-size:15px; color:{muted}; text-align:center }}
.tagline span {{ white-space:nowrap }}
form {{ width:584px; max-width:100%; display:flex; align-items:center; gap:6px; box-sizing:border-box;
        background:{pill}; border:1px solid transparent; border-radius:999px; padding:4px 6px 4px 18px }}
form:focus-within {{ background:{background}; border-color:{border} }}
input, button {{ font-family:inherit }}
input {{ flex:1; min-width:0; border:0; background:transparent; color:{text}; font-size:16px;
         padding:11px 6px; outline:none }}
button {{ flex-shrink:0; width:42px; height:38px; border:0; border-radius:999px; background:{accent}; color:{on_accent};
          display:flex; align-items:center; justify-content:center; padding:0 }}
.shortcuts {{ width:100%; max-width:584px; display:flex; gap:14px; flex-wrap:wrap; justify-content:center }}
.shortcuts a {{ display:flex; flex-direction:column; align-items:center; gap:8px; width:92px;
                padding:14px 8px; border-radius:12px; color:inherit; text-decoration:none }}
.shortcuts a:hover {{ background:{hover} }}
.badge {{ width:44px; height:44px; border-radius:50%; background:{pill}; display:flex;
          align-items:center; justify-content:center }}
svg {{ display:block }}
.shortcuts b {{ font-size:12px; font-weight:500; color:{muted}; white-space:nowrap }}
</style></head><body>
<h1 class="logo">Kaze<em>.</em></h1>
<p class="tagline"><span>軽量で高速な</span> <span>Web ブラウザ</span></p>
<form action="kaze:home" method="get">
<input name="q" placeholder="検索または URL を入力" autofocus>
<button type="submit" aria-label="検索" title="検索">{search}</button>
</form>
<div class="shortcuts">
<a href="https://example.org/"><span class="badge">{website}</span><b>Example</b></a>
<a href="https://ja.wikipedia.org/"><span class="badge">{wiki}</span><b>Wikipedia</b></a>
<a href="kaze:settings"><span class="badge">{settings}</span><b>設定</b></a>
</div>
</body></html>"#
    )
}

pub(super) fn settings_html(settings: &Settings) -> String {
    let tab_bar_options = TabBarPosition::OPTIONS
        .iter()
        .map(|(position, value, label)| {
            let selected = if settings.tab_bar_position == *position {
                " selected"
            } else {
                ""
            };
            format!(r#"<a class="option{selected}" href="kaze:settings?tab_bar_position={value}">{label}</a>"#)
        })
        .collect::<String>();
    let bookmark_options = super::settings::BookmarksBar::OPTIONS.iter()
        .map(|(mode, value, label)| {
            let selected = if settings.bookmarks_bar == *mode { " selected" } else { "" };
            format!(r#"<a class="option{selected}" href="kaze:settings?bookmarks_bar={value}">{label}</a>"#)
        }).collect::<String>();
    let bookmark_density = [("0", "標準", false), ("1", "コンパクト", true)].into_iter()
        .map(|(value, label, compact)| {
            let selected = if settings.bookmark_bar_compact == compact { " selected" } else { "" };
            format!(r#"<a class="option{selected}" href="kaze:settings?bookmark_bar_compact={value}">{label}</a>"#)
        }).collect::<String>();
    let bookmark_width = [(16, "短め"), (24, "標準"), (36, "長め")].into_iter()
        .map(|(value, label)| {
            let selected = if settings.bookmark_label_width == value { " selected" } else { "" };
            format!(r#"<a class="option{selected}" href="kaze:settings?bookmark_label_width={value}">{label}</a>"#)
        }).collect::<String>();
    let ai_options = [(false, "0", "表示しない"), (true, "1", "表示する")]
        .into_iter()
        .map(|(enabled, value, label)| {
            let selected = if settings.ai_sidebar == enabled {
                " selected"
            } else {
                ""
            };
            format!(
                r#"<a class="option{selected}" href="kaze:settings?ai_sidebar={value}">{label}</a>"#
            )
        })
        .collect::<String>();
    let palette = palette(settings.theme);
    let Palette {
        text,
        muted,
        background,
        panel,
        border,
        hover,
        accent,
        selected,
        ..
    } = palette;
    let surface = if settings.theme == Theme::Dark {
        background
    } else {
        "#f4f7fb"
    };
    let on_accent = if settings.theme == Theme::Dark {
        background
    } else {
        "#ffffff"
    };
    let theme_option = |theme: Theme, label: &str, symbol: &str| {
        let current = settings.theme == theme;
        format!(
            r#"<a class="option{selected}" href="kaze:settings?theme={value}">{symbol} {label}</a>"#,
            selected = if current { " selected" } else { "" },
            value = match theme {
                Theme::Light => "light",
                Theme::Dark => "dark",
            },
        )
    };
    let zoom_options = ZOOM_STEPS
        .iter()
        .map(|zoom| {
            format!(
                r#"<a class="option{selected}" href="kaze:settings?zoom={zoom}">{zoom}%</a>"#,
                selected = if settings.zoom == *zoom {
                    " selected"
                } else {
                    ""
                },
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let choice = |value: &str, label: &str, active: bool| {
        let selected = if active { " selected" } else { "" };
        format!(r#"<option value="{value}"{selected}>{label}</option>"#)
    };
    let platform_options = super::settings::Platform::OPTIONS
        .iter()
        .map(|(platform, value, label)| choice(value, label, settings.platform == *platform))
        .collect::<String>();
    let engine_options = super::settings::SearchEngine::OPTIONS
        .iter()
        .map(|(engine, value, label)| choice(value, label, settings.search_engine == *engine))
        .collect::<String>();
    let language = escape_markup(settings.language.as_deref().unwrap_or(""));
    let preferred_language = escape_markup(&settings.preferred_language());
    let time_zone = escape_markup(settings.time_zone.as_deref().unwrap_or(""));
    let custom_search_url = escape_markup(settings.custom_search_url.as_deref().unwrap_or(""));
    let https_options = format!(
        "{}{}",
        choice("0", "無効", !settings.https_only),
        choice("1", "有効", settings.https_only)
    );
    let discard_options = [
        (0, "無効"),
        (5, "5 分"),
        (15, "15 分"),
        (30, "30 分"),
        (60, "60 分"),
    ]
    .iter()
    .map(|(minutes, label)| {
        choice(
            &minutes.to_string(),
            label,
            settings.discard_after_minutes == *minutes,
        )
    })
    .collect::<String>();
    let tab_options = [12, 32, 64, 128, 256]
        .iter()
        .map(|limit| {
            choice(
                &limit.to_string(),
                &limit.to_string(),
                settings.tab_limit == *limit,
            )
        })
        .collect::<String>();
    let allow = choice("1", "許可する", settings.social_embeds);
    let block = choice("0", "許可しない", !settings.social_embeds);
    format!(
        r#"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>設定</title>
<style>
html {{ background:{surface}; color:{text}; font-family:"Noto Sans JP",system-ui,sans-serif }}
body {{ margin:0; padding:40px 20px; display:flex; justify-content:center }}
main {{ width:880px; max-width:100% }}
header {{ background:{selected}; border:1px solid {border}; border-radius:22px;
          padding:22px 24px; margin-bottom:16px }}
h1 {{ margin:0 0 5px; font-size:30px; letter-spacing:-.01em }}
.lead {{ margin:0; color:{muted}; font-size:14px }}
.quick-settings {{ display:grid; grid-template-columns:minmax(0,1fr) minmax(0,1.55fr);
                   gap:16px }}
.bookmark-settings {{ display:grid; grid-template-columns:minmax(0,1.4fr) minmax(0,1fr) minmax(0,1fr);
                      gap:16px }}
@media (max-width:720px) {{
  .quick-settings, .bookmark-settings {{ display:block }}
}}
section {{ background:{panel}; border:1px solid {border}; border-radius:20px; padding:22px 24px;
           margin-bottom:16px }}
h2 {{ margin:0 0 6px; font-size:17px }}
h3 {{ margin:10px 0 5px; font-size:13px; font-weight:500; color:{muted} }}
p {{ margin:6px 0 14px; color:{muted}; font-size:14px; line-height:1.65 }}
.options {{ display:flex; gap:8px; flex-wrap:wrap }}
.option {{ display:inline-flex; align-items:center; gap:6px; padding:9px 14px; border-radius:999px;
           border:1px solid {border}; color:inherit; text-decoration:none; font-size:14px; white-space:nowrap }}
.option:hover {{ background:{hover} }}
.option.selected {{ border-color:{accent}; color:{accent}; background:{selected} }}
.note {{ margin:12px 0 0; font-size:13px; color:{muted} }}
.field {{ display:flex; align-items:center; flex-wrap:wrap; gap:8px 24px;
          padding:12px 0; border-bottom:1px solid {border} }}
.field label {{ width:220px; max-width:100%; font-weight:600; font-size:14px }}
.field input, .field select {{ box-sizing:border-box; width:320px; max-width:100%; min-height:40px;
                              border:1px solid {border}; border-radius:10px;
                              padding:8px 12px; color:{text}; background:{background};
                              font:inherit }}
.field select {{ background:{selected}; border-color:{accent} }}
.field input:focus, .field select:focus {{ border-color:{accent} }}
button {{ margin-top:16px; padding:9px 22px; border:1px solid {accent}; border-radius:999px;
          color:{on_accent}; background:{accent}; font:inherit; font-weight:600 }}
button:hover {{ color:{accent}; background:{selected} }}
</style></head><body><main>
<header>
<h1>設定</h1>
<p><a href="kaze:settings?clear_data=1">閲覧データを消去（Ctrl+Shift+Delete）</a></p>
<p class="lead">Kaze Browser の動作と表示を調整します。</p>
</header>
<section><h2>接続とメモリ</h2><form action="kaze:settings" method="get">
<div class="field"><label>HTTPS のみモード</label><select name="https_only">{https_options}</select></div>
<div class="field"><label>背景タブを休止するまで</label><select name="discard_after_minutes">{discard_options}</select></div>
<div class="field"><label>タブ数の上限</label><select name="tab_limit">{tab_options}</select></div>
<p>フォームを編集中・音声再生中・通信中・POST のタブは休止しません。</p><button type="submit">保存</button></form></section>
<div class="quick-settings">
<section>
<h2>外観</h2>
<p>ブラウザの配色を選択します。</p>
<div class="options">{light}{dark}</div>
<h3>タブバーの位置</h3>
<div class="options">{tab_bar_options}</div>
</section>
<section>
<h2>既定のズーム</h2>
<p>新しく開くタブに適用されます。</p>
<div class="options">{zoom_options}</div>
</section>
</div>
<section>
<h2>AI サイドバー</h2>
<p>有効にすると、ツールバーに AI アイコンを表示します。</p>
<div class="options">{ai_options}</div>
</section>
<section>
<h2>ブックマークバー</h2>
<div class="bookmark-settings">
<div><h3>表示する場所</h3><div class="options">{bookmark_options}</div></div>
<div><h3>表示密度</h3><div class="options">{bookmark_density}</div></div>
<div><h3>タイトル幅</h3><div class="options">{bookmark_width}</div></div>
</div>
</section>
<section>
<h2>ウェブサイトへの情報と埋め込み</h2>
<form action="kaze:settings" method="get">
<div class="field"><label for="settings-language">サイトに提示する言語</label><input type="text" id="settings-language" name="language" value="{language}" maxlength="128" placeholder="{preferred_language}"></div>
<div class="field"><label for="settings-zone">タイムゾーン</label><input type="text" id="settings-zone" name="time_zone" value="{time_zone}" maxlength="128" placeholder="Asia/Tokyo"></div>
<div class="field"><label for="settings-platform">サイトに提示する端末</label><select id="settings-platform" name="platform">{platform_options}</select></div>
<div class="field"><label for="settings-search">既定の検索エンジン</label><select id="settings-search" name="search_engine">{engine_options}</select></div>
<div class="field"><label for="settings-custom-search">カスタム検索 URL</label><input type="text" id="settings-custom-search" name="custom_search_url" value="{custom_search_url}" maxlength="4096" placeholder="https://example.com/search?q=%s"></div>
<p class="note">「カスタム」を選び、HTTP または HTTPS の検索結果 URL を入力します。?q=%s のように検索語句を %s に置き換えてください。%s はクエリーの値に1つだけ指定できます。無効な URL は保存されません。カスタム選択中に空欄で保存すると DuckDuckGo に戻ります。</p>
<div class="field"><label for="settings-embeds">外部SNSからの埋め込み</label><select id="settings-embeds" name="social_embeds">{block}{allow}</select></div>
<p class="note">空欄はシステム既定です。保存後、サイトを再読み込みすると反映されます。</p>
<button type="submit">保存</button>
</form>
</section>
<section>
<h2>ライセンス</h2>
<div class="options"><a class="option" href="kaze:licenses">オープンソースライセンスを表示</a></div>
</section>
<section>
<h2>その他</h2>
<p>設定はプロファイルの settings.json に保存されます。</p>
<div class="options"><a class="option" href="kaze:settings?reset=1">設定を初期化</a></div>
</section>
</main></body></html>"#,
        light = theme_option(Theme::Light, "ライト", "☀"),
        dark = theme_option(Theme::Dark, "ダーク", "☾"),
    )
}

pub(super) fn licenses_html(theme: Theme) -> String {
    let Palette {
        background,
        text,
        accent,
        ..
    } = palette(theme);
    let style = format!(
        "<style>html {{ background:{background}; color:{text} }} a {{ color:{accent} }}</style>"
    );
    include_str!(concat!(env!("OUT_DIR"), "/open-source-licenses.html"))
        .replace("</head>", &format!("{style}</head>"))
        .replacen(
            "<main>",
            "<main><p><a href=\"kaze:settings\">設定に戻る</a></p>",
            1,
        )
}

pub(super) fn extensions_page(
    mut url: Url,
    profile: Option<&Path>,
    trusted_source: bool,
) -> super::Page {
    let mut notice = "";
    let mut rows = String::new();
    let registry = profile
        .ok_or("プロファイルを開けません。")
        .and_then(|profile| {
            Registry::open(profile).map_err(|_| "拡張機能の一覧を読み込めませんでした。")
        });
    match registry {
        Ok(mut registry) => {
            let mut selected = None;
            if trusted_source {
                let query = |name| {
                    url.query_pairs()
                        .find(|(key, _)| key == name)
                        .map(|(_, value)| value.into_owned())
                };
                if let (Some(action), Some(store), Some(id)) =
                    (query("action"), query("store"), query("id"))
                {
                    match action.as_str() {
                        "confirm-remove" => selected = Some((store, id)),
                        "enable" | "disable" | "remove" => {
                            let result = match action.as_str() {
                                "remove" => registry.remove(&store, &id),
                                _ => registry.set_enabled(&store, &id, action == "enable"),
                            };
                            notice = match result {
                                Ok(true) if action == "remove" => "拡張機能を削除しました。",
                                Ok(true) => {
                                    "有効状態を変更しました。表示中のサイトには再読み込み後に反映されます。"
                                }
                                Ok(false) => "拡張機能が見つかりませんでした。",
                                Err(_) => "拡張機能の変更に失敗しました。",
                            };
                        }
                        _ => {}
                    }
                }
            }
            match registry.entries() {
                Ok(entries) if entries.is_empty() => {
                    rows.push_str("<p>インストール済みの拡張機能はありません。</p>")
                }
                Ok(entries) => {
                    for entry in &entries {
                        let confirm = selected
                            .as_ref()
                            .is_some_and(|(store, id)| &entry.store == store && &entry.id == id);
                        extension_row(entry, confirm, &mut rows);
                    }
                }
                Err(_) => notice = "拡張機能の一覧を読み込めませんでした。",
            }
        }
        Err(error) => notice = error,
    }
    url.set_query(None);
    let palette = palette(Settings::load().theme);
    let notice = if notice.is_empty() {
        String::new()
    } else {
        format!("<p role=\"status\">{notice}</p>")
    };
    super::Page::internal(
        url,
        format!(
            r#"<!doctype html><html lang="ja"><meta charset="utf-8"><title>拡張機能</title>
<style>
html {{ background:{background}; color:{text}; font:16px/1.5 system-ui,"Noto Sans JP",sans-serif }}
body {{ margin:0; padding:32px 20px }}
main {{ max-width:850px; margin:0 auto }}
h1 {{ margin:0 0 20px; font-size:28px }}
h2 {{ margin:0; font-size:18px; overflow-wrap:anywhere }}
section {{ border:1px solid {border}; background:{panel}; border-radius:12px; padding:16px; margin-top:12px }}
p {{ margin:8px 0; overflow-wrap:anywhere }}
.meta {{ color:{muted}; font-size:14px }}
.actions {{ display:flex; flex-wrap:wrap; gap:8px; margin-top:14px }}
a {{ color:{accent}; text-decoration:none }}
.actions a {{ border:1px solid {border}; border-radius:8px; padding:5px 10px }}
.actions a:hover {{ background:{hover} }}
</style><main><h1>拡張機能</h1>{notice}{rows}</main></html>"#,
            background = palette.background,
            text = palette.text,
            border = palette.border,
            panel = palette.panel,
            muted = palette.muted,
            accent = palette.accent,
            hover = palette.hover,
        ),
    )
}

fn extension_row(entry: &Entry, confirm: bool, output: &mut String) {
    let link = |action: &str| {
        let mut url = Url::parse("kaze:extensions").unwrap();
        url.query_pairs_mut()
            .append_pair("action", action)
            .append_pair("store", &entry.store)
            .append_pair("id", &entry.id);
        escape_markup(url.as_str())
    };
    let source = match entry.store.as_str() {
        "chrome" => "Chrome Web Store",
        _ => "Firefox Add-ons",
    };
    let (status, toggle, toggle_label) = if entry.enabled {
        ("有効", "disable", "無効にする")
    } else {
        ("無効", "enable", "有効にする")
    };
    let _ = write!(
        output,
        r#"<section><h2>{name}</h2><p class="meta">{version} · {source} · {status}</p><p class="meta">ID {id}</p>"#,
        name = escape_markup(&entry.name),
        version = escape_markup(&entry.version),
        id = escape_markup(&entry.id),
    );
    if confirm {
        let _ = write!(
            output,
            r#"<p>この拡張機能を削除しますか？</p><div class="actions"><a href="{}">削除する</a><a href="kaze:extensions">キャンセル</a></div>"#,
            link("remove")
        );
    } else {
        let _ = write!(
            output,
            r#"<div class="actions"><a href="{}">{toggle_label}</a><a href="{}">削除…</a>"#,
            link(toggle),
            link("confirm-remove")
        );
        if let Ok(source_url) = Url::parse(&entry.source)
            && source_url.scheme() == "https"
            && source_url.host().is_some()
        {
            let _ = write!(
                output,
                r#"<a href="{}">ストアで見る</a>"#,
                escape_markup(source_url.as_str())
            );
        }
        output.push_str("</div>");
    }
    output.push_str("</section>");
}

pub(super) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn apps_html(entries: &str, notice: &str) -> String {
    let theme = palette(Settings::load().theme);
    format!(
        r#"<!doctype html><html lang="ja"><meta charset="utf-8"><title>サイトアプリ</title>
<style>
html {{ background:{background}; color:{text}; font:16px/1.5 system-ui,"Noto Sans JP",sans-serif }}
body {{ margin:0; padding:32px 20px }}
main {{ max-width:850px; margin:0 auto }}
section {{ background:{panel}; border:1px solid {border}; border-radius:12px; padding:14px; margin:10px 0 }}
p {{ margin:6px 0; overflow-wrap:anywhere }}
a {{ color:{accent} }}
</style><main><h1>サイトアプリ</h1>{notice}{entries}</main></html>"#,
        background = theme.background,
        text = theme.text,
        panel = theme.panel,
        border = theme.border,
        accent = theme.accent,
    )
}
