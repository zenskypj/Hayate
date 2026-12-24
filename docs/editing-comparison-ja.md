# 編集コマンドの互換性確認

`Document.execCommand()` と状態照会、`designMode`、入力欄の `setRangeText()` はデスクトップと Android の共通エンジンで処理する。選択範囲はページの Selection と Range を使い、編集対象は選択の両端を含む編集可能な領域か、フォーカスされた入力欄に限定する。

## 対象を選んだ理由

2026 年 12 月 19 日の保存結果（`target/verification/compat-1219/before/wpt.jsonl`）では、`editing/run/` 内で `execCommand` に言及するハーネスエラーが 97 バリアントあった。このグループに記録されたサブテスト数は合計 29,003 件。結果が記録される前に中断したバリアントもある。これは修正前の状況であり、今回の変更で合格に転じた件数は未測定。

## 再現方法

```sh
cargo test --offline --test javascript_editing
cargo build --offline --bin hayate
node tools/compare_editing.mjs
```

比較にはローカルの Chrome と Hayate を使う。実行ファイルは `CHROME_BIN` と `HAYATE_BIN` で指定できる。差があれば両方の値を表示して終了コード 1 を返す。Chrome の一時プロファイルは実行後に削除する。

| 比較グループ | 件数 | 観察する結果 |
| --- | ---: | --- |
| commands | 36 | 実行可否、状態、混在、値、実行結果、HTML、選択文字列 |
| selections | 25 | 書式の部分解除、逆方向の選択、削除、改行、input イベント |
| controls | 43 | input、textarea、contenteditable の各モードでの編集結果 |
| ranges | 2,520 | 絵文字を含む文字列の置換後の値と UTF-16 の選択位置 |

Linux での比較は 2,624 件中 2,623 件が一致した。ranges は選択モードごとに 630 件ずつ、4 ページに分けて実行する。差は fontName 指定前のフォント名で、Chrome は環境の既定フォント名を、Hayate は serif を返した。指定後の値と HTML は一致した。

この比較は WPT の合格数を予測するものではない。実際のキー入力、IME、描画位置は別に検証が必要。クリップボードと undo / redo はこの実装の対象外。複数の段落にまたがるリスト変換など、複雑な編集への対応は部分的。
