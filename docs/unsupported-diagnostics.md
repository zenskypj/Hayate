# 未対応機能のローカル集計

`--log-unsupported FILE` または `KAZE_LOG=unsupported` で、CSS・JavaScript・読み込みエラーの種類を JSON Lines に集計する。既定では無効。外部の計測サービスへ送信しない。

```sh
cargo run --locked -- --log-unsupported /tmp/hayate-unsupported.jsonl --browse https://example.org
KAZE_LOG=unsupported cargo run --locked -- --render-url https://example.org /tmp/page.png
```

環境変数だけで有効にした場合はプロファイルの `unsupported.jsonl`、`KAZE_UNSUPPORTED_LOG` を指定した場合はそのファイルへ追記する。新規ファイルの Unix 権限は 0600。プライベートウィンドウでは、通常ウィンドウで集計を有効にしていても記録しない。

既定の URL はオリジンまでに丸める。本文、Cookie、CSS の値そのもの、例外メッセージ全文、文字列リテラルは保存しない。`--log-unsupported-full-urls`（または `KAZE_LOG_URLS=full`）を明示した場合だけパスとクエリも含める。認証情報とフラグメントはその場合も取り除く。パスやクエリには個人情報が含まれる可能性があるため、このオプションは共有するログには使わない。

```json
{"url":"https://example.org","kind":"js-global","name":"UnsupportedGlobal","count":3}
```

種類は `css-property`、`css-at-rule`、`js-global`、`js-method`、`js-syntax`、`load-error`。構文エラーは byte offset と周辺のトークン種別を記録し、実際のリテラルは含めない。ReferenceError / TypeError にはサイト自体の不具合も含まれるので、件数だけでブラウザの未対応と断定しない。

## 保存経路と制限

ページのスレッドはメモリ内で集計し、既存の View IPC に載せて親プロセスへ渡す。保存するのは親のみで、ログのためにページ sandbox の書き込み許可を増やさない。親は受け取った種類・名前・URL・件数を再検証する。CLI の headless 実行は終了時に自分の集計を追記する。

Windows のページ worker には集計の有効・無効と URL 方針だけを渡し、保存先のホスト側パスは渡さない。broker 引数の処理後にプロファイルなしの private worker と分かった場合も集計を停止し、未送信分を破棄する。集計と追記の入口では現在の private 状態も確認する。

スレッド内の異なる集計キーは 2,048 件、名前は 160 byte、URL は 2,048 byte に制限する。上限を超える新しいキーは記録しない。スナップショットごとに差分を排出するので、同じキーが複数の行に現れる。正常終了前に強制終了した処理の未送信分は残らない。

画像や tokenizer の分離 worker は診断ファイルを書かない。JavaScript の任意の throw 文やサイトが自分で生成したエラーテキストは集計対象にしない。全 Web API や全構文の適合性を検査する機能ではない。

## URL 一覧と頻度の集計

HTTP(S) URL を UTF-8 のローカルファイルへ一行ずつ書き、次のコマンドで順に描画できる。空行と `#` で始まる行は無視する。

```sh
python tools/unsupported_report.py --urls /tmp/urls.txt --hayate target/release/hayate \
  --log /tmp/hayate-unsupported.jsonl --output /tmp/unsupported-summary.json
python tools/unsupported_report.py --log /tmp/hayate-unsupported.jsonl
```

レポートは `url / kind / name` ごとの件数を降順に並べる。描画失敗・タイムアウトと不完全な JSONL 行は別に報告する。ページの console 出力をレポートへ転載しない。

## 検証

`diagnostics::tests` はオリジンへの丸め、認証情報・フラグメントの除去、親での入力検証、JSONL、Unix 権限を確認する。性能は同じ fixture・viewport・ビルド条件で、集計無効の基準バイナリと変更版の `--render-html` を比較して評価する。無効時の追加処理は enabled の検査のみであり、具体的な速度差は計測結果なしに保証しない。

集計 JSON の `features` は機能ごとの検出回数と検出したオリジン数を持ちます。複数サイトに影響する機能から優先できるように、オリジン数、検出回数の順に並べます。従来のサイト別明細は `records` に含まれます。
