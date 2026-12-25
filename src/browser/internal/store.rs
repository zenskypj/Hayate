#[path = "store-guide.rs"]
mod guides;
#[path = "store-preview.rs"]
mod preview;
use super::*;
use crate::browser::settings::presets;

pub(super) fn sets() -> Vec<serde_json::Value> {
    presets()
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
            Self::BuiltIn => ("met", crate::ui!("Hayate 本体", "Built into Hayate"), None),
            Self::Parents(description) => ("met", description, None),
            Self::Manual(description) => ("unknown", description, None),
            Self::Display => {
                let description = crate::ui!(
                    "Linux（X11・FFmpeg）または Windows（同梱ヘルパー）",
                    "Linux (X11 and FFmpeg) or Windows (bundled helper)"
                );
                match crate::browser::permissions::DISPLAY_REQUIREMENTS.get() {
                    Some(Ok(())) => (
                        "met",
                        description,
                        Some(crate::ui!(
                            "必要な共有ツールと画面を確認しました。",
                            "Screen and required sharing tools detected."
                        )),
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
    let tabs = Parents(crate::ui!(
        "タブバーと複数タブ",
        "Tab bar and multiple tabs"
    ));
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
            crate::ui!("ツール", "Tools"),
            crate::ui!("ページの翻訳。", "Translate pages."),
            crate::ui!(
                "訳文の表示を停止しても原文に戻せます。",
                "Switch back to the original page at any time."
            ),
            &["ai_sidebar"],
            Manual(crate::ui!(
                "アシスタントと翻訳先の接続設定",
                "Assistant and a configured translation provider"
            )),
        ),
        "gestures" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "マウスのサイドボタンで履歴を移動。",
                "Navigate with your mouse side buttons."
            ),
            crate::ui!(
                "戻る・進むをマウスから操作できます。",
                "Go back and forward with your mouse."
            ),
            &["module_navigation"],
            Manual(crate::ui!(
                "戻る・進むと対応マウス",
                "Navigation controls and a compatible mouse"
            )),
        ),
        "extension_store" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!("拡張ストアからの導入。", "Install extensions from stores."),
            crate::ui!(
                "既存の拡張を残してストアからの追加を停止できます。",
                "Block new store installations without removing existing extensions."
            ),
            &["module_extensions"],
            Manual(crate::ui!(
                "拡張機能とネット接続",
                "Extensions and internet access"
            )),
        ),
        "diagnostics" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("未対応機能の診断記録。", "Log unsupported features."),
            crate::ui!(
                "環境変数で指定したときだけ記録します。",
                "Only logs when enabled by environment variable."
            ),
            &[],
            Manual(crate::ui!(
                "通常ウィンドウと書き込み可能な保存先",
                "Regular window and writable storage"
            )),
        ),
        "setup_motion" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("セットアップ時の演出。", "Setup animations."),
            crate::ui!(
                "セットアップ画面で動きを抑えられます。",
                "Reduce motion during setup."
            ),
            &[],
            BuiltIn,
        ),
        "setup_sound" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("セットアップ時の効果音。", "Setup sound effects."),
            crate::ui!(
                "ページの音声とは別に切り替えます。",
                "Control these separately from page audio."
            ),
            &[],
            Manual(crate::ui!("音声出力デバイス", "Audio output device")),
        ),
        "character" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!("案内役の表示。", "Show your guide."),
            crate::ui!(
                "アシスタントの文章を残して画像を隠せます。",
                "Hide the avatar while keeping assistant text."
            ),
            &[],
            BuiltIn,
        ),
        "tabs" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!(
                "読みかけのページを残して、別のサイトへ。",
                "Keep your place while opening another site."
            ),
            crate::ui!(
                "オフで単一ページに移行。複数開いている場合は残り1ページまで閉じてください。",
                "Turn off for single-page mode. Close all but one page first."
            ),
            &[],
            BuiltIn,
        ),
        "workspaces" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!(
                "仕事と趣味のタブを別々に並べる。",
                "Separate work and personal tabs."
            ),
            crate::ui!(
                "かばんのアイコンから作成・名前変更・切り替え。",
                "Use the briefcase to create, rename or switch workspaces."
            ),
            &["module_tabs"],
            tabs,
        ),
        "split" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!(
                "資料を見ながら、隣で作業。",
                "Keep reference material beside your work."
            ),
            crate::ui!(
                "相手のタブを選び、仕切りをドラッグして幅を調整。",
                "Choose a second tab and drag the divider to resize."
            ),
            &["module_tabs"],
            Manual(crate::ui!(
                "同じワークスペース内の2タブ",
                "Two tabs in one workspace"
            )),
        ),
        "preload" => info(
            crate::ui!("高速化", "Performance"),
            crate::ui!(
                "次に読みたいページを一歩先に。",
                "Get a head start on the next page."
            ),
            crate::ui!(
                "同一サイトのリンク先に先行通信。通信量が増える場合があります。",
                "Preload same-site links. This may use more data."
            ),
            &[],
            Manual(crate::ui!(
                "通常ウィンドウ・ネット接続",
                "Regular window and internet access"
            )),
        ),
        "tab_search" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!(
                "開いたままの資料をすぐに探す。",
                "Find an open tab quickly."
            ),
            crate::ui!(
                "タイトルや URL から候補を絞り込み。",
                "Filter by title or URL."
            ),
            &["module_tabs"],
            tabs,
        ),
        "restore" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!("次の起動時に続きから再開。", "Pick up where you left off."),
            crate::ui!(
                "前回のページを復元。入力内容の保存は保証されません。",
                "Restore previous pages. Form entries may be lost."
            ),
            &["module_tabs"],
            Manual(crate::ui!(
                "複数タブ・通常プロファイル",
                "Multiple tabs and a regular profile"
            )),
        ),
        "reopen" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!(
                "閉じてしまったページをもう一度。",
                "Return to a closed page."
            ),
            crate::ui!(
                "閉じたタブを記録し、後から開き直せます。",
                "Keep track of closed tabs to reopen them."
            ),
            &["module_tabs"],
            tabs,
        ),
        "navigation" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("ひとつ前のページへ、また先へ。", "Go back and forward."),
            crate::ui!(
                "ページ内の移動履歴を使うので、閲覧履歴の保存は不要です。",
                "Uses tab navigation without saving browsing history."
            ),
            &[],
            BuiltIn,
        ),
        "reload" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("表示中の情報を最新に。", "Refresh the current page."),
            crate::ui!(
                "ツールバーから同じ URL を再読み込み。",
                "Reload the same URL from the toolbar."
            ),
            &[],
            BuiltIn,
        ),
        "menu" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("よく使う操作を一か所に。", "Keep common actions together."),
            crate::ui!(
                "オフでも設定とホームはツールバーに残ります。",
                "Home and Settings stay on the toolbar when disabled."
            ),
            &[],
            BuiltIn,
        ),
        "suggestions" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "短い入力で目的のサイトへ。",
                "Reach sites with fewer keystrokes."
            ),
            crate::ui!(
                "アドレスバーの入力に合わせて候補を表示。",
                "Show suggestions as you type in the address bar."
            ),
            &[],
            BuiltIn,
        ),
        "search" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "気になった言葉をそのまま入力。",
                "Search directly from the address bar."
            ),
            crate::ui!(
                "選択中の検索エンジンへ検索語を送信。",
                "Send queries to your selected search engine."
            ),
            &[],
            Manual(crate::ui!(
                "検索エンジン・ネット接続",
                "Search engine and internet access"
            )),
        ),
        "autofill" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("ログインの入力を短縮。", "Sign in faster."),
            crate::ui!(
                "保存済みのアカウントをフォームに入力。",
                "Fill forms with saved accounts."
            ),
            &["module_passwords"],
            Manual(crate::ui!(
                "パスワード管理・保存済みの情報",
                "Password manager and a saved login"
            )),
        ),
        "download_history" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("昨日のファイルを一覧で探す。", "Find earlier downloads."),
            crate::ui!(
                "ダウンロードの記録を次回起動時にも復元。",
                "Restore download records on startup."
            ),
            &["module_downloads"],
            Manual(crate::ui!(
                "ダウンロード・通常プロファイル",
                "Downloads and a regular profile"
            )),
        ),
        "audio" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!(
                "音声ファイルをブラウザで聴く。",
                "Listen to audio in the browser."
            ),
            crate::ui!(
                "外部プレーヤーを開かずに再生。",
                "Play without opening an external player."
            ),
            &[],
            Manual(crate::ui!(
                "対応音声形式・音声出力",
                "Supported audio format and output device"
            )),
        ),
        "video" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!("動画ファイルをその場で再生。", "Play video files in place."),
            crate::ui!(
                "オフにすると再生中の動画も停止します。",
                "Turning this off stops active video playback."
            ),
            &[],
            Manual(crate::ui!(
                "対応動画形式・デコーダー",
                "Supported video format and decoder"
            )),
        ),
        "captions" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!(
                "音を出せない場所でも内容を追う。",
                "Follow videos without sound."
            ),
            crate::ui!(
                "映像の時間に合わせて字幕を表示。",
                "Show subtitles in sync with video."
            ),
            &["module_video"],
            Manual(crate::ui!(
                "動画再生・字幕付きコンテンツ",
                "Video playback and subtitled content"
            )),
        ),
        "home_search" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("ホームからすぐ調べもの。", "Search from Home."),
            crate::ui!(
                "ページの検索欄から既定の検索先へ。",
                "Use the home search box with your default provider."
            ),
            &[],
            Manual(crate::ui!(
                "検索エンジン・ネット接続",
                "Search engine and internet access"
            )),
        ),
        "wallpaper" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("ホームに好きな景色を。", "Personalize Home."),
            crate::ui!(
                "新しいページの背景を写真で彩ります。",
                "Use a photo as your new tab background."
            ),
            &[],
            BuiltIn,
        ),
        "frequent" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("いつものサイトをホームに。", "Keep familiar sites on Home."),
            crate::ui!(
                "訪問したページからショートカットを表示。",
                "Show shortcuts based on visits."
            ),
            &[],
            Manual(crate::ui!(
                "通常ウィンドウ・訪問記録",
                "Regular window and visits"
            )),
        ),
        "bookmarks" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("大切な場所にしおりを。", "Bookmark pages."),
            crate::ui!(
                "ページを登録して一覧から再訪。",
                "Save pages and revisit them from a list."
            ),
            &[],
            BuiltIn,
        ),
        "history" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("調べた道筋を端末に残す。", "Keep a local record of visits."),
            crate::ui!(
                "オフで新しい記録を停止。既存の履歴は残ります。",
                "Turning this off stops new entries and keeps existing history."
            ),
            &[],
            Manual(crate::ui!("通常プロファイル", "Regular profile")),
        ),
        "history_list" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("過去に訪れたページを見返す。", "Revisit earlier pages."),
            crate::ui!(
                "記録のオン・オフと独立して一覧を開けます。",
                "Browse history even when recording is off."
            ),
            &[],
            Manual(crate::ui!("保存済みの閲覧履歴", "Saved browsing history")),
        ),
        "find" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "長い文章からキーワードを発見。",
                "Find words in long documents."
            ),
            crate::ui!(
                "ページを離れず一致する箇所へ移動。",
                "Jump to matches on this page."
            ),
            &[],
            Manual(crate::ui!("検索できるテキスト", "Searchable text")),
        ),
        "downloads" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("ウェブのファイルを端末へ。", "Save files from the web."),
            crate::ui!(
                "ブラウザでダウンロードの進行を管理。",
                "Manage download progress in Hayate."
            ),
            &[],
            Manual(crate::ui!("書き込み可能な保存先", "Writable destination")),
        ),
        "passwords" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("ログイン情報を手元で管理。", "Manage logins locally."),
            crate::ui!(
                "入力補助は別モジュールで選択できます。",
                "Enable autofill separately."
            ),
            &[],
            Manual(crate::ui!(
                "通常プロファイル・認証情報の保管先",
                "Regular profile and credential storage"
            )),
        ),
        "extensions" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "使い方に合った機能を追加。",
                "Add features with extensions."
            ),
            crate::ui!(
                "拡張の動作を確認するには新しいページで開き直してください。",
                "Open a fresh page to test extensions."
            ),
            &[],
            Manual(crate::ui!(
                "Hayate 対応の拡張機能",
                "Compatible Hayate extensions"
            )),
        ),
        "console" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!("動かないページの原因を調べる。", "Investigate page issues."),
            crate::ui!(
                "F12 で DOM、通信、描画、JavaScript のログを調査。",
                "Press F12 to inspect the DOM, network, rendering and JavaScript logs."
            ),
            &[],
            BuiltIn,
        ),
        "updates" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!("新しいバージョンを見逃さずに。", "Stay up to date."),
            crate::ui!(
                "更新の有無を自動で確認。通知は個別に選べます。",
                "Check for updates automatically. Alerts are optional."
            ),
            &[],
            Manual(crate::ui!("ネット接続", "Internet connection")),
        ),
        "windows" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "別の画面にもページを広げる。",
                "Open pages on another screen."
            ),
            crate::ui!(
                "単一ページでも新規リンクの行き先に指定できます。",
                "Open links in another window even in single-page mode."
            ),
            &[],
            BuiltIn,
        ),
        "context" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "クリックした場所で操作を選ぶ。",
                "Access actions where you click."
            ),
            crate::ui!(
                "リンクや選択範囲に応じたメニューを表示。",
                "Show commands for links and selected content."
            ),
            &[],
            Manual(crate::ui!("右クリック操作", "Right-click support")),
        ),
        "print" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!("ページを紙の資料に。", "Print web pages."),
            crate::ui!(
                "印刷画面から出力先を選択。",
                "Choose a destination in the print dialog."
            ),
            &[],
            Manual(crate::ui!("OS の印刷機能", "System printing support")),
        ),
        "source" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "ページの構造を読み解く。",
                "Explore the structure of a page."
            ),
            crate::ui!(
                "元の HTML をテキストで確認。",
                "Read the original HTML as text."
            ),
            &[],
            Manual(crate::ui!("HTML ページ", "HTML page")),
        ),
        "fullscreen" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!("画面いっぱいにコンテンツを表示。", "Use the entire screen."),
            crate::ui!(
                "ブラウザの操作部分を一時的に隠します。",
                "Temporarily hide browser controls."
            ),
            &[],
            BuiltIn,
        ),
        "autoscroll" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "長い記事を一定のペースで読む。",
                "Scroll through long articles at a steady pace."
            ),
            crate::ui!(
                "中クリック後のポインター位置で速度を調整。",
                "Middle-click and move the pointer to adjust speed."
            ),
            &[],
            Manual(crate::ui!("中ボタン付きマウス", "Mouse with middle button")),
        ),
        "tab_menu" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!("ページごとの操作をすぐ近くに。", "Keep tab actions close."),
            crate::ui!(
                "タブの右クリックで利用可能な操作を表示。",
                "Right-click a tab to see available actions."
            ),
            &["module_tabs"],
            tabs,
        ),
        "pin" => info(
            crate::ui!("タブ", "Tabs"),
            crate::ui!(
                "いつも使うタブに定位置を。",
                "Keep important tabs in place."
            ),
            crate::ui!(
                "タブのメニューから固定と解除を切り替え。",
                "Pin or unpin from the tab menu."
            ),
            &["module_tabs", "module_tab_menu"],
            Parents(crate::ui!(
                "複数タブ・タブのメニュー",
                "Multiple tabs and tab menus"
            )),
        ),
        "private_window" => info(
            crate::ui!("データ", "Data"),
            crate::ui!(
                "普段の閲覧環境と分けて開く。",
                "Browse separately from your regular session."
            ),
            crate::ui!(
                "通常のプロファイルから独立したウィンドウを起動。",
                "Open a window isolated from your regular profile."
            ),
            &[],
            BuiltIn,
        ),
        "save_page" => info(
            crate::ui!("データ", "Data"),
            crate::ui!("あとで読むためにページを保存。", "Save pages for later."),
            crate::ui!(
                "現在のページをローカルファイルに書き出します。",
                "Write the current page to a local file."
            ),
            &[],
            Manual(crate::ui!("書き込み可能な保存先", "Writable destination")),
        ),
        "task_manager" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!("ブラウザの負荷を確認。", "Monitor browser activity."),
            crate::ui!(
                "動作中の処理を一覧で確認できます。",
                "See a list of running tasks."
            ),
            &[],
            BuiltIn,
        ),
        "site_apps" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "よく使うウェブサービスをアプリに。",
                "Use websites as apps."
            ),
            crate::ui!(
                "登録したサイトをまとめて管理。",
                "Manage installed sites in one place."
            ),
            &[],
            Manual(crate::ui!("対応サイト", "Supported site")),
        ),
        "external_browser" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "別のブラウザで表示を確認。",
                "Compare pages in another browser."
            ),
            crate::ui!(
                "現在の URL を外部アプリに渡します。",
                "Send the current URL to an external app."
            ),
            &[],
            Manual(crate::ui!("外部ブラウザ", "External browser")),
        ),
        "pdf" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!("文書をブラウザで読む。", "Read documents in Hayate."),
            crate::ui!(
                "PDF リンクを開いてそのまま内容を確認。",
                "Open a PDF link to read it directly."
            ),
            &[],
            Manual(crate::ui!("対応 PDF ファイル", "Supported PDF file")),
        ),
        "webrtc" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!(
                "ウェブでリアルタイムにやりとり。",
                "Communicate in real time."
            ),
            crate::ui!(
                "機器の利用はカメラとマイクで別々に管理。",
                "Manage camera and microphone access separately."
            ),
            &[],
            Manual(crate::ui!(
                "対応サイト・ネット接続",
                "Supported site and internet access"
            )),
        ),
        "screen_share" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!(
                "会議などで画面全体を映像として共有。",
                "Share your entire screen as video."
            ),
            crate::ui!(
                "共有先を毎回確認。カメラ・マイクとは別に停止できます。",
                "Confirm the destination each time. Stop sharing independently of the camera and microphone."
            ),
            &[],
            Display,
        ),
        "camera" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!("ビデオ通話に映像を届ける。", "Send video in calls."),
            crate::ui!(
                "オンにしてもサイトへの許可が必要です。",
                "Sites still need permission when this is on."
            ),
            &[],
            Manual(crate::ui!(
                "カメラ機器・サイト権限",
                "Camera and site permission"
            )),
        ),
        "microphone" => info(
            crate::ui!("メディア", "Media"),
            crate::ui!("ブラウザから声を届ける。", "Speak through the browser."),
            crate::ui!(
                "サイトごとに音声入力の利用を許可。",
                "Allow audio input per site."
            ),
            &[],
            Manual(crate::ui!(
                "音声入力機器・サイト権限",
                "Audio input device and site permission"
            )),
        ),
        "notifications" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "サイトからのお知らせを受け取る。",
                "Receive site notifications."
            ),
            crate::ui!(
                "許可したサイトの通知だけを表示。",
                "Only approved sites can notify you."
            ),
            &[],
            Manual(crate::ui!(
                "通知対応環境・サイト権限",
                "Notification support and site permission"
            )),
        ),
        "update_notifications" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "更新の準備ができたらお知らせ。",
                "Get alerts about available updates."
            ),
            crate::ui!(
                "ウェブサイトの通知とは別に切り替えられます。",
                "Control these separately from website notifications."
            ),
            &["module_updates"],
            Parents(crate::ui!("更新の自動確認", "Automatic update checks")),
        ),
        "zoom" => info(
            crate::ui!("操作", "Controls"),
            crate::ui!(
                "細かい文字を読みやすい大きさに。",
                "Make small text easier to read."
            ),
            crate::ui!("ページの拡大・縮小を操作。", "Zoom pages in or out."),
            &[],
            BuiltIn,
        ),
        "bookmarks_bar" => info(
            crate::ui!("データ", "Data"),
            crate::ui!(
                "お気に入りにワンクリックで移動。",
                "Open favorites with one click."
            ),
            crate::ui!(
                "ホームだけに表示して閲覧中は広々と。",
                "Show only on Home for more browsing space."
            ),
            &["module_bookmarks"],
            Parents(crate::ui!("ブックマーク管理", "Bookmark management")),
        ),
        "prewarm_tabs" => info(
            crate::ui!("高速化", "Performance"),
            crate::ui!(
                "次のタブを開く前に準備。",
                "Prepare the next tab in advance."
            ),
            crate::ui!(
                "待機プロセスを1つ確保するためメモリを使います。",
                "Keeping one process ready uses memory."
            ),
            &["module_tabs"],
            tabs,
        ),
        "discard_after_minutes" => info(
            crate::ui!("高速化", "Performance"),
            crate::ui!(
                "使っていないタブのメモリを解放。",
                "Free memory from idle tabs."
            ),
            crate::ui!(
                "背景タブを休止し、選び直したときに読み込みます。",
                "Suspend background tabs and reload them when selected."
            ),
            &["module_tabs"],
            tabs,
        ),
        "video_acceleration" => info(
            crate::ui!("高速化", "Performance"),
            crate::ui!(
                "動画の処理を GPU で補助。",
                "Offload video decoding to the GPU."
            ),
            crate::ui!(
                "対応する動画でハードウェアデコードを使用。",
                "Use hardware decoding for supported videos."
            ),
            &["module_video"],
            Manual(crate::ui!(
                "動画再生・対応 GPU とドライバー",
                "Video playback, supported GPU and driver"
            )),
        ),
        "ai_sidebar" => info(
            crate::ui!("ツール", "Tools"),
            crate::ui!(
                "ページを見ながらアシスタントに相談。",
                "Use the assistant alongside a page."
            ),
            crate::ui!(
                "端末内の操作と外部 AI 接続を選べます。",
                "Choose on-device actions or an external AI service."
            ),
            &[],
            Manual(crate::ui!(
                "AI 接続時はネット接続と接続設定",
                "External AI requires a connection and provider setup"
            )),
        ),
        _ => unreachable!("missing module listing: {id}"),
    }
}

fn categories() -> &'static [(&'static str, &'static str)] {
    crate::ui!(
        &[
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
        ],
        &[
            (
                "Tabs",
                include_str!("../../assets/material-symbols/tab.svg"),
            ),
            (
                "Performance",
                include_str!("../../assets/material-symbols/refresh.svg"),
            ),
            (
                "Controls",
                include_str!("../../assets/material-symbols/search.svg"),
            ),
            (
                "Data",
                include_str!("../../assets/material-symbols/bookmark.svg"),
            ),
            (
                "Media",
                include_str!("../../assets/material-symbols/fullscreen.svg"),
            ),
            (
                "Tools",
                include_str!("../../assets/material-symbols/extension.svg"),
            ),
        ]
    )
}

fn switch(id: &str, label: &str, on: bool) -> String {
    let options = choices([
        ("1", crate::ui!("オン", "On"), on),
        ("0", crate::ui!("オフ", "Off"), !on),
    ]);
    crate::ui_format!(
        r#"<div class="field"><label for="toggle-{id}">{label}</label>
<select hidden id="{id}" name="{id}">{options}</select>
<button id="toggle-{id}" type="button" role="switch" class="switch" aria-label="{label}" aria-checked="{on}"><span class="on">オン</span><span class="off">オフ</span><i><b></b></i></button></div>"#,
        r#"<div class="field"><label for="toggle-{id}">{label}</label>
<select hidden id="{id}" name="{id}">{options}</select>
<button id="toggle-{id}" type="button" role="switch" class="switch" aria-label="{label}" aria-checked="{on}"><span class="on">On</span><span class="off">Off</span><i><b></b></i></button></div>"#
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
    let index = categories().iter().position(|c| c.0 == category).unwrap();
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
        _ => categories()[index].1,
    };
    let icon = decorative_symbol(svg).replace("stroke=\"black\"", "stroke=\"currentColor\"");
    let search =
        crate::browser::escape_markup(&format!("{category} {id} {overview} {feature} {needs}"));
    crate::ui_format!(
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
<div class="extra"><h4>一緒に使えるモジュール</h4><div class="related"></div></div></article>"##,
        r##"<article data-check="{check}" data-needs="{needs}" data-status="{status}" data-parents="{parents}" data-search="{search}" class="module tile-{index}" data-category="{category}" data-item="{id}">
<div class="module-head"><div class="badge">{icon}{category}</div><a class="details" href="#about-{id}">Details ›</a></div>{field}
<div class="extra"><div class="summary">
<svg class="preview" role="img" aria-label="Preview" viewBox="0 0 260 132" xmlns="http://www.w3.org/2000/svg">
<rect width="260" height="132" rx="16" fill="#143853"/>
<circle cx="222" cy="111" r="96" fill="#19586a"/>
<rect x="25" y="15" width="210" height="102" rx="9" fill="#f1fafc"/>
<path d="M25 35H235" stroke="#ccdfe9"/>
<path d="M37 25H39M46 25H48M55 25H57" stroke="#2b879a" stroke-width="4" stroke-linecap="round"/>
<path d="M40 53H85M40 66H78M40 79H87M40 92H66" stroke="#a5c8dd" stroke-width="6" stroke-linecap="round"/>
<rect x="104" y="42" width="120" height="68" rx="7" fill="#13696b"/>
<path transform="translate(114 44)" d="{artwork}" stroke="#afffea" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
</svg>
<div><h4>Requirements</h4><strong class="verdict" role="status"></strong><div class="advice"></div></div></div><div class="specs"></div><h4>Overview</h4></div>
<p class="overview">{overview}</p><p class="feature">{feature}</p>
<div class="extra"><h4>How to use</h4><p>{guide}</p></div>
<div class="extra"><h4>Related modules</h4><div class="related"></div></div></article>"##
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
        crate::ui!("ブックマークバー", "Bookmarks bar"),
        &choices(
            BookmarksBar::options()
                .map(|(mode, key, label)| (key, label, mode == settings.bookmarks_bar)),
        ),
    );
    let assist_mode = select(
        "ai_sidebar",
        crate::ui!("アシスタント", "Assistant"),
        &choices([
            ("0", crate::ui!("オフ", "Off"), !settings.ai_sidebar),
            (
                "2",
                crate::ui!("端末内", "On device"),
                settings.ai_sidebar && settings.local_assist,
            ),
            (
                "1",
                crate::ui!("AI 接続", "AI connection"),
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
                crate::ui!(
                    "新規タブ用プロセスの事前起動",
                    "Preload a process for new tabs"
                ),
                settings.prewarm_tabs,
            ),
        ),
        ("discard_after_minutes", discard_field(settings)),
        (
            "video_acceleration",
            switch(
                "video_acceleration",
                crate::ui!(
                    "動画のハードウェアアクセラレーション",
                    "Hardware video acceleration"
                ),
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
    let script = crate::ui!(
        include_str!("store.js"),
        include_str!(concat!(env!("OUT_DIR"), "/store.js"))
    );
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
        std::iter::once(("custom", crate::ui!("個別に選択", "Custom selection"), true))
            .chain(has_previous.then_some((
                "previous",
                crate::ui!("直前の保存構成に戻す", "Restore previous selection"),
                false,
            )))
            .chain(presets().iter().map(|&(id, title, _)| (id, title, false))),
    );
    let mut filters = String::new();
    for label in
        std::iter::once(crate::ui!("すべて", "All")).chain(categories().iter().map(|c| c.0))
    {
        let _ = write!(
            filters,
            r#"<button type="button" data-filter="{label}" aria-pressed="{}">{label}</button>"#,
            label == crate::ui!("すべて", "All")
        );
    }
    crate::ui_format!(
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
</form></main>{navigation}<script>({script})({sets},{detail},{previous})</script></body></html>"##,
        r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Module Store</title>
<style>html {{ --ui-font:{font}; {colors} }} {common} {css}</style></head>
<body class="preferences store{night}"><main class="store-shell">
<header class="store-bar"><a href="hayate:settings">{back_icon}Back to settings</a>
<div class="store-brand">Hayate<span> / </span>Module Store</div>
<div class="counter"><i></i>On <strong id="total"></strong></div></header>
<section class="collection">
<div class="skyline">{art}<div class="edition">HAYATE　 /　 MODULES</div>
<h1>Module Store</h1>
<div class="lookup">{search_icon}<input id="module-query" type="search" aria-label="Search modules" placeholder="Search features or keywords" maxlength="100">
<button type="button" id="clear-query" aria-label="Clear search" hidden>×</button></div></div>
</section>
<form id="settings-edit" class="setting-form" action="hayate:modules">
<p id="save-status" class="feedback" role="alert" hidden></p>
<div class="filters">
<div class="selection"><div class="field"><label for="sets">Choose a preset</label><select id="sets">{options}</select></div>
<p id="set-note" role="status">Start with a preset and adjust individual features.</p></div>
<div class="filter-row"><div class="categories" role="group" aria-label="Category">{filters}</div>
<div class="states" role="group" aria-label="Status"><button type="button" data-state="all" aria-pressed="true">All</button><button type="button" data-state="on" aria-pressed="false">On</button><button type="button" data-state="off" aria-pressed="false">Off</button></div></div>
<div class="results"><h2 id="category-title">All features</h2><span id="result-count" role="status"></span><button type="button" id="reset-filter" hidden>Clear filters</button></div>
</div>
<p id="no-results" hidden>No matching modules. Change the search or filters.</p>
<div id="detail-bar" hidden><a href="#catalog">{back_icon}Back to list</a></div>
<div hidden><table id="module-info" aria-label="Module information"><tbody>
<tr><th scope="row">Category</th><td class="group-name"></td></tr>
<tr><th scope="row">Parent modules</th><td class="parents"></td></tr>
<tr><th scope="row">System requirements</th><td class="requirements"></td></tr>
<tr><th scope="row">Included in</th><td class="included"></td></tr>
</tbody></table></div>
<div class="catalog">{cards}</div>
<section id="link-policy" class="setting-card"><h3>Links that open a new tab</h3>
<p class="note">With tabs enabled, links open in new tabs. To open another window, enable Additional windows as well.</p>{links}</section>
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
        let mut art = crate::hash::HashSet::default();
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
