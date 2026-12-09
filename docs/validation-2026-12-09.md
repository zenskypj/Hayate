# 実装と検証の記録 — 2026-12-09

基準は main `266243ce7c1a14a02b279065e49aafc93ba7ecb1`。実装範囲と未完了項目は [issue 対応表](issue-implementation.md) を参照してください。機能変更と、既存ファイルを含む Rust の整形は別コミットに分けています。

## ローカル回帰テスト

| 検証 | 結果 |
| --- | --- |
| Rust library | 174 passed、0 failed、既存の1件 ignored、Landlock 必須1件を除外 |
| Rust のローカル integration/binary suites | 340 passed、0 failed、Landlock 必須2件を除外 |
| 外部応答の challenge 分類テスト | 1 passed。実サイトへの通信は不要 |
| Python の CI 回帰判定・接続 fixture | 9 passed |
| `cargo fmt --all -- --check` | 成功 |
| `git diff --check` | 成功 |
| `tools/generate_licenses.py --offline --check` | cargo-about 0.9.3 で成功 |
| GitHub Actions 静的確認 | actionlint 1.7.7、全 Bash の `bash -n`、Python の構文確認が成功 |

Rust の library とローカル integration は合計 **514 件成功**です。最後に追加した TypedArray のテストは library を再実行して確認しました。既存の無視設定は uBlock background の smoke 1件です。外部サイトの11件はコンテンツや API 認証情報に依存するため、今回のローカル成功数には含めません。

### この環境で実行できない3件

Linux x86-64、kernel 6.18.64 のこの実行環境では、Landlock ABI の問合せが `-1 / ENOSYS` を返します。通常の全件実行でも、以下の3件だけがサンドボックスを確立できずに失敗しました。最終ローカル実行ではこの3件を明示的に除外しました。製品コードと CI には除外を追加していません。

- `sandbox::page_engine::tests::page_engine_cannot_read_or_modify_files_outside_allowed_directories`
- `independent_engine_owns_navigation_and_rasterization`
- `rejects_truncated_or_oversized_engine_packets`

主な実行条件は Rust 1.92.0、`--locked --offline`、`CARGO_BUILD_JOBS=2`、dev/test profile の debug 情報無効です。通常の確認コマンドは以下です。Landlock 対応環境では除外せず実行してください。

```bash
args=(--lib --bins)
for path in tests/*.rs; do
  name=${path##*/}
  name=${name%.rs}
  if [[ "$name" != live_sites ]]; then
    args+=(--test "$name")
  fi
done
cargo test --locked --offline --no-fail-fast "${args[@]}"
cargo test --locked --offline --test live_sites \
  challenge_responses_are_classified_separately_from_browser_failures -- --exact
python3 -m unittest discover -s tools -p 'test_*.py'
```

### 追加した回帰の対象

Cookie の永続化・絶対有効期限・Secure/HttpOnly/SameSite・HostOnly/Domain の置換、親ブローカーでのタブ共有と private 分離、古い Storage schema の移行、期間指定の削除を確認しています。

HTTP キャッシュは実際のローカルサーバーで、fresh 時の要求省略、ETag/304 の本文再利用、Cookie/no-store の除外、cached response の credentialed CORS、POST→303→GET の更新を確認しています。Vary の変更と複数の CSP ヘッダーの再検証にも回帰があります。

フォームは live FileList/ValidityState/selectedOptions、invalid の順序、送信阻止と例外指定、multipart の binary/文字コード、picker キャンセル・読込み失敗・古い返信を確認しています。拡張は同意前保存の拒否、権限増加更新、同意中の更新競合を確認しています。

CSS は描画/ヒットテストを含む71件の layout tests と、sticky、transition、Web font の取得条件/CORS/実シェーピングを確認しています。PDF は実際の1ページの PDF をラスター化してピクセルを検証し、不正入力と上限も確認しています。

JS は clone の循環/同一性/Map/Set/views、detach の原子性、getter 再入、history/MessagePort/実 Worker 間の受渡し、Fetch 予算の文字列/JSON/clone/別スレッドでの保持と解放を確認しています。TypedArray の共通 getter の descriptor、receiver brand、detached 状態、非 strict な読取り専用代入を検証しています。既存の strict assignment/Reflect.set の完全準拠は今回の修正範囲に含めていません。

## 固定した upstream テストの抜粋

| コーパス | 実行範囲 | Passed | Failed | Skipped |
| --- | --- | ---: | ---: | ---: |
| WPT HTML | manifest の6ファイル | 292 | 0 | 0 |
| WPT layout | manifest の10件 | 10 | 0 | 0 |
| Test262 | manifest の27件、async を有効化 | 27 | 0 | 0 |

WPT は `57bdb7f88a04f09d441ecb4eeebf23664884aa06`、Test262 は `d13898713a32f2078d86b3248e03c3dd5bd8fbcd` の固定ファイルを使いました。layout の grid fixture では24個の script assertion も成功しています。

初回の Test262 では、propertyHelper が要求する TypedArray 共通プロトタイプの `byteLength` getter がなく、2件失敗しました。共通の branded metadata getter を追加して再実行し、27件が成功しました。manifest の削除や skip による調整は行っていません。

これは各 runner と固定サンプルの検証です。WPT/Test262 全体の合格、GitHub 上の checkout・過去 artifact の取得を含む nightly workflow 全体の成功を意味しません。

## 接続再利用の実測

`tools/measure_connections.py` で document + 24 assets を各条件3回取得しました。全6回で25要求を完了し、資源の欠落はありません。HTTP/1.1 の実際に accept された TCP ソケット数です。

| 条件 | 1回目 | 2回目 | 3回目 |
| --- | ---: | ---: | ---: |
| keep-alive | 4 | 5 | 5 |
| 毎回 Connection: close | 25 | 25 | 25 |

資源応答区間の中央値は599.49 ms / 621.51 ms、プロセス全体は745.35 ms / 720.09 ms でした。並行負荷のある環境なので、時間差を性能改善の根拠には使っていません。接続再利用が機能することの確認です。TLS handshake、Chrome/Firefox、HTTP/2 の比較は行っていません。再現方法は [接続計測の説明](network-measurement.md) にあります。

## まだ確認していない範囲

OS の file picker、権限ダイアログ、複数選択、プライベートウィンドウ、JIS/Dvorak のキー操作などの対話的な受入確認は未実施です。Windows のコンパイル/AppContainer/一時ファイル削除、配布パッケージ、実機 RSS/起動時間も確認が必要です。

週次 audit、nightly の baseline retrieval、タグからの draft release は静的確認までです。これらの hosted workflow を実行した結果は、この記録には含めていません。
