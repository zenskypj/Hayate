# 日常利用機能の査読と実装計画

> これは当時の査読です。現行の操作・仕様は [日本語ガイド](../docs-ja/README.md)／[English documentation](README.md) を参照してください。

初回査読基準コミット: `00e957a09479ded8c1ea3cf7cf11de0a750ce38f`。提出版には上流 main `e8cedbc93ce2f4737774c491eef130e349e55ebf` までを取り込み、本書の該当箇所も更新した。`0194ad0` 統合時点の検証結果と、それ以降の上流差分のコード査読は区別する。以下は Rust 版の実装経路を調べた結果であり、Chrome と同等の品質・互換性を表すものではない。Python 試作版は対象外。「今回」はこの PR の変更を指す。

## 今回実装した検索機能

既存の DuckDuckGo、Google、Bing、Yahoo! JAPAN に Brave Search、Ecosia、日本語 Wikipedia を追加し、カスタム検索 URL を設定できるようにした。`hayate:settings` の「既定の検索エンジン」で「カスタム」を選び、`https://example.com/search?q=%s` のような URL を保存する。

`Settings::search_url` をアドレスバー、新規タブの検索フォーム、選択文字の検索から共通利用する。検索エンジンを変更しても明示的な URL、localhost、内部ページへの移動は維持する。設定の旧 JSON には既定値を補い、新しい設定は既存の保存処理で永続化する。

カスタム URL は HTTP(S)、認証情報なし、4,096 バイト以内、検索パラメーターの値に `%s` がちょうど1つある形式に限定する。語句を UTF-8 のフォーム URL エンコードで置換するので、`&`、`#`、`+`、絵文字などが URL の構造を変えない。不正な入力は以前の有効な設定を維持する。カスタムを利用中にテンプレートを空欄にすると DuckDuckGo に戻る。パスやフラグメントへのプレースホルダー配置、複数の登録、検索キーワード、OpenSearch 自動検出は追加実装の範囲である。既存のアドレス判定が未知のスキームを拒否するため、空白を含まない `site:example.org` のような検索演算子も今後の改善対象に残る。

既存 Issue [#11](https://github.com/zenskypj/Hayate/issues/11) の対象。Chrome の `%s` テンプレートは[公式ヘルプ](https://support.google.com/chrome/answer/95426?hl=ja)を参照した。追加プリセットは [Brave FAQ](https://support.brave.app/hc/en-us/articles/4403568397837-Brave-Search-FAQ)、[Ecosia の導入案内](https://support.ecosia.org/article/657-installing-ecosia-on-your-desktop-device)、[MediaWiki の検索案内](https://www.mediawiki.org/wiki/API:Search_and_discovery)を参考にした。これらのサイト自体が Hayate で完全動作するという評価は行っていない。

回帰テストは、7プリセットの URL とホーム送信、カスタムの共通 URL 生成とホーム送信、語句に含まれる日本語・絵文字・予約記号、設定フィールドの順序、JSON 往復、旧設定、削除・初期化、不正 URL の拒否を対象とする。GUI の目視確認と実機 OS ごとの入力確認は別の検証項目である。

初回査読基準にこの変更を加えた作業ツリーで `cargo test --locked --offline --lib browser::settings::tests` は10件、`cargo test --locked --offline --lib search` は6件成功した。4件が重複するため合計12件の異なるテストであり、そのうち新規追加は5件である。`git diff --check` も成功した。上流更新を統合した後の全体検証は PR の検証欄を参照する。Linux GUI の目視確認、Windows 実機、追加した検索サイトの実表示は未検証である。

## 既存実装の確認と説明の修正点

| 項目 | 確認結果 | 根拠 |
| --- | --- | --- |
| タブ | 複製、右側・他のタブを閉じる、タブ検索、閉じたタブの復元がある | `src/desktop/tab_menu.rs`、`tab_search.rs`、`mod.rs::reopen_tab` |
| ブックマーク | 追加、編集、削除、全タブ登録、バーの並べ替えがある | `src/desktop/library.rs`、`library_ui.rs`、`drag_ui.rs` |
| 履歴 | 最近500 URLを保持。個別削除と全件削除があり、全件削除は閉じたタブも消す | `src/desktop/library.rs::visit / clear_history` |
| ズーム | タブごとの倍率に加えて、オリジン単位の倍率保存がある | `src/desktop/library.rs::site_zoom / set_site_zoom` |
| パスワード | 認証暗号による保管庫、マスターパスワード、OS の端末認証、CSV取込、フォーム入力がある | `src/desktop/password_vault.rs`、`password_device/`、`password_import.rs`、`password_ui.rs` |
| ダウンロード | 保存先選択、進捗、中止、途中ファイルの扱いがある | `src/desktop/download_ui.rs`、`src/browser/download.rs` |
| セッション | URL、選択タブ、倍率、スクロール位置を SQLite に保存する。フォームや JS ヒープ全体の復元ではない | `src/desktop/restore.rs::SavedTab / Snapshot` |
| Cookie | メモリ内の CookieJar。GUI は1タブ1プロセスで、Cookie のタブ間共有経路はない | `src/desktop/engine.rs::Client::open / run_worker`、`src/browser/mod.rs::Network::default` |
| PWA | マニフェストの取得・登録・一覧がある。Service Worker登録は `NotSupportedError` | `src/browser/apps.rs`、`src/js/runtime/navigator_ext.rs::ServiceWorkerRegister` |
| 拡張機能 | インストール・有効化・content script・静的 DNR がある。上流 `e8cedbc` が document 内の MV2 background とリソース取得前の blocking webRequest、各 API の入口を追加。API ごとの実動作は下記参照 | `src/extensions/content_scripts.rs`、`network_rules.rs`、`src/js/runtime/dom/extension_worlds.rs`、`extensions_api.rs` |
| アクセシビリティ | GTK 操作ボタン等には ATK 名を付けている。ページ内容の OS アクセシビリティツリー公開は査読範囲で見つからなかった | `src/desktop/icon.rs`、`menu_ui.rs`、`gtk.rs`、ページの `gtk_drawing_area_new` |

初回査読時の README にあった「起動中はタブ間で Cookie を共有」は、後段の「Cookie はタブ単位」と矛盾していた。実際には `Client::open` が同じページプロセスの2回目の割当てを拒み、各 `run_worker` が独立した `Network` を作る。上流 [`ce71633`](https://github.com/zenskypj/Hayate/commit/ce71633) がこの説明を「タブ単位で保持し、別タブや再起動後には引き継がれない」へ修正済みであり、この PR による新規の修正としては扱わない。Cookie の共有・永続化そのものは依然として #2 の実装対象である。

既存 Issue #4 の期間指定案も補足が必要。`CookieJar::Stored.created` は `sequence` に基づく挿入順であり、壁時計の時刻ではない。履歴にも `position` しかない。1時間・24時間などの消去を実装するには、作成・更新のタイムスタンプを保存し、旧データの扱いを決める必要がある。

Linux の保存領域の境界にも改善余地がある。`desktop::resolve_page_profile` は Windows 以外では親のプロファイルをそのまま返し、`sandbox/page_engine.rs::restrict` はその配下への読み書き・削除を許可する。一方、親の `password_ui::run` は同じ場所の `credentials.sqlite3` を開く。保管庫の暗号化は実装済みだが、ページプロセスが侵害された場合のファイルアクセス境界は Windows の分離ディレクトリと同等ではない。これは通常の JavaScript からファイルを直接読めるという指摘ではない。

上流 `ce71633` は古い Landlock ABI でも利用可能な制約を適用して起動する変更を含む。この変更は許可するプロファイルディレクトリの分離を追加するものではなく、上記の保存領域の改善案は引き続き対象となる。

### 最新上流の拡張機能を再確認

上流 [`e8cedbc`](https://github.com/zenskypj/Hayate/commit/e8cedbc93ce2f4737774c491eef130e349e55ebf) は MV2 の `background.scripts` / `background.page` を読み込み、document の解析前に起動する経路を追加した。background の `webRequest.onBeforeRequest` による cancel / redirect をスクリプト・スタイルシート・画像・frame の取得へ接続し、`moz-extension://` のパッケージ内リソース取得も追加している。これらは上流の成果であり、「background や blocking webRequest が一切ない」という評価は現在には当てはまらない。

`runtime`、`storage`、`i18n`、`browserAction`、`tabs`、`webNavigation`、`menus`、`alarms`、`privacy`、`dns` の API 入口も増えたが、すべての機能が実動作までつながった状態ではない。`extensions_api.rs` は `storage.local` / `sync` / `session` に同じ Local backend を使い、`alarms` / `privacy` / `dns` の一部を成功する `PromiseStub` に接続する。`tabs.insertCSS` / `executeScript` は空の結果を返し、Port の送信・切断は no-op である。対応表は API 名ではなく操作単位で管理し、未接続部分の成功契約と保存領域の意味を整える必要がある。

background は document ごとの生成であり、タブをまたぐ常駐処理や MV3 worker の休止・再起動は残件である。ページ内 fetch / XHR、CSS 背景画像の blocking、ヘッダー操作、popup UI、実メッセージの i18n、自動更新も別に検証・実装する。module 用の読込処理はある一方、`content_scripts.rs::background_scripts` が `type=module` のとき空配列を返し、`Worlds::new` は非空の classic background の場合だけ module の entry を起動する。module 専用 background の起動には独立した回帰試験が必要であり、この再査読では実行による確認はしていない。

上流 `7572ae4` の `debugger` 文受理は構文処理の追加であり、対話型の開発者ツールが完成したことを示すものではない。

## 優先する機能と受入条件

P0 は日常利用の基本状態と利用者の選択を正しく保つもの、P1 は操作・性能・互換性の中心機能、P2 は基盤の後に増やす機能とする。工数は実装・OS 統合・検証までを含む相対評価。

| 優先 | 機能・既存 Issue | 実装案 | 完了の判定 | 規模 |
| --- | --- | --- | --- | --- |
| P0 | 親・ページの保存領域分離 | Linuxにもページ専用ディレクトリを設け、履歴・セッション・保管庫は親のみ。Cookieや設定の共有は許可されたIPCへ集約 | 分離ワーカーから親DBを読む・書く・削除する操作が拒否され、必要なStorage/フォントは引き続き利用可能 | 中〜大 |
| P0 | Cookie 共有と永続化 [#2](https://github.com/zenskypj/Hayate/issues/2) | 親または専用ネットワークプロセスが Cookie を所有し、ページプロセスは IPC で取得・更新。永続 Cookie のみ SQLite 保存。プロファイル・プライベートを分離 | 同一プロファイルの2タブでログイン共有、再起動後の永続 Cookie 復元、セッション Cookie 非保存、Secure/HttpOnly/SameSite保持 | 大 |
| P0 | 閲覧データ消去 [#4](https://github.com/zenskypj/Hayate/issues/4) | 履歴・Cookie・Storage を選択し、日時列を持たせて期間消去。全タブへ世代番号付き無効化を通知 | 消去中の書き込み競合でデータが復活せず、選んでいない種類は残る | 大 |
| P0 | プライベートウィンドウ [#6](https://github.com/zenskypj/Hayate/issues/6) | 明示的なプロファイル文脈をすべての保存 API に渡す。メモリ内 Cookie/Storage、別プロセス群、視覚表示 | 通常とプライベートで Cookie が混ざらず、履歴・閉じたタブ・設定・保管庫へ意図しない書き込みがない | 大 |
| P0 | 接続情報・HTTPS優先 [#13](https://github.com/zenskypj/Hayate/issues/13) | TLS 結果をネットワーク層から UI へ渡す。HTTP/HTTPS/エラーの区別、証明書情報、HTTPS自動試行と明示的例外 | 無効な証明書を正常表示しない。戻る・リダイレクト・例外取消でも表示が一致 | 中〜大 |
| P0 | サイト権限管理 | 位置・通知・カメラ・マイク等を親の permission broker で扱い、オリジン・操作開始・保存期限を管理 | 許可前は機器へアクセスしない。拒否、取消、サイト削除が API と設定画面へ反映 | 大 |
| P0 | Web API の能力表示を実装と一致させる | `permissions.query` の一律 prompt、MediaCapabilities の一律 supported/smooth などを実状態へ接続 | 未接続の機能は成功を装わず、対応判定の結果と実操作が一致する。今回の Web API 修正は別テストで検証 | 中 |
| P1 | タブの休止・固定上限 [#5](https://github.com/zenskypj/Hayate/issues/5) | Active/Frozen/Discarded の状態を定義し、OSメモリ圧迫と非アクティブ時間で解放。POST、未送信入力、通信・録音・ダウンロードを保護 | 対象タブの RSS が解放され、再選択で復元。保護対象の状態を失わない。12タブ制限の変更はこれと同時に評価 | 大 |
| P1 | 新規タブ・起動の応答 [#14](https://github.com/zenskypj/Hayate/issues/14) | ウィンドウのメインスレッドで起動完了を待たず、必要なら未使用プロセスを1つ準備。復元時は選択タブを先行 | 起動失敗・遅延中も UI 操作できる。1/12タブの初回描画と親 RSS を前後測定 | 中 |
| P1 | タブ固定・グループ | Tab と SavedTab に固定/グループIDを持ち、順序・閉じる操作・復元・タブ検索を統一 | 再起動後も順序と所属を保持、固定タブを一括閉じる対象から保護 | 中 |
| P1 | 開発者ツール | DOM/計算済CSS/Console/Network から開始。時刻・転送量・キャッシュ・CORS・例外を構造化して親に送信 | 固定ページで原因の特定に必要な情報が得られ、ツールを閉じた際のコストを測れる | 大 |
| P1 | ページのアクセシビリティ | DOM+ARIA+レイアウトから意味ツリーを生成し、AT-SPI/Windows UIA に接続。フォーカス・選択・ライブ領域の変更を通知 | Orca/NVDA でリンク・見出し・フォームを巡回でき、名前/役割/状態が一致 | 大 |
| P1 | PDF表示 [#7](https://github.com/zenskypj/Hayate/issues/7) | 分離プロセスの PDF ライブラリでページ単位の描画・テキスト抽出。仮想スクロール、拡大、検索 | 不正 PDF の隔離、長文のメモリ上限、選択/検索/印刷の座標整合 | 大 |
| P1 | 印刷・PDF保存 | 印刷用 CSS とページ分割を独立パイプラインにし、印刷プレビューとOSダイアログへ接続 | `@page`、改ページ、表、固定要素、縦横の用紙で期待する出力 | 大 |
| P1 | メディア・タブ音声表示 | 再生の実バックエンドとコーデック照会を接続し、音声インジケーター・消音・再生権限を追加 | 音が実際に鳴る状態と表示が一致、背景/切替/デバイス変更で整合 | 大 |
| P1 | ダウンロードの再開と永続履歴 | ETag/Last-Modified/Range を記録。ファイル検証後に継続し、未対応サーバーは再取得 | 中断・再起動・リソース更新時に破損ファイルを完成扱いしない | 中〜大 |
| P2 | ブックマークフォルダー・入出力 | ID/parent/order のモデルへ移行、HTML形式のimport/exportと重複処理 | 現在のタイトル・並びを保った移行、他ブラウザと往復可能 | 中 |
| P2 | 検索ショートカット・複数登録 | 今回のテンプレートをID付き一覧へ発展させ、キーワード、既定、OpenSearch追加をUI化 | 「w 語句」のような入力が特定エンジンに届き、URL判定と衝突しない | 中 |
| P2 | 複数プロファイル・ゲスト | プロファイルIDを起動から全ストアへ伝播。切替UI、データ境界、別ウィンドウ | 同名サイトでも保存データを混ぜず、プロファイル単位で削除できる | 大 |
| P2 | PWAの独立ウィンドウとオフライン | 登録済み manifest の scope を維持し、OSショートカット、Service Worker、Cache Storageと統合 | オフライン再起動、更新、アンインストール、scope外遷移が明確 | 大 |
| P2 | 拡張機能の実用互換 | 上流の MV2 background・blocking webRequest を土台に、タブ横断 background、module 専用 entry、MV3 休止/再起動、world 間 messaging、権限、local/sync/session の分離、API 実動作、更新を整える | 代表拡張の操作・要求種別ごとの対応表を作る。worker 再起動、タブ間通信、許可外通信、header/fetch/XHR の規則適用を独立試験し、未接続の機能は成功を装わない | 大 |
| P2 | リーディング表示・翻訳 | 本文抽出と読みやすい再組版、翻訳プロバイダーを選択。元ページへ戻れるUI | リンク・言語・選択を保持、外部送信を有効にした場合だけ翻訳へ送る | 中〜大 |
| P2 | タスクマネージャー | タブ/ワーカーのPID、CPU、RSS、通信量を親から表示し、安全な停止/再読み込みを提供 | 子プロセス終了やPID再利用でも別プロセスを誤操作しない | 中 |

Chrome との比較では、[Memory Saverの保護対象](https://support.google.com/chrome/answer/12929150?hl=ja)、[DevTools の機能](https://developer.chrome.com/docs/devtools/overview/)、[Chromiumのアクセシビリティ構成](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/accessibility/overview.md)、[拡張 Service Worker のライフサイクル](https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle)を受入条件の参考にした。各OSやバージョンで差があり、すべてを一度に同等とみなさない。

## 進める順序

まず Cookie・データ消去・プロファイル文脈と権限の所有を明確にし、現在の成功/失敗表示を実動作へ合わせる。並行して開発者ツールの最小版と性能メトリクスを入れると、後続の互換性不具合を追いやすくなる。

次にタブの状態遷移、起動待ち、アクセス可能なページツリーを実装する。休止はメモリの測定と入力保護を満たしてから既定で有効にする。固定のタブ数を増やすだけでは、プロセス数・接続数・メモリの問題は解消しない。

PDF、印刷、メディア、PWA、拡張は独立して検証できる単位に分け、対応している操作を明示する。全項目の完成を今回の PR が表すものではなく、今回の実装は検索機能と他のレビュー対象で確認・検証した改善に限る。
