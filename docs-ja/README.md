# Hayate Browser ドキュメント

Rust デスクトップ版の v0.1.93 を基準に、利用手順・内部実装・制限を整理したガイドです。Linux／Windows の配布版、Python 試作版、[Android 版](getting-started.md)は、同じ機能と互換性を持つわけではありません。「一部対応」「実験的」とある機能は、その API を使うサイトすべてでの動作を保証しません。

読む目的で入口を選べます。

- **[利用ガイド](guide/README.md)：** どこを押すか、結果をどう確かめるか、困ったらどう戻すか。内部実装の知識は不要です。
- **[技術者向け教科書](engineering/README.md)：** 基礎概念、実装の流れ、図解・例題、実習。エンジンを直すときや検証結果を読むときのための本です。

| やりたいこと | 読むページ |
| --- | --- |
| 版を選び、ファイルを検証して起動する | [はじめに](getting-started.md) |
| タブや検索を使い、ページやファイルを保存する | [ブラウザーの基本操作](browsing.md) |
| プライベートウィンドウ・Cookie・パスワードの扱いを知る | [プライバシー・権限・保存データ](privacy.md) |
| マイク・カメラを使い、実験的な通話を試す | [メディアと WebRTC](webrtc.md) |
| 拡張機能・サイトアプリ・AI サイドバーを使う | [外部サービスとの連携](integrations.md) |
| Web API で何が動き、何が未対応かを調べる | [Web 仕様の対応範囲](platform.md) |
| 画面描画や権限リクエストをソースで追う | [アーキテクチャ](architecture.md) |
| ビルド・回帰テスト・リリース準備をする | [開発と検証](development.md) |
| v0.4.0 の機能分割案と軽量化の判定方法を確認する | [Truly Simple.](truly-simple-0.4.0.md) |
| ストア配布、権限、最小構成の設計を確認する | [コンポーネントストア設計](component-store.md) |
| 白画面、起動失敗、通話失敗を切り分ける | [トラブルシューティング](troubleshooting.md) |

### 参照資料

- [CI と配布](../docs/ci-and-release.md)、[通信の計測記録](../docs/network-measurement.md)、[ローカル診断ログ](../docs/unsupported-diagnostics.md)、[v0.1.93 の変更内容](../docs/releases/v0.1.93.md)。
- [Issue 対応表](../docs/issue-implementation.md)、[日常機能の査読](../docs/review-browser-features.md)、[Web プラットフォームの拡張](../docs/web-platform-expansion.md)、[JavaScript エンジン査読](../docs/javascript-engine-review-ja.md)、[当時の検証記録](../docs/validation-2026-12-09.md)は、各文書に記された時点の記録です。現行の説明は上のガイドから確認してください。
- [リポジトリの README](../README.md)、[本体のライセンス](../LICENSE)、[同梱する第三者ライセンス](../OPEN_SOURCE_LICENSES.html)。

---

[English](../docs/README.md) · [目次](README.md)
