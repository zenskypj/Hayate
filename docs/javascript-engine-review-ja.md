# JavaScript 実行系の査読・改善・検証

2026-12-09（JST）。基準は main [`30fbe36602b83048ec27e0a379cf9d3f01a5ec0f`](https://github.com/zenskypj/Hayate/commit/30fbe36602b83048ec27e0a379cf9d3f01a5ec0f)。[Issue #42](https://github.com/zenskypj/Hayate/issues/42) の実装と検証結果を記録する。

今回の対象は関数呼出し、名前アクセス、多段 bind、Array / Promise の仕様差、弱参照 GC、Test262 の実行基盤である。Hayate は引き続き AST interpreter で、GC は task 境界の mark-and-sweep。Function AST / body の Rc 共有と Map / Set のハッシュ索引は基準版にもあり、今回の成果には含めない。

## 実装した変更

| 領域 | 基準版で確認した問題 | 変更と確認する動作 |
| --- | --- | --- |
| 関数呼出し | 毎回、引数・宣言・衝突検査用の情報を再構築する | 不変な FunctionPlan を再利用し、呼出しごとの環境・closure・TDZ を維持 |
| 名前アクセス | bindings と同じ索引を別 map に持ち、通常代入でも名前を clone する | IndexMap の slot を直接探索し、必要な場合だけ名前を確保 |
| 多段 bind | 各段で、それまでの全引数をコピーし直す | 最終順序の一つの Vec に配置。各段の累積引数の limit charge は維持 |
| bind / Proxy / construct | Proxy の prototype と length の観測順、bound newTarget、IsConstructor に不一致 | 内部操作の順序と能力判定を修正し、Proxy trap を余分に読まない |
| コピー系 Array | 穴を詰めて添字を壊す、疎配列で Rust slice panic、不要な getter を読む | toReversed / toSorted / toSpliced / with の Get・変換・範囲検査を修正 |
| Promise | combinator の iterator close 漏れ、finally cleanup の PromiseResolve が選択済み species を使わない | 元の例外・host limit・constructor を保持し、捕捉値を GC trace |
| 弱参照 | WeakMap / WeakSet / WeakRef が対象を強く保持し、FinalizationRegistry は実処理を持たない | ephemeron、内部 brand、対象消去、登録・解除・後続 cleanup を実装 |
| GC の参照と会計 | class / private instance の過剰 root、Symbol key と Super base の保持漏れ、entry の会計漏れ | 所有者から trace し、弱い参照の消去を slot 再利用前に確定。live cost と解放を修正 |
| 仕様検証 | 非 strict のみ、harness の連結、例外文字列での判定 | Script 分離、variant ごとの Realm / process、phase・例外分類、固定集合・既知不足の gate |

実装: [runtime](../src/js/runtime.rs)、[FunctionPlan](../src/js/runtime/execution_plan.rs)、[function operations](../src/js/runtime/functions.rs)、[Array](../src/js/runtime/array_methods.rs)、[Promise](../src/js/runtime/promises.rs)、[GC](../src/js/runtime/gc.rs)、[弱参照状態](../src/js/runtime/weak_refs.rs)。

### 関数の準備と bound function

FunctionPlan は引数名、default / rest / arguments の条件、var / lexical 名、関数宣言の AST 位置を保持する。キャッシュは最大 512 関数・保持 metadata 4 MiB。Function AST へは Weak で参照し、JavaScript の Value / ObjectId / ScopeId を保存しない。上限を超える単一 plan はその呼出しにだけ使う。これはプロセス全体や JavaScript heap の上限ではない。

parameter の評価、default parameter の環境、TDZ、var 初期化、function object と closure の作成は呼出しごとに行う。with / eval / delete で変わる環境を固定 slot だけで処理する最適化は入れず、scope 内で重複していた索引だけを除いた。キャッシュの退避は古い保持項目から行い、LRU とはしていない。

bind の引数は内側の bound 引数、外側の bound 引数、実際の呼出し引数の順に配置する。各段の実行制限は緩めない。construct では、その段の bound function 自身と一致する newTarget だけを次の target に置換し、明示された別の newTarget は維持する。Proxy の prototype → own length descriptor → length → name の観測順も確認する。

IsConstructor は Proxy の construct getter を読まず、target の能力を調べる。prototype プロパティを持たない組込み Proxy も constructor と認識する。Symbol / BigInt は構築の本体が throw することと能力判定を区別し、direct / bound / Proxy wrapper の回帰で誤って除外しないことを確認する。仕様: [bind](https://tc39.es/ecma262/2026/multipage/fundamental-objects.html#sec-function.prototype.bind)、[Bound Function](https://tc39.es/ecma262/2026/multipage/ordinary-and-exotic-objects-behaviours.html#sec-bound-function-exotic-objects)、[Symbol](https://tc39.es/ecma262/2026/multipage/fundamental-objects.html#sec-symbol-constructor)、[BigInt](https://tc39.es/ecma262/2026/multipage/numbers-and-dates.html#sec-bigint-constructor)。

Native 全体の能力判定には不足が残る。Proxy の特例以外では変更可能な own `prototype` も判定に使うため、`Math.max.prototype = {}` としてから Promise の species に指定すると、本来必要な TypeError が出ない。これは基準版から残る問題で、Native に不変の `[[Construct]]` 能力を持たせ、通常・bound・Proxy の各経路から同じ判定を使う修正が必要である。今回の変更を IsConstructor の完全対応とはしない。

### Array と Promise

コピー系4メソッドは、疎配列の穴を出力の undefined 要素として扱う。toReversed の降順 Get、toSorted の comparator 検証、toSpliced の省略引数と undefined の区別、with の index 変換と範囲検査を、それぞれの順序で行う。toSpliced で削除する位置、with で置換する位置は読み取らない。結果の長さが不正な場合は要素を読む前に拒否する。

toSpliced は入力全体を中間 Vec にする処理を除き、出力に残る範囲だけを読む。大量削除時の改善と、getter を余分に呼ばない仕様修正が同じ処理で成立する。

Promise combinator は iterator 取得後、constructor.resolve の呼出しや、その結果の then の取得・呼出しに失敗した場合に iterator を閉じる。constructor.resolve 自体の取得失敗は iterator を取得する前に拒否し、iterator 自身の next / done / value の失敗とも区別する。通常の例外では元の拒否理由を維持し、host の allocation limit は実行停止として伝える。finally は最初に決めた species を cleanup handler から保持し、cleanup の戻り値を待つ PromiseResolve に利用する。

仕様: [Array](https://tc39.es/ecma262/2026/multipage/indexed-collections.html)、[Promise](https://tc39.es/ecma262/2026/multipage/control-abstraction-objects.html#sec-promise-objects)、[IteratorClose](https://tc39.es/ecma262/2026/multipage/abstract-operations.html#sec-iteratorclose)。

### 弱参照 GC と finalization

WeakMap の value は key が別の強い経路から到達できた場合に mark する。未確定の value を key ごとの待機表に置き、新たに key が mark されたとき作業リストへ移す。全 WeakMap を繰り返し総走査せず、長い連鎖も再帰なしで処理する。WeakSet は要素を強参照しない。

Symbol は通常の値、property / descriptor の key、class の computed field、停止した generator の reference からの到達を追跡する。well-known と登録済み Symbol の強い参照も維持する。WeakRef の状態は通常 property に置かず、receiver を内部状態で検証する。constructor / deref で見た対象は現在の同期処理と Promise checkpoint の終わりまで保持する。

FinalizationRegistry の callback と held value は強く、target と unregister token は弱く参照する。GC は user callback を呼ばず後続 checkpoint 用の queue を作る。通常の Promise job を先に処理し、callback にも task budget を適用する。cell は callback を呼ぶ前に取り除き、例外で同じ cell を再配信しない。残る cleared cell は再queueする。unregister は既に cleanup 待ちの cell にも効く。

生存中の登録と cleanup 待ちの登録を分け、GC で一度だけ振り分ける。cleanup ごとに大量の生存登録を探し直さない。弱い target / token と collection entry は arena slot の再利用より先に消去する。class constructor / private instance の side table 自体は無条件 root にせず、到達できる所有者から metadata を trace する。

collection entry（強い collection の tombstone を含む）と finalization cell を GC 後の live allocation cost に含める。初期組込みの回収によって基準分の控除後の counter が 0 になった場合も、解放で underflow しない。byte 単位の総 heap 会計や incremental / concurrent / generational GC は今回導入していない。

仕様: [WeakRef / FinalizationRegistry](https://tc39.es/ecma262/2026/multipage/managing-memory.html)、[弱参照の処理モデル](https://tc39.es/ecma262/2026/multipage/executable-code-and-execution-contexts.html#sec-processing-model-of-weakref-and-finalizationregistry-targets)。回収と cleanup の実行時刻を保証する API ではない。

## 実行性能と Rust 回帰

### 実行時間

同じ [Rust example](../examples/bench_javascript.rs) を両版で release build し、8条件について3ラウンド、ラウンドと条件ごとに実行順を交互にした。各プロセスは1回 warmup の後、9 sample × 3回の実行を測り、各回の戻り値を検証する。全48プロセス、432 sample、1,296回の測定が成功した。表はプロセス内中央値を3ラウンド集めた中央値で、倍率は基準時間 ÷ 候補時間。

| 条件（1回の測定対象） | 基準 ms | 候補 ms | 時間比 |
| --- | ---: | ---: | ---: |
| 1分岐の関数を10,000回呼ぶ | 11.345 | 9.957 | 1.14倍 |
| 512分岐の関数を10,000回呼ぶ（先頭8分岐を使用） | 62.200 | 14.115 | 4.41倍 |
| 小さな加算関数を10,000回呼ぶ | 12.594 | 10.096 | 1.25倍 |
| 単純代入3種を30,000ループ | 26.991 | 29.313 | 0.92倍 |
| bind 1段を2,000回呼ぶ | 3.666 | 2.782 | 1.32倍 |
| bind 128段を2,000回呼ぶ | 21.106 | 8.437 | 2.50倍 |
| 2,000要素から1,999要素を toSpliced で削除、1,000回 | 356.403 | 7.736 | 46.07倍 |
| 2,000要素を toReversed、50回 | 88.969 | 90.112 | 0.99倍 |

大きな関数の宣言情報再利用、多段 bind のコピー削減、大量削除時の不要な Get の除去が狙った条件で改善した。一方、単純代入は約8.6%、逆順コピーは約1.3%遅い測定となり、これらの高速化は確認できなかった。条件別・ラウンド別の値を残し、遅い値を除外していない。複数変更をまとめて比較しているため、単独最適化ごとの寄与は分離していない。

環境は Linux x86_64、Intel Xeon Platinum 8573C、Rust 1.92.0、thin LTO、`CARGO_INCREMENTAL=0`。CPU affinity は固定せず共有環境で測っており、特に短い処理にはラウンド間の変動がある。ビルド、他のテスト、他の測定プロセスを停止してから正式計測を開始した。設定確認用の calibration は正式値に含めていない。

Realm 作成、workload の初回解析と配列・bound chain の構築、プロセス起動、ビルドは時間から除いた。毎回の短い `runBenchmark()` の解析、実行、通常の Promise / GC checkpoint は含む。これは固定した JS microbenchmark の差であり、実サイトの表示・応答時間、Chromeとの速度比、RSS、GC停止時間は測っていない。

基準・候補のビルド入力と binary hash は、ビルドから計測終了まで一致した。測定時のローカル commit `970b324664a4d827d83604f1d8759575cc2fd013` と公開した実装 commit `a23c84e2eb4a3b254f58a671be62abe0b328c49e` は同じ tree `937535d66ebc326f1aa6c85437583d0e9886d4a5` を持つ。測定中の未commit差分は文書・結果ファイルで、測定入力は変更していない。

[全 sample・stdout・実行順・環境・build / input / binary hash](benchmarks/javascript-execution.json) と、実際に使った [集計driver](benchmarks/run-javascript-execution.py) を保存した。次の手順で同じ8条件を再実行できる。worktree と output には未使用のパスを使い、他のビルド・テストを止めてから最後のコマンドを実行する。driver は既存の結果ファイルを上書きしない。

```sh
git worktree add --detach ../hayate-js-baseline 30fbe36602b83048ec27e0a379cf9d3f01a5ec0f
cp examples/bench_javascript.rs ../hayate-js-baseline/examples/
cargo build --locked --release --example bench_javascript --target-dir target/js-candidate
cargo build --locked --release --example bench_javascript \
  --manifest-path ../hayate-js-baseline/Cargo.toml --target-dir target/js-baseline
python3 docs/benchmarks/run-javascript-execution.py \
  --baseline target/js-baseline/release/examples/bench_javascript \
  --candidate target/js-candidate/release/examples/bench_javascript \
  --baseline-repo ../hayate-js-baseline --candidate-repo . \
  --baseline-commit 30fbe36602b83048ec27e0a379cf9d3f01a5ec0f \
  --output target/javascript-execution.json
```

### Rust の前後比較

同じ追加テスト64件を基準版にも置いて実行した。既存541件の結果はすべて維持し、追加テストで基準版の47失敗を再現して解消した。

| 対象 | 基準版の成功 / 失敗 / 無視 | 候補版の成功 / 失敗 / 無視 |
| --- | ---: | ---: |
| 既存541件 | 527 / 13 / 1 | 527 / 13 / 1 |
| 追加: Array コピー | 0 / 13 / 0 | 13 / 0 / 0 |
| 追加: 関数実行・bind | 9 / 3 / 0 | 12 / 0 / 0 |
| 追加: Promise | 3 / 7 / 0 | 10 / 0 / 0 |
| 追加: 弱参照・GC | 5 / 24 / 0 | 29 / 0 / 0 |
| 全605件 | 544 / 60 / 1 | 591 / 13 / 1 |

両版で `cargo test --locked --offline --no-fail-fast` を実行し、40個の Cargo harness の最終 summary を集計した。子プロセスが出した summary を各3件除き、二重計上していない。名前の欠落・増加、新しい失敗は0件。両版の追加テスト4ファイルと example 2ファイルは同一で、基準版の production source は変更していない。

全 suite は両版とも終了コード101であり、全件成功とはしていない。残る失敗は同じ13件で、次の実行環境上の制約だった。

無視された1件は、既存の `extensions::network_rules::ubo_smoke::ublock_background_starts_without_errors` で、両版とも実行されていない。

| 件数 | ログで確認した原因 | 判定できなかったこと |
| ---: | --- | --- |
| 3 | Landlock が強制されず page engine が起動を拒否。後続の2件は engine reply が Disconnected | この環境での隔離プロセスによる描画とプロトコル処理 |
| 9 | 公開サイトへの接続が Connection refused | 実サイトの応答を取得した後の表示・操作 |
| 1 | Google公式検索API用の GOOGLE_API_KEY が NotPresent | API応答処理。GOOGLE_CSE_ID の確認には到達していない |

入力ハッシュは全 suite と adapter build の前後で一致した（候補286ファイル、基準284ファイル）。記録中の candidate full-test HEAD は commit 前の基準SHAだが、実行した working tree は [公開した実装 commit](https://github.com/zenskypj/Hayate/commit/a23c84e2eb4a3b254f58a671be62abe0b328c49e) と同じソースである。HEADだけから検証版を推定せず、個別入力のSHA-256で照合する。

公開前の必須 formatting check に合わせ、`tests/javascript_weak_gc.rs` の1文だけ改行と末尾 comma を整えた。JavaScript のテスト文字列、production source、adapter、benchmark example と driver は変更していない。この整形だけの差と前後SHAは検証記録に残し、測定時の入力ハッシュを後から書き換えていない。`cargo fmt --all -- --check` と `git diff --check` は成功した。

記録: [全テスト名と前後結果](benchmarks/javascript-regression-comparison.json)、[実行条件・失敗分類・照合](benchmarks/javascript-verification.json)、[基準入力](benchmarks/javascript-baseline-input-sha256.json)、[候補入力](benchmarks/javascript-candidate-input-sha256.json)。

## Test262 の実行基盤

[runner](../tools/check_js.py) は [Rust adapter](../examples/test262.rs) を variant ごとに別プロセスで呼ぶ。harness と本体は一つに連結せず、同じ Realm の別 Script として実行する。これにより directive prologue を保ち、harness の失敗を期待例外として合格させない。

| 条件 | 実行・分類 |
| --- | --- |
| 通常 / onlyStrict / noStrict | 通常は sloppy と strict の2 variant、指定があればその1 variant |
| raw | 改行を含め本体を保持し、strict 変換と harness 読込みをしない |
| parse negative | 本体の解析だけで判定し、harness と本体を実行しない |
| runtime negative | 解析後の本体・Promise job の phase と例外種別を照合 |
| async | Promise job を処理し、$DONE の成功が1回だけで後続失敗がないことを確認 |
| fixture / 重複 | _FIXTURE を単独実行せず、同じパスの重複選択を除く |
| metadata / harness 不正 | engine failure と分離し、runner_error / harness_error として保存 |

module resolver、複数 Realm、$262 の gc / detach / agent 等、外部 event loop、async negative の構造化例外など、adapter が設定できない条件は unsupported とする。$262 の参照検出は保守的で、コメント中の参照も対象にし得る。公開 Error が失った thrown Value の constructor を表示文字列から推測しない。strict variant の追加は strict semantics の完成を意味しない。

[manifest](../tools/test262-subset.json) は公式 Test262 の revision `2e72a642e5e17e8d8a96387ff7e21a1352ab19e4`、88 テスト、harness / LICENSE 等を含む95ファイル・168,484 bytesを固定する。実行結果を見る前に集合を選び、取得時にサイズと SHA-256 を検証した。JSON manifest 使用時は実際に読む harness が未列挙なら拒否する。raw / parse-only が読まない harness は要求しない。

この集合は変更箇所の検証用で、ECMAScript 全体から無作為に選んだ標本ではない。結果を全体の準拠率に換算せず、失敗ケースも残す。Test262 の契約は [INTERPRETING](https://github.com/tc39/test262/blob/2e72a642e5e17e8d8a96387ff7e21a1352ab19e4/INTERPRETING.md) と [CONTRIBUTING](https://github.com/tc39/test262/blob/2e72a642e5e17e8d8a96387ff7e21a1352ab19e4/CONTRIBUTING.md) を参照する。

同じ runner / manifest で両版を実行した結果は次のとおり。通常実行の終了コードは両版とも1である。

| 結果 | 基準版 | 候補版 |
| --- | ---: | ---: |
| passed | 66 | 156 |
| failed | 91 | 9 |
| unsupported | 2 | 2 |
| engine limit | 8 | 0 |
| harness_error / runner_error / timeout / crash | すべて0 | すべて0 |

failed → passed が82、limit → passed が8で、90 variant が改善した。元の66 passedはすべて維持した。runner / adapter 自体の契約テストは46件成功（Pythonのみ38件、実adapter8件）。

| 残件 | 件数 | 具体的な確認箇所 |
| --- | ---: | --- |
| BigInt64Array が未定義 | 2 failed | `built-ins/Map/valid-keys.js` の sloppy / strict |
| 関数内 strict の未宣言代入で ReferenceError が出ない | 4 failed | `directive-prologue/func-decl-runtime.js`、`func-expr-runtime.js` と各 no-semi 版 |
| if 本体の宣言で必要な early error が出ない | 3 failed | `if-const-no-else.js` の2 variant、`if-decl-no-else-strict.js` |
| 別 Realm の host binding がない | 2 unsupported | `WeakRef/proto-from-ctor-realm.js` |

期待結果の gate は、この9 failedと2 unsupportedを明記した11件に完全一致して終了コード0となった。これは不足の解消を意味せず、raw結果も156 / 9 / 2のままである。

記録: [基準版の全167結果](benchmarks/javascript-test262-baseline.json)、[候補版の全167結果](benchmarks/javascript-test262-candidate.json)、[比較・gate・adapter hash](benchmarks/javascript-test262-comparison.json)、[46契約テストのログ](benchmarks/javascript-runner-contracts.txt)。

### 再現と CI

Python 3.9以降と PyYAML が必要。Rust dependency は追加していない。

```sh
cargo build --locked --example test262
python3 tools/fetch_test262.py ../test262-hayate-subset
KAZE_TEST262_ADAPTER=target/debug/examples/test262 \
  python3 -m unittest discover -s tools -p 'test_*.py' -v
python3 tools/check_js.py ../test262-hayate-subset \
  --adapter target/debug/examples/test262 \
  --manifest tools/test262-subset.json --run-async \
  --json target/test262-results.json
```

通常実行は成功以外があれば非ゼロで終了する。CI では `--expectations tools/test262-expectations.json` を加え、[既知不足の記録](../tools/test262-expectations.json) と集合・status・理由が一致した場合だけ回帰 gate として通す。failed を passed に変換せず、raw 件数を artifact に保存する。予想外の成功も期待ファイル更新を必要とし、新しい失敗、結果欠落・重複、pin 不一致は失敗になる。harness / runner error、limit、timeout、crash は許容する既知不足に登録できない。

`CARGO_TARGET_DIR` を指定した場合は、その debug/examples/test262 を渡す。Windows では .exe を付ける。旧 --binary は同じ profile の examples/test262 を探す手掛かりとして受け付け、adapter がなければ build 手順を示して停止する。

既存 nightly のテキスト manifest と --json-output は維持した。JSON manifest と --json は variant ごとの詳細、--json-output は既存の共通 schema・ファイル単位の IDを使う。全 variant 成功時だけそのファイルを成功とし、内訳も残す。nightly の build にも adapter を加えた。新しい PR gate と従来 nightly の結果を混同しない。

## Chrome 水準へ向けた実装順

| 優先 | 課題 | 実装の単位と受入条件 |
| --- | --- | --- |
| P0 | strict semantics と early error | Script / Function / eval / module の strict 状態を解析から実行まで渡す。未宣言代入、this、eval、delete、readonly、arguments と Statement / Declaration の境界を検証する |
| P0 | Native の構築能力 | 変更可能な prototype プロパティと内部の構築能力を分離し、Native に不変の capability を持たせる。Math.max 等への prototype 後付け、constructor の prototype 変更、bound / Proxy wrapper / Reflect.construct / species を同じ判定で検証する |
| P0 | BigInt TypedArray | BigInt64Array / BigUint64Array の変換、符号・wrap、buffer view、DataViewを実装。Numberとの混同、例外、endianness、境界を Test262 で確認する |
| P0 | Test262 host / module | 構造化例外、createRealm / evalScript / gc / detach、module fixture resolver と parse / link / evaluate を実装。unsupported を実行結果へ置き換える |
| P1 | bytecode VM | Function AST から一度だけ compile。local / captured environment / property / call / jump / exception を命令化し、source位置・limit charge・GC root map・generator再開位置を保持。副作用を実行済みの関数を先頭から再実行する fallback はしない |
| P1 | shape と property inline cache | shape とslotを分け、prototype変更・delete・defineProperty・accessor・Symbol・Proxyで失効するcacheを実装。getterのreceiver・回数と例外も比較する |
| P1 | dense array の専用格納 | indexed elementsをnamed propertyから分離し、hole・length・descriptor・prototypeを保ってsparse表現へ移行する。高速経路は条件を満たす場合だけ使う |
| P1 | byte会計とGC pause | 文字列・buffer・property・arena capacity・code cacheまで計数し、継続allocationでRSSとpause中央値/p95を測る。incremental/世代別導入の必要性を測定から決める |
| P2 | baseline JIT と最適化 | bytecodeと正しい例外/GC mapを土台に頻出関数からcompile。type/shape feedback、guard失敗時の再開状態、code cache上限、CPU別検証を設ける |
| P2 | 実サイトとChromeの比較 | 正しい画面・操作結果が成立するworkloadを固定。同じデータ・viewport・Chrome versionでcold/warm、応答時間、RSS、GC停止を記録し、未実装で終了したケースを分ける |

設計の参考: V8 の [property representation](https://v8.dev/blog/fast-properties)、[Sparkplug](https://v8.dev/blog/sparkplug)、[Maglev](https://v8.dev/blog/maglev)。これらの過去の性能値を Hayate の予測倍率へ転用しない。bytecode、shape、JIT は別々の PR と受入条件に分ける。
