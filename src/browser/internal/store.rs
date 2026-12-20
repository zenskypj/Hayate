#[path = "store-guide.rs"]
mod guides;
#[path = "store-preview.rs"]
mod preview;
use super::*;
use crate::browser::settings::PRESETS;

pub(super) fn sets() -> Vec<serde_json::Value> {
    PRESETS
        .iter()
        .map(|&(id, title, description)| {
            let mut s = Settings::default();
            s.apply_module_preset(id);
            serde_json::json!({ "id":id,"title":title,"description":description,"values":s.module_selection()})
        })
        .collect()
}

// The condition describes what we can verify, independently of whether the
// user has switched this module on. Never infer availability from UI copy.
enum Requirement {
    BuiltIn,
    Parents(&'static str),
    Manual(&'static str),
    Display,
}

impl Requirement {
    fn check(&self) -> (&'static str, &'static str, Option<&'static str>) {
        match self {
            Self::BuiltIn => ("met", "Hayate 本体", None),
            Self::Parents(description) => ("met", description, None),
            Self::Manual(description) => ("unknown", description, None),
            Self::Display => {
                let description = "Linux（X11・FFmpeg）または Windows（同梱ヘルパー）";
                match crate::browser::permissions::DISPLAY_REQUIREMENTS.get() {
                    Some(Ok(())) => (
                        "met",
                        description,
                        Some("必要な共有ツールと画面を確認しました。"),
                    ),
                    Some(Err(reason)) => ("blocked", description, Some(reason.as_str())),
                    None => ("unknown", description, None),
                }
            }
        }
    }
}

struct ModuleInfo {
    category: &'static str,
    overview: &'static str,
    feature: &'static str,
    parents: &'static [&'static str],
    requirement: Requirement,
    guide: &'static str,
    artwork: &'static str,
}

fn listing(id: &str) -> ModuleInfo {
    use Requirement::*;
    let tabs = Parents("タブバーと複数タブ");
    let info =
        |category, overview, feature, parents: &'static [&'static str], requirement| ModuleInfo {
            category,
            overview,
            feature,
            parents,
            requirement,
            guide: guides::guide(id),
            artwork: preview::artwork(id),
        };
    match id.trim_start_matches("module_") {
        "translation" => info(
            "ツール",
            "ページの翻訳。",
            "訳文の表示を停止しても原文に戻せます。",
            &["ai_sidebar"],
            Manual("アシスタントと翻訳先の接続設定"),
        ),
        "gestures" => info(
            "操作",
            "マウスのサイドボタンで履歴を移動。",
            "戻る・進むをマウスから操作できます。",
            &["module_navigation"],
            Manual("戻る・進むと対応マウス"),
        ),
        "extension_store" => info(
            "ツール",
            "拡張ストアからの導入。",
            "既存の拡張を残してストアからの追加を停止できます。",
            &["module_extensions"],
            Manual("拡張機能とネット接続"),
        ),
        "diagnostics" => info(
            "データ",
            "未対応機能の診断記録。",
            "環境変数で指定したときだけ記録します。",
            &[],
            Manual("通常ウィンドウと書き込み可能な保存先"),
        ),
        "setup_motion" => info(
            "操作",
            "セットアップ時の演出。",
            "セットアップ画面で動きを抑えられます。",
            &[],
            BuiltIn,
        ),
        "setup_sound" => info(
            "操作",
            "セットアップ時の効果音。",
            "ページの音声とは別に切り替えます。",
            &[],
            Manual("音声出力デバイス"),
        ),
        "character" => info(
            "ツール",
            "案内役の表示。",
            "アシスタントの文章を残して画像を隠せます。",
            &[],
            BuiltIn,
        ),
        "tabs" => info(
            "タブ",
            "読みかけのページを残して、別のサイトへ。",
            "オフで単一ページに移行。複数開いている場合は残り1ページまで閉じてください。",
            &[],
            BuiltIn,
        ),
        "workspaces" => info(
            "タブ",
            "仕事と趣味のタブを別々に並べる。",
            "かばんのアイコンから作成・名前変更・切り替え。",
            &["module_tabs"],
            tabs,
        ),
        "split" => info(
            "タブ",
            "資料を見ながら、隣で作業。",
            "相手のタブを選び、仕切りをドラッグして幅を調整。",
            &["module_tabs"],
            Manual("同じワークスペース内の2タブ"),
        ),
        "preload" => info(
            "高速化",
            "次に読みたいページを一歩先に。",
            "同一サイトのリンク先に先行通信。通信量が増える場合があります。",
            &[],
            Manual("通常ウィンドウ・ネット接続"),
        ),
        "tab_search" => info(
            "タブ",
            "開いたままの資料をすぐに探す。",
            "タイトルや URL から候補を絞り込み。",
            &["module_tabs"],
            tabs,
        ),
        "restore" => info(
            "タブ",
            "次の起動時に続きから再開。",
            "前回のページを復元。入力内容の保存は保証されません。",
            &["module_tabs"],
            Manual("複数タブ・通常プロファイル"),
        ),
        "reopen" => info(
            "タブ",
            "閉じてしまったページをもう一度。",
            "閉じたタブを記録し、後から開き直せます。",
            &["module_tabs"],
            tabs,
        ),
        "navigation" => info(
            "操作",
            "ひとつ前のページへ、また先へ。",
            "ページ内の移動履歴を使うので、閲覧履歴の保存は不要です。",
            &[],
            BuiltIn,
        ),
        "reload" => info(
            "操作",
            "表示中の情報を最新に。",
            "ツールバーから同じ URL を再読み込み。",
            &[],
            BuiltIn,
        ),
        "menu" => info(
            "操作",
            "よく使う操作を一か所に。",
            "オフでも設定とホームはツールバーに残ります。",
            &[],
            BuiltIn,
        ),
        "suggestions" => info(
            "操作",
            "短い入力で目的のサイトへ。",
            "アドレスバーの入力に合わせて候補を表示。",
            &[],
            BuiltIn,
        ),
        "search" => info(
            "操作",
            "気になった言葉をそのまま入力。",
            "選択中の検索エンジンへ検索語を送信。",
            &[],
            Manual("検索エンジン・ネット接続"),
        ),
        "autofill" => info(
            "データ",
            "ログインの入力を短縮。",
            "保存済みのアカウントをフォームに入力。",
            &["module_passwords"],
            Manual("パスワード管理・保存済みの情報"),
        ),
        "download_history" => info(
            "データ",
            "昨日のファイルを一覧で探す。",
            "ダウンロードの記録を次回起動時にも復元。",
            &["module_downloads"],
            Manual("ダウンロード・通常プロファイル"),
        ),
        "audio" => info(
            "メディア",
            "音声ファイルをブラウザで聴く。",
            "外部プレーヤーを開かずに再生。",
            &[],
            Manual("対応音声形式・音声出力"),
        ),
        "video" => info(
            "メディア",
            "動画ファイルをその場で再生。",
            "オフにすると再生中の動画も停止します。",
            &[],
            Manual("対応動画形式・デコーダー"),
        ),
        "captions" => info(
            "メディア",
            "音を出せない場所でも内容を追う。",
            "映像の時間に合わせて字幕を表示。",
            &["module_video"],
            Manual("動画再生・字幕付きコンテンツ"),
        ),
        "home_search" => info(
            "操作",
            "ホームからすぐ調べもの。",
            "ページの検索欄から既定の検索先へ。",
            &[],
            Manual("検索エンジン・ネット接続"),
        ),
        "wallpaper" => info(
            "操作",
            "ホームに好きな景色を。",
            "新しいページの背景を写真で彩ります。",
            &[],
            BuiltIn,
        ),
        "frequent" => info(
            "データ",
            "いつものサイトをホームに。",
            "訪問したページからショートカットを表示。",
            &[],
            Manual("通常ウィンドウ・訪問記録"),
        ),
        "bookmarks" => info(
            "データ",
            "大切な場所にしおりを。",
            "ページを登録して一覧から再訪。",
            &[],
            BuiltIn,
        ),
        "history" => info(
            "データ",
            "調べた道筋を端末に残す。",
            "オフで新しい記録を停止。既存の履歴は残ります。",
            &[],
            Manual("通常プロファイル"),
        ),
        "history_list" => info(
            "データ",
            "過去に訪れたページを見返す。",
            "記録のオン・オフと独立して一覧を開けます。",
            &[],
            Manual("保存済みの閲覧履歴"),
        ),
        "find" => info(
            "操作",
            "長い文章からキーワードを発見。",
            "ページを離れず一致する箇所へ移動。",
            &[],
            Manual("検索できるテキスト"),
        ),
        "downloads" => info(
            "データ",
            "ウェブのファイルを端末へ。",
            "ブラウザでダウンロードの進行を管理。",
            &[],
            Manual("書き込み可能な保存先"),
        ),
        "passwords" => info(
            "データ",
            "ログイン情報を手元で管理。",
            "入力補助は別モジュールで選択できます。",
            &[],
            Manual("通常プロファイル・認証情報の保管先"),
        ),
        "extensions" => info(
            "ツール",
            "使い方に合った機能を追加。",
            "拡張の動作を確認するには新しいページで開き直してください。",
            &[],
            Manual("Hayate 対応の拡張機能"),
        ),
        "console" => info(
            "ツール",
            "動かないページの原因を調べる。",
            "ページが出力するメッセージやエラーを確認。",
            &[],
            BuiltIn,
        ),
        "updates" => info(
            "ツール",
            "新しいバージョンを見逃さずに。",
            "更新の有無を自動で確認。通知は個別に選べます。",
            &[],
            Manual("ネット接続"),
        ),
        "windows" => info(
            "操作",
            "別の画面にもページを広げる。",
            "単一ページでも新規リンクの行き先に指定できます。",
            &[],
            BuiltIn,
        ),
        "context" => info(
            "操作",
            "クリックした場所で操作を選ぶ。",
            "リンクや選択範囲に応じたメニューを表示。",
            &[],
            Manual("右クリック操作"),
        ),
        "print" => info(
            "ツール",
            "ページを紙の資料に。",
            "印刷画面から出力先を選択。",
            &[],
            Manual("OS の印刷機能"),
        ),
        "source" => info(
            "ツール",
            "ページの構造を読み解く。",
            "元の HTML をテキストで確認。",
            &[],
            Manual("HTML ページ"),
        ),
        "fullscreen" => info(
            "操作",
            "画面いっぱいにコンテンツを表示。",
            "ブラウザの操作部分を一時的に隠します。",
            &[],
            BuiltIn,
        ),
        "autoscroll" => info(
            "操作",
            "長い記事を一定のペースで読む。",
            "中クリック後のポインター位置で速度を調整。",
            &[],
            Manual("中ボタン付きマウス"),
        ),
        "tab_menu" => info(
            "タブ",
            "ページごとの操作をすぐ近くに。",
            "タブの右クリックで利用可能な操作を表示。",
            &["module_tabs"],
            tabs,
        ),
        "pin" => info(
            "タブ",
            "いつも使うタブに定位置を。",
            "タブのメニューから固定と解除を切り替え。",
            &["module_tabs", "module_tab_menu"],
            Parents("複数タブ・タブのメニュー"),
        ),
        "private_window" => info(
            "データ",
            "普段の閲覧環境と分けて開く。",
            "通常のプロファイルから独立したウィンドウを起動。",
            &[],
            BuiltIn,
        ),
        "save_page" => info(
            "データ",
            "あとで読むためにページを保存。",
            "現在のページをローカルファイルに書き出します。",
            &[],
            Manual("書き込み可能な保存先"),
        ),
        "task_manager" => info(
            "ツール",
            "ブラウザの負荷を確認。",
            "動作中の処理を一覧で確認できます。",
            &[],
            BuiltIn,
        ),
        "site_apps" => info(
            "ツール",
            "よく使うウェブサービスをアプリに。",
            "登録したサイトをまとめて管理。",
            &[],
            Manual("対応サイト"),
        ),
        "external_browser" => info(
            "ツール",
            "別のブラウザで表示を確認。",
            "現在の URL を外部アプリに渡します。",
            &[],
            Manual("外部ブラウザ"),
        ),
        "pdf" => info(
            "メディア",
            "文書をブラウザで読む。",
            "PDF リンクを開いてそのまま内容を確認。",
            &[],
            Manual("対応 PDF ファイル"),
        ),
        "webrtc" => info(
            "メディア",
            "ウェブでリアルタイムにやりとり。",
            "機器の利用はカメラとマイクで別々に管理。",
            &[],
            Manual("対応サイト・ネット接続"),
        ),
        "screen_share" => info(
            "メディア",
            "会議などで画面全体を映像として共有。",
            "共有先を毎回確認。カメラ・マイクとは別に停止できます。",
            &[],
            Display,
        ),
        "camera" => info(
            "メディア",
            "ビデオ通話に映像を届ける。",
            "オンにしてもサイトへの許可が必要です。",
            &[],
            Manual("カメラ機器・サイト権限"),
        ),
        "microphone" => info(
            "メディア",
            "ブラウザから声を届ける。",
            "サイトごとに音声入力の利用を許可。",
            &[],
            Manual("音声入力機器・サイト権限"),
        ),
        "notifications" => info(
            "ツール",
            "サイトからのお知らせを受け取る。",
            "許可したサイトの通知だけを表示。",
            &[],
            Manual("通知対応環境・サイト権限"),
        ),
        "update_notifications" => info(
            "ツール",
            "更新の準備ができたらお知らせ。",
            "ウェブサイトの通知とは別に切り替えられます。",
            &["module_updates"],
            Parents("更新の自動確認"),
        ),
        "zoom" => info(
            "操作",
            "細かい文字を読みやすい大きさに。",
            "ページの拡大・縮小を操作。",
            &[],
            BuiltIn,
        ),
        "bookmarks_bar" => info(
            "データ",
            "お気に入りにワンクリックで移動。",
            "ホームだけに表示して閲覧中は広々と。",
            &["module_bookmarks"],
            Parents("ブックマーク管理"),
        ),
        "prewarm_tabs" => info(
            "高速化",
            "次のタブを開く前に準備。",
            "待機プロセスを1つ確保するためメモリを使います。",
            &["module_tabs"],
            tabs,
        ),
        "discard_after_minutes" => info(
            "高速化",
            "使っていないタブのメモリを解放。",
            "背景タブを休止し、選び直したときに読み込みます。",
            &["module_tabs"],
            tabs,
        ),
        "video_acceleration" => info(
            "高速化",
            "動画の処理を GPU で補助。",
            "対応する動画でハードウェアデコードを使用。",
            &["module_video"],
            Manual("動画再生・対応 GPU とドライバー"),
        ),
        "ai_sidebar" => info(
            "ツール",
            "ページを見ながらアシスタントに相談。",
            "端末内の操作と外部 AI 接続を選べます。",
            &[],
            Manual("AI 接続時はネット接続と接続設定"),
        ),
        _ => unreachable!("missing module listing: {id}"),
    }
}

const CATEGORIES: &[(&str, &str)] = &[
    (
        "タブ",
        include_str!("../../assets/material-symbols/tab.svg"),
    ),
    (
        "高速化",
        include_str!("../../assets/material-symbols/refresh.svg"),
    ),
    (
        "操作",
        include_str!("../../assets/material-symbols/search.svg"),
    ),
    (
        "データ",
        include_str!("../../assets/material-symbols/bookmark.svg"),
    ),
    (
        "メディア",
        include_str!("../../assets/material-symbols/fullscreen.svg"),
    ),
    (
        "ツール",
        include_str!("../../assets/material-symbols/extension.svg"),
    ),
];

fn switch(id: &str, label: &str, on: bool) -> String {
    let options = choices([("1", "オン", on), ("0", "オフ", !on)]);
    format!(
        r#"<div class="field"><label for="toggle-{id}">{label}</label>
<select hidden id="{id}" name="{id}">{options}</select>
<button id="toggle-{id}" type="button" role="switch" class="switch" aria-label="{label}" aria-checked="{on}"><span class="on">オン</span><span class="off">オフ</span><i><b></b></i></button></div>"#
    )
}

fn card(id: &str, field: &str) -> String {
    let ModuleInfo {
        category,
        overview,
        feature,
        parents,
        requirement,
        guide,
        artwork,
    } = listing(id);
    let parents = parents.join(" ");
    let (check, needs, reason) = requirement.check();
    let status = crate::browser::escape_markup(reason.unwrap_or_default());
    let index = CATEGORIES.iter().position(|c| c.0 == category).unwrap();
    let svg = match id {
        "module_workspaces" => include_str!("../../assets/workspaces.svg"),
        "module_split" => include_str!("../../assets/split.svg"),
        "module_downloads" | "module_download_history" => {
            include_str!("../../assets/material-symbols/download.svg")
        }
        "module_bookmarks" | "bookmarks_bar" => {
            include_str!("../../assets/material-symbols/bookmarks.svg")
        }
        "module_navigation" => include_str!("../../assets/material-symbols/arrow_back.svg"),
        "module_menu" | "module_tab_menu" | "module_context" => {
            include_str!("../../assets/material-symbols/more_vert.svg")
        }
        "module_passwords" | "module_private_window" | "module_autofill" => {
            include_str!("../../assets/material-symbols/lock.svg")
        }
        "module_history" | "module_history_list" | "module_reopen" | "module_restore" => {
            include_str!("../../assets/material-symbols/history.svg")
        }
        "module_find" | "module_tab_search" => {
            include_str!("../../assets/material-symbols/find_in_page.svg")
        }
        "module_reload" | "module_updates" => {
            include_str!("../../assets/material-symbols/refresh.svg")
        }
        "module_preload" => include_str!("../../assets/material-symbols/link.svg"),
        "module_fullscreen" => include_str!("../../assets/material-symbols/fullscreen.svg"),
        "module_site_apps" => include_str!("../../assets/material-symbols/install_desktop.svg"),
        "module_pdf" => include_str!("../../assets/material-symbols/menu_book.svg"),
        "module_external_browser" | "module_webrtc" => {
            include_str!("../../assets/material-symbols/language.svg")
        }
        _ => CATEGORIES[index].1,
    };
    let icon = decorative_symbol(svg).replace("stroke=\"black\"", "stroke=\"currentColor\"");
    let search =
        crate::browser::escape_markup(&format!("{category} {id} {overview} {feature} {needs}"));
    format!(
        r##"<article data-check="{check}" data-needs="{needs}" data-status="{status}" data-parents="{parents}" data-search="{search}" class="module tile-{index}" data-category="{category}" data-item="{id}">
<div class="module-head"><div class="badge">{icon}{category}</div><a class="details" href="#about-{id}">詳細を見る　›</a></div>{field}
<div class="extra"><div class="summary">
<svg class="preview" role="img" aria-label="利用イメージ" viewBox="0 0 260 132" xmlns="http://www.w3.org/2000/svg">
<rect width="260" height="132" rx="16" fill="#143853"/>
<circle cx="222" cy="111" r="96" fill="#19586a"/>
<rect x="25" y="15" width="210" height="102" rx="9" fill="#f1fafc"/>
<path d="M25 35H235" stroke="#ccdfe9"/>
<path d="M37 25H39M46 25H48M55 25H57" stroke="#2b879a" stroke-width="4" stroke-linecap="round"/>
<path d="M40 53H85M40 66H78M40 79H87M40 92H66" stroke="#a5c8dd" stroke-width="6" stroke-linecap="round"/>
<rect x="104" y="42" width="120" height="68" rx="7" fill="#13696b"/>
<path transform="translate(114 44)" d="{artwork}" stroke="#afffea" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
</svg>
<div><h4>利用条件</h4><strong class="verdict" role="status"></strong><div class="advice"></div></div></div><div class="specs"></div><h4>概要と特徴</h4></div>
<p class="overview">{overview}</p><p class="feature">{feature}</p>
<div class="extra"><h4>使い方</h4><p>{guide}</p></div>
<div class="extra"><h4>一緒に使えるモジュール</h4><div class="related"></div></div></article>"##
    )
}

pub(in crate::browser) fn module_store(settings: &Settings, fragment: Option<&str>) -> String {
    let mut cards = String::new();
    let mut entries = settings.modules.entries().collect::<Vec<_>>();
    entries.sort_by_key(|e| match e.0 {
        "module_tabs" => 0,
        "module_workspaces" => 1,
        "module_preload" => 2,
        _ => 3,
    });
    for (name, label, on) in entries {
        let label = label.split('（').next().unwrap_or(label);
        let field = switch(name, label, on);
        cards.push_str(&card(name, &field));
    }
    let bar = select(
        "bookmarks_bar",
        "ブックマークバー",
        &choices(
            BookmarksBar::OPTIONS
                .map(|(mode, key, label)| (key, label, mode == settings.bookmarks_bar)),
        ),
    );
    let assist_mode = select(
        "ai_sidebar",
        "アシスタント",
        &choices([
            ("0", "オフ", !settings.ai_sidebar),
            ("2", "端末内", settings.ai_sidebar && settings.local_assist),
            (
                "1",
                "AI 接続",
                settings.ai_sidebar && !settings.local_assist,
            ),
        ]),
    );

    for (name, field) in [
        ("bookmarks_bar", bar),
        (
            "prewarm_tabs",
            switch(
                "prewarm_tabs",
                "新規タブ用プロセスの事前起動",
                settings.prewarm_tabs,
            ),
        ),
        ("discard_after_minutes", discard_field(settings)),
        (
            "video_acceleration",
            switch(
                "video_acceleration",
                "動画のハードウェアアクセラレーション",
                settings.video_acceleration,
            ),
        ),
        ("ai_sidebar", assist_mode),
    ] {
        cards.push_str(&card(name, &field));
    }
    let links = links_field(settings);
    let has_previous = settings.previous_modules.is_some();
    let detail = fragment
        .and_then(|f| f.strip_prefix("about-"))
        .filter(|id| id.len() <= 64 && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
    let navigation = settings_navigation();
    let css = include_str!("store.css");
    let common = include_str!("settings.css");
    let script = include_str!("store.js");
    let sets = serde_json::to_string(&sets()).unwrap();
    let detail = serde_json::to_string(&detail).unwrap();
    let previous = serde_json::to_string(&settings.previous_modules).unwrap();
    let font = settings.ui_font.css(false);
    let colors = appearance_colors(settings.theme, settings.appearance_style);
    let night = if settings.theme == Theme::Dark {
        " night"
    } else {
        ""
    };
    let search_icon = decorative_symbol(include_str!("../../assets/material-symbols/search.svg"));
    let back_icon = decorative_symbol(include_str!("../../assets/material-symbols/arrow_back.svg"));
    let art = include_str!("store-art.svg");

    let options = choices(
        std::iter::once(("custom", "個別に選択", true))
            .chain(has_previous.then_some(("previous", "直前の保存構成に戻す", false)))
            .chain(PRESETS.iter().map(|&(id, title, _)| (id, title, false))),
    );
    let mut filters = String::new();
    for label in std::iter::once("すべて").chain(CATEGORIES.iter().map(|c| c.0)) {
        let _ = write!(
            filters,
            r#"<button type="button" data-filter="{label}" aria-pressed="{}">{label}</button>"#,
            label == "すべて"
        );
    }
    format!(
        r##"<!doctype html><html lang="ja"><head><meta charset="utf-8"><title>モジュールストア</title>
<style>html {{ --ui-font:{font}; {colors} }} {common} {css}</style></head>
<body class="preferences store{night}"><main class="store-shell">
<header class="store-bar"><a href="hayate:settings">{back_icon}設定に戻る</a>
<div class="store-brand">Hayate<span> / </span>モジュールストア</div>
<div class="counter"><i></i>オン <strong id="total"></strong></div></header>
<section class="collection">
<div class="skyline">{art}<div class="edition">HAYATE　 /　 MODULES</div>
<h1>モジュールストア</h1>
<div class="lookup">{search_icon}<input id="module-query" type="search" aria-label="モジュールを検索" placeholder="機能名やキーワードで検索" maxlength="100">
<button type="button" id="clear-query" aria-label="検索をクリア" hidden>×</button></div></div>
</section>
<form id="settings-edit" class="setting-form" action="hayate:modules">
<p id="save-status" class="feedback" role="alert" hidden></p>
<div class="filters">
<div class="selection"><div class="field"><label for="sets">セットから選ぶ</label><select id="sets">{options}</select></div>
<p id="set-note" role="status">使い方に合うセットを選んで、機能ごとに調整できます。</p></div>
<div class="filter-row"><div class="categories" role="group" aria-label="カテゴリ">{filters}</div>
<div class="states" role="group" aria-label="使用状態"><button type="button" data-state="all" aria-pressed="true">すべて</button><button type="button" data-state="on" aria-pressed="false">オン</button><button type="button" data-state="off" aria-pressed="false">オフ</button></div></div>
<div class="results"><h2 id="category-title">すべての機能</h2><span id="result-count" role="status"></span><button type="button" id="reset-filter" hidden>絞り込みを解除</button></div>
</div>
<p id="no-results" hidden>一致するモジュールがありません。検索語や絞り込みを変更してください。</p>
<div id="detail-bar" hidden><a href="#catalog">{back_icon}一覧に戻る</a></div>
<div hidden><table id="module-info" aria-label="モジュール情報"><tbody>
<tr><th scope="row">カテゴリ</th><td class="group-name"></td></tr>
<tr><th scope="row">親モジュール</th><td class="parents"></td></tr>
<tr><th scope="row">システム要件</th><td class="requirements"></td></tr>
<tr><th scope="row">含まれるセット</th><td class="included"></td></tr>
</tbody></table></div>
<div class="catalog">{cards}</div>
<section id="link-policy" class="setting-card"><h3>新規タブを指定したリンク</h3>
<p class="note">タブがオンなら新規タブで開きます。別ウィンドウを選ぶ場合は「追加ウィンドウ」もオンにしてください。</p>{links}</section>
</form></main>{navigation}<script>({script})({sets},{detail},{previous})</script></body></html>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Network;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn every_module_has_unique_art_and_resolvable_parents() {
        let html = module_store(&Settings::default(), None);
        let mut art = std::collections::HashSet::new();
        for item in html.split("data-item=\"").skip(1) {
            let id = item.split('"').next().unwrap();
            let path = preview::artwork(id);
            assert!(path.starts_with('M') && art.insert(path), "{id}");
            assert!(
                item.split("</article>")
                    .next()
                    .unwrap()
                    .contains("class=\"preview\"")
            );
            for parent in listing(id).parents {
                assert_ne!(id, *parent);
                assert!(html.contains(&format!("data-item=\"{parent}\"")));
            }
        }
        assert_eq!(art.len(), 62);
        assert!(listing("module_screen_share").parents.is_empty());
    }

    #[test]
    fn standalone_store_combines_filters_and_keeps_them_on_return() {
        let network = Network::default().with_interactive_loading();
        let cancel = AtomicBool::new(false);
        let settings = network
            .load(crate::browser::address("hayate:settings").unwrap(), &cancel)
            .unwrap();
        let url = settings
            .document()
            .walk(crate::html::Document::ROOT)
            .filter_map(|(id, _)| settings.link(id))
            .find(|url| url.as_str() == "hayate:modules")
            .unwrap();
        let mut page = network.load(url, &cancel).unwrap();
        assert_eq!(page.url().as_str(), "hayate:modules");
        assert!(!page.settings_changed());
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
        page.scripts().evaluate(r#"
            const input = document.getElementById('module-query');
            const share = document.getElementById('module_screen_share').closest('article');
            input.value='画面共有';
            input.dispatchEvent(new Event('input',{bubbles:true}));
            document.querySelector('[data-filter="メディア"]').click();
            if(share.hidden || !document.getElementById('module_tabs').closest('article').hidden)throw Error('filter');
            share.querySelector('.details').click();
            document.querySelector('#detail-bar a').click();
            if(input.value!=='画面共有'||share.hidden)throw Error('back');
        "#).unwrap();
        assert!(!page.settings_changed());
        page.scripts()
            .evaluate(
                r#"
            const sw=share.querySelector('.switch');
            const value=sw.getAttribute('aria-checked');
            sw.click();
            if(sw.getAttribute('aria-checked')===value)throw Error('switch');
            document.querySelector(value==='true'?'[data-state="on"]':'[data-state="off"]').click();
            if(!share.hidden)throw Error('state');
            document.getElementById('reset-filter').click();
            if(share.hidden || input.value!=='')throw Error('reset');
        "#,
            )
            .unwrap();
        assert!(page.settings_changed());
    }

    #[test]
    fn missing_parent_links_and_condition_checks_follow_changes() {
        let mut settings = Settings::default();
        settings.apply_module_preset("minimal");
        let mut page = crate::browser::Page::internal(
            Url::parse("hayate:modules#about-module_workspaces").unwrap(),
            module_store(&settings, Some("about-module_workspaces")),
        );
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
        page.scripts().evaluate(r#"
            const workspace=document.getElementById('module_workspaces').closest('article');
            const verdict=()=>workspace.querySelector('.verdict').textContent;
            const missing=workspace.querySelector('.parents a');
            if(verdict()!=='条件未達'||!missing.textContent.includes('オフ'))throw Error('missing');
            missing.click();
            document.getElementById('toggle-module_tabs').click();
            document.querySelector('#detail-bar a').click();
            workspace.querySelector('.details').click();
            if(verdict()!=='条件を満たしています'||!workspace.querySelector('.parents a').textContent.includes('オン'))throw Error('met');
            document.querySelector('#detail-bar a').click();
            const camera=document.getElementById('module_camera').closest('article');
            camera.querySelector('.details').click();
            if(camera.querySelector('.verdict').textContent!=='要確認')throw Error('manual');
        "#).unwrap();
    }

    #[test]
    fn detail_links_open_the_selected_module() {
        let network = Network::default().with_interactive_loading();
        let mut page = network
            .load(
                Url::parse("hayate:settings?section=modules#about-module_workspaces").unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(
            page.url().as_str(),
            "hayate:modules#about-module_workspaces"
        );
        page.scripts().evaluate(r#"
            const card=document.getElementById('module_workspaces').closest('article');
            if (document.getElementById('detail-bar').hidden || card.hidden || !card.textContent.includes('かばん')) throw new Error('direct');
            const parent=card.querySelector('.parents a');
            if(parent.getAttribute('href')!=='#about-module_tabs'||!parent.textContent.includes('オン'))throw Error('parent');
            parent.click();
            if (!card.hidden || document.getElementById('module_tabs').closest('article').hidden) throw new Error('related');
        "#).unwrap();
    }

    #[test]
    fn filter_and_customize_a_set() {
        let network = Network::default().with_interactive_loading();
        let mut page = network
            .load(
                Url::parse("hayate:settings?section=modules").unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(
            page.scripts().errors().is_empty(),
            "{:?}",
            page.scripts().errors()
        );
        page.scripts().evaluate(r#"
            const byId = id=>document.getElementById(id);
            const choose = id=>{
                byId('sets').value=id;
                byId('sets').dispatchEvent(new Event('change',{bubbles:true}));
            };
            choose('minimal');
            if (byId('total').textContent!=='0 / 62') throw new Error('minimal '+byId('total').textContent);
            choose('full');
            if (byId('total').textContent!=='62 / 62' || byId('ai_sidebar').value!=='2') throw new Error('full');
        "#).unwrap();
        page.scripts().evaluate(r#"
            choose('work');
            document.querySelector('[data-filter="タブ"]').click();
            if (!byId('module_audio').closest('article').hidden || byId('module_split').closest('article').hidden) throw new Error('filter');
            if (byId('module_split').value!=='1' || byId('discard_after_minutes').value!=='15') throw new Error('work');
            byId('module_tabs').value='0';
            byId('module_tabs').dispatchEvent(new Event('change',{bubbles:true}));
            if (byId('sets').value!=='custom') throw new Error('custom');
        "#).unwrap();
        page.scripts().evaluate(r#"
            const tabCard=byId('module_tabs').closest('article');
            tabCard.querySelector('.details').click();
            if (byId('detail-bar').hidden || !tabCard.querySelector('.included').textContent.includes('仕事')) throw new Error('detail');
            byId('detail-bar').querySelector('a').click();
            if (!byId('detail-bar').hidden || byId('module_tabs').value!=='0' || !byId('module_audio').closest('article').hidden) throw new Error('list');
        "#).unwrap();
    }
}
