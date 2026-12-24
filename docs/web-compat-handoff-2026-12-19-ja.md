# Hayate ウェブ互換性改善の引き継ぎ（2026-12-19）

## 次のセッションに貼るプロンプト

> Hayate のウェブ互換性改善を引き継いでください。AGENTS.md と docs/web-compat-handoff-2026-12-19-ja.md を読み、まず継続中の測定の状態を確認して結果を回収してください。既存の変更と測定結果を保全し、重複起動を避けてください。wpt.fyi 掲載を目指して WPT を最優先にし、Test262 は 98〜99% を目安にします。失敗の多い共通原因と回帰を直し、主な未対応仕様を広く実装した後、有名サイトを複数選んで実際のエラーと見た目を同条件の Chrome と比較してください。最後にジャンル別の実装内容と件数、同条件での WPT・Test262 の前後差と回帰、サイト別の結果と未解決点を報告して一旦停止してください。外部への結果送信や公開は行いません。

## 最初に確認すること

- リポジトリは `/media/kazuya/DATA3/Hayate-public`。開始時 HEAD は `e8e81460d279d670b550ddb44322c031a094774a`。実装は未コミットで、新規のソースやテストにも未追跡ファイルがある。開始前からの `.github/workflows/nightly-conformance.yml` の変更と `examples/setup/preview/` を保全する。リセットや一括削除をしない。
- ユーザーの希望で新しい実装と測定の開始を停止し、既存の WPT 測定と専用サーバーを残した。セッション番号は次回使えない場合がある。PID は起動引数と保存先を照合し、ログの更新状況も確認する。サンドボックス内からプロセスが見えない場合がある。
- ローカルの測定データ、再現用コマンド、バイナリは Git 管理外。以下はリポジトリのルートから実行する読み取り専用の確認手順。

~~~bash
R="$PWD/target/verification/compat-1219"
C=/media/kazuya/DATA3/hayate-full.WEE5nw
cat "$R/replay.md"
ps -p 2899685,2904467,3824414,3969699 -o pid,etime,args | cut -c1-240
wc -l "$R/before/wpt.jsonl" "$R/stage2/focus.jsonl"
tail -n 4 "$R/before/wpt.log" "$R/stage2/focus.log" | cut -c1-200
grep -c 'TEST_START:' "$R/upstream/full-before/run.log"
tail -n 5 "$R/upstream/full-before/"{out,run}.log | cut -c1-200
ls -lh "$R/upstream/full-before/wptreport.json"
~~~

### 2026-12-19 22時05分 JST の途中経過

| 測定 | セッション / PID | 保存先（$R 以下） | 途中経過 |
|---|---|---|---|
| 独自 WPT 変更前、18 並列 | 21926 / 2904467 | `before/wpt.{jsonl,log,provenance.json}` | 54,775 行 / 135,010 件 |
| upstream wptrunner 変更前、12 並列 | 11447 / 3824414 | `upstream/full-before/{run.log,out.log,wptreport.json,screenshots.txt}` | TEST_START 6,837 回、対象 73,882 件 |
| 独自 WPT stage2 抜粋、6 並列 | 85032 / 3969699 | `stage2/focus.{jsonl,log,provenance.json}` | 791 行 / 1,273 件 |
| 独自 WPT 専用サーバー | 78268 / 2899685 | `server.json`、`server-24080.log` | HTTP 24080、HTTPS 24443 |

- 上記は完走件数や合格数ではない。wptreport.json は終了まで空の場合がある。完走判定には末尾の集計、JSON、ID の重複・欠落を使う。途中で停止した場合は保存済みバイナリを使い別名で再測定する。独自サーバーは依存する測定がすべて終わった後に今回のものだけ終了する。既存の 38080 番には触れない。
- WPT は `6f10607af23ea6e469a0e7122d4778161749380f`、`$C/wpt-manifest.json` の SHA-256 は `e8e6d09480b6a866c6b3559c000c61df6a0e1756265e6d7ca7ace9181d44e71a`。Test262 は `022c08cbd30ff8936afc56e4dca5862fba8388af`。比較元は今回保存した `$R/before`。別作業の `$C/after` を混ぜない。
- upstream は `tools/wpt/run_upstream.py` と `tools/wpt/product/`、`$R/tmp/wpt-venv`、`$R/tmp/up-wpt`（28080 / 28443）を使用。testharness・reftest・crashtest が対象。独自の `tools/check_wpt.py` は manual や第三者テストなどを含み母集団が異なる。wpt.fyi への掲載・アップロードは未実施。WebDriver 対応や掲載要件の確認も残る。

## 確定した中間比較

| 指標 | before | stage1 | 差 |
|---|---:|---:|---:|
| Test262 全 103,752 variant（53,999 ファイル） | 94,406 合格、90.99% | 96,328 合格、92.84% | +1,922、回帰 0 |
| upstream 固定 1,044 件の全項目合格ファイル | 126 | 368 | 新規合格 285、回帰 43、純増 242 |
| 同じ抜粋の ERROR / TIMEOUT | 332 / 21 | 64 / 18 | −268 / −3 |

- Test262 は `$R/{before,stage1}/test262.{jsonl,json,log}`。失敗 9,271 → 7,349、limit は両方 75。タイムアウト・クラッシュはいずれも 0。98% まであと 5,349 合格。比較キーは path と variant の組。
- upstream は `$R/upstream/{before,stage1}/wptreport.json` と `$R/upstream/stage1/compare.json`。サブテスト合格は 10,044 / 22,635 → 21,013 / 34,626。初期化エラーの解消で母数が変わった。ファイルの OK だけで全項目合格と判定しない。43 件の回帰には後続で修正を入れたが、同条件での再確認は未了。
- stage1 は JS と初期の CSS 対応まで。stage2 は追加の CSSOM、フォント、フレーム、IndexedDB 等を含む。途中の共通 IndexedDB 453 件は 2 → 346 合格。CSS Text の `hanging-punctuation-valid.html` と `word-space-transform-valid.html` で回帰を観測。完走後に再集計する。stage2 には最後の CSS プロパティ登録と XML 関連変更が入っていない。現ワークツリーでの最終版測定は未実施。

## 実装の棚卸し

以下は差分確認用。括弧内は数えられるメソッドや型の件数で、仕様全体の完了数ではない。最終報告は同じ粒度でジャンルごとに数え、部分対応と試験基盤を区別する。

| 分野 | 追加・改善した内容 | 主な場所 |
|---|---|---|
| JS 組み込み | Annex B の String HTML メソッド 13 件、match 系、repeat、Error.cause / stack / isError、Array の species・Proxy・flatten、bind、関数のソース表現、JSON | `src/js/runtime/{sequence_methods,errors,array_methods}.rs` ほか |
| JS 非同期・反復 | DisposableStack 系 2 型、Iterator.zip / zipKeyed 2 件、Promise の withResolvers / allKeyed / allSettledKeyed 3 件。using 構文は別課題 | `disposal.rs`、`iterators/zip.rs`、`promises.rs` |
| CSS・描画 | ネストと相対セレクタ、:scope、display、テキスト・空白、整列、背景レイヤー、平面変形、フォントと合字、値検証。単位換算などに部分対応あり | `src/css/{nesting,cssom}.rs`、`src/css/computed/`、`src/layout/`、`src/raster/` |
| CSSOM | ルールの動的編集、CSSNestedDeclarations、Typed OM と 3 種のスタイルマップ、@property / CSS.registerProperty / CSSPropertyRule と継承 | `src/js/runtime/{styles.rs,stylesheet.rs,css_typed_om.js}`、`src/css/computed/registration.rs` |
| DOM・表示 | DOMRect 系 2 型、DOMQuad、DOMMatrix 系 2 型、変形後の矩形、elementsFromPoint、checkVisibility、scrollIntoView。smooth は即時移動 | `src/js/runtime/geometry.js`、`src/js/runtime/dom/geometry.rs` ほか |
| HTML・URL・XML | Shift_JIS / EUC-JP のクエリ、名前付き iframe へのフォーム送信、XML 系 3 MIME のスクリプト順序、CSP、名前空間、XHTML の定義済み実体。任意 DTD は未対応 | `src/browser/`、`src/html/xhtml.rs` |
| データ・永続化 | Blob.stream、Blob / File の構造化複製、IndexedDB 12 インターフェースと DOMStringList、SQLite 保存、競合処理、ロールバック、索引、カーソル。32 MiB 上限あり | `src/js/runtime/indexed_db.js`、`structured_clone/persistent.rs`、`src/browser/storage/indexed.rs` |
| 試験基盤 | upstream wptrunner 用 Hayate product、実行・比較ツール、回帰テスト | `tools/wpt/`、`examples/wpt_probe.rs`、`tests/` |

直近の対象別テストは `$R/xml2.log` で XML 2 件と CDATA 1 件、`reg1.log` で CSS 20 + 15 件、`db2.log` で lib 9 + browser 3 件が合格。既存の `tests/javascript_iterators.rs` は Iterator.concat のプリミティブ文字列を TypeError とし、ボックス化した文字列の成功も検証するよう修正。全変更後の Rust 全体テストは未実施。

## 回収後の進め方

1. 既存結果を保全し、`$R/replay.md` の共通 variant 集計を使う。WPT の分野別失敗と回帰を調べる。IndexedDB の大きな getAll、イベント例外とトランザクションの有効期間、CSS Text の回帰、DOM・HTML、CSS reftest、未実装の SharedWorker が候補。Test262 は RegExp、Intl、Annex B、Temporal などから WPT にも効くものを優先する。
2. ビルドや大規模テストの前後に `df -h / /media/kazuya/DATA3 /tmp /dev/shm` と対象の `du -xhd1` を確認する。既存 target を再利用する。稼働中の環境、成果物、配布ツール、他作業のキャッシュを保全し、AGENTS.md に従って不要な今回の一時生成物だけを作業終了後に整理する。treg は使わない。
3. `cargo fmt --all -- --check`、`git diff --check`、`mkdir -p target/hc19` の後に `TMPDIR="$PWD/target/hc19" CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --lib --tests`。ソケット用に一時パスを短くする。ローカル通信等に必要な権限は環境に合わせて申請する。
4. `$R/replay.md` に沿って最終版の release バイナリとハッシュを保存し、固定抜粋、upstream 全対象、独自 WPT、Test262 の前後をそれぞれ同条件で比較する。upstream は `tools/wpt/compare_reports.py` で同じリビジョン・ID 集合を確認する。
5. **実サイトはまだ未調査。** Wikipedia、Yahoo! JAPAN、GitHub、MDN、YouTube、Zenn などで、実際の Chrome（`/usr/bin/google-chrome`）と Hayate 変更前・最終版を同一 URL、画面幅、DPR、フォント、待機条件、未ログインで比較する。例として 1280×900、DPR 1。スクリーンショット、JS 例外、通信失敗、レイアウト崩れ、主要操作を記録する。`tools/compare_browser_layout.mjs` は幾何情報の補助に使う。通信制限やボット判定とエンジンの問題を切り分ける。
6. ジャンル別件数、テストの対象範囲・合格数・増減・回帰、実サイト別のエラーと Chrome との差、残課題を日本語で報告して停止する。
