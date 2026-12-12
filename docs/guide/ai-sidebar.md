# AI sidebar

[日本語](../../docs-ja/guide/ai-sidebar.md) · [User guide](README.md)

## Send a simple message first

1. In a normal window, enable **AI sidebar** (AI サイドバー) in **Settings** (設定), then click its toolbar button. It isn't available in private windows.
2. Select a provider. In **Connection settings** (接続設定), enter the trusted endpoint, API key, or executable as required by that provider. An endpoint is the service address that will receive your requests. Use a local CLI only if you know the executable and its configuration. **Continue with ChatGPT** (ChatGPT で続行) opens an external browser for sign-in; that is not the API-key flow. Check the account before authorizing.
3. Choose **Save connection settings** (接続設定を保存), then try **Refresh models** (モデル更新). If your service doesn't offer a model list, enter the model identifier it documents in **Enter model ID manually** (モデル ID を手入力（任意）).
4. Uncheck both **Share the target page's text, elements and images** (対象ページの本文・要素・画像を共有) and **Allow AI to operate the browser** (AI にブラウザ操作を許可). Send a short message without private data. A response confirms that path works, not that the provider is private, free, or allowed to see another page.

## Stop a reply in progress

A spinner appears where the reply will go. If your provider streams text, Hayate displays each part as it arrives and formats Markdown headings, lists and code. For a single response, the spinner stays until the answer arrives.

Click **■ Stop response** (応答を停止) in place of Send to ask another question immediately. The partial answer stays visible and is excluded from the conversation history sent with your next question. Stopping cannot recall sent data or undo completed actions.

## Share deliberately, not by habit

Your message goes to the provider or CLI you chose. If you turn on page sharing, check which tab is the target and what could be in the text, fields, or images, including names or account data. A service on your computer can still forward data to a remote backend. For a quick question about a sensitive page, keep sharing off and describe just the part the provider needs, with personal details removed.

Browser operation is a separate switch. Review the target and exact change before using **Run** (実行); choose **Cancel** (取り消し) if it's wrong, surprising, or involves something you didn't mean to send.

If the sidebar shows no models or can't sign in, recheck the provider selection, endpoint, credential type, and model ID. Use **Sign out** (サインアウト) where offered if you signed into the wrong account. Never paste keys, tokens, or authorization URLs into a help ticket or prompt.

## Sending and line breaks

Press **Enter** to send or **Shift+Enter** for a new line. To send with **Ctrl+Enter** and insert a line break with **Enter**, change **アシストの送信キー** in Settings. The same preference applies to offline commands.

## Read a translation in the page

Leave the composer empty, choose **翻訳…**, select a language and choose **ページ内で読む**. Review the site and provider before sharing. The browser sends up to 24,000 characters per request for page translation, prioritizing visible paragraphs. It skips form fields, code, embedded frames and text marked against translation. **サイドバーで翻訳** keeps translations in the sidebar.

Stopping leaves completed translations in place. Repeat **ページ内で読む** to send remaining or newly loaded text. Use **原文に戻す** on the toolbar to restore the original display before switching languages. Changes affect layout in the tab. Page scripts still see the original text. Invalid replies and text that changed during translation are skipped.
