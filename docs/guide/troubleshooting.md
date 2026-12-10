# Troubleshooting and feedback

[日本語](../../docs-ja/guide/troubleshooting.md) · [User guide](README.md)

## Narrow down the problem before changing settings

1. Write down the version from the download or release you installed, the OS, and the package type. Save any work you still have on-screen before restarting.
2. Try one simple public HTTPS page. If nothing loads or every tab is blank, follow the startup checks below. If one page fails, try it in your fallback browser. A site can fail in both browsers for reasons unrelated to Hayate, such as an outage.
3. For a non-sensitive page, compare a fresh private window and a normal window. Don't expect either to inherit the other's login. If only the normal window fails, try disabling one extension at a time or refreshing the cache. If authentication itself is broken, test the site's supported browser before clearing cookies or resetting your profile.
4. Change only one thing between attempts. Write down which step changed the result. Don't work around certificate warnings or process-isolation checks to make a test pass.

## Start with the lowest-risk check

| What happened | Check first |
| --- | --- |
| AppImage doesn't open | Check checksum, x86-64 architecture, and the file's execution permission. If the error mentions FUSE, the same verified AppImage supports `--appimage-extract-and-run`. If the worker can't start because Landlock is unavailable, use a supported environment. |
| Windows app opens blank, or won't open | Check that you launched the installed copy from the Start menu, rather than a separately copied EXE. Don't weaken computer security settings. Note the exact error; the [startup and package notes](../troubleshooting.md) have further checks. |
| Just one site's layout or button is broken | Compare the same public page and window size elsewhere. Check browser zoom; then try with extensions off. Use the site's recommended browser if the work is urgent. |
| An attachment never saves or a PDF won't search | Check **Downloads** (ダウンロード) for completion. The built-in PDF viewer doesn't search text; use an external reader. See [Forms and files](forms-files.md). |
| Can't sign into a site or connect the AI sidebar | Treat these as separate problems. Check the site URL and account first. For AI, use the [provider and model checks](ai-sidebar.md) without changing your normal site cookies. |

## Send a report someone else can check

Use [GitHub Issues](https://github.com/zenskypj/Hayate/issues) for a public report after checking for an existing issue. Include Hayate version, OS and package type, the shortest safe steps, what you expected, what happened, whether a private window or another browser behaved differently, and the exact message if any. If you can show the same behavior using a simple public or test page, prefer that to a real account.

Crop or cover names, forms, account details, personal paths, invitation links and full addresses with query strings before sharing a screenshot. Never include passwords, keys or session cookies. If you can't report the problem without exposing private data, describe the symptom and conditions without the attachments. A compatibility report doesn't require printing your entire activity history.
