# 兄弟要素の検索と文字方向の検証

基準は `c26639240c6e76b81ac98eaf1468f27c5a77ecb1`。両版に同じ `examples/bench_cascade.rs` を使った。[全サンプル](cascade-siblings.json)には1回の走査あたりの時間をミリ秒単位で収録した。

## CSS の照合時間

Linux x86-64 の開発ビルドで、1,500 要素の DOM を初回に一度走査した後、同じ DOM を2回ずつ7組測定した。下表は中央値。HTML の解析、初回の索引構築、レイアウト、描画は含まない。

| セレクター | 変更前 (ms) | 変更後 (ms) |
| --- | ---: | ---: |
| `p + p` | 42.50 | 5.08 |
| `p:has(+ p)` | 43.62 | 4.86 |
| 1,500 クラスを1規則に列挙 | 3.69 | 3.76 |
| 1,500 クラスを個別に指定 | 3.77 | 3.83 |

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --example bench_cascade
for mode in adjacent relative grouped separate; do
    target/debug/examples/bench_cascade "$mode" 1500 1500 2 7
done
```

子ノードが16個以上の親では、最初の参照時にノードごとの位置を記録する。テキストやコメントを含む順序を DOM と CSS で共有し、要素が必要なときだけ読み飛ばす。文書のリビジョンが変わると次回の読み出し時に索引を破棄する。頻繁に書き換えるリストの効果は未測定。

## WPT の対象

WPT `63dedc2bfee58204c870dbb14c34d52d28e29616` のファイルをローカル HTTP で配信し、`examples/wpt_probe.rs` と `tools/wpt/report.js` で確認した。`.any.js` は META の依存スクリプトを読み込む Window 用ページで検証した。Worker 版は含まない。

| testharness の対象 | 成功数 / 実行数 |
| --- | ---: |
| `dom/nodes/Element-{next,previous}ElementSibling.html` | 2 / 2 |
| `css/selectors/dir-{selector-querySelector,selector-auto,pseudo-on-bdi-element,pseudo-on-input-element}.html` | 51 / 51 |
| `html/dom/elements/global-attributes/document-dir.html` | 3 / 3 |
| `html/dom/elements/the-innertext-and-outertext-properties/innertext-setter.html` | 126 / 126 |
| `wasm/jsapi/module/{imports,exports,customSections,toString}.any.js` | 35 / 35 |
| `css/css-writing-modes/parsing/{direction,unicode-bidi,writing-mode}-{valid,invalid,computed}.html` | 28 / 28 |

開発ビルドでは `innertext-setter.html` のスクリプト実行が時間制限に達した回もあった。最終確認は Rust のテスト終了後に順次実行した。`innerText` の読み出しはテキストと改行要素に対応する。CSS の非表示やブロック境界を含む表示テキストの完全な再現は未対応。

## 画像比較で残った差

800 × 600 で RGBA を比較した。次の3群のうち、参照先を取得した152件で147件が完全一致した。さらに2件は各テストが指定する許容範囲に収まった。

- `css/selectors/dir-*.html` は19件中17件が完全一致した。`dir-style-01a.html` と `dir-style-01b.html` は各16画素、最大差254。両ファイルの許容範囲は30画素以内、最大差255以内。
- `html/dom/elements/global-attributes/dir_auto*.html` は51件中49件が完全一致した。`dir_auto-textarea-mixed.html` と `dir_auto-textarea-script-mixed.html` は各12画素、最大差5。許容範囲の指定がなく不一致とした。
- `css/css-writing-modes/bidi-*.html` は82件中81件が完全一致した。iframe 内のテキストノードを親文書へ移す `bidi-dynamic-iframe-001.html` が不一致。

テキストの描画位置だけを並べ替え、検索用の論理順を保持する。改行と折り返しを区別する。画像などのインラインボックスを含む行は従来の配置に戻る。長い段落をまたぐ埋め込み制御や、最初の強い文字が折り返し後に登場する場合には制約がある。

## JavaScript の処理時間

数値同士の演算では型変換を省き、リテラルの評価では再帰用のスタック確認を省いた。式の深さとステップ数の制限は維持する。変数が4個以下のスコープでは名前を直接照合する。JIT は導入していない。将来の導入判断にはページ全体での効果とメモリ使用量の測定も必要になる。

開発ビルドで各ケースを一度ウォームアップし、4,000 回分の処理を2組ずつ7回測定した。[測定記録](javascript-numeric.json)の中央値を示す。ページ読込時間への影響は未測定。

| ケース | 変更前 (ms) | 変更後 (ms) |
| --- | ---: | ---: |
| assignments | 16.31 | 9.62 |
| calls | 24.77 | 21.14 |
| declarations | 27.79 | 25.79 |

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --example bench_javascript
for mode in assignments calls declarations; do
    target/debug/examples/bench_javascript "$mode" 128 4000 2 7
done
```

## ECMAScript の検証範囲

Test262 の記録上のリビジョンは `6688321c936914503983d6145cd88f8ab3f3ec5a`。個々のファイルのハッシュは未照合。以下の 1,047 ファイルで 2,037 通りのうち 2,035 通りが合格した。`BigInt/prototype/valueOf/cross-realm.js` の通常・厳格モードはランナーに `$262.createRealm` がなく未対応。選択範囲内の失敗・時間切れ・クラッシュはいずれもゼロ。全体の準拠率はこの集計からは算出できない。

```bash
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --example test262
python3 tools/check_js.py "$TEST262" --adapter target/debug/examples/test262 \
  --run-async --jobs 4 --timeout 8 --json result.json \
  test/built-ins/String/prototype/{at,isWellFormed,toWellFormed} test/built-ins/BigInt \
  test/language/expressions/{addition,subtraction,multiplication,division,modulus,exponentiation} \
  test/language/expressions/{less-than,greater-than,greater-than-or-equal,less-than-or-equal} \
  test/language/expressions/{left-shift,right-shift,unsigned-right-shift,bitwise-and,bitwise-or,bitwise-xor} \
  test/language/expressions/{prefix-increment,prefix-decrement,postfix-increment,postfix-decrement} \
  test/language/expressions/{strict-equals,equals,does-not-equals,strict-does-not-equals}
```
