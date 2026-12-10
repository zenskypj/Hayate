# Passwords and import

[日本語](../../docs-ja/guide/passwords.md) · [User guide](README.md)

## Open the vault and try it with one account

1. In a normal window, click **Password manager** (パスワードマネージャー) in the toolbar. On first use, **Set master password** (マスターパスワードを設定) asks for at least 12 characters. Use a unique password you can recover securely; device authentication doesn't replace the master password for recovery.
2. Choose **Add new** (新規追加) to enter a site address, optional display name and login ID, and password. Or, if the toolbar offers to save a login you entered, check whether you want **Save as new** (新規として保存) or **Update selected entry** (選んだ項目を更新). Don't update another account at the same site by mistake.
3. At the correct site, choose the matching account, then use the offered fill action such as **Fill ID and password** (ID とパスワードを入力). If the destination changed, select the correct field and try again. Check the values before submitting. **Close and lock** (閉じてロック) when done.

## Bring over a supported export

1. Export only accounts you own or are authorized to handle. Hayate accepts common browser **CSV/TSV** exports plus **Bitwarden JSON**, **1Password 1PUX**, and **KeePass 2 XML** in supported forms. It won't read arbitrary encrypted profile databases. An export may contain plaintext passwords: choose a private local folder, not a cloud drive, shared directory, or chat.
2. In **Password manager → Import** (パスワードマネージャー → インポート), choose **Pick a file** (ファイルを選ぶ). Use the file option rather than putting secrets on a clipboard with history or sync.
3. In **Review logins to import** (取り込むログインを確認), check counts for new entries, exact duplicates, conflicting passwords, and unsupported/incomplete entries. Existing items are not overwritten. Leave **Add differing passwords as separate entries** (異なるパスワードも別の項目として追加) off unless you really need both.
4. Choose **Encrypt and import** (暗号化して取り込む). Open the manager again to check a few entries and test one low-stakes sign-in at its correct address. Keep the original manager usable until you've verified access, then remove temporary export copies you no longer need. Importing doesn't change a password at the site.

This is a local vault, not a browser account sync service. Private windows don't use it. When an account is missing, check the site address and the skipped/conflict counts before importing the whole file again.
