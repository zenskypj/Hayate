# Issue 対応範囲と検証

> これは時系列の実装記録です。現行の操作・仕様は [日本語ガイド](../docs-ja/README.md)／[English documentation](README.md) を参照してください。

基準は main `266243c`、確認日は 2026-12-09。未解決の25 issueを読み、既存実装との差分をこの変更にまとめています。**この変更は、全ロードマップの完了を意味しません。** #30・#31・#32 は複数の独立した開発計画を含むため、部分対応として扱います。各機能の利用方法と制約は README に記載しています。

## 個別 issue

| Issue | この変更で追加した動作 | 残る確認・制約 |
| --- | --- | --- |
| #2 Cookie 永続化 | 親プロセスで共有、SQLite WAL、差分保存、絶対有効期限、0600、セッション Cookie 除外 | 平文保存。別の親プロセスとのリアルタイム同期なし |
| #3 HTTP キャッシュ | 64 MiB LRU、要求元分離、Vary、Cache-Control/Expires/Age、ETag/Last-Modified/304、POST 後の無効化 | メモリのみ。実サイトの表示速度は未測定 |
| #4 閲覧データ消去 | 種類・期間の選択、親 DB と各タブの Web Storage/キャッシュ消去、タブ応答後の結果表示 | 同じウィンドウが対象。別の親プロセスへの通知なし |
| #5 タブ休止 | 入力・POST・音声・通信などを保護し、プロセス終了後に URL/倍率/スクロール復元。上限設定 | 既定は無効。実機 RSS と UI 操作の受入確認が必要 |
| #6 プライベートウィンドウ | 専用メモリ Cookie/Storage/履歴、プロファイル保存停止、専用表示、拡張・AI停止 | private localStorage はタブ単位。ダウンロードの保存先は利用者が選択 |
| #7 PDF | 分離した PDF ワーカー、複数ページのスクロール表示、ページリンク、通常のズーム | 初期版。本文検索・選択・フォーム・注釈・印刷・暗号化 PDF の入力なし。ズームは既存画像の拡大。32 MiB/64ページ/16 Mピクセル上限 |
| #9 ファイル送信 | 親のネイティブ選択、File/FileList、サイズ制限、ネイティブ multipart、キャンセル時保持 | OS ダイアログの実機操作確認が必要 |
| #12 フォーム検証 | ValidityState、custom validity、invalid、reportValidity、送信阻止、multiple select | pattern の Unicode-v 完全準拠は未対応 |
| #13 HTTPS のみ | ナビゲーション/リダイレクトの変更、内部確認、単回トークン、タブ単位例外、TLS専用エラー、接続表示 | 実サイトと両 OS の UI 受入確認が必要 |
| #14 非同期・事前起動 | GTK 外で Ready 待機、起動監視、待機プロセス1つ、2分後破棄、プロファイル別 | 実機の起動時間・RSS 比較は未完了 |
| #15 接続計測 | ローカル HTTP/TLS フィクスチャ、ソケット/ハンドシェイク/資源欠落の計測、close 対照 | HTTP/1.1 継続。HTTP/2・実 TLS・他ブラウザ比較は未完了 |
| #16 sticky | ビューポートと入れ子スクローラーの位置調整、描画・ヒットテスト連動 | 複雑な配置条件の互換性試験を継続 |
| #18 ellipsis | 単一行の省略記号、書記素単位の切詰め、DOM の元テキストを保持 | 全 writing-mode の網羅ではない |
| #19 Fetch 本文予算 | 受信中から32 MiB/件・64 MiB/タブ、JS 本文・文字列・JSON の保持期間と GC に連動 | 一般的な JS ヒープ全体の上限ではない。HTTP キャッシュは別予算 |
| #20 CI | Rust/ローカル試験・fmt、固定コーパスの夜間差分、週次 audit、タグから draft 配布物 | GitHub Actions の夜間・Windows・配布ジョブ自体は要実行確認 |
| #26 transitions | 対応プロパティの時刻サンプリング、delay/easing、再変更、停止、reduced-motion | 詳細な対応プロパティと未対応部分は README |
| #28 Web フォント | @font-face、CORS、必要な文字/範囲による読込、TTF/OTF・FreeType が扱える WOFF/WOFF2、文書別フォント登録 | 初回取得は同期。完全な font-display 非同期交換・Font Loading API・可変 descriptor 範囲・local() は未対応 |
| #34 拡張の権限同意 | 検証済みパッケージの同意、強い権限の追加警告、権限増加更新を停止、CLI 明示同意 | Chrome/Firefox 拡張全体の互換性とは別 |
| #35 未対応診断 | 既定無効の JSONL、種類/識別子/回数、URL をオリジンまでに制限、親側書込、private 停止、集計スクリプト | すべての未対応機能を捕捉するわけではない。無効時オーバーヘッドは未測定 |
| #36 ショートカット | 検索移動/検索入力/ウィンドウ/消去/タブ順/キャッシュ消去再読込 | Ctrl+U/S/P は機能と同時に実装予定。JIS/Dvorak の実機確認なし |
| #37 line-clamp | line-clamp と WebKit 互換指定の複数行省略 | 同じインラインフローが対象。複数のブロック子要素をまたぐ行数集計は未対応。複雑な writing-mode の互換性試験を継続 |
| #38 色関数/env | color-mix、light-dark、color-scheme、env の対応値/fallback | 対応色空間と環境値は README。全 CSS Color 構文の網羅ではない |

## #30 性能ロードマップ

フレーム間で RasterMeasurer を保持し、文書ごとの Web フォント識別子をキャッシュキーに含めました。HTTP キャッシュ、起動待機、タブ休止、接続計測も個別 issue と共通の変更です。

次の項目はこの変更では完了していません。

- スタイル・レイアウト・描画の包括的な無効化モデルと cascade 再利用。
- レイアウトを伴わない compositor、プロパティツリー、描画とヒットテストの全体統合。
- バイナリ/差分タイル IPC と backpressure、視覚的 overflow を考慮した damage/culling。
- nth-child の共有序数、セレクターの候補/一時領域再利用、文字キャッシュの借用検索と段階的 eviction。
- container query の依存追跡・収束、弱参照/GC の全体設計、bytecode/shapes/IC/JIT。
- 実機での CPU/RSS/表示時間の前後比較。

## #31 Web 標準ロードマップ

0.1.4 の main を基準とした後続の JS・CSS・DOM・Streams の追加は、[Web プラットフォーム拡張](web-platform-expansion.md) に新規件数と制約を記録しています。以下は前回 PR 時点の対応表です。

| 項目 | 状態 |
| --- | --- |
| WS01 権限・user activation | 未完了。ネイティブ権限ブローカーと一貫した trusted activation が必要 |
| WS02 WebGL | 実 GPU バックエンド未完了 |
| WS03 WebCrypto | algorithm/usages/material/JWK/format の契約検証を追加。secure-context 全体と未対応アルゴリズム条件は残る |
| WS04 Web Locks | タブをまたぐ所有と待機の実装が残る |
| WS05 WeakRef/FinalizationRegistry | ephemeron と弱い到達可能性の実装が残る |
| WS06 FormData | successful controls、実 File、順序、multipart の改善。全互換性は継続検証 |
| WS07 制約検証 | #12 の範囲を実装。Unicode-v 等の制約あり |
| WS08 ファイル | #9 の親プロセス選択経路を実装。全 picker API/activation の網羅は残る |
| WS09 structured clone | 循環・共有同一性・Map/Set/Date/RegExp/ArrayBuffer/views、失敗時に detach しない transfer、history/message/worker 共通グラフ。Blob/File/SharedArrayBuffer と全 transfer 型は残る |
| WS10 modules | strict/TLA/scopes/namespace の完全対応が残る |
| WS11 scheduling | 表示同期 rAF・task/idle 時刻の全体実装が残る |
| WS12 performance | 実測 Resource/Navigation Timing、PerformanceObserver が残る |
| WS13 rejection events | 未処理 Promise 拒否通知が残る |
| WS14 Fetch/streams | #19 の保持予算を改善。ネットワーク逐次配信/backpressure/tee の全体実装は残る |
| WS15 Shadow DOM | flat tree/slot/scoped style の完全対応が残る |
| WS16 custom elements | form-associated/ElementInternals の完全対応が残る |
| WS17 IndexedDB | 未完了 |
| WS18 Service Worker/CacheStorage | 未完了 |
| WS19 workers | 複製グラフ・buffer transfer を改善。module/shared workers と Worker の MessagePort transfer 等は残る |
| WS20 Intl | 全データ/オプション/標準試験の対応が残る |
| WS21 通信・GPU・共有メモリ | WebRTC/WebGPU/SharedArrayBuffer/cross-origin isolation が残る |

## #32 ブラウザ機能ロードマップ

Linux の親/ページプロファイル分離、共有 Cookie、データ削除、private、HTTPS、タブ休止、起動待機、PDF 初期版、拡張権限確認を進めました。それぞれ上の個別 issue の範囲・制約が適用されます。検索プリセットなど、基準コミットに存在した機能はこの変更の新規実装には数えていません。

以下は未完了です。

- 一般のサイト権限ブローカー、trusted activation、全 API の実能力に沿った公開。
- ピン留め/タブグループ、実用的な DOM/CSS/Console/Network DevTools、OS アクセシビリティツリー。
- PDF のテキスト操作、印刷 CSS/ページ分割/OS 印刷、実メディア再生と能力判定。
- 履歴付きダウンロード再開、ブックマークフォルダーと import/export。
- 検索キーワード/OpenSearch、複数プロファイル/guest、実際の PWA/offline/update/uninstall。
- 拡張の background/messaging/storage/network/update の全面互換性、reader/翻訳、タスクマネージャー。
- 通常ウィンドウをまたぐ live Cookie/消去通知、private 同一オリジン localStorage 共有、別プロセスへの storage イベント。

## 検証の読み方

追加テストは、保存・再起動、キャッシュの再検証/CORS/POST、フォームのキャンセル/送信/検証、clone のグラフ/移譲、CSS の描画/ヒットテスト、PDF の実ラスター、診断情報の秘匿など、実際の動作境界を対象にしています。テスト件数と実行条件は [検証記録](validation-2026-12-09.md) と PR 本文を参照してください。

この作業環境では `landlock_create_ruleset(..., LANDLOCK_CREATE_RULESET_VERSION)` が `ENOSYS` を返しました。実際のページエンジン起動を必須にする3テストは、保護を確立できずに停止します。テストを通すためにサンドボックスを無効化していません。Landlock 対応 Linux と Windows での GUI・分離・配布物の確認が必要です。

接続測定の条件と実測値は [network-measurement.md](network-measurement.md)、CI と配布ジョブの条件は [ci-and-release.md](ci-and-release.md) を参照してください。未完了項目を含む issue は、この PR から自動 close しません。

## 2026-12-10 の追加実装と計測

- #4 はサイトパネルから親プロセスの Cookie を消去し、永続化エラーを表示します。対象サイトの Cookie は SQLite 側でも削除します。既に起動中の別プロセスのメモリを無効化する通知は残っています。
- #6 はプライベートウィンドウの同一オリジンで localStorage を共有します。他のプライベートウィンドウと sessionStorage は分離されます。ワーカーをまたぐ storage イベントの配信は未対応です。
- #12 は requestSubmit() の送信者検証、制約検証、キャンセルと POST を接続し、submit() は暗黙の検証とイベントを経ずに送信します。pattern の Unicode sets 全体への互換性は継続課題です。
- #20 は実際の初回描画を確認する配布物テストに変更し、公開スクリプトは検査済みドラフトのチェックサムを再照合します。Linux deb は Xvfb で確認しました。Windows の GitHub Actions 上での再検証は残っています。
- #28 はデスクトップで font-display: swap のフォントを非同期に取得します。ほかの font-display モードのタイミングや Font Loading API は対応範囲に含まれません。
- #34 はストアシムの成功通知を実際のインストール完了後に送ります。キャンセルや登録失敗の場合は失敗を通知します。
- #36 は取得済み HTML のソース表示・保存と A4 PDF 出力を追加しました。プリンター選択と、印刷用 CSS によるページ分割は未対応です。
- #46 は Streams の転送に内蔵の reader/writer を使い、公開メソッドが上書きされても両側のロックを解放します。
- #30 の無条件の兄弟位置セレクターは、兄弟の多い親で DOM リビジョンごとに位置索引を共有します。#31 のナビゲーション計測は実際の取得と DOM の各時刻を返します。レンダリング、JS 実行系、Web API、日常機能のロードマップには複数の実装項目が残っています。

HTTP キャッシュ（#3）と接続再利用の実測（#15）は
[計測記録](network-measurement.md)に記載しました。未対応機能の診断（#35）は
300 段落のローカルページを交互に14回ずつ描画し、中央値は無効時 284.7 ms、
有効時 278.3 ms でした。実行ごとの幅が重なっており、無効時の計測コード自体の
コストを分離した結果ではありません。

#5 の Xvfb 実行でタブ4枚を開いて5分間待機したところ、プロセスツリーの
RSS 合計は待機前 449,788 KiB、休止後 115,984 KiB でした。#14 はタブを
閉じた後に待機ページエンジンを使い回せることをプロセス ID で確認しました。

HTTPS の接続状態は GTK の Material Symbols アイコンで表示します。

### Vulkan を使った WebGL と WebGPU

Linux と Windows のビルドに wgpu の Vulkan バックエンドを追加しました。WebGPU は
HTTPS またはループバックの HTTP で、WGSL の計算、バッファの転送と読み戻し、
単一カラーバッファへの頂点・フラグメント描画をサポートします。Canvas への合成には
既存のページ描画経路を使います。WebGL2 は GLSL ES の頂点・フラグメントシェーダーを
検証・コンパイルし、頂点バッファを使わない三角形を描画できます。WebGL と WebGL2
の色クリア、シザー、書き込みマスク、RGBA の `readPixels` は CPU バッファで動作します。

GPU アダプターとドライバーは OS 側に必要です。Debian パッケージでは Vulkan ローダー
と Mesa のドライバーを推奨し、CI では Mesa のソフトウェア Vulkan ドライバーで
WGSL の計算・描画と GLSL の描画を検証します。Linux ページワーカーは既存の
Landlock 制約下でドライバーのマニフェストと DRM のレンダーノードにアクセスします。

未対応の主な項目は WebGL の頂点バッファ、テクスチャ、拡張と、WebGPU の書き込み用
マッピング、テクスチャ操作、複数ターゲット、深度バッファ、エラーイベントです。
GPU から Canvas へのコピーは現時点では同期で処理します。

### サイトの権限と従来のテーマ

アドレスバーのサイト情報パネルから、オリジンごとに通知、位置情報、テキストの
クリップボード読み取り・書き込みを管理できます。許可とブロックは通常の
プロファイルに保存され、プライベートウィンドウではメモリ上に保持されます。
権限要求とブラウザー側の操作は、その時点で有効な文書に紐づきます。

通知はブラウザー内に送信元付きで表示します。現在位置は Linux の GeoClue を
使い、取得できない環境では位置情報の取得失敗を返します。
`navigator.permissions.query()` は許可の状態を返し、変更は生きている
`PermissionStatus` に通知します。Linux ではカメラとマイクの許可を実際のキャプチャに接続しています。カメラは
`video.srcObject` のプレビュー、マイクは `MediaRecorder` の WAV 録音を
利用できます。WebRTC、Windows のキャプチャ、リッチ形式のクリップボード、
デスクトップの通知センターは未対応です。

設定の「外観スタイル」で標準と従来を切り替えられます。配色モードは
ライトとダークを別に選べます。

## 2026-12-12 の再確認

### #14 新規タブの事前起動

Linux の Xvfb で、1120×850 のウィンドウを起動してローカルのページを
開きました。Ctrl+T から、新しいタブの内容が基準画像と一致するまでを
設定のオンとオフを交互に入れ替えて 5 回ずつ計測しました。RSS は
Ctrl+T の直前に既存のページワーカー群を合計した値です。

| 事前起動 | 初回描画までの中央値（最小–最大） | ページワーカー RSS の中央値 |
| --- | ---: | ---: |
| 無効 | 1,192 ms（1,079–1,281 ms） | 65,320 KiB（1 プロセス） |
| 有効 | 1,087 ms（1,025–1,278 ms） | 120,020 KiB（2 プロセス） |

この環境では中央値が約 104 ms 短くなり、待機中の RSS は約 53 MiB
増えました。サンプルが少なく、実際の画面での操作時間には描画や
スクリーンショットの取得間隔も含まれます。上記はこの環境での比較です。

### #30 文字計測キャッシュ

計測済みの文字列とフォント情報を借用して検索し、ヒット時の文字列の
複製を省きました。キャッシュは件数と保持するキー・計測値のサイズに
上限を設け、容量を超える場合は最近参照された項目を優先して残します。
ブラウザーの UI フォント登録世代が変わった時は計測結果を破棄します。
この変更の実サイトでの性能差は未計測です。

## タイル転送・PerformanceObserver・タスクマネージャー

- #30 の描画タイルは、固定長のヘッダーと ARGB32 のバイト列でページワーカーから転送します。幅・高さ・スクロール位置と画素数の上限を親プロセスで検証します。タイルの差分転送と描画範囲の索引は残っています。
- #31 の PerformanceObserver は mark と measure の実データをタスクで配信し、バッファ済みのナビゲーション計測を参照できます。takeRecords、disconnect、名前と種類での絞り込みに対応します。リソース計測は継続課題です。
- #32 のタスクマネージャーは「タブの管理」から開けます。ページワーカーの PID と Linux での常駐メモリを表示し、タブを再読み込み・休止できます。CPU、通信量、Windows のメモリ計測は継続課題です。
