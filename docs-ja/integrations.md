# 外部サービスとの連携：拡張機能・サイトアプリ・AI

## 拡張機能

1. Firefox Add-ons または Chrome Web Store の詳細ページを開きます。**拡張機能を保存**はファイル取得、**拡張機能をインストール**は登録を行う別の操作です。
2. 要求するサイトの範囲と API 権限を読み、信頼できるものだけ許可します。任意権限はこのインストール操作では許可されません。`hayate:extensions` で有効化・無効化・削除ができます。権限が増えた更新は再確認まで無効のことがあります。
3. 使いたい具体的な操作をテストページで確認します。MV2／MV3 のマニフェスト検査、トップレベルの対応ページへの内容スクリプト、一部のバックグラウンド処理、静的 declarativeNetRequest は実装されていますが、各ストアの全拡張が動くわけではありません。

ストアからの導入では、パッケージの署名と識別子を検証します。内容スクリプトには独立した JavaScript 環境があり、DOM はページと共有します。バックグラウンド処理は文書単位で、タブをまたぐ常駐サービスではありません。遮断できる webRequest は一部の取得経路に限られ、ページ内 fetch／XHR や CSS 背景をすべて扱うわけではありません。tabs、alarms、privacy、DNS、Port、ストレージ区分には API が存在しても実処理が一部または未接続の箇所があります。ポップアップ UI と自動更新も未対応です。

自作拡張は `hayate --inspect-extension ./my-extension` で宣言を確認し、`hayate --run-extension ./my-extension` で分離環境のバックグラウンド起動を試せます。出所の不明なパッケージは実行しないでください。`hayate --list-extensions` は JSON を出力し、`--enable-extension`・`--disable-extension`・`--remove-extension` は `<chrome|firefox> <id>` を取ります。

## サイトアプリ

対応する Web アプリマニフェストを読み、**サイトアプリを管理**に登録して起動できます。サイトをまとめる機能として使ってください。Service Worker の登録は未対応なので、登録してもオフライン対応・バックグラウンド同期・プッシュが有効になるわけではありません。

## AI サイドバー

設定で **AI サイドバー**を表示し、ツールバーから接続先を選びます。Ollama／LM Studio や OpenAI 互換サービスは、接続するつもりのある信頼できるエンドポイントを指定します。リモート API にはそのサービスのキーを設定し、一覧がないときはモデル ID を手入力します。CLI 接続は設定した実行ファイルを起動します。ChatGPT の **ChatGPT で続行**は外部ブラウザーで認証します。OpenAI API キーの接続とは別です。

送信前に、入力した指示や添付するページ内容を確認してください。それらは選択した接続先や CLI に渡り得ます。localhost 指定でも、その接続先が内部で外部へ送る構成はあり得ます。認証情報はページ処理から分離され、Windows は DPAPI、Linux はユーザー専用の設定を使います。プライベートウィンドウではサイドバーを起動しません。サービス名が選べても、利用可否・料金・モデルへのアクセスまでは保証しません。

実装: [拡張基盤](../src/extensions)、[拡張 API](../src/js/runtime/extensions_api.rs)、[登録台帳](../src/browser/apps.rs)、[AI 画面](../src/desktop/agent_ui.rs)、[API 通信](../src/desktop/agent_client.rs)、[CLI](../src/desktop/agent_cli.rs)。

---

[English](../docs/integrations.md) · [目次](README.md)
