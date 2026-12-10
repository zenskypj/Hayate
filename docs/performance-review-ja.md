# 描画性能の査読と高速化計画

初回査読・性能計測の基準: `00e957a09479ded8c1ea3cf7cf11de0a750ce38f`。調査日: 2026-12-09 (JST)。提出前に上流の `4dce80261fc17b1a3e5772d6e9b11de101f63066` までを取り込み、追加された GC を再確認した。下記の性能計測は GC 取り込み前の基準版と変更版の比較であり、上流との統合後 HEAD を再計測した値ではない。計測対象の CSS 実装に上流からの変更はない。

## 結論と評価の範囲

大幅な高速化には、CSS の候補絞り込みに加え、変更のないスタイル・レイアウト・文字計測・描画を再利用する仕組みが必要である。現状には計算済みスタイルの共有、intrinsic size のキャッシュ、文字幅キャッシュ、表示領域だけを描くタイル、DOM geometry の revision チェックが既に存在する。「キャッシュがない」「常に全ピクセルを描いている」とする評価は正しくない。一方で、その多くが 1 回のレイアウトや 1 フレーム内だけの再利用にとどまる。

この文書では、コードから確認した事実と、今後計測する性能仮説を区別する。以下の提案は Chrome と同等の性能を達成したという主張ではない。実際の Chrome 比較は、同じページ、同じ操作、同じ描画結果を確認した上で行う。

### 提出前の更新: JavaScript の GC は導入済み

上流の [`4dce802`](https://github.com/zenskypj/Hayate/commit/4dce80261fc17b1a3e5772d6e9b11de101f63066) で、mark-and-sweep の GC が導入された。`src/js/runtime/gc.rs` は object と scope の到達可能性を調べ、回収した slot を free list に入れ、次回の割り当てで再利用する。`promises.rs::microtask_checkpoint()` の終端で、割り当て数が閾値に達した場合に回収する。実行中の call frame がある時や初期化中は回収しない。既存 #17 に対する「GC を新規導入する」という提案は、この変更によって実装済みになった。

グローバル、closure、timer、event listener と、複数 task にまたがる割り当てを対象にした回帰テストも追加されている。ただし、これでメモリ回収と仕様対応が完成したとは判定しない。次に扱う項目は以下である。

- **保持し続ける参照の整理。** `gc.rs::mark_roots()` は class の副テーブルと private element の所有 object を、`DomState::trace()` は DOM wrapper cache の全値を root とする。これらからの保持が不要になった object を解放できるよう、表の所有関係・寿命を検証する。単に root から外すと実行中の参照を壊すため、先に到達可能性と副テーブルの消去条件を設計する。
- **弱参照の実際の回収。** `collections.rs::Collection::trace()` は `WeakMap` / `WeakSet` についても key / value を強く mark する。`modern.rs` の `WeakRef` は対象を通常の property に保持し、`FinalizationRegistry.register()` / `unregister()` は回収処理を実装していない。ephemeron の処理、弱い target の消去、job をまたぐ生存条件、cleanup job をそれぞれ整備する。
- **停止時間とメモリの計測。** 現在の回収は停止型であり、mark / sweep の各段階を小さく分割する実装はない。live object 数と scope 数に加え、GC の p50 / p95 停止時間、arena の確保容量、RSS、文字列・buffer 等の byte 数を測る。`heap_cost()` は object / scope / binding の個数に基づく指標であり、byte 数の計測ではない。
- **安全点の検証。** 一つの長い task が大量に割り当てる場合、checkpoint 前に allocation limit に達する可能性は残る。`KAZE_GC_TRIGGER` / `KAZE_GC_VERIFY` を使った stress test を増やし、Promise、generator、module、DOM、host が保持する値を確認する。現在の verifier は通常 property・prototype・accessor と一部 scope 参照を検査するもので、全 ObjectKind と全 host root の独立した再検証ではない。

これらは上流コードの再査読から得た次段階の課題であり、今回の CSS 高速化が GC を実装したという意味ではない。新GCの長時間安定性や停止時間の実測結果も、この文書の CSS benchmark には含まれない。

## 今回の実装: グループ化された CSS セレクターの索引

### 問題

変更前の `src/css/cascade.rs` の `Subjects` は、ID・class・タグに対してルール番号を登録していた。候補ルールを取得した後の `ordered_for()` は、そのルールのカンマ区切りセレクターを全件照合していた。

```css
.item0, .item1, /* … */, .item1999 { color: green }
```

このスタイルで `.item1000` を持つ要素を処理すると、候補を一つに絞れるにもかかわらず、2,000 個のセレクターを調べる。2,000 要素なら 1 回の cascade pass で 4,000,000 回のセレクター照合となる。同じルールのセレクター一覧の長さを L、対象要素数を N とすると、この部分は O(N × L) で増える。

### 変更

- 索引のエントリーを `(rule, selector)` に変更する。
- 要素の ID・class・タグに関係するセレクターだけを照合する。
- 候補をルール順に並べ、同一ルール内で一致したセレクターの最大詳細度を取る。宣言は一度だけ追加する。
- `:is()` などの単純なキーで安全に絞れないセレクターは、従来どおり fallback の候補に残す。
- キーの小文字化は従来のままとし、最終照合で標準モードと quirks mode の大文字・小文字規則を確認する。
- 通常要素と `::before` / `::after` / `::placeholder` を区別する。
- `KAZE_TRACE` がない通常動作では、cascade の要素ごとの時計取得と診断カウンター更新を省く。環境変数の確認は cascade 構築時に一度だけ行う。

この例では selector matching の回数が 4,000,000 回から 2,000 回になる。これは照合回数の削減であり、ページ全体が 2,000 倍速くなるという意味ではない。CSS 解析、候補のソート、宣言処理、レイアウト、描画の時間は別途残る。索引エントリーは以前のルール番号一つから番号二つになるので、索引部分のメモリは増える。

仕様根拠: [Selectors Level 4: specificity](https://www.w3.org/TR/selectors-4/#specificity-rules)。セレクター一覧は、実際に一致したセレクターのうち最大の詳細度を使う。

### 回帰テスト

`tests/cascade_index.rs` は、最大詳細度、非一致 ID の詳細度を採用しないこと、ソース順、`!important` のレイヤー順、複合セレクターの残り条件、索引を持たないセレクター、標準モードと quirks mode の大文字・小文字規則を検証する。`src/css/cascade.rs` 内の unit test は、疑似要素の混在と 2,048 候補中の 1 件だけを照合することを検証する。

## 再現可能な計測

ベンチマークは `examples/bench_cascade.rs`。既定では 2,000 セレクター・2,000 要素を使用する。HTML と CSS の解析は測定区間から外し、対象要素全体の cascade pass を測る。warmup の後、1 sample あたり 5 pass を計測して 9 sample の中央値と p95、全 sample を JSON で出力する。

```sh
cargo test --locked --test cascade_index
cargo test --locked --lib css::cascade::tests
cargo run --release --locked --example bench_cascade -- grouped 2000 2000 5 9
cargo run --release --locked --example bench_cascade -- separate 2000 2000 5 9
```

`separate` は同じ宣言を 2,000 個の独立したルールとして書いた対照ケース。通常の 1 セレクター / 1 ルールで悪化しないかも確認する。引数は順に、`grouped|separate`、要素数、セレクター数、sample 内の反復回数、sample 数。

前後比較では同じベンチマークファイルを基準コミットの worktree にコピーし、同じ Rust、依存 lockfile、release 設定、CPU、OS で実行する。`KAZE_TRACE` は双方で無効にし、ビルド時間を測定値に含めない。1 / 100 / 2,000 セレクターを比較し、実行順を入れ替えて複数回測る。ブラウザー全体の速度と混同しないよう、結果の見出しを「CSS cascade microbenchmark」とする。

worktree 間で target directory を共有する場合は、基準版の実行ファイルを別の場所へコピーした後、`cargo clean --release -p hayate` を実行してから候補版をビルドする。パッケージ名と version が同じため、更新時刻によって別 worktree の成果物が再利用される場合がある。実際に Hayate 本体が再 compile されたことと前後の binary SHA を確認する。個別の target directory を使ってもよい。

統合計測では同一ローカル fixture の screenshot または layout tree を先に比較し、`KAZE_TRACE=1` の `style_ms`、`match_ms`、`sels`、`measure_ms` を採取する。診断モード自体が時間に影響するため、最終的な体感指標は trace 無効でも測る。

### 実測: CSS cascade microbenchmark

同じ環境で基準版と候補版を release / ThinLTO でビルドし、実行順を反転しながら 3 round 計測した。下表は各 round の 9 sample の中央値を取り、さらに 3 round の中央値を取った値。すべて 2,000 要素を処理した 1 pass の時間である。

| ルール構成 | セレクター数 | 基準版 (ms) | 候補版 (ms) | 基準 / 候補 |
| --- | ---: | ---: | ---: | ---: |
| 1 個の selector list | 1 | 1.002 | 0.717 | 1.40 倍 |
| 1 個の selector list | 100 | 4.979 | 0.769 | 6.47 倍 |
| 1 個の selector list | 2,000 | 81.555 | 0.823 | 99.06 倍 |
| 個別のルール | 1 | 0.948 | 0.674 | 1.41 倍 |
| 個別のルール | 100 | 0.958 | 0.797 | 1.20 倍 |
| 個別のルール | 2,000 | 1.214 | 0.992 | 1.22 倍 |

この約 99 倍は大きな selector list を狙った cascade 単体の結果であり、実サイト全体や Chrome に対する倍率ではない。通常構成の対照ケースにも中央値の改善は見られたが、短い計測には揺れがあり、例えば個別 100 ルールの候補版は 1 round で 1.823 ms、ほかの round では約 0.8 ms だった。性能保証や CI の時間閾値には使わない。

CPU・OS・Rust version・commit・binary/source hash、全 36 実行の sample と実行コマンドは [計測結果 JSON](benchmarks/cascade-selector-index.json) に保存した。追加した cascade の統合テスト 4 件と unit test 2 件は、計測時点の変更版で成功している。Chrome 比、WPT 全件、描画全体の frame 時間はこのベンチでは測っていない。上流 GC 取り込み後の統合検証は、PR の検証欄と総合査読文書を参照する。

## 続く実装候補

| 優先度 | コードで確認した事実 | 実装案 | 受け入れ条件 |
| --- | --- | --- | --- |
| P1 | `src/desktop/session.rs::Session::render()` は毎回 `RasterMeasurer::new()` を作る。文字幅キャッシュは `src/raster.rs::RasterMeasurer` に属する。 | タブ / 描画スレッドで measurer を保持する。フォント登録世代が変わった時には Pango context と metrics を更新する。項目数だけでなく byte 数でも容量制限する。 | 同じページの 2 回目以降の layout で文字計測 miss 数が減る。Web font のロード前後で幅・折り返しが正しく更新される。日本語・絵文字・RTL の回帰がない。 |
| P1 | `src/js/runtime/dom.rs::layout_for_paint()` から `src/layout/mod.rs::layout_document_at()` に入り、毎回 Cascade を構築し、UA CSS を解析し、layout pass を実行する。geometry API 用の revision cache は別途存在する。 | stylesheet / viewport / media / font の世代に応じた cascade の再利用を導入する。その後、DOM mutation・属性・疑似状態・layout・paint の dirty フラグを分ける。 | 非描画 timer の実行だけでは layout しない。属性・フォーム・Canvas・Shadow DOM・フォント・viewport の変更が反映される。`getBoundingClientRect()` 等で必要な同期 layout は維持する。 |
| P1 | `Session::poll_scripts()` は CSS animation の期限で `render()` を呼び、現経路は通常の layout を通る。 | transform / opacity だけが変わる効果を保持描画に分ける。合成用の property tree に scroll / transform / opacity / clip を置き、対応できる animation は layout を省く。 | transform / opacity animation 中に layout 実行回数が増えない。見た目、hit test、clip、stacking、accessibility の位置が一致する。 |
| P1 | `src/raster.rs::tile_bytes::serialize()` は ARGB32 を Base64 化し、`src/desktop/engine.rs::write_packet()` は JSON 全体を Vec に作る。画像面から Vec へのコピーもある。 | 最初に tile の payload を長さ付きバイナリに分離し、次に共有メモリ / Windows section / Linux memfd と複数バッファを検討する。制御メッセージは JSON のままでもよい。 | 同じスクロール操作で IPC bytes、encode/decode CPU、ピークメモリが減る。サイズ検証、破損パケット、遅い受信者、タブ終了時のバッファ寿命を検証する。 |
| P1 | `src/raster.rs::paint_page()` は fragment tree を走査し、Box は子へ再帰する。画像・テキストには clip 判定があるが、可視領域外の部分木をまとめて除外する索引はない。 | visual-overflow bounds を各部分木に保持し、タイルに交差しない部分木を除外する。変更矩形を追跡し、scroll では新しく露出したタイルのみ描画する。 | 画面外に内容が多いページで訪問 fragment 数が可視内容に近づく。はみ出した子、影、transform、sticky、絶対配置を切り落とさない。 |
| P2 | `src/css/selectors.rs::Nth::position()` は兄弟列の先頭 / 末尾から対象の位置を探す。全行に `:nth-child()` を適用すると繰り返し走査になる。 | 不変の style pass 内で parent ごとの element ordinal / type ordinal を作る。`of <selector>` は filter ごとの選択結果を共有する。 | N=1k/5k/10k の一覧で計算量を確認する。コメント・テキスト・別namespace・DOM挿入・削除・`:nth-last-*` の結果を維持する。 |
| P2 | `Selector::matches_target()` は複雑な selector のたびに pending Vec と seen HashSet を作る。子孫関係で祖先候補を列挙する。 | 小さい固定スタック / 再利用 scratch buffer と ancestor filter を段階導入する。`:has()` は selector と mutation の依存関係を記録する。 | 単純ケースのメモリ確保回数を削減。否定・兄弟・入れ子`:is()`・`:has()`の一致結果を全走査版と比較する。 |
| P2 | `src/raster.rs::measure()` は cache hit でも font family・language・text を複製し、16,384 件になると cache を全消去する。 | font の intern ID と借用可能な key lookup に変更し、LRU / clock eviction を使う。1 件の巨大文字列も byte budget に含める。 | hit path の allocation を測定。16k 件境界で突然全件 miss にならず、メモリ上限を維持する。 |
| P2 | container query があると `src/layout/mod.rs::layout_with_cascade()` は最大 9 pass を行い、各 pass で style cache を消す。安定時は途中終了する。 | query container 依存グラフを作り、サイズの変わった container に依存する要素だけ再評価する。循環は仕様に従って扱う。 | independent container が多いページで unrelated subtree の再計算を減らす。無条件に iteration 上限を下げる変更はしない。 |
| P1/P2 | 上流 `4dce802` で mark-and-sweep と slot 再利用を導入済み。checkpoint 終端で停止型の回収を行う。host 副テーブルの強い保持と弱参照の回収には残課題があり、実行系は AST 評価を使う。 | 既存 GC の root の寿命、弱参照、停止時間を改善する。その上で bytecode interpreter、shape / inline cache を導入し、profile で必要性を確認して baseline JIT へ進む。 | 生存する closure / Promise / host callback を保持しつつ、破棄された class / DOM を繰り返し作る長寿 SPA で heap / RSS が安定する。GC pause を計測し、Test262 の対応範囲を下げない。 |

優先度はコード構造と予想される利用頻度からの判断であり、実測結果に応じて並べ替える。

### IPC のサイズ例

1920 × 1080 の ARGB32 フレームは `1920 × 1080 × 4 = 8,294,400 bytes`。Base64 部分だけで `4 × ceil(bytes / 3) = 11,059,200 bytes` になる。仮に毎秒 60 枚を転送すれば約 664 MB/s という計算になるが、これは仮定の帯域量であり、現在の Hayate がこの頻度で転送できる、または常時転送しているという測定結果ではない。実際のタイル寸法、再描画回数、画面倍率、overscan をログに残して評価する。

## Chrome に近づける順序

1. ローカル fixture と実サイトで trace、CPU profile、RSS、転送量、p50 / p95 の frame 時間を採取する。壊れた描画や未実行の script は「高速化成功」に数えない。
2. selector 索引と text metrics の再利用で無駄な計算を減らす。既存 #3 HTTP cache と #15 接続再利用も、同一サイト再訪の測定に組み込む。
3. paint bounds、差分 tile、バイナリ IPC でスクロールの固定費を下げる。
4. dirty style / layout / paint と retained display list を整備する。
5. compositor thread と property tree を導入し、対象を絞った GPU 合成を行う。GPU を使うだけでは、毎フレームの DOM / CSS / layout の計算は消えない。
6. 導入済み GC の stress test、不要な強い保持の解消、弱参照の回収と停止時間計測を先に進める。次に AST から bytecode への変換と、実行 frame の root を明確にした interpreter を作る。property access の profile に基づいて shape / inline cache を入れ、それでも CPU の主要因が JS なら baseline JIT を検討する。書き込みバリアを要する世代別・incremental GC は、正確な root と mutation の管理が整ってから導入する。#5 の背景タブ休止・timer / animation 抑制は、この手順と並行して進められる。

[Chromium の RenderingNG 設計](https://developer.chrome.com/docs/chromium/renderingng-architecture)は style、layout、pre-paint、paint、raster、compositing を分け、不要な段階を省略する。この考え方を Hayate の現在の不変 `LayoutPage` とタイル設計に接続できる。[property tree と fragment 等のデータ構造](https://developer.chrome.com/docs/chromium/renderingng-data-structures)は、段階間の無効化境界を設計する参考になる。

## 評価セットと完了基準

| 分類 | ページ / 操作 | 測るもの |
| --- | --- | --- |
| CSS | 大きな selector list、utility CSS、深い子孫、nth-child の長い一覧 | cascade 時間、照合数、確保回数、結果一致 |
| Layout | 日本語記事、長文、table、flex / grid、container query | layout p50 / p95、pass 数、text cache hit、pixel / geometry 比較 |
| 入力 | 入力欄連打、IME、リサイズ、フォーム更新 | 入力から次の frame まで、UI 応答時間 |
| Scroll | 1万行、画像の多い一覧、nested overflow | missed frame、paint 訪問数、IPC bytes、CPU / RSS |
| Animation | transform / opacity、サイズ変更、requestAnimationFrame | layout 回数、compositor 時間、frame p95 |
| Navigation | cold / warm、同一サイト再訪、戻る・進む | DNS / connect / TLS / download / parse / style / layout / first frame |
| JS | Test262 で対応確認済みの workload、DOM 更新を含む SPA | wall time、task latency、heap plateau、GC pause |

Chrome 比は release build、同じ viewport・font・ページ内容・ネットワーク条件で計測し、Hayate が同じ処理と描画を完了するケースだけ比較する。全テストの成功率と速度の両方を出す。[Speedometer](https://browserbench.org/Speedometer3.1/)は Web アプリ応答性の統合評価に適するが、未対応 API によって workload が省略された場合はスコアを比較しない。60 Hz なら 1 frame の予算は約 16.7 ms、120 Hz なら約 8.3 ms という目安を使い、中央値だけでなく遅い frame を確認する。

## 参考一次資料

- [Selectors Level 4](https://www.w3.org/TR/selectors-4/)
- [Chromium RenderingNG architecture](https://developer.chrome.com/docs/chromium/renderingng-architecture)
- [RenderingNG data structures](https://developer.chrome.com/docs/chromium/renderingng-data-structures)
- [V8 Ignition](https://v8.dev/docs/ignition) — bytecode interpreter を先に置く設計の参考。
- [Speedometer 3.1](https://browserbench.org/Speedometer3.1/)

実行環境・前後の測定値・実際に成功したテストコマンドは PR の検証欄に記録する。未実行の WPT / Test262 全件や Chrome 比の値を、この査読結果から推定しない。
