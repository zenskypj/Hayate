# Web 仕様の対応範囲

これは機能別の地図で、互換性の点数ではありません。「一部対応」は、実装と検証できる経路があるという意味です。実際にサイトが必要とする操作ごとに確認してください。API 名があるだけで処理が未接続の場合もあります。

| 分野 | Rust デスクトップ版で動く範囲 | 制限・実装 |
| --- | --- | --- |
| HTML・文字・画像・フレーム | HTML 文書／断片の解析と回復、XHTML 描画、文字コード判定、フォーム、旧来の同一オリジンフレーム、iframe の表示・基本スクロール。PNG／JPEG／GIF／WebP や SVG の描画経路 | XHTML のスクリプト・外部実体は未対応。案内する sandbox／srcdoc iframe の経路ではスクリプトを動かしません。[HTML](../src/html)、[フレーム](../src/browser/frames.rs)、[素材](../src/resources.rs)。 |
| CSS・フォント | `:has()` などのセレクター、レイヤー、変数、機能・メディア条件、色・数学関数、Web フォント、Grid／Flexbox／表の一部、sticky、一部のアニメーション | CSSOM とレイアウトの組み合わせには制限。Web フォントはサイズ・範囲を制限し、別オリジンには CORS が必要。[CSS](../src/css)、[レイアウト](../src/layout)、[フォント](../src/browser/web_fonts.rs)、[詳細](../docs/web-platform-expansion.md#css)。 |
| ECMAScript | AST 実行。クロージャー、クラス、BigInt、Symbol、コレクション、Promise、非同期関数・ジェネレーター、新しい配列・数値操作、Intl／Temporal の一部 | strict mode、構文の早期エラー、正規表現、Intl は全仕様に準拠していません。モジュールは動的 import と基本の import map に対応し、トップレベル await や完全な scopes は未対応。[実行系](../src/js/runtime)、[計測](../docs/javascript-engine-review-ja.md)。 |
| Temporal | ISO 日付・時刻の生成、`PlainYearMonth`、`PlainMonthDay`、`ZonedDateTime`。夏時間の切り替わりを考慮し、暦日と経過時間を区別して計算します。 | ISO 暦のみ。タイムゾーン付き日時は Jiff の対応範囲で、IANA 名と固定オフセットに対応します。書式指定とロケール対応は一部です。[Temporal テスト](../tests/javascript_temporal.rs)。 |
| DOM・イベント | Node／Element の更新、セレクター、入力イベント、History API、Selection／Range の基本、フォーム、Worker・メッセージ、一部の structured clone | Shadow DOM の slot 割り当てと表示処理は未対応。複製・転送できる型は経路で異なります。[DOM テスト](../tests/javascript_dom_interfaces.rs)、[複製処理](../src/js/runtime/structured_clone.rs)。 |
| Fetch・XHR・WebSocket | Fetch の応答ヘッダー、テキスト・JSON・上限付きバイナリ、CORS／プリフライト、Abort、XHR の一部、WebSocket のテキスト／バイナリと切断 | Fetch 本文の逐次受信、`no-cors` は未対応。WebSocket は WebRTC と別です。[Fetch](../src/js/runtime/fetch.rs)、[通信](../src/browser/fetch)、[WebSocket](../src/js/runtime/websocket.rs)。 |
| 保存・計測 | オリジン別 Web Storage、親プロセスの Cookie、マーク・メジャーと一部のナビゲーション計測 | 別ワーカーへの storage イベント、完全な Resource Timing や PerformanceObserver は未対応。[保存](../src/browser/storage.rs)、[計測](../src/js/runtime/timers.rs)、[データの扱い](privacy.md)。 |
| グラフィックス・PDF | Canvas、WebGL／2 のクリア・シザー・読出し、WebGL2 の一部シェーダー描画、WebGPU の計算・転送・単純な描画、PDF の画像化 | GPU 経路には Vulkan が必要。テクスチャ・頂点などは部分対応。PDF ビューアーはテキスト選択・パスワード入力なし。[WebGL](../src/js/runtime/webgl.rs)、[WebGPU](../src/js/runtime/webgpu.rs)、[PDF](../src/pdf.rs)。 |
| バイナリ・ストリーム・暗号・WASM | 型付きバッファ、文字エンコード、文書内の読み書き・変換ストリーム、Web Crypto の一部、Wasmi による数値エクスポート | Streams が使えても Fetch は逐次受信をしません。WASM は一般のホスト import やメモリ・テーブル・グローバルの JS 連携に未対応。[Streams](../tests/streams_platform_expansion.rs)、[暗号](../tests/javascript_crypto_policy.rs)、[WASM](../src/js/runtime/wasm.rs)。 |
| メディア・権限・RTC | ブラウザーの許可画面、対応 OS の収録・プレビュー・WAV 録音、限定的な WebRTC | RTC は既定オフでコーデックと接続先に制限。一般の会議サービスは未検証。サイトアプリの登録に Service Worker は含まれません。[メディア](webrtc.md)、[サイトアプリ](integrations.md)。 |

通常の取得は本文64 MiB、Fetch は本文32 MiBまでで、タブ単位の応答受け渡しにも予算があります。メモリ HTTP キャッシュには別の上限があり、認証を含む要求・応答などを再利用しません。これらはレンダラー全体のメモリ使用量を一つの数値以下に抑える保証ではありません。テスト数の読み方は[開発と検証](development.md)へ。

---

[English](../docs/platform.md) · [目次](README.md)
