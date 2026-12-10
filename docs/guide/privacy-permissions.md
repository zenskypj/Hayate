# Privacy and permissions

[日本語](../../docs-ja/guide/privacy-permissions.md) · [User guide](README.md)

## Give a site only the permission it needs

1. Check the address before granting anything. Next to it, open the site-information panel and find **Site permissions** (サイトの権限). A secure connection indicates encryption in transit, not that the site's owner is trustworthy.
2. Read the available rows for **Notifications** (通知), **Location** (位置情報), **Camera** (カメラ), **Microphone** (マイク), and text clipboard access. Choose **Ask** (確認する), **Allow** (許可), or **Block** (ブロック). Leave **Ask** on if you only need the feature occasionally. **Unsupported** (未対応) means there isn't a permission you can simply switch on to fix it.
3. If a site was blocked but now needs to ask again, change its row to **Ask**, then retry the site's action. If a mic or camera is already running, use the capture stop button before changing permission. Decisions apply to the displayed origin (scheme, host, and port), not all related domains.

Hayate can show site notifications inside the browser; don't assume they will appear in the operating system's notification center. A browser permission also doesn't replace an OS permission.

## Choose the smallest cleanup that solves the problem

| Problem | Action | What it won't do |
| --- | --- | --- |
| One account needs signing out | Use the site's sign-out first. If you need to remove this site's cookies, choose **Delete cookies** (Cookie を削除) under **Site data** (サイトデータ) in the site-information panel. Reload after a successful deletion. | Deleting cookies doesn't clear all site storage or revoke a remote account's other sessions. |
| Pages are stale | **Ctrl+Shift+R** clears the HTTP cache and reloads. | It isn't a sign-out control. |
| Need to remove a category of data | **Ctrl+Shift+Delete** opens **Clear browsing data** (閲覧データを消去). Choose the category and period, then **Clear** (消去). | Clearing history isn't the same as deleting bookmarks. Neither this dialog nor resetting settings removes the password vault or downloaded files. |

The dialog offers **1 hour** (1 時間), **24 hours** (24 時間), and **all time** (すべて) for relevant categories; HTTP cache clearing is always all-time. **Web Storage** is data a site keeps locally; removing it can lose settings or drafts even if you keep its cookies. Read any partial-failure notice before assuming the data is gone.

## When an HTTP site fails to open

In **Settings → Secure connections and embedded content** (設定 → 安全な接続と埋め込み), **HTTPS-only mode** (HTTPS のみモード) asks Hayate to try an encrypted connection for eligible addresses. For sign-in, payment, or personal data, don't accept an HTTP fallback or ignore a certificate warning. Use the correct official HTTPS address instead.

## Try a fresh session without disturbing your normal one

Press **Ctrl+Shift+N** (**New private window** / 新しいプライベートウィンドウ). It doesn't use your normal login cookies, history, extensions, password vault, or AI sidebar. Tabs in the same private window can still share site data. Closing the window ends that window's temporary session, but explicitly saved files remain. Neither the site nor the network stops seeing your activity. Use it to test whether a problem also happens without your usual cookies and add-ons, not as an anonymity tool.
