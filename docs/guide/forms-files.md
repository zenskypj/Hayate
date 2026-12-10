# Forms and files

[日本語](../../docs-ja/guide/forms-files.md) · [User guide](README.md)

## Submit a form once and check the confirmation

1. Check that you are on the correct site before filling in anything private. Use a public, low-stakes form to learn how Hayate behaves before moving to an application or payment.
2. Fill in the required fields. For an attachment, select the intended file and check the displayed name before submitting. Hayate allows up to **8 MiB per file**, **16 MiB total in a tab**, and **64 files per selection**; the site can impose a smaller limit. Hayate doesn't disclose the local path, but the site receives the filename and contents when the file is sent.
3. Click Submit once. Look for the confirmation screen, receipt, or the site's submission history. If a confirmation never appears, check with the site's own status page before retrying. Don't reload or resubmit just because it seems slow; the server might already have received it.

If the form won't let you continue, first check required fields, accepted file types and limits. Then switch to a browser the site supports, if needed. Keep anything you still need to enter somewhere safe before leaving the page.

## Find a downloaded file

1. Choose a name and folder in **Save file** (ファイルを保存). If it isn't clear what the file is or why it was offered, choose **Cancel** (キャンセル).
2. Press **Ctrl+J** or open **Downloads** (ダウンロード) to check. **Saving…** (保存中…) means the file is still transferring; **Saved** (保存しました) means it finished. Choose **Stop** (中止) to cancel a transfer. The maximum size is 1 GiB.
3. Open the folder in your system's file manager and only open the file if you expected it. If the download failed, check space and folder access before starting again. A file you explicitly save in a private window remains on disk after closing that window.

## Decide whether you need HTML, a PDF, or the original file

| You need… | Use… | Check before sharing |
| --- | --- | --- |
| The HTML received from the site | **Ctrl+S** | Images, fonts, and later changes made by a script aren't necessarily saved with the HTML. This is not an offline copy of the whole page. |
| A PDF of the page as displayed | **Ctrl+P** | Hayate exports to A4; it doesn't open a printer picker or apply print-CSS pagination. Open the result and verify the visible content and page breaks first. |
| To read an existing PDF | Open the PDF link | Hayate's viewer shows page images, so don't expect text search or selection. Save and open it in a dedicated reader if you need to search, fill forms, or open a password-protected PDF. |
