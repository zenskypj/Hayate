# アーキテクチャとソースの見取り図

## URL が画面に出るまで

```text
GTK 親プロセス：タブ・アドレスバー・許可画面・ダウンロード・親側の保存データ
       │ プロセス間のパイプで型付きメッセージ
       ▼
ページワーカー：通信・リソース → HTML ツリー → CSS → レイアウト → 描画
                    ↕ JavaScript、DOM、イベント、タイマー、保存領域
       │ 描画結果と操作状態
       ▼
GTK 親プロセス：表示領域に合成し、入力をワーカーに返す
```

1. GTK がタブを選び、移動や操作をページワーカーへ送ります。内部ページ、HTML、対応メディア、ダウンロードでは読み込み先が分かれます。
2. ワーカーは文書からの相対 URL を解決し、取得・埋め込み・スクリプトの各方針を適用します。HTML、CSS、JavaScript は読み込み中にも相互作用します。DOM を変更しても、必ずネットワーク取得からやり直すわけではありません。
3. 描画と DOM のセレクター API は照合器を共有します。レイアウトの座標は描画と入力位置の判定に使います。文字の整形は Pango、ラスタライズは Cairo が担当。PDF・画像や Windows の CSS には別の隔離処理があり、一部の Canvas 操作は wgpu／Vulkan へ進みます。
4. 親はワーカーの結果を受けて表示します。ファイル選択と保存先ダイアログは親が持ち、ダウンロードはワーカーからパイプで受け取って保存します。

## プロセス・保存先・権限の境界

- GTK は処理するタブごとにワーカーを起動し、プロファイルごとに待機プロセスを最大1つ持てます。起動待ちは GTK スレッド外で行います。同じタブ内のサイト移動やクロスサイト iframe ごとにプロセスを分ける設計にはなっていません。
- Linux x86-64 のページワーカーは Landlock によるファイル制限などを使います。Windows は AppContainer と制限付き Job Object を使います。通常のページワーカーと専用デコード処理の権限は同じではありません。必要な分離を確立できなければエラーにし、GUI 内での解析へ切り替えません。
- 通常のプロファイルは Linux で `$XDG_DATA_HOME/kaze`（既定 `~/.local/share/kaze`）、Windows で `%LOCALAPPDATA%\kaze`。ページ側の設定・DB を `page-data` に置き、親が Cookie 操作、ブックマーク・履歴、セッション、保管庫を管理します。プライベートウィンドウはメモリ上で分離します。[データの扱い](privacy.md)参照。
- サイト権限は有効な文書に紐づきます。収録・通話の処理は親が管理し、JavaScript のオブジェクトが存在するだけではデバイスを開けません。[WebRTC](webrtc.md)にはループバックと TURN の違いを記載しています。
- クリップボード、ダウンロード、AI の接続設定はブラウザー側が管理します。ツールバーなどを GTK が扱うことと、ページ本文のアクセシビリティツリーを OS に公開することは別です。

## ソースを読む場所

| パス | 役割 |
| --- | --- |
| [src/main.rs](../src/main.rs)、[src/desktop](../src/desktop) | CLI の入口。GTK のタブ、設定、OS との連携 |
| [src/desktop/engine.rs](../src/desktop/engine.rs)、[src/desktop/profile.rs](../src/desktop/profile.rs) | プロセス起動とパイプ通信、ページ専用の保存領域 |
| [src/browser](../src/browser) | 読込、HTTP キャッシュ、Cookie、取得方針、権限、メディア、内部ページ |
| [src/html](../src/html)、[src/css](../src/css)、[src/layout](../src/layout)、[src/raster.rs](../src/raster.rs) | ツリー構築、解析とカスケード、配置と位置判定、描画 |
| [src/js](../src/js)、[src/extensions](../src/extensions) | JavaScript 実行系、DOM／Web API、拡張パッケージと読み込み方針 |
| [src/sandbox](../src/sandbox)、[src/pdf.rs](../src/pdf.rs) | ワーカーの権限制限と隔離処理、PDF の画像化 |
| [hayate](../hayate)、[android](../android) | Python 試作版と、Rust エンジンを JNI 経由で利用する Android 版 |

再現調査では、取得結果・ツリー・スタイル・配置・画素・入力イベント・永続データのどこで初めて期待とずれたかを確認します。ワーカーの起動失敗、API の明示的な拒否、描画結果の差は分けて記録してください。

---

[English](../docs/architecture.md) · [目次](README.md)
