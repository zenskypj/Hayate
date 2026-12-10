# 開発と検証

## ソースからビルド

リポジトリで固定している Rust を使います。Linux では C リンカー、GTK 3／Cairo／Pango／fontconfig の実行環境が必要です。Windows 配布版は GNU ターゲットの手順に従い、Cargo のビルドだけで再配布用インストーラーができるとは考えないでください。生成されたライセンス HTML は手で編集しません。

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo build --locked --offline --bins
cargo test --locked --offline --lib
```

### 現象に合うテストを選ぶ

| 確認したいこと | 入口 |
| --- | --- |
| パーサー、実行系、ワーカー間の動作 | `cargo test --locked --offline --test rust_engine`、`--test javascript`、`--test engine_process` など |
| HTML の構造とレイアウト | ローカルの再現用 HTML に `--parse-html` と `--render-html`。[HTML テスト](../tools/check_html.py)・[WPT レイアウト](../tools/check_layout.py)へ |
| 取得とクリック後のページ操作 | 管理下の試験で `--probe-url`。API 名ではなく操作の前後の結果を比較 |
| 固定した JS テスト群の互換性 | [Test262 アダプター](../examples/test262.rs)、[実行ツール](../tools/check_js.py)、[CI](../docs/ci-and-release.md)。成功・失敗・未対応は別に集計し、部分集合の成功を全仕様準拠としない |
| インストール後の起動と分離 | [配布物の起動テスト](../tools/smoke_packaged_browser.py)。クロスビルド成功だけでなく、配布するバイナリの起動を確認 |
| 試作版の確認 | Python は `/usr/bin/python3 -m unittest discover -s tests -v`、Android は [android](../android/README.md) で `./gradlew assembleDebug` |

### 最小のローカル再現例

```sh
printf '<p id="msg">before</p><script>document.querySelector("#msg").textContent="after";</script>' \
  | target/debug/hayate --run-html -
printf '<!doctype html><p>Hayate</p>' \
  | target/debug/hayate --render-html - /tmp/hayate-fixture.png 800 600
```

権限・保存・通信の変更には許可される経路と拒否される経路の両方のテストを追加します。合成テストでは一時プロファイルとローカルサーバーを使います。対応 OS／カーネルがないときは分離を無効にせず、未検証として扱います。GPU は実機ドライバーかソフトウェアかも記録し、公開サイトの認証要求や接続失敗とローカル回帰を区別します。

## 配布と文書の保守

[配布ビルド用スクリプト](../packaging/release.sh)で対象コミットをビルドします。タグと Cargo の版番号、SHA-256、配布ファイルに対応するネイティブライブラリの通知・ソース、Linux と Windows のテスト結果を照合します。古い公開タグを新しいバイナリのために付け替えないでください。Linux でのクロスビルドは、Windows インストール後の動作や実機カメラの検証とは別です。

API やメニューが変わったら[英語](../docs/README.md)と[日本語](README.md)の関連ページを更新します。対応・既定値・OS 差・制限を記載し、細かな API の別名を二重管理する代わりに、実装と再現用テストへリンクします。過去の査読は対象時点を示し、現行の説明と区別します。

[公式サイト](https://zenskypj.github.io/Hayate/)は GitHub Pages の `main:/docs` から公開します。トップページは `docs/index.html` と `docs/en/index.html`、共通素材は `docs/assets/` です。ガイドは GitHub 上の正本の Markdown にリンクします。掲載する版を変えるときは、日英両方の版表示、3種類のダウンロード、ハッシュ一覧とリリースノートを一緒に変更してください。[GitHub Pages の公開元の資料](https://docs.github.com/ja/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site)。

---

[English](../docs/development.md) · [目次](README.md)
