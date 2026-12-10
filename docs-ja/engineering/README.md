# Hayate 技術者向け教科書

この本は **Hayate の Rust デスクトップ版**を題材に、ブラウザーの仕組みを実装とテストから学ぶものです。まず基礎から章順に読み、具体的な問題を調べたい場合は該当する章から始めてください。

前提は HTML・CSS・JavaScript の基本と、Rust ソースを読める程度の知識です。ネットワーク、グラフィックス、プロセス分離の専門知識は各章で補います。使い方だけを知りたい場合は[利用ガイド](../guide/README.md)へ。

**各章の読み方：** 原理 → 小さな例 → Hayate での実装 → どこまで検証できるか。標準一般の説明と、参照した Hayate の実装範囲は同じではありません。実習の出力は、出した環境・版・設定と一緒に記録してください。

## 第I部：文書が読み込まれ、動き、描かれるまで

- [ページワーカー：タブを開いてから最初の描画まで](a-01-worker.md)
- [HTML ツリーと CSS カスケード](a-02-document-cascade.md)
- [ボックスから画素へ、画素の位置からノードへ](a-03-layout-paint.md)
- [JavaScript・生きた DOM・イベントループ](a-04-runtime-jobs.md)
- [ナビゲーション、再検証、Cookie ジャー](a-05-navigation-cache.md)

## 第II部：ブラウザーの機能と検証の設計

- [B.1 ピクセル、マイクの標本、WebRTC](b-01-media-and-graphics.md)
- [B.2 拡張機能の身元、同意、実行ワールド](b-02-extension-capabilities.md)
- [B.3 プロファイル、サイトの権限、データの永続化](b-03-profile-and-permissions.md)
- [B.4 再現できる実験としての標準適合性測定](b-04-conformance-measurement.md)
- [B.5 ソースの版から検証済みリリース候補まで](b-05-release-evidence.md)

## 第III部：実習と参照資料

- [実習 C1：クリックしたのに色が変わらないとき、壊れた最初の境界を探す](c-01-capstone.md)。画素とイベントを別々に測る。座標クリックを含む実行例。
- [実習 C2：本当に守りたい仕様が壊れたときに落ちるテストを書く](c-02-regression-design.md)。キャッシュを例に、必要な観測点と対照実験を設計する。
- [参照 C3：ブラウザーを読むための用語集。似ているものを区別する](c-03-glossary.md)。URLとオリジン、文書とタブ、権限とAPIなどを区別する。

## 次に進む

[現行の対応範囲](../platform.md)と[ソースの地図](../architecture.md)は参照用です。実際の変更の前には[開発・検証](../development.md)も確認してください。

---

[English](../../docs/engineering/README.md) · [ドキュメント全体](../README.md)
