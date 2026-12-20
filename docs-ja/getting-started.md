# はじめに

## 使う版を選ぶ

| 版 | 用途 | 注意点 |
| --- | --- | --- |
| Linux x86-64 AppImage | deb をインストールせず Rust 版を試す | ページワーカーに Landlock が必要。一部機能はホスト側の補助プログラムを使用。 |
| Debian 13／Ubuntu 24.04 amd64 deb | パッケージ管理を通して Rust 版を導入する | 共有ライブラリはシステムのものを使用。機能によって推奨パッケージが必要。 |
| Windows x64 インストーラー | Rust 版と必要なランタイムを一緒に導入する | この配布版はコード署名なし。AppContainer のワーカーや同梱ファイルも必要。 |
| Python 試作版 | 静的ページの描画や基本操作を試す | JavaScript、Flexbox／Grid、Rust 版の分離ワーカーは未対応。 |
| Android プロジェクト | モバイル UI と WebView の開発 | Rust エンジンは未統合。拡張機能や権限はデスクトップ版と同一ではない。[Android 開発メモ](../android/README.md)参照。 |

## ファイルを検証して起動する

1. [GitHub のリリース](https://github.com/zenskypj/Hayate/releases/tag/v0.4.2)の **Assets** で、OS に合うファイルと `SHA256SUMS` を取得します。ファイル名と版を確認し、署名がないことを理由に OS の保護機能を無効化しないでください。
2. Linux では `sha256sum /path/to/download`、Windows では PowerShell の `Get-FileHash .\HayateBrowser-0.4.2-Windows-x64.exe -Algorithm SHA256` を実行します。出力されたハッシュ全体を `SHA256SUMS` の同じファイル名の行と照合します。取得したファイルの一致確認であり、Windows のコード署名とは別です。
3. AppImage は `chmod u+x HayateBrowser-0.4.2-x86_64.AppImage` で実行可能にして起動します。FUSE が使えない場合は同じファイルに `--appimage-extract-and-run` を付けます。deb は `sudo apt install ./hayate-browser_0.4.2_amd64.deb` で導入します。Windows はインストーラーを使い、スタートメニューから起動します。実行ファイルは同梱のライブラリと一緒にインストール先に置いてください。
4. 初回は「端末に従う」「日本語」「English」から表示言語を選びます。「端末に従う」では日本語の端末で日本語、それ以外で英語が表示されます。「設定」→「言語と地域」→「表示言語」からも変更できます。開いているすべてのウィンドウに反映するには Hayate を再起動してください。サイトに提示する言語は別に設定できます。
5. セットアップ後に URL なしで起動すると、復元可能な前回のタブか `hayate:home` が開きます。特定ページには HTTPS URL を入力します。Ctrl+, で `hayate:settings` を開き、配色・検索先・倍率を確認してからサイトを試せます。

実験版なので、提出や決済など中断できない作業には別のブラウザーも用意してください。初回から白画面なら、分離を外して起動するのではなく[起動の切り分け](troubleshooting.md)を参照してください。

---

[English](../docs/getting-started.md) · [目次](README.md)
