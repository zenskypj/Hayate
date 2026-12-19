#[path = "store-guide.rs"]
mod guides;
use super::*;
use crate::browser::settings::PRESETS;

pub(super) fn sets() -> Vec<serde_json::Value> {
    PRESETS
        .iter()
        .map(|&(id, title, description)| {
            let mut s = Settings::default();
            s.apply_module_preset(id);
            serde_json::json!({ "id":id,"title":title,"description":description,"values":{
                "modules":s.modules,"bookmarks_bar":s.bookmarks_bar,"prewarm_tabs":s.prewarm_tabs,
                "video_acceleration":s.video_acceleration,"ai_sidebar":s.ai_sidebar,
                "local_assist":s.local_assist,"discard_after_minutes":s.discard_after_minutes
            }})
        })
        .collect()
}

// Group, overview, distinguishing feature, runtime requirements.
fn listing(id: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    let base = "Hayate 本体";
    let tabs = "タブバーと複数タブ";
    match id.trim_start_matches("module_") {
        "tabs" => (
            "タブ",
            "読みかけのページを残して、別のサイトへ。",
            "オフで単一ページに移行。複数開いている場合は残り1ページまで閉じてください。",
            base,
        ),
        "workspaces" => (
            "タブ",
            "仕事と趣味のタブを別々に並べる。",
            "かばんのアイコンからグループを切り替え。",
            tabs,
        ),
        "split" => (
            "タブ",
            "資料を見ながら、隣で作業。",
            "2つのタブを同じウィンドウの左右に表示。",
            "同じワークスペース内の2タブ",
        ),
        "preload" => (
            "高速化",
            "次に読みたいページを一歩先に。",
            "同一サイトのリンク先に先行通信。通信量が増える場合があります。",
            "通常ウィンドウ・ネット接続",
        ),
        "tab_search" => (
            "タブ",
            "開いたままの資料をすぐに探す。",
            "タイトルや URL から候補を絞り込み。",
            tabs,
        ),
        "restore" => (
            "タブ",
            "次の起動時に続きから再開。",
            "前回のページを復元。入力内容の保存は保証されません。",
            "複数タブ・通常プロファイル",
        ),
        "reopen" => (
            "タブ",
            "閉じてしまったページをもう一度。",
            "閉じたタブを記録し、後から開き直せます。",
            tabs,
        ),
        "navigation" => (
            "操作",
            "ひとつ前のページへ、また先へ。",
            "ページ内の移動履歴を使うので、閲覧履歴の保存は不要です。",
            base,
        ),
        "reload" => (
            "操作",
            "表示中の情報を最新に。",
            "ツールバーから同じ URL を再読み込み。",
            base,
        ),
        "menu" => (
            "操作",
            "よく使う操作を一か所に。",
            "オフでも設定とホームはツールバーに残ります。",
            base,
        ),
        "suggestions" => (
            "操作",
            "短い入力で目的のサイトへ。",
            "アドレスバーの入力に合わせて候補を表示。",
            base,
        ),
        "search" => (
            "操作",
            "気になった言葉をそのまま入力。",
            "選択中の検索エンジンへ検索語を送信。",
            "検索エンジン・ネット接続",
        ),
        "autofill" => (
            "データ",
            "ログインの入力を短縮。",
            "保存済みのアカウントをフォームに入力。",
            "パスワード管理・保存済みの情報",
        ),
        "download_history" => (
            "データ",
            "昨日のファイルを一覧で探す。",
            "ダウンロードの記録を次回起動時にも復元。",
            "ダウンロード・通常プロファイル",
        ),
        "audio" => (
            "メディア",
            "音声ファイルをブラウザで聴く。",
            "外部プレーヤーを開かずに再生。",
            "対応音声形式・音声出力",
        ),
        "video" => (
            "メディア",
            "動画ファイルをその場で再生。",
            "再生中のページは切り替え後に再読み込みしてください。",
            "対応動画形式・デコーダー",
        ),
        "captions" => (
            "メディア",
            "音を出せない場所でも内容を追う。",
            "映像の時間に合わせて字幕を表示。",
            "動画再生・字幕付きコンテンツ",
        ),
        "home_search" => (
            "操作",
            "ホームからすぐ調べもの。",
            "ページの検索欄から既定の検索先へ。",
            "検索エンジン・ネット接続",
        ),
        "wallpaper" => (
            "操作",
            "ホームに好きな景色を。",
            "新しいページの背景を写真で彩ります。",
            base,
        ),
        "frequent" => (
            "データ",
            "いつものサイトをホームに。",
            "訪問したページからショートカットを表示。",
            "通常ウィンドウ・訪問記録",
        ),
        "bookmarks" => (
            "データ",
            "大切な場所にしおりを。",
            "ページを登録して一覧から再訪。",
            base,
        ),
        "history" => (
            "データ",
            "調べた道筋を端末に残す。",
            "オフで新しい記録を停止。既存の履歴は残ります。",
            "通常プロファイル",
        ),
        "history_list" => (
            "データ",
            "過去に訪れたページを見返す。",
            "記録のオン・オフと独立して一覧を開けます。",
            "保存済みの閲覧履歴",
        ),
        "find" => (
            "操作",
            "長い文章からキーワードを発見。",
            "ページを離れず一致する箇所へ移動。",
            "検索できるテキスト",
        ),
        "downloads" => (
            "データ",
            "ウェブのファイルを端末へ。",
            "ブラウザでダウンロードの進行を管理。",
            "書き込み可能な保存先",
        ),
        "passwords" => (
            "データ",
            "ログイン情報を手元で管理。",
            "入力補助は別モジュールで選択できます。",
            "通常プロファイル・認証情報の保管先",
        ),
        "extensions" => (
            "ツール",
            "使い方に合った機能を追加。",
            "拡張の動作を確認するには新しいページで開き直してください。",
            "Hayate 対応の拡張機能",
        ),
        "console" => (
            "ツール",
            "動かないページの原因を調べる。",
            "ページが出力するメッセージやエラーを確認。",
            base,
        ),
        "updates" => (
            "ツール",
            "新しいバージョンを見逃さずに。",
            "更新の有無を自動で確認。通知は個別に選べます。",
            "ネット接続",
        ),
        "windows" => (
            "操作",
            "別の画面にもページを広げる。",
            "単一ページでも新規リンクの行き先に指定できます。",
            base,
        ),
        "context" => (
            "操作",
            "クリックした場所で操作を選ぶ。",
            "リンクや選択範囲に応じたメニューを表示。",
            "右クリック操作",
        ),
        "print" => (
            "ツール",
            "ページを紙の資料に。",
            "印刷画面から出力先を選択。",
            "OS の印刷機能",
        ),
        "source" => (
            "ツール",
            "ページの構造を読み解く。",
            "元の HTML をテキストで確認。",
            "HTML ページ",
        ),
        "fullscreen" => (
            "操作",
            "画面いっぱいにコンテンツを表示。",
            "ブラウザの操作部分を一時的に隠します。",
            base,
        ),
        "autoscroll" => (
            "操作",
            "長い記事を一定のペースで読む。",
            "中クリック後のポインター位置で速度を調整。",
            "中ボタン付きマウス",
        ),
        "tab_menu" => (
            "タブ",
            "ページごとの操作をすぐ近くに。",
            "タブの右クリックで利用可能な操作を表示。",
            tabs,
        ),
        "pin" => (
            "タブ",
            "いつも使うタブに定位置を。",
            "タブのメニューから固定と解除を切り替え。",
            "複数タブ・タブのメニュー",
        ),
        "private_window" => (
            "データ",
            "普段の閲覧環境と分けて開く。",
            "通常のプロファイルから独立したウィンドウを起動。",
            base,
        ),
        "save_page" => (
            "データ",
            "あとで読むためにページを保存。",
            "現在のページをローカルファイルに書き出します。",
            "書き込み可能な保存先",
        ),
        "task_manager" => (
            "ツール",
            "ブラウザの負荷を確認。",
            "動作中の処理を一覧で確認できます。",
            base,
        ),
        "site_apps" => (
            "ツール",
            "よく使うウェブサービスをアプリに。",
            "登録したサイトをまとめて管理。",
            "対応サイト",
        ),
        "external_browser" => (
            "ツール",
            "別のブラウザで表示を確認。",
            "現在の URL を外部アプリに渡します。",
            "外部ブラウザ",
        ),
        "pdf" => (
            "メディア",
            "文書をブラウザで読む。",
            "PDF リンクを開いてそのまま内容を確認。",
            "対応 PDF ファイル",
        ),
        "webrtc" => (
            "メディア",
            "ウェブでリアルタイムにやりとり。",
            "機器の利用はカメラとマイクで別々に管理。",
            "対応サイト・ネット接続",
        ),
        "camera" => (
            "メディア",
            "ビデオ通話に映像を届ける。",
            "オンにしてもサイトへの許可が必要です。",
            "カメラ機器・サイト権限",
        ),
        "microphone" => (
            "メディア",
            "ブラウザから声を届ける。",
            "サイトごとに音声入力の利用を許可。",
            "音声入力機器・サイト権限",
        ),
        "notifications" => (
            "ツール",
            "サイトからのお知らせを受け取る。",
            "許可したサイトの通知だけを表示。",
            "通知対応環境・サイト権限",
        ),
        "update_notifications" => (
            "ツール",
            "更新の準備ができたらお知らせ。",
            "ウェブサイトの通知とは別に切り替えられます。",
            "更新の自動確認",
        ),
        "zoom" => (
            "操作",
            "細かい文字を読みやすい大きさに。",
            "ページの拡大・縮小を操作。",
            base,
        ),
        "bookmarks_bar" => (
            "データ",
            "お気に入りにワンクリックで移動。",
            "ホームだけに表示して閲覧中は広々と。",
            "ブックマーク管理",
        ),
        "prewarm_tabs" => (
            "高速化",
            "次のタブを開く前に準備。",
            "待機プロセスを1つ確保するためメモリを使います。",
            tabs,
        ),
        "discard_after_minutes" => (
            "高速化",
            "使っていないタブのメモリを解放。",
            "背景タブを休止し、選び直したときに読み込みます。",
            tabs,
        ),
        "video_acceleration" => (
            "高速化",
            "動画の処理を GPU で補助。",
            "対応する動画でハードウェアデコードを使用。",
            "動画再生・対応 GPU とドライバー",
        ),
        "ai_sidebar" => (
            "ツール",
            "ページを見ながらアシスタントに相談。",
            "端末内の操作と外部 AI 接続を選べます。",
            "AI 接続時はネット接続と接続設定",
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

pub(super) fn card(id: &str, field: &str) -> String {
    let guide = guides::guide(id);
    let (category, overview, feature, needs) = listing(id);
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
    format!(
        r##"<article class="module tile-{index}" data-category="{category}" data-item="{id}">
<div class="module-head"><div class="badge">{icon}{category}</div><a class="details" href="#about-{id}">詳細を見る　›</a></div>{field}
<div class="extra"><h4>概要と特徴</h4></div>
<p class="overview">{overview}</p><p class="feature">{feature}</p>
<div class="extra"><h4>使い方</h4><p>{guide}</p></div>
<div class="needs"><b>システム要件</b>　{needs}</div>
<div class="extra"><div class="included"></div><h4>一緒に使えるモジュール</h4><div class="related"></div></div></article>"##
    )
}

pub(super) fn page(cards: String, links: &str) -> String {
    let options = choices(
        std::iter::once(("custom", "個別に選択", true))
            .chain(PRESETS.iter().map(|&(id, title, _)| (id, title, false))),
    );
    let mut filters = String::new();
    for label in ["すべて", "オン", "オフ"]
        .into_iter()
        .chain(CATEGORIES.iter().map(|c| c.0))
    {
        let _ = write!(
            filters,
            r#"<button type="button" data-filter="{label}" aria-pressed="{}">{label}</button>"#,
            label == "すべて"
        );
    }
    format!(
        r##"<section class="collection"><div class="skyline">
<div class="edition">HAYATE　 /　 MODULES</div>
<h3>Truly Simple.</h3><p>手元に残す機能を、ひとつずつ。</p>
<div class="orbit"><span id="total"></span><small>モジュール ON</small></div></div>
<div class="selection"><div class="field"><label for="sets">セットから選ぶ</label><select id="sets">{options}</select></div>
<button type="submit">変更を保存</button></div>
<p id="set-note" role="status">セットを選んだ後も、機能ごとに調整できます。</p></section>
<div class="filters">{filters}</div>
<p id="no-results" hidden>この条件に一致する機能はありません。</p>
<div id="detail-bar" hidden><a href="#catalog">‹　一覧に戻る</a><span>HAYATE　 /　 MODULES</span></div>
<div class="catalog">{cards}</div>
<section id="link-policy" class="setting-card"><h3>新規タブを指定したリンク</h3>
<p class="note">タブがオンなら新規タブで開きます。別ウィンドウを選ぶ場合は「追加ウィンドウ」もオンにしてください。</p>{links}</section>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Network;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn detail_links_open_the_selected_module() {
        let network = Network::default().with_interactive_loading();
        let mut page = network
            .load(
                Url::parse("hayate:settings?section=modules#about-module_workspaces").unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
        page.scripts().evaluate(r#"
            const card=document.getElementById('module_workspaces').closest('article');
            if (document.getElementById('detail-bar').hidden || card.hidden || !card.textContent.includes('かばん')) throw new Error('direct');
            card.querySelector('.related a').click();
            if (!card.hidden || document.getElementById('module_tabs').closest('article').hidden) throw new Error('related');
        "#).unwrap();
    }

    #[test]
    fn filter_and_customize_a_set_before_saving() {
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
            if (byId('total').textContent!=='0 / 54') throw new Error('minimal '+byId('total').textContent);
            choose('full');
            if (byId('total').textContent!=='54 / 54' || byId('ai_sidebar').value!=='2') throw new Error('full');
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
