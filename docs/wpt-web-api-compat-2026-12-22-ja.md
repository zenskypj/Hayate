# DOM と Web API の WPT 比較（2026年12月22日）

CSS の作業後に別途選んだ 144 件を対象にした。全項目合格は **92 → 121 / 144 件**（+29）、サブテスト合格は **15,691 → 16,016 / 16,257 件**（+325）。変更前に通っていたテストとサブテストの失敗はともに 0 件。

## 分野別の結果

| 分野 | 件数 | 全項目合格（前 → 後） | サブテスト数 | 合格（前 → 後） |
| --- | ---: | ---: | ---: | ---: |
| dom/abort | 4 | 4 → 4 | 35 | 35 → 35 |
| dom/collections | 13 | 4 → 13 | 60 | 25 → 60 |
| dom/lists | 5 | 3 → 3 | 189 | 180 → 180 |
| dom/traversal | 18 | 15 → 15 | 1,610 | 1,602 → 1,602 |
| encoding | 35 | 28 → 30 | 11,636 | 11,368 → 11,555 |
| fetch | 14 | 6 → 10 | 293 | 178 → 229 |
| url | 28 | 21 → 22 | 2,314 | 2,222 → 2,237 |
| xhr | 27 | 11 → 24 | 120 | 81 → 118 |

## 主な変更

- HTMLCollection の名前付きプロパティと数値添字、属性の追加・削除を反映した NamedNodeMap と dataset の列挙に対応した。
- FormData が同じ File オブジェクトを保持するようにした。送信ボタンの所属と種類の検証、反復中の変更、ファイル名を指定した場合の処理も修正した。
- Headers の反復で Set-Cookie の各行を分け、バイト値を維持した。Request の no-cors 指定時にヘッダーの種類と長さを検査する。ネットワーク経由の no-cors 通信全般への対応は今回の範囲外。
- XHR の overrideMimeType とレスポンスの charset を復号に使用し、バイト順マークを優先した。data URL の取得でも既存のリクエスト数と本文容量の上限を適用する。
- URL の不透明パス末尾の空白と、切り離されたバッファに対する TextEncoder.encodeInto の処理を修正した。

## 測定条件

[CSS の測定](wpt-css-compat-2026-12-22-ja.md)と同じ WPT リビジョン、Linux x86_64、5 並列で upstream ランナーを実行した。対象は dom/abort、dom/collections、dom/lists、dom/traversal、encoding、fetch/api/headers、url、xhr/formdata から選んだ固定セット。WPT 全体への換算は行っていない。

比較元は CSS 変更後のバイナリ。測定記録は `target/verification/compat-1222/` に保存した。変更前は `web.sh` の対象を実行し、結果を `web-before/wptreport.json` に保存した。最終ビルドでは `combined.sh` で CSS と合わせて 620 件を再実行した。`combined/wptreport.json` が元の結果で、比較用に変更前と同じ 144 件を ID で抽出した結果が `web-integrated/wptreport.json`。全項目合格はテスト本体が OK または PASS で、全サブテストも PASS の場合に限った。テスト ID と各サブテスト名は重複数を含めて一致した。タイムアウトとスキップも分母に含めた。

## 未完了の項目

- `/encoding/encodeInto-tail-unmodified.any.html` は TIMEOUT（0 / 1 項目合格）。
- `/encoding/single-byte-decoder.any.html?XMLHttpRequest` は TIMEOUT（160 / 168 項目合格）。
- `/xhr/formdata/submitter-coordinate-value.html` は SKIP。

XHR の単一バイト文字コード試験は、ページあたり 160 件のリクエスト上限に達した。送信ボタンの座標値試験はランナーが testdriver.js に対応していないため実行できなかった。ほかに、別のフレームにまたがる TreeWalker、共有メモリ、HTTP ヘッダーの制御文字、file URL のパス処理などで一部のサブテストが失敗した。

## リポジトリ内の検証

DOM、フォーム、Fetch、URL、Web API の結合テスト 79 件と、ブラウザー経由の Fetch・XHR テスト 5 件が合格した。テストを追加し、ファイルの同一性、反復中の変更、属性の列挙、XHR の復号などを確認した。
