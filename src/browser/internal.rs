//! Markup for bundled browser pages.

use super::settings::{AppearanceStyle, Settings, Theme};

mod settings;
use crate::extensions::registry::{Entry, Registry};
pub(super) use settings::SettingsView;
use std::{fmt::Write, path::Path};
use url::Url;

pub(super) struct Palette {
    pub(super) text: &'static str,
    muted: &'static str,
    pub(super) background: &'static str,
    panel: &'static str,
    pill: &'static str,
    pub(super) border: &'static str,
    hover: &'static str,
    pub(super) accent: &'static str,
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
            text: "#f1f7f4",
            muted: "#b7cac2",
            background: "#141e1b",
            panel: "#202e29",
            pill: "#293b34",
            border: "#4c635a",
            hover: "#324b40",
            accent: "#9de4ce",
            selected: "#2c463c",
        },
    }
}

pub(super) fn appearance_palette(settings: &Settings) -> Palette {
    if settings.appearance_style == AppearanceStyle::Modern {
        return palette(settings.theme);
    }
    match settings.theme {
        Theme::Light => palette(Theme::Light),
        Theme::Dark => Palette {
            text: "#f1f3f4",
            muted: "#c0c8d0",
            background: "#202124",
            panel: "#292a2d",
            pill: "#303134",
            border: "#53575d",
            hover: "#3c4856",
            accent: "#a3c9ff",
            selected: "#273f5b",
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

pub(super) fn home_html(settings: &Settings) -> String {
    let ui_font = settings.ui_font.css(false);
    let theme = settings.theme;
    let palette = appearance_palette(settings);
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
html {{ background:{background}; color:{text}; font-family:{ui_font} }}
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
<h1 class="logo">Hayate<em>.</em></h1>
<p class="tagline"><span>軽量で高速な</span> <span>Web ブラウザ</span></p>
<form action="hayate:home" method="get">
<input name="q" placeholder="検索または URL を入力" autofocus>
<button type="submit" aria-label="検索" title="検索">{search}</button>
</form>
<div class="shortcuts">
<a href="https://example.org/"><span class="badge">{website}</span><b>Example</b></a>
<a href="https://ja.wikipedia.org/"><span class="badge">{wiki}</span><b>Wikipedia</b></a>
<a href="hayate:settings"><span class="badge">{settings}</span><b>設定</b></a>
</div>
</body></html>"#
    )
}

pub(super) fn licenses_html(settings: &Settings) -> String {
    let Palette {
        background,
        text,
        accent,
        ..
    } = appearance_palette(settings);
    let ui_font = settings.ui_font.css(false);
    let style = format!(
        "<style>html {{ font-family:{ui_font}; background:{background}; color:{text} }} a {{ color:{accent} }}</style>"
    );
    include_str!(concat!(env!("OUT_DIR"), "/open-source-licenses.html"))
        .replace("</head>", &format!("{style}</head>"))
        .replacen(
            "<main>",
            "<main><p><a href=\"hayate:settings\">設定に戻る</a></p>",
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
            let mut inspect = None;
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
                        "permissions" => inspect = Some((store, id)),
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
                        let permissions = inspect
                            .as_ref()
                            .filter(|(store, id)| &entry.store == store && &entry.id == id)
                            .map(|_| registry.permission_details(&entry.store, &entry.id));
                        extension_row(entry, confirm, permissions, &mut rows);
                    }
                }
                Err(_) => notice = "拡張機能の一覧を読み込めませんでした。",
            }
        }
        Err(error) => notice = error,
    }
    url.set_query(None);
    let settings = Settings::load();
    let ui_font = settings.ui_font.css(false);
    let palette = appearance_palette(&settings);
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
html {{ background:{background}; color:{text}; font:16px/1.5 {ui_font} }}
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

fn extension_row(
    entry: &Entry,
    confirm: bool,
    permissions: Option<std::io::Result<crate::extensions::permissions::Permissions>>,
    output: &mut String,
) {
    let link = |action: &str| {
        let mut url = Url::parse("hayate:extensions").unwrap();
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
    if let Some(permissions) = permissions.as_ref() {
        match permissions {
            Ok(permissions) => {
                output.push_str("<p>マニフェストで要求された権限</p><ul>");
                for line in permissions.lines() {
                    let _ = write!(output, "<li>{}</li>", escape_markup(&line));
                }
                output.push_str("</ul>");
            }
            Err(_) => output.push_str("<p>権限情報を読み込めませんでした。</p>"),
        }
    }
    if confirm {
        let _ = write!(
            output,
            r#"<p>この拡張機能を削除しますか？</p><div class="actions"><a href="{}">削除する</a><a href="hayate:extensions">キャンセル</a></div>"#,
            link("remove")
        );
    } else {
        let _ = write!(
            output,
            r#"<div class="actions"><a href="{}">{toggle_label}</a><a href="{}">削除…</a>"#,
            link(toggle),
            link("confirm-remove")
        );
        if permissions.is_none() {
            let _ = write!(
                output,
                r#"<a href="{}">要求された権限</a>"#,
                link("permissions")
            );
        } else {
            output.push_str(r#"<a href="hayate:extensions">権限を閉じる</a>"#);
        }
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

pub(crate) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn apps_html(entries: &str, notice: &str) -> String {
    let settings = Settings::load();
    let ui_font = settings.ui_font.css(false);
    let theme = appearance_palette(&settings);
    format!(
        r#"<!doctype html><html lang="ja"><meta charset="utf-8"><title>サイトアプリ</title>
<style>
html {{ background:{background}; color:{text}; font:16px/1.5 {ui_font} }}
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
