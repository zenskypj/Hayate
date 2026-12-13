# TypedArray と ArrayBuffer の Test262 検証

2026-12-13。直前の JavaScript 高速化と双方向レイアウト変更を含む作業ツリーを基準にした。今回の対象はインタープリターと検証ランナー。[集計と実行ファイルのハッシュ](typed-arrays-test262.json)を併記する。

## 実装した動作

- `BigInt64Array` と `BigUint64Array` は符号と下位 64 ビットを整数のまま扱う。`DataView` ではバイト順を指定できる。
- `TypedArray` のメソッドは内部の長さを使う。`map`、`filter`、`slice`、`subarray` は `Symbol.species` を参照する。重なる同型ビュー間の `set` と `copyWithin` はバイト列を直接移動する。
- `ArrayBuffer` の縮小・再拡張時に、長さを追従するビューと固定範囲のビューを区別する。値の変換やコールバックでバッファが変更される場合に備え、読み書きの時点で有効範囲を確認する。
- 通常の配列の `copyWithin` は欠損要素と Proxy の例外を扱う。厳格モードの識別子への代入、ブロックなしの `if` の宣言も修正した。

## 同じ 2,305 ファイルでの比較

Test262 の取得記録は `6688321c936914503983d6145cd88f8ab3f3ec5a`。この選択ではファイルごとのハッシュを照合していない。通常・厳格などの実行条件ごとに数えた。全体の準拠率や実行速度を表す数値ではない。

| 段階 | 合格 | 失敗 | 未対応 | 実行制限 |
| --- | ---: | ---: | ---: | ---: |
| 変更前 | 673 | 3,449 | 436 | 2 |
| ランナー拡張前の中間測定 | 3,896 | 224 | 436 | 4 |
| 最終測定 | 4,276 | 226 | 48 | 10 |

テスト専用アダプターでは初期化時に保持した `ArrayBuffer.prototype.transferToFixedLength` を使い、`$262.detachArrayBuffer` で元のバッファを切り離す。未対応から実行可能になった 388 件中、380 件が合格した。別の Realm が必要なテストは未対応として残している。失敗には `SharedArrayBuffer`、不変バッファ、プロパティ操作などが含まれる。

## 再実行

`TEST262` にコーパスのルートを指定する。下記のシェルは Bash。出力ファイルは検証用ディレクトリに保存する。

```bash
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --offline --example test262
args=("$TEST262" --adapter target/debug/examples/test262 --run-async --jobs 5 --timeout 6)
python3 tools/check_js.py "${args[@]}" --json "$OUT/typed.json" \
  test/built-ins/{TypedArray,TypedArrayConstructors,Array/prototype/copyWithin,DataView/prototype/{get,set}Big{Int,Uint}64}
python3 tools/check_js.py "${args[@]}" --json "$OUT/extra.json" \
  test/built-ins/ArrayBuffer/prototype/{slice,resize,maxByteLength,resizable,detached,transfer,transferToFixedLength} \
  test/built-ins/Array/prototype/toLocaleString test/language/{directive-prologue,statements/if}
```

追加の 479 件では合格 441、失敗 36、実行制限 2。別集計の CI 用 [固定マニフェスト](../../tools/test262-subset.json) は SHA-256 照合済みで、167 件中 165 件が合格し、`WeakRef/proto-from-ctor-realm.js` の 2 件が未対応。以前の既知の失敗 9 件は合格を確認した上で[期待結果](../../tools/test262-expectations.json)から削除した。対象ファイルと実行条件は維持した。
