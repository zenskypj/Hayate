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

## Prompt suggestions and offline assistance

Select **候補** beside the composer to generate suggestions on your device from the draft or previous request. **次の候補** shows more. Choosing a suggestion replaces the draft. Review and edit it before sending.

Choose **簡易アシスト（端末内）** in Settings to use the Japanese phrase and topic library without connecting a model. Try **タブが多すぎて困ってる** for advice on managing tabs, then **もっと詳しく** for an example or **別の案は？** for another approach. Start a message with **要約：** and paste text to extract up to three sentences locally. The limit is 4,000 characters including the instruction.

Combine up to six commands, for example **文字を大きくしてからページの一番下へ**. Put actions requiring confirmation or navigation last. Earlier actions remain in effect if a later one fails. Approving a web search sends the query to the search engine.

Ask **本文の期限は？** after a local summary to see a matching sentence from the pasted text. **タブバーの位置を変える方法は？** retrieves instructions from the bundled guide. Check that the excerpt addresses your question.

To draft a message, try **田中さんに「資料の確認」の依頼メールを書いて**, followed by **期限は金曜日** or **もっと短く**. Offline assistance only drafts text. Start a new conversation to reset this context.

If the assistant offers numbered examples, reply **1番** to place the first one in the composer. Review it before sending. **重複したタブを閉じて** previews a cleanup based on identical web URLs. Current and pinned tabs are protected. Check for unsaved edits before approving.

### Refine a set of tabs

Try **右側で「資料」を含むタブを見せて**, then **その中で固定タブを除いて** to exclude pinned tabs. **その中の2件目を表示して** selects the second search result. **その結果をブックマークして** and **その結果を「調べもの」グループにまとめて** require review and apply only to the displayed results, up to 30 tabs.

### Follow up on a calculation or plan

Ask **90分で英語と数学と読書の予定を組んで**, then **数学を優先して** or **休憩は5分にして** to adjust the allocation. The plan stays in the conversation. It creates no calendar events or notifications. Try **来週の金曜は何日？** followed by **その日から3日後は？** for dates, or **（120＋30）×4は？** followed by **それを3で割って** for arithmetic. After summarizing pasted text, **本文のキーワードは？** shows candidate keywords and counts.
