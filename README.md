# Hayate Browser

旧称は Kaze Browser です。v0.1.93 から Hayate に改名しました。

Linux と Windows 向けの独自エンジンブラウザです。Rust で開発しているエンジンと、描画・操作を試せる Python 試作版があります。

**[公式サイト](https://zenskypj.github.io/Hayate/)** · **ドキュメント:** [日本語](docs-ja/README.md) · [English](docs/README.md)

操作手順、対応範囲、内部構成、検証方法は日英のガイドから確認できます。

## 📣 機能提案・不具合報告は Issue へ！

**思いついたら、とりあえず [Issue に投げまくってください！！](https://github.com/zenskypj/Hayate/issues)**

「このサイトが崩れる」「この機能がほしい」「こう動いてほしい」など、小さなことでも大歓迎です。再現手順がまとまっていなくても大丈夫です。スクリーンショットや URL、使っていて気づいたことをそのまま書いてもらえれば、こちらで確認します。どんどん送ってください！

## お試し版について

Hayate は動作確認を目的とした実験版です。現状のまま無保証で提供します。法律が許す範囲で、利用や利用できないことによって生じた損害について開発者は責任を負いません。

Windows 版はコード署名証明書の費用を確保できていないため、署名されていません。Microsoft Defender SmartScreen やセキュリティ対策ソフトが警告を表示したり、実行をブロックしたりすることがあります。

## ダウンロードと新バージョンの通知

[GitHub Releases](https://github.com/zenskypj/Hayate/releases) の公開済みリリースを開き、**Assets** から環境に合うファイルを選びます。

| 環境 | ファイル | 使い方 |
| --- | --- | --- |
| Linux x86-64 | `HayateBrowser-…-x86_64.AppImage` | ファイルに実行権限を付けて起動します。 |
| Debian / Ubuntu amd64 | `hayate-browser_…_amd64.deb` | ダウンロードしたファイルを `sudo apt install ./ファイル名.deb` でインストールします。 |
| Windows x64 | `HayateBrowser-…-Windows-x64.exe` | インストーラーを起動します。 |

各リリースには変更内容、`SHA256SUMS`、オープンソースライセンス一覧を掲載します。更新通知を受けるには、リポジトリ上部の **Watch → Custom → Releases** を選ぶか、[リリースのAtomフィード](https://github.com/zenskypj/Hayate/releases.atom) を購読してください。

デスクトップ版は、通常ウィンドウを開いている間に GitHub の公開リリースを24時間に1回確認します。現在と同じ配布形式・アーキテクチャの新しいファイルがあるときに通知します。**⋮ → ソフトウェア情報 → 更新を確認**から手動でも確認でき、ダウンロードはボタンを押したときに開始します。

## ローカルファイルと既定のアプリ

デスクトップ版ではアドレスバーに `file:///home/user/sample.pdf` や `file:///C:/Work/sample.html`、絶対パスを入力できます。起動時は相対パスも使えます。

```sh
HayateBrowser "./資料 1.pdf" ./index.html
```

Windows 版はインストール後に「設定 → アプリ → 既定のアプリ」で Hayate Browser を選びます。Linux の deb 版はファイルマネージャーの「別のアプリで開く」から指定できます。AppImage 版はデスクトップ環境への統合が必要です。インストール時に既定のアプリは変更しません。

対象は HTML（`.html`、`.htm`）、XHTML（`.xhtml`、`.xht`）、PDF、テキスト（`.txt`）、PNG、JPEG、GIF、WebP、SVG です。ローカルファイルは 32 MiB まで、PDF は既存の PDF ビューアで 64 ページまで表示できます。

ローカル HTML から別のローカルファイルを開くときは確認画面が出ます。ローカルの画像や CSS などの別ファイルは自動で読み込みません。Web ページからのローカルファイル参照やネットワーク共有の URL には対応していません。

## Rust 版

Rust 1.92.0 と rustfmt を `rust-toolchain.toml` で固定しています。初回の `cargo fetch --locked` で依存クレートを取得すると、以降はオフラインでビルドできます。Linux ホストでは C リンカと GTK 3、Cairo、Pango、PangoCairo、GObject の共有ライブラリが必要です。Ubuntu 24.04 では `build-essential` と `libgtk-3-0t64`、およびその依存パッケージで構成できます。

```sh
cargo fetch --locked
cargo fmt --check
cargo test --locked --offline
cargo build --release --locked --offline
target/release/hayate --browse https://example.org/
printf '<!doctype html><p>Hello &amp; Hayate</p>' | target/release/hayate --parse-html -
printf '<tr><td>表のセル' | target/release/hayate --parse-fragment table -
printf 'const twice = x => x * 2; twice(21);' | target/release/hayate --run-js -
printf '<p id="out"></p><script>document.getElementById("out").textContent = "Hayate";</script>' \
  | target/release/hayate --run-html -
target/release/hayate --render-html ./example.html /tmp/hayate-page.png 800 600
target/release/hayate --render-url https://example.org/ /tmp/hayate-site.png 800 600
target/release/hayate --probe-url https://example.org/ --seconds 3 \
  --eval-before setup.js --click 40,30 --shot /tmp/hayate-probe.png --eval check.js
```

`--probe-url` はページを読み込んで指定秒数だけタスクを回し、`--click X,Y` でビューポート座標をクリック（インラインフレームの中まで届きます）、`--shot` でその時点の PNG を保存します。`--eval-before` はクリック前に、`--eval` はクリック後にスクリプトを実行するので、メニューを開く・チェックボックスを押すといった操作の前後を1回の実行で調べられます。

実サイトのリンク遷移は `--bench-navigation` で測れます。開始ページに対象の記事へのリンクがある期間に実行してください。

```sh
target/release/hayate --bench-navigation \
  'https://ja.wikipedia.org/wiki/メインページ' \
  'https://ja.wikipedia.org/wiki/佐久間ダム'
```

1280×800 のヘッドレス描画で開始ページを表示し、リンクをクリックして、記事の確定時刻、初回描画時刻、読み込み完了時刻をクリックからのミリ秒で出力します。読み込み完了は、画像・フォント・フレーム・通信の保留が150ミリ秒続けてなくなった後の描画が終わった時点です。30秒以内にこの状態に達しなければ `complete_ms` は `null` になります。

「設定」→「外観」→「ブラウザーの文字」で、同梱の書体、OS 標準、端末のフォント、Google Fonts を選べます。Google Fonts は保存時に選択した書体を [Google Fonts の公式リポジトリ](https://github.com/google/fonts) から取得し、プロファイルに保存します。通常のウェブサイトの書体指定は変更しません。

HTML 文書と断片の解析から、CSS のセレクター照合、値計算、レイアウト、PNG 描画までを Rust で処理します。CSS の継承、カスタムプロパティ、`calc()`、基本的なメディアクエリを利用できます。ブロック、インライン、Flexbox、Grid、表は部分対応です。文字のシェーピングは Pango、描画は Cairo を使います。日本語フォント（Noto Sans JP、BIZ UDPGothic、LINE Seed JP、いずれも SIL OFL 1.1）を同梱して起動時に fontconfig へ登録し、Windows では `C:/Windows/Fonts` も fontconfig の対象にします。文字コードの宣言がないページは UTF-8 を優先し、不正なバイト列では Shift_JIS / EUC-JP を自動判定します。HTTP(S) のページ、外部スタイルシート、PNG・JPEG・GIF・WebP の静止画を読み込めます。GTK 3 のウィンドウにはアドレスバー、タブ、戻る・進む、再読み込み、停止があります。

Grid は `grid-template`、名前付き領域の `grid-template-areas` と `grid-area` に対応します。リストは記号や番号の書式を変更でき、`list-style: none` で記号を非表示にできます。CSS と DOM の `:checked` はチェックボックス、ラジオボタン、選択肢の現在の状態に追従します。

CSS と DOM のセレクターは `:nth-child()`、`:nth-last-child()`、`:nth-of-type()`、`:nth-last-of-type()` に対応します。`nth-child` 系では `of <selector-list>` で数える要素を絞れます。

`:has()` は、子孫・直接の子・後続兄弟を起点とする相対セレクターに対応します。スタイルシートと `querySelector()`／`matches()` は同じ照合処理を使います。

旧来の HTML ページでは、`<frameset>` 直下の同一オリジンの `<frame>` を行・列に配置し、名前付きリンクの指定先をフレーム内で開きます。`bgcolor`、`align` などの表示用属性と、`body background` の繰り返し画像にも対応します。フレーム内の履歴とフレームごとの独立スクロールは未対応です。

通常の `<iframe>` は独立したビューポートで HTTP(S) の文書や画像を表示します。表示領域内のフレームを優先して読み込み、フレーム内での縦スクロールとリンク操作に対応します。複数のオリジンを含む埋め込みでは、応答の `frame-ancestors` と `X-Frame-Options`、親の `frame-src` を確認します。`srcdoc` と `sandbox` 付きフレームはスクリプトを実行せずに表示します。

`overflow-wrap: anywhere`、`overflow-wrap: break-word` とその旧名 `word-wrap`、互換用の `word-break: break-word` に対応します。長い単語を途中で折り返す場合も、結合文字や絵文字の書記素クラスタを維持します。

`:focus`、`:focus-within`、絶対配置要素の `clip: rect(...)` に対応します。フォーカス時に表示するスキップリンクは、通常時の描画とクリック判定から外れます。

`@import` は相対 URL、入れ子、メディアクエリ、`supports()` の条件に対応します。`@layer` は名前付き・匿名・入れ子のレイヤー、順序宣言、`!important` による優先順位の反転、`@import ... layer(...)` を扱います。`revert-layer`、`revert`、`all` による値の巻き戻しとリセットに対応します。CSSOM は `CSSStyleSheet`、`cssRules`、`insertRule()` / `deleteRule()`、構築可能スタイルシートと文書の `adoptedStyleSheets` に部分対応します。レイヤー専用の CSSOM インターフェースは未対応です。`@keyframes` と `animation-*`、`Element.animate()` は `opacity`・`transform`・`width`・`height` の基本的な補間に対応します。Shadow DOM は `attachShadow()` と独立した DOM ツリー、基本的な composed event 配信に部分対応しますが、slot による要素割り当てと Shadow ツリーのスタイル・レイアウトは未対応です。`@supports` と `CSS.supports()` は実装済みのプロパティ・値とセレクターを確認できます。`application/xhtml+xml` は XML として解析して描画できます。XHTML のスクリプト実行、内部 DTD、外部エンティティの読み込みは未対応です。

独自 JavaScript 実行系は UTF-16 文字列、演算と型変換、関数・クロージャー、例外、配列、プロトタイプなどを実装しています。オプショナルチェーン（`?.`）、式の埋め込みとタグ付きテンプレート、`String.raw()`、オブジェクトの getter・setter、残余引数、配列と関数呼び出しのスプレッドにも対応します。Promise の連鎖と基本的な静的メソッド、`queueMicrotask()` を利用できます。

`Symbol()`、`Symbol.for()`、`Symbol.keyFor()` と、シンボルを使ったプロパティキーに対応します。`Symbol.iterator` で定義した反復処理を `for…of`、スプレッド、Promise の集約に使えます。`Symbol.toPrimitive`、`Symbol.toStringTag`、`Symbol.hasInstance` と `Promise.then()` の `Symbol.species` にも対応します。すべての well-known symbol に対応する組み込み操作があるわけではありません。

`structuredClone()`、Worker / MessagePort / window のメッセージ、履歴の state は共通の直列化処理を使い、循環参照と共有オブジェクトの同一性、Map / Set、Date / RegExp、BigInt、ArrayBuffer と同じバッファを参照する TypedArray / DataView を保持します。普通のオブジェクトは受信側の `Object.prototype` を使い、列挙可能な文字列キーの値を複製します。Symbol 値、関数、WeakMap / WeakSet、未対応のホストオブジェクトは `DataCloneError` になります。ArrayBuffer の transfer は全項目の検証と直列化に成功した後にだけ元バッファを切り離します。window / MessagePort はポートの転送にも対応します。Blob / File など追加の直列化可能な型、グローバル `structuredClone()` と Worker の MessagePort 転送、SharedArrayBuffer は未対応です。

`eval()` は直接呼び出しでは呼び出し元のスコープ、間接呼び出しではグローバルスコープを使います。評価するソースが `"use strict"` を宣言している場合、そこで宣言した `var` は外部に作られません。strict モード全体への対応は実装途中です。

`Function()` はグローバルスコープで実行する関数を作成できます。`Function.prototype.bind()` は引数と呼び出し時の `this` を束縛し、コンストラクターとして使う場合は元の関数でインスタンスを作ります。`apply()` は配列風オブジェクトから引数を読み取ります。関数の引数は、入れ子・既定値・残余プロパティ付きのオブジェクト分割代入に対応します。

クラス宣言・式、`extends`、`super()`、`super` によるプロパティアクセス、静的メソッド、getter/setter、公開フィールドに対応します。private フィールド・メソッド・アクセサー、`#name in` によるブランド確認、static 初期化ブロックを実装しています。クラス内の strict semantics 全体は引き続き検証が必要です。

文字列の `charAt()`、`charCodeAt()`、`substring()`、`substr()`、`slice()` は UTF-16 単位で動きます。`match()`、`split()`、`replace()` は対応範囲内の正規表現と、それぞれ `Symbol.match`／`Symbol.split`／`Symbol.replace` を扱います。`Date` は `now()`、`UTC()`、ISO 形式の解析と出力、基本的な時刻取得と `setTime()` に対応します。ホストのタイムゾーン情報を取得できない場合は UTC を使います。

`Intl.Locale` は ICU4X のデータを使って言語タグを正規化し、`maximize()`／`minimize()` と `getTextInfo()` に対応します。`Intl.NumberFormat`、`Intl.DateTimeFormat`、`Intl.ListFormat` は基本的な `format()` に対応します。通貨、タイムゾーン、複雑なロケール別書式は未対応です。

Google 検索結果のカード形状は、`MjjYud` カードと `Intl.NumberFormat` を使うローカル fixture でも検証します。

Google News など Google の別サービスが 429 や確認応答を返す場合は、Web 検索結果の代替として数えません。

JavaScript の配列は `at`、`includes`、`indexOf`、`find`、`findIndex`、`findLast`、`findLastIndex`、`forEach`、`some`、`every`、`map`、`filter`、`reduce`、`reduceRight`、`sort` に対応します。元の配列を変更しない `toReversed`、`toSorted`、`toSpliced`、`with` では、疎配列の穴、getter の読み取り順序、削除・置換する要素を読み取らない動作も検証しています。

関数とアロー関数の既定引数、ラベル付き `break`／`continue`、`do…while` に対応します。正規表現リテラルと `RegExp` は `test()`、`exec()`、キャプチャ、`lastIndex` の基本操作のほか、作業量の上限付きで先読み、固定長の後読み、後方参照を扱います。Unicode 集合とマッチ範囲配列は未対応です。

`parseInt()` と `parseFloat()` は文字列の先頭から数値を読み取ります。`Number.isFinite()`、`isNaN()`、`isInteger()`、`isSafeInteger()` も使えます。

`URL` と `URLSearchParams` を実装しています。相対 URL の解決、URL の各部の読み書き、クエリーの追加・置換・削除・並べ替え・反復に対応します。URL に属する `searchParams` と URL 本体は変更を共有します。

`Math` は定数、基本演算、丸め、対数・三角関数、乱数を実装しています。

`JSON.parse()` は reviver とプリミティブ値の `context.source` に対応します。`JSON.stringify()` は `toJSON`、replacer、インデント、`JSON.rawJSON()` の値を扱います。`response.json()` も同じ JSON パーサーを使います。

DOM の主要操作として `innerHTML` / `outerHTML`（取得・設定）、`insertAdjacentHTML()`、`dataset`、`toggleAttribute()`、`getAttributeNames()` に対応します。`location.href` / `assign()` / `replace()` による JavaScript からの遷移と、`window.parent` / `top` 経由のリダイレクトも扱います。`innerHTML` はコンテキスト要素に応じたフラグメントとして解析し、挿入されたスクリプトは実行しません。

`getComputedStyle()` は色、文字、表示形式などの主要プロパティとカスタムプロパティを読み取れます。幅・高さは取得できる場合にレイアウト結果を返します。戻り値は読み取り専用で、同じオブジェクトから DOM の変更後の値を取得できます。擬似要素のスタイルと全プロパティのシリアライズは未対応です。スタイルシートを編集する CSSOM API は別経路で部分対応しています。


`matchMedia()` は CSS と共通の評価器を使い、ビューポートの幅・高さ・縦横比・向きを確認できます。比較演算子による範囲、条件の組み合わせ、サイズ変更に伴う `change` イベントに対応します。ウィンドウや iframe のビューポートの幅・高さは `innerWidth` と `innerHeight` で取得できます。端末設定に依存するメディア機能は未対応です。

`performance.now()` はページ内の単調増加時計をミリ秒単位で返し、`performance.timeOrigin` で起点を取得できます。`mark()`、`measure()`、`getEntries()`、`getEntriesByName()`、`getEntriesByType()`、`clearMarks()`、`clearMeasures()` を実装しています。一部の Navigation Timing は文書取得と DOM 処理の実測時刻を返します。完全な Resource Timing と PerformanceObserver は未対応です。`new Image()` は文書に未挿入でも `src` の設定で読み込み対象になり、`load` / `error`、`naturalWidth` / `naturalHeight`、`complete` を扱います。

インラインスクリプトと通常の外部スクリプトは解析順に実行し、外部スクリプトの `defer` に対応します。要素の検索・作成・更新、解析中の `document.write`、基本的なイベントを利用できます。JavaScript の `async` 関数・`await`、非同期ジェネレーター、`for await…of` に対応します。モジュールは静的 `import` / `export`、動的 `import()`、`import.meta.url`、基本的な import map と依存グラフの評価を実装しています。top-level await、import map の `scopes`、モジュールの strict semantics 全体と namespace exotic object の完全準拠、Promise の未処理拒否イベントは未対応です。ページ処理の分離については後述のサンドボックスの説明を参照してください。

`Element.classList` は元の `class` 属性と同期し、トークンの読み取り、追加、削除、切り替え、置換、反復に対応します。

ページスクリプトは `Event`、`CustomEvent`、`EventTarget` と `dispatchEvent()` を使えます。DOM のイベント配信はキャプチャ・ターゲット・バブリングの順に行い、伝播の停止と既定動作のキャンセルを扱います。リスナーには `capture`、`once`、`passive` を指定できます。メディアクエリの変更は `MediaQueryListEvent` で通知します。Shadow DOM 境界をまたぐ基本的な composed event 配信と retargeting は部分対応です。イベント経路全体と入力イベントの詳細は継続して検証しています。

HTTP の `Set-Cookie` と `document.cookie` に対応します。通常プロファイルごとに一つの Cookie サービスがあり、タブやウィンドウをまたいでログイン・ログアウトが反映されます。有効期限のある Cookie は `cookies.sqlite3` に差分をまとめて保存し、再起動後に復元します。セッション Cookie とプライベートウィンドウの Cookie はディスクに保存しません。各プライベートウィンドウは独立した Cookie 保存領域を使います。SQLite は WAL とビジー待ちを使い、Linux のファイル権限は 0600 です。**Cookie の保存内容は暗号化していません。**

`fetch()` は、Cookie、テキストの送信、HTTP ステータスとヘッダーの参照、`response.text()` と `response.json()` に対応します。通信を別スレッドで処理し、受信後に Promise のコールバックを実行します。別オリジンには CORS の許可判定、プリフライト、レスポンスヘッダーの公開範囲を適用します。成功したプリフライトは文書内でキャッシュします。`Access-Control-Max-Age` に従い最大2時間、256件まで保持し、オリジン・URL・メソッド・ヘッダー名・資格情報モードが一致する場合だけ再利用します。実レスポンスの CORS 判定は毎回行います。プリフライト許可の文書間共有、`no-cors` モード、ネットワーク本文の逐次ストリーミングは未対応です。

GET の 200 応答には、ページ処理プロセスごとに上限 64 MiB のメモリ HTTP キャッシュを使います。URL、要求元オリジン、`Vary` を区別し、`max-age`、`Expires`、`Age`、`no-cache`、`no-store`、ETag／Last-Modified の条件付き再検証を扱います。Cookie／Authorization 付き要求と Set-Cookie 付き応答は再利用しません。拡張機能の要求判定、CORS、埋め込み制限はキャッシュ時にも適用します。ディスク HTTP キャッシュは未対応です。

`AbortController` と `AbortSignal` は `fetch()` の中断とイベントリスナーの一括解除に使えます。`AbortSignal.abort()`、`timeout()`、`any()`、`throwIfAborted()` に対応します。`fetch()` は中断時に指定された理由で Promise を拒否し、受信済みで未読のレスポンス本文にも中断を適用します。通信ワーカーは送受信の区切りで中断を検知し、ブロック中の I/O には既存の通信タイムアウトが適用されます。

ページスクリプトは `setTimeout()`、`setInterval()`、`clearTimeout()`、`clearInterval()` を使えます。タイマーによる処理の後にマイクロタスクを実行します。タブを閉じるか別の文書に移動すると、その文書のタイマーは終了します。`--run-html` と `--render-html` はタイマーを最長 1 秒、`--render-url` は Fetch とタイマーを最長 5 秒処理してから結果を出力します。

タブのセッション履歴は `history.state`、`pushState()`、`replaceState()`、`back()`、`forward()`、`go()` に対応します。同一文書の履歴を戻る・進むと `popstate` が発生します。履歴状態に保存できるのは基本値、配列、通常のオブジェクトです。

Web Storage はオリジンごとに管理します。通常ウィンドウの `localStorage` は、ページ用プロファイル内の `page-data/webstorage/local.sqlite3` に保存します。Linux のプロファイルの基準は `$XDG_DATA_HOME/kaze`（既定は `~/.local/share/kaze`）、Windows は `%LOCALAPPDATA%\kaze` です。`sessionStorage` はタブごとに保持し、タブを閉じると消えます。各オリジンの容量はそれぞれ 5 MiB です。同一オリジンのデータを共有しても、別ページワーカーへの `storage` イベントの配信は未対応です。

フォームはテキスト、パスワード、複数行入力、チェックボックス、ラジオボタン、単一・複数選択、ファイル添付、送信ボタンの基本操作に対応します。入力欄の見た目はページの HTML/CSS で描画し、GTK は文字入力・IME、Ctrl/Shift を使う複数選択、ファイル選択に使います。`:enabled`、`:disabled`、`:required`、`:optional`、`:valid`、`:invalid` を利用でき、`select.value`、`selectedIndex`、`option.selected`、ライブの `selectedOptions` を扱えます。単一選択では `selectedcontent` に選択肢の内容を反映します。GET、URL エンコード・プレーンテキスト・multipart/form-data の POST を送信できます。送信先タブの指定は今後の実装です。

フォームの送信前に `required`、`minlength` / `maxlength`、`pattern`、email / URL / number の型、数値の min / max / step、`setCustomValidity()` を検証します。`checkValidity()` と `reportValidity()` は invalid イベントを送り、通常の送信は最初の無効な項目へフォーカスしてメッセージを表示します。`novalidate` と `formnovalidate` で検証を省略できます。pattern は実行量を制限した正規表現を使用し、JavaScript の Unicode-v 文字クラス集合の全構文にはまだ対応していません。

ファイル添付は1ファイル8 MiB、タブ内の選択合計16 MiB、1回64ファイルまでです。選択した通常ファイルを親プロセスで読み、ファイル名・種類・更新時刻・内容だけをページ処理に渡します。実際のファイルパスは渡しません。JavaScript からは `File` / `FileList` と `C:\fakepath\` 形式の値を参照でき、スクリプトによる任意パスの指定は拒否します。`FormData(form)` は現在の入力値、複数選択、選択ファイルを含みます。選択をキャンセルした場合は既存の添付を保持します。

リンクを中クリックまたは Ctrl+クリックするとバックグラウンドに新しいタブが開きます。Shift を押しながら同じ操作をすると、そのタブを選択します。`target="_blank"` のリンクは通常のクリックで新しいタブを開きます。Wayland・X11・Windows ではタブとウィンドウ操作ボタンを一体型のタイトルバーに配置します。Linux では操作ボタンの並びがデスクトップ設定に従います。

アドレスバーにページ名や URL の一部を入力すると、ブックマークと最近の履歴から候補が表示されます。`Esc` で候補を閉じ、候補が閉じた状態で `Esc` を押すと入力を取り消して現在の URL に戻せます。`Alt+←`／`Alt+→` で閲覧履歴を戻る・進む操作ができます。

星または `Ctrl+D` でブックマークを追加・解除できます。`Ctrl+Shift+O` でブックマーク、`Ctrl+H` で履歴を開きます。閲覧データはブラウザのプロファイル内の `browsing.sqlite3` に保存します。履歴の保持件数は最近の 500 URL です。ブックマークパネルから他のブラウザの HTML ファイルを取り込んだり、HTML に書き出したりできます。取り込みはリンクを登録し、同じ URL の既存ブックマークを保持します。

`Ctrl++` と `Ctrl+-` でタブごとにページを 50〜300% に拡大・縮小できます。`Ctrl+0` またはアドレスバーの横に表示される倍率を押すと 100% に戻ります。ツールバーの `+` と `-` でも倍率を変更できます。ズームは CSS のビューポート幅と高さにも反映されます。

ブラウザーのスクロール範囲はページのレイアウト全体から計算し、表示する部分をコンテンツ領域内で描画します。通常のページ・リソース取得では1レスポンスの本文を64 MiB、JavaScriptの Fetch では32 MiBまでに制限します。Fetch応答の受け渡しにはタブ単位の64 MiB予算も設けていますが、受信中とJavaScript側に渡した後を含む総メモリ会計は継続課題です。隔離画像ワーカーの符号化済み入力は64 MiBまでです。画像のデコード、スクリプト実行、分離ワーカーには個別の処理上限があります。

設定で7種類の検索先またはカスタム URL を選べます。検索パラメーターの値に `%s` を1つ置く HTTP(S) テンプレートを、アドレスバー・新規タブ・選択文字の検索で共用します。検索語句は URL エンコードされます。

ツールバーの `⋮` メニューから新しいタブ、ブックマークと履歴、ダウンロード、設定、全画面表示、終了を選べます。メニューやポップオーバーは外側をクリックすると閉じます。

`Ctrl+,` または `⋮` → 設定で `hayate:settings` を開きます。ライト／ダークの配色と、新しく開くタブの既定ズームを選べます。設定はプロファイルの `settings.json` に保存され、配色は開いているウィンドウへ即時反映されます。URL を指定せずに開くタブは、検索ボックス付きの `hayate:home` を表示します。

`Ctrl+F` または `⋮` →「ページの操作」→「ページ内検索」で検索欄を開きます。本文で1行・160文字以内のテキストを選択しておくと、そのまま検索できます。`Enter` または `F3` で次の一致へ、`Shift+Enter` または `Shift+F3` で前の一致へ移動します。検索欄で `Esc` を押すとページに操作が戻ります。

ページの入力欄では `Ctrl+←`／`Ctrl+→` で単語単位に移動し、`Shift` を加えると選択範囲を伸縮できます。`Ctrl+Backspace`／`Ctrl+Delete` で前後の単語を削除できます。

添付ファイルのレスポンス、表示対象外のファイル、同一オリジンの `download` リンクを開くと保存先を選べます。ツールバーの ↓ または `Ctrl+J` で進捗を確認し、転送中のファイルを中止できます。保存上限は 1 GiB です。通常ウィンドウは完了したダウンロードの保存先を最大20件記録します。ダウンロード一覧から保存先フォルダーを開けます。履歴は個別に、または閲覧データ消去から削除できます。

URL を指定せずに起動すると、前回のタブと選択状態、ズーム、スクロール位置を復元します。タブの状態はプロファイルの `session.sqlite3` に保存します。POST の結果は新しいタブとして復元します。URL を明示して起動したウィンドウは保存済みのセッションから独立して開きます。

タブを右クリックすると、ピン留めとグループ分けができます。「グループ名」に同じ名前を入力したタブは、タブバーの上・左・右どの配置でも隣り合います。ピン留めしたタブはタブ列の先頭に並びます。通常ウィンドウではピン留めとグループもセッションから復元します。ピン留めしたタブは一括で閉じる操作と自動休止から除外します。背景タブの右クリックメニューから手動で休止できます。

`Ctrl+PageUp`／`Ctrl+PageDown` で前後のタブへ移動します。`Ctrl+1`～`Ctrl+8` は先頭からの番号で、`Ctrl+9` は最後のタブを選びます。ワークスペースを有効にした場合は、現在のワークスペース内のタブだけが対象です。

JavaScript の `Set` と `Map` は、挿入順を保ち、NaN と符号付きゼロを SameValueZero で比較します。基本操作、`size`、`forEach()`、`keys()`、`values()`、`entries()`、`for…of`、スプレッドに加え、Set の `union/intersection/difference/symmetricDifference/isSubsetOf/isSupersetOf/isDisjointFrom` と Map/WeakMap の `getOrInsert/getOrInsertComputed` に対応します。`RegExp.escape`、Uint8Array の Base64/hex 変換、`Math.sumPrecise`、DOM のライブ Range/NodeIterator/Selection、document 環境の Writable/Transform/Encoding Stream も追加しています。追加 API と制約は [Web プラットフォーム拡張](docs/web-platform-expansion.md) を参照してください。

`WeakMap` と `WeakSet` は、到達不能になったキーを GC 時に解放します。オブジェクトと未登録の Symbol を弱参照の対象にできます。`WeakRef` は対象の回収後に `deref()` が `undefined` を返し、`FinalizationRegistry` は登録・解除と、回収後の後続 checkpoint での cleanup を実装しています。回収や cleanup の実行時期は保証しません。

JavaScript 実行系は AST を評価する構成です。関数の宣言情報の再利用、名前アクセスの確保削減、多段 `bind` の引数コピー削減を実装しています。strict mode の一部、一部の early error、BigInt 系 TypedArray などには不足が残ります。[実装・性能測定・仕様差分と次の計画](docs/javascript-engine-review-ja.md)に検証範囲と残件を記録しています。

### 拡張機能のダウンロードと開発

Firefox Add-ons または Chrome Web Store で公開されている拡張機能の詳細ページを開くと、ツールバーに「拡張機能を保存」が表示されます。クリックすると Hayate の保存先ダイアログが開き、Firefox 用の XPI または Chrome 用の CRX3 を保存できます。Hayate は両ストアの HTTPS ナビゲーションとパッケージ取得に対応する User-Agent を使用します。

```sh
target/debug/hayate --download-extension https://addons.mozilla.org/firefox/addon/ublock-origin/ ./ublock-origin.xpi
target/debug/hayate --inspect-extension ./ublock-origin.xpi
target/debug/hayate --run-extension ./my-unpacked-extension
target/debug/hayate --install-extension https://addons.mozilla.org/firefox/addon/ublock-origin/
target/debug/hayate --list-extensions
target/debug/hayate --enable-extension firefox uBlock0@raymondhill.net
```

`--inspect-extension` は展開済みディレクトリ、XPI、CRX3 の Manifest V2/V3 を読み取ります。`--run-extension` はローカルで指定したパッケージのバックグラウンドスクリプト（クラシック／ES モジュール）を分離ワーカーで実行します。両方の名前空間で `runtime.id`、`runtime.getManifest()`、`runtime.getURL()`、`runtime.getPlatformInfo()` を使えます。Chrome Web Store のパッケージを保存する際は、配布元と開発者の CRX3 署名を検証し、拡張 ID が詳細 URL と一致することを確認します。Firefox Add-ons の XPI は、Mozilla の公開ルートへの署名チェーン、詳細 URL に対応する拡張 ID、署名済み JAR マニフェストが列挙する各ファイルの SHA-256 を照合します。詳細ページの「拡張機能をインストール」または `--install-extension` は、署名検証後に要求するサイト権限・API と任意権限を表示し、許可後に保存・有効化します。任意権限はこの操作では許可しません。すべてのサイトへのアクセスやネットワーク要求の検査などの強い権限は再確認します。CLI は対話端末で確認し、確認を省略する場合だけ `--yes` を明示します。キャンセルした場合は登録しません。従来の版で登録済みの拡張機能は、ツールバーの「拡張機能」から個別に有効にできます。更新時は署名を再検証し、以前より古いバージョンへの置き換えを拒否します。権限が増えない更新は前の有効状態を引き継ぎ、権限が増える更新は再確認後に無効の状態で保存します。確認中に別ウィンドウが登録を変更した場合は更新を拒否し、再操作を求めます。`--list-extensions` で JSON の一覧を表示します。`--enable-extension`、`--disable-extension`、`--remove-extension` には `<chrome|firefox> <id>` を指定します。

有効な拡張機能の `content_scripts` に宣言された CSS とクラシック JavaScript を、URL が一致するトップレベルの HTML ページに読み込みます。JavaScript のグローバル変数は拡張機能ごとに分離され、ページと DOM を共有します。Manifest V2 の `background.scripts`、`background.page`、および ES モジュールのバックグラウンドも読み込み、ページの解析前に起動します。`runtime` のメッセージイベント、`storage.local`/`sync`、`i18n`、`browserAction`、`tabs`、`webNavigation`、`menus`、`alarms`、`privacy`、`dns` の基本 API を提供します。`webRequest.onBeforeRequest` の `cancel` と `redirectUrl` は、スクリプト、スタイルシート、画像、フレームの読み込み前に適用します。拡張機能パッケージ内のファイルは `moz-extension://` URL の `fetch()` で読めます。

制限もあります。バックグラウンドはタブ（ドキュメント）ごとに起動し、タブをまたいで常駐しません。`webRequest` の遮断はページ読み込みとリソース取得が対象で、ページ内 JavaScript の `fetch()`/XHR と CSS の背景画像はまだ対象外です。`onBeforeSendHeaders`/`onHeadersReceived` によるヘッダー操作、ブラウザーアクションのポップアップ UI、`i18n` の実メッセージ、自動更新は未実装です。uBlock Origin 1.57 のバックグラウンドは起動を確認していますが、アイコン更新経路で 1 件のエラーが残ります。静的 `declarativeNetRequest` は引き続き利用できます。

拡張APIには実処理が未接続の部分もあります。`alarms`・`privacy`・`dns`の一部、`tabs.insertCSS()` / `executeScript()`、Portの送信・切断などは、名前空間や戻り値の形だけを提供しています。`storage.local` / `sync` / `session`も同じbackendを参照する段階です。API名の存在だけで、その機能を利用可能とは判断しないでください。

### 分離ワーカー

```sh
printf '<p>test</p><script>document.querySelector("p").textContent = "ok"</script>' | target/debug/hayate --sandbox --run-html -
```

`--sandbox` は HTML 文書・断片の解析と HTML／JavaScript のコマンドライン実行を対象にします。Linux x86-64 では seccomp でシステムコールを制限し、Windows では追加のケイパビリティを付与しない AppContainer と Job Object を使います。両者ともメモリと実行時間に上限があり、分離を確立できなければ実行を中止します。

GUI は GTK のウィンドウ・操作・保存ダイアログを持つプロセスと、タブを動かすページ処理プロセスに分かれています。ページ処理プロセスがネットワーク、HTML・CSS・JavaScript・WASM、DOM、レイアウト、表示領域のラスタライズを担当します。GTK 側はパイプから操作状態とピクセルを受け取り、表示を合成します。ダウンロード本体はパイプから順次読み込み、利用者が選んだファイルへ GTK 側で保存します。

GUI はタブごとにページ処理プロセスを起動します。起動完了の待機は GTK スレッドの外で行い、同じプロファイル用の待機プロセスを最大1つ準備します。待機プロセスは未使用で2分経つと終了します。設定の「タブの休止と上限」で事前起動を無効にできます。タブを閉じるとページ処理を終了し、そのタブで始めたダウンロードがある場合は処理が終わるまでプロセスを維持します。プロセスが停止した場合は、該当するタブを再読み込みするとそのタブのプロセスを再起動します。Cookie は同じウィンドウのタブで共有し、sessionStorage はタブ単位です。通常モードの localStorage の永続データは同一オリジンのタブで共有します。プライベートモードの localStorage は同じウィンドウの同一オリジンでメモリ上のデータを共有します。サイトをまたぐ同一タブ内のプロセス切り替え、クロスサイト iframe のプロセス分離、別プロセスのタブへの storage イベント配信は今後の実装です。

Linux x86-64 では Landlock を有効にした Linux 5.13 以降が必要です（ABI 3 未満のカーネルでも起動し、その場合はファイル切り詰めの制限だけが無効になります）。ページ処理プロセスのファイルアクセスは `page-data` 内のページ用データ、一時ディレクトリ、ランタイムとフォントなどに限定され、仮想アドレス空間には 3 GiB の上限があります。従来のプロファイルからは設定とページ用 SQLite の整合したスナップショットだけを移行します。Windows ではページ処理を専用の AppContainer と Job Object で実行します。同梱ランタイムは読み取り・実行専用で、アプリのデータではページ用プロファイルだけを共有します。両 OS で Cookie、パスワード保管庫、閲覧履歴、セッションのデータベースをページ用データから分離します。Job Object でプロセスツリー全体のメモリを 3 GiB に制限します。Windows のラスター画像と CSS の処理は、ブラウザ本体が別の AppContainer で起動するネットワーク権限なしのワーカーに委ねます。

### 閲覧データ・プライベートウィンドウ・タブ管理

設定ページ、メニュー、Ctrl+Shift+Delete から閲覧データの消去ダイアログを開きます。Cookie、履歴、Web Storage、HTTP キャッシュを選択でき、Cookie／履歴／Web Storage は1時間・24時間・全期間を指定できます。HTTP キャッシュは全期間が対象です。同じウィンドウの動作中のタブから消去完了を受け取ってから結果を表示します。別プロセスで開いた通常ウィンドウへの同時消去通知は未対応です。

Ctrl+Shift+N または `hayate --private --browse URL` でプライベートウィンドウを開きます。専用のメモリ Cookie・Web Storage・履歴を使い、セッション、設定、診断ログを保存しません。通常ウィンドウとは Cookie を共有せず、拡張機能と AI サイドバーを起動しません。暗い配色とタイトルの「プライベート」で区別します。パスワード保管庫は開きません。利用者が保存ダイアログで選んだダウンロードファイルはウィンドウを閉じた後も残ります。

タブ上限は設定から12～256の選択肢で変更でき、既定は64です。背景タブの自動休止は既定で無効で、5／15／30／60分から有効にできます。読み込み、入力内容、POST の結果、音声、埋め込みフレーム、未処理の通信や終了確認などを確認し、休止可能なタブのプロセスを終了します。選択時に URL・倍率・スクロールを復元します。破棄したページの JavaScript 状態やタブ内の履歴全体は復元しません。実機の RSS・起動待ち時間の比較は継続検証事項です。

HTTPS のみモードは設定から有効にできます。公開 HTTP サイトへのナビゲーションとリダイレクトを HTTPS に変更し、失敗時にはブラウザ内部の確認ページを表示します。HTTP への続行はそのタブで明示的に許可したオリジンだけに適用し、POST は再送しません。localhost・ローカル IP は対象外です。TLS 証明書の検証を省略する機能はありません。ツールバーには実際に表示したページの接続状態を表示します。

追加ショートカットは Ctrl+G／Ctrl+Shift+G（検索結果移動）、Ctrl+K／Ctrl+E（検索入力）、Alt+D（アドレス入力）、Ctrl+N（通常ウィンドウ）、Ctrl+Shift+PageUp／PageDown（タブ並べ替え）、Ctrl+Shift+R／Ctrl+F5（HTTP キャッシュを消去して再読み込み）です。Ctrl+U は取得した HTML のソース表示、Ctrl+S は同じ HTML の保存、Ctrl+P は表示内容の A4 PDF 出力です。PDF は保存ダイアログから出力し、プリンター選択や印刷用 CSS は未対応です。

各 issue の実装範囲と未完了項目は [issue 対応表](docs/issue-implementation.md) を参照してください。

### AI サイドバー

設定で AI サイドバーを表示し、ツールバーの AI アイコンから接続先を選べます。Ollama、LM Studio、ChatGPT、Codex CLI、Claude Code、OpenAI API、OpenRouter、OrcaRouter、Anthropic API、Gemini、DeepSeek、GLM、Qwen などを選べます。任意の OpenAI 互換サーバーにも接続できます。

「接続設定」でプロバイダーごとに API のベース URL を保存できます。CLI の接続では使用する実行ファイルも指定できます。「接続設定を保存」で API キーと選択中の接続を保存し、再起動後も使えます。Windows の認証情報は DPAPI で保護し、Linux ではページ処理から分離したユーザー専用設定ファイルに保存します。モデル一覧は接続先から取得し、一覧を提供しない接続先ではモデル ID を手入力できます。

ChatGPT を選び、「ChatGPT で続行」を押すと外部ブラウザが開きます。OS の既定ブラウザが Hayate の場合は、接続設定で Firefox、Chrome、Edge などの実行ファイルを指定できます。認証後はアカウントで利用できるモデルが表示されます。[OpenAI のサインイン仕様](https://developers.openai.com/siwc/token-sharing-open-source)

### 開発用 AppImage

x86_64 の Debian・Ubuntu 系ビルドホストで作成できます。ビルドツール取得後は FUSE とネットワーク接続なしでパッケージ化できます。Wayland と X11 を個別に確認する場合は `GDK_BACKEND` を指定します。

```sh
packaging/install-build-tools.sh
PATH="$PWD/.build-tools/bin:$PATH" /usr/bin/python3 packaging/build.py \
  dist/Hayate-rust-development.AppDir --rust-binary target/release/hayate \
  --appimage dist/HayateBrowser-development.AppImage
GDK_BACKEND=wayland dist/HayateBrowser-development.AppImage --appimage-extract-and-run
GDK_BACKEND=x11 dist/HayateBrowser-development.AppImage --appimage-extract-and-run
```

### 互換性テスト

[Web Platform Tests の HTML ツリー構築テスト](https://github.com/web-platform-tests/wpt/tree/57bdb7f88a/html/syntax/parsing/resources) に対して測定できます。以下のパスには、ローカルに展開した同ディレクトリを指定します。

```sh
python3 tools/check_html.py /path/to/wpt/html/syntax/parsing/resources \
  --binary target/release/hayate --run-scripted
```

HTML テストはツリー構造を比較します。`--run-scripted` を付けると、スクリプトを実行した結果も照合します。[Test262](https://github.com/tc39/test262) は専用 adapter を使い、metadata に従って sloppy / strict の各 variant を別プロセスで検証します。harness と本体を別 Script として評価し、解析段階と実行段階の例外を区別します。metadata の読み取りには PyYAML が必要です。

```sh
cargo build --locked --release --example test262
python3 tools/check_js.py /path/to/test262 --adapter target/release/examples/test262 \
  test/language/expressions/addition test/language/expressions/coalesce \
  test/language/expressions/logical-and test/language/expressions/strict-equals \
  test/language/literals/numeric test/language/literals/string
python3 tools/check_js.py /path/to/test262 --adapter target/release/examples/test262 \
  --run-async test/built-ins/Promise
python3 tools/check_js.py /path/to/test262 --adapter target/release/examples/test262 test/built-ins/JSON
python3 tools/check_js.py /path/to/test262 --adapter target/release/examples/test262 \
  test/language/expressions/template-literal test/language/expressions/tagged-template test/built-ins/String/raw
```

`--run-async` は Script と Promise job を処理し、`$DONE` の成功報告が一度だけあり、後続の失敗もないことを検証します。module resolver や `$262.createRealm` など、adapter が扱えない条件は `unsupported` として分けます。旧 `--binary` 構文は同じ profile の `examples/test262` の位置を探す手掛かりとして受け付けます。nightly のテキスト manifest と `--json-output` の形式も維持します。

[公式 subset の manifest](tools/test262-subset.json) はリビジョンとファイルの SHA-256 を固定します。CI は既知の失敗・未対応を明記した結果集合との一致を検査し、raw 件数を artifact に残します。CI の成功は ECMAScript 全体への準拠を意味しません。[取得・再実行・結果の読み方](docs/javascript-engine-review-ja.md)を参照してください。

固定した WPT リビジョン `57bdb7f88a` に対し、マニフェストに記載した63件の画像比較とJavaScriptによるレイアウト検証を実行できます。実行には Pillow が必要です。ループバック上の一時 HTTP サーバーから HTML・XHTML、外部CSS、インポートしたCSSを読み込みます。描画参照もテストハーネスもないケースや、ハーネスが完了を報告しないケースは失敗として報告します。WPT の Ahem フォントがチェックアウトにあれば、テストのプロセスに登録します。

```sh
python3 tools/check_layout.py /path/to/wpt tools/layout_wpt_cases.txt --binary target/release/hayate
```

未実施や不一致がある場合は非ゼロで終了します。

公式 Test262 と WPT の全項目を列挙し、variant ごとの結果を保存する手順もあります。[全件検証の手順](docs/full-conformance.md)

公開サイトの検証は通常のテスト実行に含まれ、インターネット接続が必要です。Google公式検索APIには `GOOGLE_API_KEY` と `GOOGLE_CSE_ID` も必要です。サイトのレスポンス、ページタイトル、複数のウィンドウ幅での表示を検証します。
サイトマップと検索フォームの検証を行う場合は、対象サイトのオリジンを `KAZE_TEST_SITEMAP_ORIGIN` に設定します。

```sh
cargo test --locked --offline --test live_sites -- --nocapture
```

### LAN での開発版配布

配布ページは、LAN 内の配布サーバーのホスト名と構成したポートで開きます。Linux AppImage は `/linux`、Windows インストーラーは `/windows` から取得できます。LAN サービスは TLS 証明書、秘密鍵、配布署名の公開鍵をそれぞれ `~/.config/kaze-lan/tls.crt`、`tls.key`、`signing.pub` から読み込みます。クライアントが信頼する証明書を用意し、証明書の SAN に使用する IP アドレスまたはホスト名を含めてください。署名の公開鍵は信頼済みの経路で受け渡します。

`HAYATE_SIGNING_KEY` に署名用の秘密鍵のパスを設定して `packaging/publish-development.sh` または `packaging/publish-pair.sh` を実行すると、配布ファイルに対応する `.sha256` と `.sha256.sig` が生成されます。サービスは署名とファイルのハッシュを検証してから配信します。受信側でも、実行前に次のように検証できます。

```sh
openssl dgst -sha256 -verify signing.pub -signature HayateBrowser-development.AppImage.sha256.sig HayateBrowser-development.AppImage.sha256
sha256sum -c HayateBrowser-development.AppImage.sha256
```

ユーザーサービスとして運用する場合は、各環境のホストとパスに合わせてユニットを作成してください。

### Windows x64 版

同じ LAN の Windows PC で配布サーバーの `/windows` を開くと、`HayateBrowser-Windows-x64.exe` を取得できます。インストーラーはユーザーの `%LOCALAPPDATA%\Programs\Kaze Browser` にブラウザと GTK の DLL を配置し、スタートメニューに登録します。Windows 版のローカルストレージは `%LOCALAPPDATA%\kaze\page-data\webstorage\local.sqlite3` に保存します。初回起動時に既存のページ用データをコピーします。インストーラーはワーカーに同梱ランタイムの読み取り・実行権限を設定し、CSS ワーカーの起動、ページワーカーのファイル・プロセス権限、通常のページ処理の起動を確認します。確認に失敗した場合は、インストール先の `css-sandbox-install.log` で詳細を確認できます。インストール済みの `bin\hayate.exe --check-page-sandbox` でもページワーカーの分離を再確認できます。AppContainer のネットワーク制約により、Windows 版のページワーカーからホストの localhost への接続は制限されます。

実験的なマイク・カメラ通話は [WebRTC の設定](docs/webrtc.md) を参照してください。WebRTC は既定で無効で、明示的に指定したオリジン用です。一般の会議サービスでの動作は保証しません。

セットアップ画面は Material Design 3 の配色と丸みのあるボタンを Win32 で実装しています。`build-windows.py` は MinGW-w64 の GCC と windres で画面をクロスビルドし、NSIS でブラウザと共に単一の EXE にまとめます。ファイル配置、アンインストール、および `/S` での無人インストールには NSIS を使います。

Linux でのビルドには Rust の `x86_64-pc-windows-gnu` ターゲット、MinGW-w64、NSIS、`glib-compile-schemas`、GTK 3 を導入した MSYS2 mingw64 プレフィックスが必要です。`packaging/install-build-tools.sh` は amd64 スタブを含む NSIS 3.09 を `.build-tools/nsis` に導入します。`build-windows.py` は `--makensis` を省略すると同梱版を探します。別の MinGW-w64 を使う場合は `--cc`、`--windres`、`--objdump` で実行ファイルを指定できます。

```sh
rustup target add x86_64-pc-windows-gnu
CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc \
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --locked --offline --target x86_64-pc-windows-gnu
python3 packaging/build-windows.py \
  --binary target/x86_64-pc-windows-gnu/release/hayate.exe \
  --msys-prefix /path/to/mingw64 /tmp/HayateBrowser-Windows-x64.exe
```

検証後に `dist/HayateBrowser-Windows-x64.exe` に配置すると、ポート 3322 の Windows 用 URL に反映されます。

Linux と Windows を同じ開発段階で更新する場合は、検証済みの `HayateBrowser-development.AppImage` と `HayateBrowser-Windows-x64.exe` を同じディレクトリに置き、`packaging/publish-pair.sh <ディレクトリ>` を実行します。両ファイルをステージして SHA-256 を生成し、固定の配布パスを置き換えます。配布署名に使う秘密鍵のパスを `HAYATE_SIGNING_KEY` に指定します。

## Python 試作版

GTK 3 はウィンドウと入力、Pango と Cairo は文字と図形の描画、GdkPixbuf はラスター画像の読み込みに使います。

### 起動

Debian・Ubuntu 系では `python3-gi`、`python3-gi-cairo`、`gir1.2-gtk-3.0` が必要です。グラフィカルセッションのターミナルで実行します。

```sh
/usr/bin/python3 -m hayate
/usr/bin/python3 -m hayate https://example.org/
```

GTK がデスクトップに応じて Wayland または X11 を選びます。バックエンドを指定して確認する場合は次のように起動します。

```sh
GDK_BACKEND=wayland /usr/bin/python3 -m hayate
GDK_BACKEND=x11 /usr/bin/python3 -m hayate
```

### 現在の機能

- HTTP(S) で HTML・プレーンテキスト・外部 CSS・画像を読み込みます。リダイレクトとセッション中の Cookie に対応します。
- タグ、ID、クラス、属性の有無、子・子孫結合子による CSS を適用します。文字スタイル、色、余白、背景、境界線、ブロック・インライン配置に対応します。
- タブ、URL・検索バー、リンク、ページ内リンク、戻る・進む、再読み込み・停止、ズームが使えます。
- 基本的なフォームは入力ダイアログで編集し、GET または URL エンコードした POST で送信できます。

JavaScript、Flexbox、Grid、メディアクエリ、動画、サイト分離は未実装です。HTML のエラー回復と CSS の対応範囲は限定的です。履歴と Cookie は終了時に消えます。

### AppDir と AppImage

`packaging/build.py` はビルドホストの Python・GTK ランタイムと依存ライブラリを含む AppDir を作ります。対象は Debian・Ubuntu 系のビルドホストです。配布対象を広げるときはサポート範囲の最古に当たる環境でビルドし、Wayland と Xorg で起動確認します。

```sh
/usr/bin/python3 packaging/build.py dist/Hayate.AppDir
dist/Hayate.AppDir/AppRun
```

x86_64 では、ビルドツールと Type 2 ランタイムをワークスペースに入れられます。取得元のアセットと SHA-256 はインストーラーに固定しています。取得後は FUSE とネットワーク接続なしでパッケージ化できます。

```sh
packaging/install-build-tools.sh
PATH="$PWD/.build-tools/bin:$PATH" /usr/bin/python3 packaging/build.py \
  dist/Hayate-prototype.AppDir --appimage dist/HayateBrowser-prototype.AppImage
```

### 試作版のテスト

```sh
/usr/bin/python3 -m unittest discover -s tests -v
/usr/bin/python3 -m hayate --render /tmp/hayate-home.png
/usr/bin/python3 -m hayate --html ./example.html --render /tmp/hayate-page.png
```

ネットワークテストはループバック上に一時 HTTP サーバーを起動します。PNG 出力はディスプレイなしで動き、出力の高さは最大 8192 ピクセルです。

## 目指す仕様

配布版は Rust で開発します。Python 版で動く入力と期待結果をテストに残し、Rust 版で HTML、DOM、CSS、レイアウト、描画をつなげていきます。フォント処理、TLS、画像・音声・動画のデコード、OS 統合には汎用ライブラリを使う方針です。

1. **静的ページを正しく表示する。** HTML のツリー構築と CSS のカスケードを広げ、表、Flexbox、Grid、レスポンシブレイアウト、文字選択に対応します。
2. **動的なサイトを操作できるようにする。** JavaScript 実行系、DOM イベント、Fetch、同一オリジン制御、永続ストレージを整備します。ページ処理のプロセス分離とサンドボックスもこの段階の要件です。
3. **日常利用と配布に必要な機能を整える。** ダウンロード管理、ブックマーク、セッション復元、アクセシビリティ、入力支援、音声・動画、開発者向け診断を追加します。Linux の Wayland／Xorg を対象に AppImage を提供します。

互換性は機能ごとにテストで測ります。Web Platform Tests は Rust 版の対応範囲に合わせて取り込みます。

### DOM 実装の検証範囲

Rust 版の DOM は `DocumentFragment` と `template.content` の分離、`Node` の移動・置換・削除、`append()`・`before()`・`after()`・`replaceWith()`・`replaceChildren()`、静的な `querySelectorAll()` とライブな `childNodes`・`children`・`getElementsByTagName()`・`getElementsByClassName()` を実装しています。`compareDocumentPosition()` は文書内の順序、包含関係、切り離されたノードを識別します。異なる文書のノードを挿入する場合は所有文書を更新し、階層制約と参照ノードの検証に失敗した操作は `DOMException` を送出します。`tests/javascript.rs` の DOM テストで動作を検証します。

ページ内の `overflow-x: auto` と `overflow-x: scroll` は横スクロールバーを描画し、トラックのクリックとつまみのドラッグに対応します。幅 310 px の開閉式のないタブ列を同じ HTML で検証し、Hayate と Chrome の双方で高さ 15 px のスクロールバーを確保し、ドラッグ後に隠れていたリンクへクリックが届くことを確認しました。

`Element.matches()` と `closest()` は描画と共通のセレクター照合器を使います。`:first-of-type`、`:last-of-type`、`:only-of-type` に対応しています。

`TextEncoder.encode()` は UTF-8 の `Uint8Array` を返し、`encodeInto()` は既存の配列に書き込みます。`TextDecoder.decode()` はエンコーディングのラベル、`fatal`、`ignoreBOM`、分割入力の `stream` を扱います。

WebAssembly は `validate()`、`Module`、`Instance`、`compile()`、`instantiate()` を実装しています。`compileStreaming()` と `instantiateStreaming()` は、成功した `application/wasm` の Fetch レスポンスを受信してからコンパイルします。Fetch レスポンスの `arrayBuffer()` と `bytes()` でもバイナリを読み取れます。バイナリの検証と実行には Wasmi を使い、命令数とメモリを制限します。インポートを要求しないモジュールの数値型（i32、f32、f64）のエクスポート関数を JavaScript から呼べます。複数の戻り値は配列になります。受信中の段階的なコンパイル、JavaScript との i64・参照型の受け渡し、インポート、メモリ・テーブル・グローバルの JS API は未対応です。

## ライセンス

Hayate 本体のソースコードは [Mozilla Public License 2.0](LICENSE) の下で提供します。
第三者のコード、素材、データには [オープンソースライセンス一覧](OPEN_SOURCE_LICENSES.html) に記載した各ライセンスが適用されます。
ブラウザでは **設定 → ライセンス → オープンソースライセンスを表示**（`hayate:licenses`）から読めます。

依存関係や同梱素材を更新したら、cargo-about 0.9.3 で公開用の HTML を再生成します。

```sh
cargo install cargo-about --version 0.9.3 --locked
cargo fetch --locked
python3 tools/generate_licenses.py --offline
```

GitHub Actions が生成結果を検証し、GitHub Release の公開時に同じ HTML を添付します。
配布ビルドでは固定された依存関係から HTML を再生成してブラウザと各配布物に組み込みます。AppImage と Windows インストーラーには、そのビルドで使用したネイティブライブラリの通知も同梱します。deb はシステムの共有ライブラリを利用します。
配布版に対応するソースは [Hayate リポジトリのタグ](https://github.com/zenskypj/Hayate/tags) から入手できます。

## リリース担当者向け

配布ビルドは x86-64 Linux 上で行います。Rust の Windows GNU ターゲット、MinGW-w64、NSIS、appimagetool、`dpkg-dev`、`glib-compile-schemas`、cargo-about 0.9.3、および Windows 向けの MSYS2 mingw64 GTK ランタイムが必要です。ランタイムには配布対象の DLL とライセンス文書を用意してください。

```sh
export HAYATE_MSYS_PREFIX=/path/to/mingw64
export HAYATE_MSYS_PACKAGE_MANIFEST=/path/to/msys2-packages.txt
./packaging/release.sh
```

`dist/releases/v<バージョン>/` に AppImage、deb、EXE、ライセンス一覧、ネイティブライブラリの通知、SHA-256、リリースノートが揃います。版番号は `Cargo.toml` から取得します。リリースノートに今回の変更事項を加える場合は `KAZE_RELEASE_CHANGES` に Markdown ファイルのパスを指定します。

公開時は、監査済みのソースを GitHub の `main` に送り、そのコミットをクリーンな状態でチェックアウトします。GitHub CLI にログインして gitleaks を利用できる環境で実行します。配布するネイティブライブラリの対応ソースの取得先は `HAYATE_NATIVE_SOURCE_URL` に指定します。取得先をまとめた Markdown をリリースに添付する場合は `HAYATE_NATIVE_SOURCES_FILE` に指定できます。

```sh
export HAYATE_NATIVE_SOURCE_URL=https://your-host.example/hayate-native-sources/
./packaging/release.sh --publish
```

版番号のタグを push すると GitHub Actions が3形式をビルドし、配布物の検査に成功した場合にドラフトを作成します。`--publish` はそのドラフトのチェックサムを検査済み成果物と照合し、対応ソースの案内を添えて GitHub プレリリースとして公開します。

## 査読と改善計画

性能・Web仕様・日常利用機能の実装状況、今回の改善と検証、継続課題は [2026年12月9日の査読](docs/review-2026-12-09.md) にまとめています。API名が存在するだけの実装は仕様対応に数えず、実測のない Chrome 同等性能を主張しません。


### 開発者ツールでページを調べる

対象のタブで **F12**、**Ctrl+Shift+I**、**Ctrl+Shift+J** のいずれかを押します。「ログ消去」で履歴を消してから問題を再現すると、クリック、リンク遷移、HTTP 応答、画像の取得とデコード、JavaScript の出力と例外、描画の順序を確認できます。Windows の `Windows broker` 行では、画像・CSS・PDF の処理待ち時間と実行時間を区別できます。時刻はページ処理プロセスの起動からの経過時間です。

- **ログの検索**　左上で JavaScript、ネットワーク、描画、警告・エラーを選び、検索欄に URL の一部やメッセージを入力します。大文字と小文字を区別しません。警告・エラーには HTTP 4xx・5xx やスクリプト例外も含まれます。
- **要素 (DOM)**　検索欄を空にして Enter を押すと、現在のメイン文書の要素をツリー表示します。`main > p` や `#app .card` などの CSS セレクターで絞り込むと、最初の描画ボックスがある要素では位置・寸法に加えて、内側の余白、枠幅、背景色、不透明度を確認できます。表示は最大 500 要素です。ページを操作した後は「調査・更新」で再取得します。
- **一時停止とコピー**　停止中も新しいログを記録し、停止時点の一覧を検索できます。「表示をコピー」は現在の検索結果または DOM の表示内容だけをコピーします。

保持上限は直近 10,000 行または 2 MiB で、長いメッセージは約 16 KB で省略します。通常ウィンドウで環境変数 `HAYATE_CONSOLE=1` を設定して起動すると、ページ処理のログを標準エラーにも出力します。

通信記録の URL から認証情報、クエリ、フラグメントを除きます。パス、ページ自身が出力したメッセージ、DOM の属性や本文には個人情報が含まれることがあります。共有前に確認してください。

### 未対応機能のローカル集計

`--log-unsupported FILE` または `KAZE_LOG=unsupported` で、未対応 CSS・JS の API 名や読み込みエラーの種類をローカル JSONL に集計できます。既定は無効で、URL はオリジンに丸め、本文・Cookie・生の CSS 値は記録しません。プライベートウィンドウでは記録しません。`tools/unsupported_report.py` で URL 一覧の描画と頻度順レポートを作成できます。使い方と集計範囲は [診断ログの説明](docs/unsupported-diagnostics.md) を参照してください。

### 追加した CSS・Web フォント・PDF の対応範囲

`position: sticky` は通常フローの領域を保ち、最も近いスクロールコンテナまたはビューポートの四辺の inset と包含ブロックから位置を補正します。同じフラグメント座標を描画とヒットテストに使います。`text-overflow: ellipsis` は非 visible の overflow であふれる行を、書記素クラスタの途中で切らずに省略します。`line-clamp`、および `display: -webkit-box`・`-webkit-box-orient: vertical` と組み合わせる `-webkit-line-clamp` は、同じインラインフローの折り返し後の行数を制限します。隠れた行と省略記号は選択・ページ内検索の対象から外します。複数のブロック子要素をまたぐ行数の集計は未対応です。

CSS transition は短縮形と `transition-property`・`duration`・`delay`・`timing-function` を解析し、`opacity`・`color`・`background-color`・`transform` を補間します。途中の変更はその時点の表示値から開始し、終了後は描画の予約を止めます。`KAZE_REDUCED_MOTION=1` で `prefers-reduced-motion: reduce` と transition の停止を指定できます。OS の動きの低減設定との連動、transition イベント、width / height などレイアウトを動かす transition は未対応です。

`hsl/hsla/hwb/lab/lch/oklab/oklch/color` に対応します。`color-mix()` は sRGB、linear sRGB、Lab/OKLab、LCH/OKLCH、HSL/HWB、Display P3、A98 RGB、ProPhoto RGB、Rec.2020、XYZ を含む15色空間、4種類の hue 補間、省略した割合、割合の正規化、アルファ補間を扱います。最終描画は8-bit sRGBです。`round/mod/rem/abs/sign/hypot/pow/sqrt/log/exp` と三角関数を含む17の数学関数も値の型を検証して計算します。詳細な色空間名、対応次元、未対応構文は [対応表](docs/web-platform-expansion.md#css) を参照してください。`light-dark()` は継承した `color-scheme` とブラウザのテーマから色を選び、`var()` 内でも使えます。`env(safe-area-inset-top/right/bottom/left)` は `0px`、未対応の環境変数は指定されたフォールバックを使います。タイトルバー領域の環境値は未対応です。

Web フォントは `@font-face` の family・weight・style・unicode-range と URL の候補を読み取り、表示される通常のテキストで使う family と文字範囲に一致したものを取得します。異なるオリジンには CORS が必要です。TTF / OTF と、同梱またはシステムの FreeType がデコードできる WOFF / WOFF2 を受け入れ、無効な候補では次の URL を試します。1 ファイル 16 MiB、1 文書 64 MiB・32 フェイスを上限とし、圧縮フォントの展開サイズも検査します。文書ごとに独立した fontconfig 設定を使い、別ページの同名フォントへ登録を漏らしません。デスクトップで明示した `font-display: swap` は、代替フォントで表示しながらバックグラウンドで取得します。登録が済むとページを再描画します。解析は既存のページ処理サンドボックス内で行い、フォント専用ワーカー、可変フォントの descriptor 範囲、`src: local()` は未対応です。

`application/pdf` は Hayro 0.10.0 で分離ワーカー内で描画し、ページ画像を縦にスクロールして表示します。ページへのリンク、保存、既存のブラウザの拡大縮小を使えます。入力は 32 MiB、64 ページ、全ページ合計 1,600 万画素までとし、ページ数に応じて描画解像度を抑えます。PDF のテキスト検索・選択、入力フォーム、暗号化 PDF のパスワード入力、ズーム時の再ラスタライズは未対応です。ワーカーを起動できない環境では解析をブラウザ本体へ切り替えず、表示エラーにします。追加ライブラリと同梱フォント・CMap・色プロファイルの通知は [オープンソースライセンス一覧](OPEN_SOURCE_LICENSES.html) に含めています。

### CI と接続数の計測

PR のローカル回帰試験に加え、固定 WPT / Test262 サンプルを前回成功時の個別結果と比較する nightly、週次の依存関係監査、版番号タグから Linux / Windows パッケージを検証して draft release を作る workflow を用意しています。実行範囲、基準結果の更新、公開前に残る確認は [CI とリリース](docs/ci-and-release.md) を参照してください。

`tools/measure_connections.py` は CSS・JS・画像を含むローカル fixture で実際の TCP 接続数と読み込み時間を記録します。keep-alive と接続を毎回閉じる条件、別ブラウザや信頼済み証明書を使う TLS 計測の手順は [接続数の計測](docs/network-measurement.md) にまとめています。
