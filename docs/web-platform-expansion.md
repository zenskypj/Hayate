# Web プラットフォームの変更履歴

## 0.3.0 Alpha（2026 年 12 月）

[現在の対応範囲](../docs-ja/platform.md)と [English feature map](platform.md) に、ページから確認できる動作と制限をまとめています。

- **読み込み**　外部スクリプトや画像の取得を並行して進めます。`defer` の文書順と、`async` を待つ間の DOM 準備を別々に検証します。
- **CSS と描画**　表と回り込み画像の配置を修正しました。透明度や変形だけが変わる一部の装飾では再レイアウトを省きます。表示中のタブはフレーム時計に合わせ、背景タブでは装飾専用の更新を止めます。
- **JavaScript**　プロパティが 1 個のオブジェクトの格納方法を変更し、読み込み後の空き時間に未使用領域を回収します。クロージャー、アクセサー、正規表現の状態を回収後にも検査します。

### 検証の入口

```sh
cargo test --locked --lib deferred_scripts_overlap_downloads_and_execute_in_document_order
cargo test --locked --lib async_script_allows_images_and_dom_ready_before_window_load
cargo test --locked --lib idle_trim_keeps_live_closures_accessors_and_regexp_state
cargo test --locked --test layout table_avoids_a_floated_figure_or_moves_below_it
cargo test --locked --test webapi_platform_expansion
```

以下の件数は 2026 年 12 月 9 日の実装差分です。0.3.0 全体の対応率や WPT の合格率には換算できません。

## 2026 年 12 月 9 日の JS・CSS・Web API 対応

基準は main `30fbe36602b83048ec27e0a379cf9d3f01a5ec0f`（0.1.4）。前回の issue 対応 PR のマージ後に、#31 の Web 標準対応と #38 の色関数対応を進めた変更です。以前から存在する API は新規件数に含めません。操作、関数名、色空間、インターフェースは数える単位が異なるため、合算した「対応率」は示しません。

## 追加規模

| 分野 | 今回の追加 | 数え方 |
| --- | --- | --- |
| ECMAScript | Set、Map/WeakMap、RegExp、Uint8Array、Math | **19 操作** |
| CSS 関数 | Color 4 と Values 4 | **25 関数名**。`hsla` は別名として1件を占める |
| CSS 色空間 | `color()`、既存 `color-mix()` の拡張 | `color()` は9色空間＋別名。`color-mix()` は1→15色空間 |
| CSS 単位 | `svmin/lvmin/dvmin/svmax/lvmax/dvmax` | **6 単位** |
| DOM | NodeIterator、StaticRange、Range、Selection | **15 呼び出し操作**、新規公開インターフェース3個 |
| Streams / Encoding | Writer、Transform、パイプ、文字コード変換 | **11 インターフェースを新規公開**。既存 ReadableStream の5メソッドと async iterator も追加 |

## ECMAScript

| 対象 | 新規 API | 件数 |
| --- | --- | ---: |
| Set.prototype | `union`, `intersection`, `difference`, `symmetricDifference`, `isSubsetOf`, `isSupersetOf`, `isDisjointFrom` | 7 |
| Map.prototype / WeakMap.prototype | それぞれ `getOrInsert`, `getOrInsertComputed` | 4 |
| RegExp | `escape` | 1 |
| Uint8Array | `fromBase64`, `fromHex` | 2 |
| Uint8Array.prototype | `toBase64`, `toHex`, `setFromBase64`, `setFromHex` | 4 |
| Math | `sumPrecise` | 1 |

Set は set-like プロトコルの取得順、サイズによる分岐、挿入順、処理中の集合変更、重複、SameValueZero、早期終了時の IteratorClose を扱います。結果は差し替えたグローバルコンストラクターに依存しません。Map/WeakMap は既存値が `undefined` でも維持し、computed callback 中に同じキーが挿入された場合の順序と最終値を扱います。

`RegExp.escape` は先頭英数字、構文文字、句読点、制御文字・空白、単独サロゲートを区別します。Uint8Array codec は標準／URL alphabet、padding、3種類の最終チャンク処理、部分ビュー、入力消費数、エラー以前の完了チャンクの書き込み、options getter による detach を扱います。

`Math.sumPrecise` は有限値を `2^-1074` 単位の整数として正確に加算し、最後に一度だけ ties-to-even で丸めます。途中の overflow と相殺、subnormal、符号付きゼロ、Infinity/NaN、非 Number の検証を含みます。依存ライブラリーの追加はありません。

既存の `Promise.try/withResolvers`、Iterator helpers、`Math.f16round` は新規件数に含めません。既存の strict function の `this` 変換や strict assignment の完全準拠は、この変更で解決したものではありません。

## CSS

新規の色関数名は `hsl`, `hsla`, `hwb`, `lab`, `lch`, `oklab`, `oklch`, `color` の8個です。数学関数は `round`, `mod`, `rem`, `abs`, `sign`, `hypot`, `pow`, `sqrt`, `log`, `exp`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2` の17個です。

`color()` は `srgb`, `srgb-linear`, `display-p3`, `display-p3-linear`, `a98-rgb`, `prophoto-rgb`, `rec2020`, `xyz-d50`, `xyz-d65` と、D65 を指す別名 `xyz` を受け付けます。`color-mix()` はこれら9色空間に `lab/lch/oklab/oklch/hsl/hwb` を加えた15色空間を扱います。極座標の補間では `shorter/longer/increasing/decreasing` の hue 経路を指定できます。

計算では数値、割合、長さ、角度の型を区別し、単位の合わない式を拒否します。既存の `calc/min/max/clamp` も opacity、scale、rotate、gradient の角度、色チャネルへ接続しました。色の転送関数と白色点を変換し、入れ子の色混合を浮動小数点で処理してから sRGB 描画形式に変換します。HWB の white/black の合計が100%を超える場合は比率で正規化します。

cascade、computed style、CSSOM、`CSS.supports()` は同じ値パーサーを使います。未対応の構文によって以前の有効な宣言を失わないよう、無効値の fallback も確認しています。

残る制約:

- relative color、欠損チャネル `none`、カスタム色プロファイルは未対応。
- 描画と computed style のシリアライズは8-bit sRGB の `rgb()/rgba()`。広色域ディスプレイへの直接出力ではない。
- 補間色空間の追加は `color-mix()` が対象で、gradient の `in oklab` 等は含まない。
- 未解決の px/% 混在値を必要とする非線形演算、文脈がない相対長の scalar 計算、時間・周波数・解像度・flex 次元の演算は対象外。
- 現在の viewport モデルでは small/large/dynamic は同じ寸法を使う。

## DOM

新規公開インターフェースは `NodeIterator`, `AbstractRange`, `StaticRange` の3個です。

| 対象 | 新規の呼び出し操作 | 件数 |
| --- | --- | ---: |
| StaticRange | コンストラクター | 1 |
| Document | `createNodeIterator` | 1 |
| NodeIterator | `nextNode`, `previousNode`, `detach` | 3 |
| Range | `compareBoundaryPoints`, `isPointInRange`, `comparePoint`, `intersectsNode`, `cloneContents`, `extractContents`, `surroundContents` | 7 |
| Selection | `setPosition`, `setBaseAndExtent`, `deleteFromDocument` | 3 |

`Selection.direction`、NodeIterator の読み取り属性、StaticRange の境界属性、Range の比較定数も追加しました。属性と定数は15操作に含めません。

既存 TreeWalker の7走査メソッドは `FILTER_REJECT/SKIP`、root の境界、フィルターの例外・再入を処理します。Range の `deleteContents/insertNode/toString` 等を実際のツリー操作へ接続し、部分選択された祖先を保った複製・抽出を行います。完全に選択されたノードの抽出は移動です。

Range と NodeIterator の位置はネイティブのライブ状態として保持し、挿入・削除・置換、CharacterData、`splitText`、`normalize` に追随します。Document は弱参照で登録するため、不要になった Range/Iterator を登録簿が保持し続けません。

Document の factory を `Object.prototype` に配置していた初期化順序も修正しました。Selection の anchor/focus と向き、別 Document の `getSelection()`、table/SVG の contextual fragment、`importNode` の ownerDocument を確認しています。

残る制約:

- Range の矩形は要素ボックスによる近似。文字ごとの矩形、複数行の断片、caret は未接続。
- Selection のスクリプト状態が対象で、ネイティブのドラッグ選択表示や編集 UI への接続は含まない。
- shadow DOM をまたぐ Selection、`getComposedRanges` は未対応。
- `Selection.toString()` は DOM テキストで、CSS の表示状態やフォームコントロールの選択文字列は反映しない。
- Attr を Range 境界にする操作、単独サロゲートを損失なく保持する CharacterData は基盤 DOM の制約として残る。

## Streams / Encoding

| 分野 | 新規公開インターフェース |
| --- | --- |
| Readable | `ReadableStreamDefaultReader`, `ReadableStreamDefaultController` |
| Writable | `WritableStream`, `WritableStreamDefaultWriter`, `WritableStreamDefaultController` |
| Transform | `TransformStream`, `TransformStreamDefaultController` |
| Queue | `ByteLengthQueuingStrategy`, `CountQueuingStrategy` |
| Encoding | `TextEncoderStream`, `TextDecoderStream` |

controller は直接 `new` できず、stream の callback へ渡されます。既存 ReadableStream に static `from`、`pipeTo/pipeThrough/tee/values`、`Symbol.asyncIterator` を追加しました。reader の `closed` は close/error/lock 解放に連動します。

Writable は start 完了後の write の直列化、weighted queue、`desiredSize/ready/closed`、lock、close/abort、controller の error/signal を扱います。Transform は readable の容量に応じて書き込みを待ち、transform/flush/cancel/error/terminate を伝播します。パイプは `preventClose/preventAbort/preventCancel` と AbortSignal を処理し、完了時に両側の lock を解放します。

`tee()` は各分岐へデータを配り、両方のキャンセル理由を元の source に渡します。元の source の lock は保持し、source error は分岐の queue にも伝播します。文字コード変換は chunk 境界をまたぐサロゲートペア、複数バイト列、BOM、最終 flush、fatal エラーを処理します。

残る制約:

- 追加の writable/transform/pipe/encoding API は、AbortController/EventTarget が存在する **document の環境**で公開。bare `Realm` / `--run-js` と dedicated Worker への同じ API 群の公開は今後の課題。既存 native ReadableStream/TextEncoder/TextDecoder は維持。
- default stream が中心。BYOB reader、byte stream の完全な転送・分岐、stream 自体の structured clone/transfer は未対応。
- Fetch のネットワーク取得を逐次化する変更ではなく、既存の受信・本文予算モデルを利用。
- Streams/Encoding、DOM、CSS、ECMAScript の各仕様や WPT/Test262 全体への完全準拠は主張しない。

## 検証

新規の回帰は4ファイル、計71テストです。

| ファイル | テスト数 |
| --- | ---: |
| `tests/javascript_platform_expansion.rs` | 19 |
| `tests/css_platform_expansion.rs` | 14 |
| `tests/webapi_platform_expansion.rs` | 13 |
| `tests/streams_platform_expansion.rs` | 25 |

再現コマンド:

```bash
cargo test --locked --offline --test javascript_platform_expansion \
  --test css_platform_expansion --test webapi_platform_expansion \
  --test streams_platform_expansion
cargo fmt --all -- --check
```

### 実行結果

| 検証 | 結果 |
| --- | --- |
| 変更前 main の library/binary/local integration | 527 passed、0 failed、既存1件 ignored |
| 変更後の同じ範囲＋追加4 suites | **598 passed、0 failed、既存1件 ignored** |
| 追加した4 suites の個別再実行 | 71 passed、0 failed |
| Python の CI 回帰判定・接続 fixture | 9 passed |
| `cargo fmt --all -- --check` / `git diff --check` | 成功 |
| `tools/generate_licenses.py --offline --check` | cargo-about 0.9.3 で成功 |

Rust 1.92.0、Linux x86-64、kernel 6.18.64、`--locked --offline`、`CARGO_BUILD_JOBS=2`、dev/test の debug 情報無効で実行しました。追加の依存関係や Cargo.lock の変更はありません。

この環境では Landlock ABI の問合せが `ENOSYS` を返すため、変更前後とも以下の3件だけを明示的に除外しました。製品と CI のサンドボックス設定は変更していません。

- `sandbox::page_engine::tests::page_engine_cannot_read_or_modify_files_outside_allowed_directories`
- `independent_engine_owns_navigation_and_rasterization`
- `rejects_truncated_or_oversized_engine_packets`

既存の ignored は uBlock background smoke の1件です。外部サイトの応答や API 認証情報に依存する `live_sites` は全体成功数に含めません。Windows ビルド、ネイティブ GUI 操作、WPT/Test262 全体の実行結果を示すものではありません。

## 一次仕様

- [ECMAScript collections](https://tc39.es/ecma262/2026/multipage/keyed-collections.html) / [Set methods](https://tc39.es/proposal-set-methods/) / [Map upsert](https://tc39.es/proposal-upsert/)
- [RegExp.escape](https://tc39.es/ecma262/2026/multipage/text-processing.html#sec-regexp.escape) / [Uint8Array codecs](https://tc39.es/proposal-arraybuffer-base64/spec/) / [Math.sumPrecise](https://tc39.es/ecma262/2026/multipage/numbers-and-dates.html#sec-math.sumprecise)
- [CSS Color 4](https://www.w3.org/TR/css-color-4/) / [CSS Color 5](https://www.w3.org/TR/css-color-5/) / [CSS Values 4](https://www.w3.org/TR/css-values-4/)
- [DOM Standard](https://dom.spec.whatwg.org/) / [Selection API](https://w3c.github.io/selection-api/)
- [Streams Standard](https://streams.spec.whatwg.org/) / [Encoding Standard](https://encoding.spec.whatwg.org/)
