# Hayate セットアップ

本体は初回起動時と「設定 → ブラウザー機能 → セットアップ」で `hayate:settings?setup=1` を開きます。`index.html` は Chrome 用のプレビューです。Chrome 側の操作はプレビュー用のローカルストレージに保存されます。

`setup.css`、`preferences.js`、`setup.js`、`bird.js`、`water.js` を両方の画面で共有しています。本体は `src/browser/internal/setup.rs` でこれらを埋め込み、`src/browser/internal/setup/bridge.js` から既存の設定フォームに値を渡します。通常のビルドには Chrome や Node.js は不要です。

## 確認と素材の更新

- `cargo test --locked --lib setup` で設定の保存、再表示、スキップ、デスクトップのドラッグ操作を確認できます。
- `cargo test --locked --test browser settings` で通常の設定画面とセットアップへの直接アクセスを確認できます。
- Google Chrome と Playwright が使える環境では `node examples/setup/verify.cjs` でプレビューの操作テストを実行できます。
- 背景、ロゴの切り抜き、[効果音](audio/README.md) を変更した場合は、上記の環境に ffmpeg を加えて `node examples/setup/prepare-assets.cjs` を実行すると、本体用の画像と WAV が更新されます。

`preview/hayate-*` は本体の描画結果です。飛行 GIF は本体の描画エンジンでアニメーションの時刻を 50 ミリ秒ずつ進めて書き出しています。
