# Web 仕様査読と実装計画

> これは当時の査読です。現行の操作・仕様は [日本語ガイド](../docs-ja/README.md)／[English documentation](README.md) を参照してください。

査読日: 2026-12-09 (JST)。初回査読対象: `00e957a09479ded8c1ea3cf7cf11de0a750ce38f`。
提出版は上流 main `e8cedbc93ce2f4737774c491eef130e349e55ebf`（v0.1.1）を取り込む。作業中に追加された GC（`4dce802`）、Fetch 本文上限等（`bb9f061`）、画像 worker 入力上限（`056fcda`）、タブの Fetch body budget と拡張 resource 上限（`e8cedbc`）は、以下の該当記述を再確認して更新した。
本書はソースを読んで確認した差分を扱う。全 WPT / Test262 の合格率や Chrome と同等の対応率を示すものではない。
「API が存在する」「機能が部分的に動く」「仕様の適合試験に通る」を分けて記録する。

## 結論と優先順位

API の追加数より、既存 API の観測可能な動作を直すことが先決である。
たとえば元実装の `Map.groupBy([-0, 0], x => x)` は別々の群を作った後に Map の同じキーへ書き込み、先の要素を失う。
`Object.groupBy(new Set(...), ...)` はイテレーターを使わず、`sendBeacon()` は通信を行わず成功を返す。
これはページが機能を検出できても正しく動かない原因になる。
根拠: [元の groupBy](https://github.com/zenskypj/Hayate/blob/00e957a09479ded8c1ea3cf7cf11de0a750ce38f/src/js/runtime/modern.rs#L116-L194)、[元の navigator API](https://github.com/zenskypj/Hayate/blob/00e957a09479ded8c1ea3cf7cf11de0a750ce38f/src/js/runtime/navigator_ext.rs#L399-L521)。

優先度は P0 = 外部サイトを扱う前提を支える動作保証、P1 = 一般的な Web アプリの正しさ、P2 = 対応範囲拡張とする。以下の規模は相対的な設計見積もりであり、実測工数ではない。

## 今回の実装

### Object.groupBy / Map.groupBy

[ECMA-262 GroupBy](https://tc39.es/ecma262/2026/multipage/abstract-operations.html#sec-groupby)、[Object.groupBy](https://tc39.es/ecma262/2026/multipage/fundamental-objects.html#sec-object.groupby)、[Map.groupBy](https://tc39.es/ecma262/2026/multipage/keyed-collections.html#sec-map.groupby) に沿って次を変更する。

- `Symbol.iterator` を通して Set、文字列、generator、ユーザー定義イテレーターを逐次処理する。コールバックによる後続要素の変更も次の取得に反映する。
- Object キーの `ToPropertyKey` は要素ごとに一度だけ行い、変換時の例外を保持する。
- コールバックやキー変換が例外を投げたら `IteratorClose` を行う。`return()` 自身が例外を投げても元の例外を維持する。
- Object の結果は null prototype とし、`__proto__` や Symbol を通常の own data property として保持する。
- Map のキーを SameValueZero に相当する内部キーへ正規化し、`-0` / `+0`、NaN、オブジェクト同一性を扱う。元の要素の `-0` は変更しない。
- Map の intrinsic prototype を保持し、グローバルの `Map` や `Map.prototype.set` が置き換わっても内部 Map を構築する。
- 上流の GC 追加に合わせ、保存した `Map.groupBy` から intrinsic prototype への参照を tracing に含める。グローバル `Map` を消した後の明示 GC を回帰試験する。
- groupBy メソッド自身のプロパティを non-enumerable にする。
- 以前の既出キーの全走査を insertion-ordered hash index に替える。各要素が異なるキーの場合の検索回数は二次的な増加から平均的に線形へ下がる。ハッシュとキーサイズのコストを除く計算量の説明であり、ブラウザー全体の速度倍率を意味しない。

実装: [modern.rs](../src/js/runtime/modern.rs)、[collections.rs](../src/js/runtime/collections.rs)、[gc.rs](../src/js/runtime/gc.rs)。
回帰テスト: [javascript_group_by.rs](../tests/javascript_group_by.rs)。

### 成功を報告するホスト API の動作契約

現在のページ実行系には Beacon の keepalive 送信キュー、Clipboard の OS 連携と権限付与、永続ストレージ保護の権限管理が接続されていない。
成功応答でデータ送信・コピー・保護を装う動作を次のように変える。

| API | 変更後 | 後で機能を完成させる条件 |
| --- | --- | --- |
| `navigator.sendBeacon()` | URL を document base に対して解決し、無効 URL / 非 HTTP(S) は TypeError。送信キューがないため正常 URL には `false` | browser process の keepalive POST queue が受理したときだけ `true`。本文変換、CORS、容量、終了時寿命を扱う |
| `navigator.storage.persist()` | `false`。`persisted()` と一貫する | origin の persistence permission と eviction policy を保存し、付与成功を実際の bucket 状態に反映する |
| Clipboard の `readText/read/writeText/write` | `NotAllowedError` で Promise を拒否する。`ClipboardItem` のデータ表現は維持 | secure context、trusted activation、permission、host broker と実際の OS read/write を結ぶ |

この変更は実装済み機能の対応表を正確にするための措置であり、上記 API の完全対応ではない。
特に Beacon の本文処理や storage origin の全検証、Clipboard の WebIDL 変換全体は別途適合試験が必要である。
根拠仕様: [Beacon processing model](https://www.w3.org/TR/beacon/#sec-processing-model)、[Clipboard API](https://www.w3.org/TR/clipboard-apis/#clipboard-interface)、[Storage persistence](https://storage.spec.whatwg.org/#dom-storagemanager-persist)。

実装: [navigator_ext.rs](../src/js/runtime/navigator_ext.rs)。
回帰テスト: [javascript_navigator_contracts.rs](../tests/javascript_navigator_contracts.rs)。
既存の ClipboardItem テストは、実際のコピーを行わない Clipboard 呼び出しの成功を期待していたため、権限拒否の検証へ改める。

## 残存する不足と実装設計

表の「部分」は機能名が存在するだけのものを含めず、実際の動作を読めた範囲に限定する。「探索で未検出」は全 Web 仕様の未実装証明ではなく、記載した探索範囲で実装が見つからないという意味である。

| 優先度 / 項目 | ソースから確認した現状と不足 | 実装案 | 受入条件 / 規模 |
| --- | --- | --- | --- |
| P0 capability と実機機能 | [navigator_ext.rs](../src/js/runtime/navigator_ext.rs) は mediaCapabilities の supported/smooth、storage の容量、permissions の prompt を固定で返す。userActivation も常時 true。Web Locks は同名要求を排他せず即 callback を実行する | backend capability と permission の状態表を browser process に置く。未提供機能は非公開または仕様上の拒否経路へ。activation は trusted input 時刻から消費/失効を管理。locks は origin と name ごとの共有 queue と Promise 寿命で解放 | synthetic event では activation を付与しない。同名 exclusive lock が複数タブで重ならない。API の結果が実際の host 状態を示す / 大 |
| P0 WebGL | [webgl.rs 冒頭](../src/js/runtime/webgl.rs) は描画を無視し `readPixels` をゼロで埋める設計。Canvas は webgl/webgl2 に非 null context を返す | backend が無い間は context creation を失敗させてページの fallback を有効にする。GPU process / validated command buffer / device loss を設計してから WebGL を公開 | triangle → framebuffer → readPixels の実ピクセル検査、shader error、context lost/restore、Khronos conformance / 特大 |
| P0 Web Crypto の key policy | [crypto.rs](../src/js/runtime/crypto.rs) は AES-GCM/HMAC 等の実処理を持つが、encrypt/decrypt 等で `key.usages` を検査する経路を確認できない。importKey の algorithm と key material の検査も限定的 | 処理前に normalized algorithm / key algorithm / usage / format / length / secure context を検証。共通検査関数と algorithm registry を使う | decrypt-only key の encrypt を InvalidAccessError にする等の negative WPT。成功例だけで合格にしない / 中 |
| P1 GC と weak reference | 上流 `4dce802` が [gc.rs](../src/js/runtime/gc.rs) に task 境界の mark/sweep と object/scope slot 再利用を追加した。WeakMap/WeakSet は [collections.rs](../src/js/runtime/collections.rs) で通常の Map/Set と同様にキー・値を強く trace する。[modern.rs](../src/js/runtime/modern.rs) の WeakRef は通常プロパティに target を保存し、FinalizationRegistry の register/unregister は実回収と接続されない | #17 の残件として native 捕捉参照・side table の生存関係を監査する。弱いキーの ephemeron 処理、WeakRef の kept-alive objects、finalization job を段階実装。class/private-element の無条件 root 登録と回収後の allocation 会計も検証する | クロージャー/DOM listener/Promise/module/generator と捕捉 intrinsic を保持し、到達不能グラフを回収。class/weak collection を含む長時間 SPA churn、回収停止時間、実際の heap 使用量を測る / 特大 |
| P1 FormData(form) | [form.rs の form_entries](../src/js/runtime/form.rs) は value/checked の HTML 属性を読んでいる。ライブの input 状態、textarea/select、fieldset disabled、form 外の関連 control の扱いが不足 | native submission と共有する successful-controls collector を作り、DOM live value・checked・selected と form owner を参照。submitter 引数、CRLF、disabled fieldset の最初の legend 例外も処理 | input を編集後の FormData に現在値が入る。select multiple / textarea / outside form controls / disabled / submitter の WPT / 中 |
| P1 フォーム制約検証 | `checkValidity/reportValidity/setCustomValidity/ValidityState` は [dom.rs](../src/js/runtime/dom.rs)、[forms.rs](../src/html/forms.rs) から未検出。input type=file は Other 扱い | #12: validity flags を独立した evaluator に実装し、interactive validation と submit の既定動作に接続する。file picker は親 process の user gesture 付き broker へ | required/typeMismatch/pattern/step/min/max と invalid event、フォーム送信の停止。非信頼 JS から任意パスを選択できない / 大 |
| P1 multipart とファイル | [form.rs](../src/js/runtime/form.rs) に multipart encoder と FileReader、[worker.rs](../src/js/runtime/worker.rs) に File は存在。native file picker と FileList はこの範囲から未検出 | #9 を「すべて未実装」から残件へ更新。選択済み file capability を browser process が読み、File/Blob と native submission の双方へ接続 | 日本語 filename / binary NUL / 複数ファイル / cancel / origin isolation / 大 |
| P1 structured clone | [modern.rs の structured_clone](../src/js/runtime/modern.rs) は Array/Date/RegExp/ArrayBuffer/ordinary object 等。Symbol primitive がそのまま返り、通常 object の prototype をコピー。Map/Set/typed array/transfer list/適切な DataCloneError が不足 | host-neutral serialized graph を作り、visited table、transfer validation と detach の原子性を分ける。MessagePort/Worker/history と仕様に応じて共有 | cycle と共有 identity、Map/Set/typed views、getter の回数、Symbol/function の拒否、transfer失敗時に元bufferをdetachしない / 大 |
| P1 module semantics | module の基礎対応を扱う #10 は closed。[parser/modules.rs](../src/js/parser/modules.rs) は module_goal を立てるが strict を立てない。[runtime/modules.rs](../src/js/runtime/modules.rs) は同期 evaluate と imports map、getter で namespace を近似 | 完了済みの基礎対応と区別して、strict early errors、namespace exotic internal methods、async module evaluation/TLA、scoped import maps、import attributes の残件を個別に実装 | 循環 graph の TDZ/live binding、ambiguous export、TLA rejection/order、namespace descriptor と assignment、scoped resolution / 大 |
| P1 イベントループと animation frame | [timers.rs](../src/js/runtime/timers.rs) は rAF を16ms刻みの timer として実装。idle は1ms遅延で didTimeout=false。display scheduler と idle budget の連携がない | task source を区別し、refresh driver に rAF batch、同一frame timestamp、microtask checkpoint、layout/observer/paint の順を接続。idle は残りframe budgetとtimeoutで処理 | 背景tab throttling、nested rAF が次frameになる、callback cancel、実display cadence、idle deadline / 大 |
| P1 Performance 計測 | [timers.rs](../src/js/runtime/timers.rs) に mark/measure/getEntries はある。navigationStart が固定0の合成entryで、Resource Timing/PerformanceObserver は未検出 | loader、parser、layout、paintの実時刻を event timeline に送る。buffer overflow、origin visibility、clock coarsening を定義 | ローカル delayed server の timing と host trace が整合。合成値を実測値として表示しない / 中〜大 |
| P1 Promise rejection reporting | Promise reaction と microtask queue は [promises.rs](../src/js/runtime/promises.rs) に実装。unhandledrejection/rejectionhandled/PromiseRejectionEvent は src/js/runtime 以下から未検出 | rejection tracking を task checkpoint へ実装し、後付け handler の handled transition を保持。cross-origin reporting policy と統合 | 同じturn内catchはunhandledを発火しない、後turncatchでrejectionhandled、preventDefault / 中 |
| P1 Streams と Fetch 本文 | [streams.rs](../src/js/runtime/streams.rs) に ReadableStream queue/pull/cancel がある。[browser/fetch.rs](../src/browser/fetch.rs) は上流 `bb9f061` で1応答32 MiB上限、`e8cedbc` でタブ単位の応答 body budget 64 MiBを導入した。現在も本文全体を受信後に buffered_stream へ渡す。[runtime/fetch.rs](../src/js/runtime/fetch.rs) の mode は cors/same-origin のみ | network thread から bounded chunks、backpressure、header到着時Promise解決、abort propagation。byte streams/BYOB、tee、pipe、Writable/TransformStream を段階追加。既存 budget の会計を受信中・JS側保持中の寿命まで検証 | 上限以下の本文でも先頭chunkがEOF前に読める。consumerの速度に応じたqueue制御、cancel後通信停止。同時受信中のピークとJS側body保持の会計を確認 / 大 |
| P1 Shadow DOM 描画 | [dom.rs](../src/js/runtime/dom.rs) に別treeとhost map、[events.rs](../src/js/runtime/events.rs) にcomposed event境界/retargetあり。slot assignmentやflat-treeレイアウトへの接続は対象filesから未検出 | slot assignment、assignedNodes/assignedElements、slotchange、flat tree、shadow scoped stylesheet と hit-testing を同じ tree view に統合 | slot fallback/nested slots/closed root composedPath、style encapsulation、layout/クリック座標が一致 / 特大 |
| P1 Custom Elements | [custom_elements.rs](../src/js/runtime/dom/custom_elements.rs) にdefine/upgrade/reactionsがある。form-associated custom elements / ElementInternals は対象filesから未検出 | reaction queue境界のWPT拡充、ElementInternalsとform owner/validityを共有。Shadow DOM描画と合わせて実サイト検証 | constructor例外、upgrade順、attributeChanged、disconnect/reconnect、フォームデータとvalidation / 大 |
| P1 IndexedDB | `indexedDB/IDBDatabase` は src/tests の探索で未検出 | origin-scoped database broker、versionchange/exclusive upgrade、transaction task lifetime、structured clone保存、quota/eviction | abortで全更新が戻る、複数tabupgrade競合、再起動後読出、WPT indexeddb / 特大 |
| P1 Service Worker / CacheStorage | [navigator_ext.rs](../src/js/runtime/navigator_ext.rs) にregisterはあるが必ずNotSupportedError、readyは未解決Promise。`CacheStorage/caches` はsrc/testsから未検出 | network interceptionの前に登録/更新/install/activate/controllerのlifecycleを実装。origin/scope制限とdurable CacheStorage。background worker隔離とkill/restart | offline reload、updateで旧/new worker整合、scope外非intercept、body clone/Vary、storage eviction / 特大 |
| P2 Worker と messaging | [worker.rs](../src/js/runtime/worker.rs) に別thread/queue/Blobがあり、Packetはtree表現。Map/Set/cyclic graph等の表現がない | structured serialization基盤に統合しmodule workers、transferable objects、shared workerを段階追加 | cycle/transfer/terminate/pending job、同一origin境界、遅いconsumerに対するqueue動作 / 大 |
| P2 Intl | [intl/datetime.rs](../src/js/runtime/intl/datetime.rs) は10localeのcompact dataとfallback。[intl/segmenter.rs](../src/js/runtime/intl/segmenter.rs) はUAX29の近似を明記 | ICU4Xのlocale、collationに加え正式なsegmentation/formatting dataを導入しoption normalizationを共有。日本語を優先して辞書境界/年月日/通貨を検証 | ECMA-402とUnicodeのconformance data、結合文字/ZWJ/国旗/日本語単語境界、各localeのresolvedOptions / 大 |
| P2 WebRTC / WebGPU / shared memory | `RTCPeerConnection/RTCRtp/WebGPU/SharedArrayBuffer/Atomics` は src/tests の探索で未検出 | hardware APIはdevice/permission broker、GPU processとmedia pipelineから設計。shared memoryはcross-origin isolationとmemory modelの適合を先行 | 単にconstructorを公開せずend-to-end通信/描画を実証。negative permission/isolation tests / 特大 |

関連する一次仕様: [HTML processing model](https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model)、[DOM](https://dom.spec.whatwg.org/)、[structured serialization](https://html.spec.whatwg.org/multipage/structured-data.html)、[form entry list](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-the-entry-list)、[Streams](https://streams.spec.whatwg.org/)、[Fetch](https://fetch.spec.whatwg.org/)、[ECMAScript modules](https://tc39.es/ecma262/2026/multipage/ecmascript-language-scripts-and-modules.html)、[Web Crypto](https://www.w3.org/TR/WebCryptoAPI/)、[WebGL](https://registry.khronos.org/webgl/specs/latest/1.0/)、[IndexedDB](https://w3c.github.io/IndexedDB/)、[Service Workers](https://w3c.github.io/ServiceWorker/)、[ECMA-402](https://tc39.es/ecma402/)。

### 上流 GC 変更の再査読

`4dce802` の mark/sweep は新規実装であり、「GC が無い」という初回査読時の説明は提出版には当てはまらない。
上流には通常オブジェクト、閉じた closure scope、timer、DOM listener、複数 task の一時 allocation を扱う回帰試験も追加された。
ただし `WeakRef` / `WeakMap` / `WeakSet` / `FinalizationRegistry` の弱い到達可能性と cleanup は別の残件である。
特に `FinalizationRegistry` の constructor は現在も WeakRef と同じ経路を呼び、register/unregister は undefined を返すだけである。

今回の `Map.groupBy` は intrinsic prototype を native enum に捕捉するため、この参照を GC に伝える変更を追加する。
関数だけを保存し、`globalThis.Map` を消し、GC を挟んでも返る Map の `get` / `size` / toString tag が保たれることを確認する。
上流の `KAZE_GC_VERIFY` は通常 property / prototype / scope binding を検査するが、全 native 捕捉参照を自動的に検証するものではないため、この独立試験が必要である。

追加査読で、pending な `ReadableStream.start()` の reaction が捕捉する stream と、`Intl.Collator.compare` の bound receiver / cached function の参照も tracing から漏れていた。
修正前に [javascript_gc_roots.rs](../tests/javascript_gc_roots.rs) の3試験を実行し、Stream と保存済み compare の呼出で Rust の `unreachable!()` panic、collator から compare を再取得すると non-callable の TypeError を再現した。
今回の修正はこれらの参照に加え、native enum が直接保持する Proxy revoke、DOMParser/observer の constructor prototype、Animation の receiver を列挙して trace する。
GC の大規模な設計変更や weak reference 対応は含めない。
Collator の双方向参照は [ECMA-402 compare accessor](https://tc39.es/ecma402/#sec-intl.collator.prototype.compare) の bound closure と `[[BoundCompare]]` cache に対応する。weak reference の残件は [ECMA-262 managing memory](https://tc39.es/ecma262/2026/multipage/managing-memory.html) を基準に扱う。

継続監査では、class constructor と private-element 所有 object の無条件 root 登録、DOM wrapper cache 等の長期保持、`heap_cost()` と property / collection entry の allocation 課金単位の整合を調べる。
現在の上流 GC テストだけで weak semantics、長時間利用時のメモリ上限、低い停止時間を達成したとは判定しない。

### 上流の Fetch / 画像入力制限の取り込み

`bb9f061` は configured request header の parse 失敗をエラーとして扱い、Fetch の1応答の本文 buffer を32 MiBに制限する。本文の上限丁度と超過を扱う単体試験も上流に追加された。今回の CORS preflight cache とは別の上流変更として記録する。
`056fcda` は [resources.rs](../src/resources.rs) の隔離画像 worker へ渡す符号化済み画像入力に64 MiB上限を設け、上限丁度と超過を扱う単体試験を追加する。
さらに `e8cedbc` はタブ単位の `FetchBudget`（64 MiB）と、[extensions/network_rules.rs](../src/extensions/network_rules.rs) の packaged resource 1ファイル32 MiB制限を追加した。応答 body の予約と guard の drop による解放を扱う単体試験もある。
現在の `FetchBudget::reserve()` は本文受信完了後に実行され、guard は [runtime/fetch.rs](../src/js/runtime/fetch.rs) の `fetch_response()` がJSの buffered stream を作った後に解放される。既存の総量制限を認めた上で、受信中の同時bufferとJS側のbody保持を含む寿命全体の会計は追加検証が必要である。Fetch の逐次配信と backpressure、画像 decode 後のメモリも別に評価する。

## README と既存 Issue を照合するときの注意

README の「未対応」をそのまま不足リストへ写してはいけない。初回査読対象 commit には以下が既にある。

| 古い説明 | 実装の確認箇所 | 正しい表現 |
| --- | --- | --- |
| modules 未対応 | [parser/modules.rs](../src/js/parser/modules.rs)、[runtime/modules.rs](../src/js/runtime/modules.rs) | 基本実装あり。strict / TLA / namespace / import-map scopes等を別項目にする |
| private/static block 未対応 | [classes.rs](../src/js/runtime/classes.rs)、[parser.rs](../src/js/parser.rs)、既存private element tests | private field/method/accessor、brand check、static block実装あり。strict semantics全体の検証は別 |
| for await…of 未対応 | [resumable.rs](../src/js/runtime/resumable.rs)、[iterators.rs](../src/js/runtime/iterators.rs)、既存async stream loop test | async/sync iterator経路を実装済み。網羅的Test262は未確認 |
| Performance entry取得未対応 | [timers.rs](../src/js/runtime/timers.rs) | User Timingの基本あり。Resource/Navigationの実測、PerformanceObserverとは区別 |
| 文書未挿入Imageの読込未対応 | [dom/image.rs](../src/js/runtime/dom/image.rs)、[browser/mod.rs](../src/browser/mod.rs) のscript_images | src setterで読込対象に追加しload/errorとnatural sizeを扱う。responsive image等の全範囲対応ではない |
| multipart全体未対応 | [form.rs](../src/js/runtime/form.rs)、[fetch.rs](../src/js/runtime/fetch.rs) | JS FormData bodyのmultipartは存在。native file inputとsubmissionの残件を明示する |
| Shadow DOM / CSSOM 全体未対応 | [dom.rs](../src/js/runtime/dom.rs)、[events.rs](../src/js/runtime/events.rs)、[stylesheet.rs](../src/js/runtime/stylesheet.rs) | DOM tree/events/CSSStyleSheetの基礎あり。flat tree、scoped style、slot等と分ける |

CORS preflight cache は初回査読対象 commit と取り込み済みの上流 main `e8cedbc` には無く、今回の変更で追加する項目である。
実装先は [browser/fetch/cors.rs](../src/browser/fetch/cors.rs) と [browser/fetch/cors/cache.rs](../src/browser/fetch/cors/cache.rs)。
共有作業中の変更後ソースと査読対象の状態を区別する。

## 適合性と性能の受入計画

1. 仕様台帳を API 名ではなく「algorithm / subfeature / test directory」で管理し、implemented / partial / absent / unverified を区別する。
2. HTML parserはhtml5lib tree construction、DOM/Fetch/Layout等はWPT、ECMAScriptはTest262、IntlはECMA-402/Unicodeデータを使う。suite revision、実行mode、除外理由、期待失敗を固定し、実行しなかった試験を成功数に入れない。
3. 現在の [check_js.py](../tools/check_js.py) は module / onlyStrict を skipする。両者のrunnerを追加するまでは全ECMAScript適合率を出さない。asyncは `$DONE` の成功とexactly-onceを確認する。
4. positiveとnegativeを併用する。feature detectionだけ、constructor作成だけ、形の一致だけではhost機能を合格にしない。描画ならpixels、コピーならOS clipboard、通信ならserverの受信、保存なら再起動後データまで検査する。
5. 性能測定は同一revisionのbaselineとhead、同一compiler/profile/fixtureを使い、medianとばらつき、入力sizeを記録する。Chromeとの比較は同一ページ、同一hardware、画面サイズ、warm/cold条件を揃えて別実験として扱う。

今回の回帰コマンド:

```sh
cargo test --locked --offline --test javascript_group_by --test javascript_navigator_contracts
cargo test --locked --offline --test javascript_gc_roots
cargo test --locked --offline --test javascript intl_segmenter_and_clipboard_item_match_the_platform_shapes
```

上流 GC 取り込み前の実行結果: groupBy 9件、navigator契約 5件、既存ClipboardItem関連 1件が成功した。
上流 GC 取り込み後は `cargo test --locked --offline --test javascript_gc_roots --test javascript_group_by` を実行し、GC の新規3件と intrinsic prototype 保持を含む groupBy 10件、合計13件が成功した。
GC の3件は対象の tracing 修正前に全件失敗し、修正後に全件成功した。この focused 結果は上流 `0194ad0` の再取り込み前の実行であり、最新 `e8cedbc` 基準の全体 suite は提出時の統合検証に記録する。
追加した3つのテストファイルは `rustfmt --edition 2024 --check` も成功。
変更した既存ソースと既存テストは `git diff --check` で空白エラー無し。

これらは追加した動作の回帰検証であり、全仕様適合試験の代替ではない。
