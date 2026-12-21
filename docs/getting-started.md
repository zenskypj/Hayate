# Getting started

## Pick the right build

| Build | Intended use | Important difference |
| --- | --- | --- |
| Linux x86-64 AppImage | Try the Rust desktop browser without installing a Debian package | The desktop page worker needs Linux with Landlock enabled. Some features use host helpers. |
| Debian 13 / Ubuntu 24.04 amd64 deb | Install the Rust desktop browser through the package manager | The package uses system libraries and has optional feature dependencies. |
| Windows x64 installer | Install the Rust desktop browser and its companion runtime | This release is not code signed. The AppContainer worker and installed helper files are part of the program. |
| Python prototype | Work on static rendering and basic navigation | No JavaScript, modern layout such as Flexbox/Grid, or desktop Rust worker isolation. |
| Android 8.0+ | APK with the Hayate engine | Supports arm64-v8a and x86_64. Japanese interface. |

## Try the Android debug build

Verify the [APK](https://github.com/zenskypj/Hayate/releases/download/v0.4.4/HayateBrowser-0.4.4-mobile.1-Android-debug.apk) against its [SHA-256](https://github.com/zenskypj/Hayate/releases/download/v0.4.4/SHA256SUMS-Android-mobile.1.txt), then open it to install. Avoid sensitive data in this debug build.

Choose Hayate or WebView in the menu. The choice persists across tabs and restarts even when tab restoration is off. In WebView, tap the dimmed Extensions item to see why it is unavailable. Switching reloads the page and discards unsent form input. Cookies are separate. Extensions run only in the Hayate engine.

**Set as default**　Open ⋮ → 設定 (Settings) → 標準ブラウザに設定 (Set as default browser) and select Hayate. On Android 8–9, choose Hayate under Browser app in system settings.

**Choose where links open.** When Hayate finds a matching app, tap アプリで開く to launch it. Tap ウェブで開く or dismiss the prompt to continue in Hayate. If an app-only link has no web fallback, dismissing it keeps you on the current page.

**Customize browsing.** In ⋮ → 設定, choose a search engine, select a light, dark or system theme, or hide the tab strip. Use ⋮ → テキスト表示 to adjust reading size.

Swipe along the bottom bar to switch tabs. [Android notes in Japanese](https://github.com/zenskypj/Hayate/tree/android-0.4.4-mobile.1/android)

## Verify and start on Windows or Linux

Linux media playback requires FFmpeg and bubblewrap.

1. Open the [GitHub release](https://github.com/zenskypj/Hayate/releases/tag/v0.4.4) and download the matching file from **Assets**, along with `SHA256SUMS`. Confirm the filename and version. Do not disable a platform protection just to run an unsigned file.
2. On Linux, run `sha256sum /path/to/download`. On Windows, run `Get-FileHash .\HayateBrowser-0.4.4-Windows-x64.exe -Algorithm SHA256` in PowerShell. Compare the complete digest with the line for that **exact** filename, not with another platform's line. This checks the bytes against the GitHub manifest; it does not add Windows code signing.
3. On Linux, make the AppImage executable with `chmod u+x HayateBrowser-0.4.4-x86_64.AppImage` and launch it. If FUSE is unavailable, try the same file with `--appimage-extract-and-run`. For the deb, run `sudo apt install ./hayate-browser_0.4.4_amd64.deb`. On Windows, use the installer and launch from the Start menu. Keep the executable and its runtime files together.
4. On first launch, choose **Use device language**, **日本語** or **English**. The device option uses Japanese on Japanese devices and English otherwise. To change it later, open **Settings → Language and region → Interface language**. Restart Hayate to update all open windows. You can set the language reported to websites separately.
5. After setup, start Hayate without a URL to reopen an eligible saved session or show `hayate:home`. Type a full HTTPS URL to visit a specific page. Open `hayate:settings` with Ctrl+, and check your theme, search provider and zoom before testing a site.

The browser is experimental. Keep a second browser available for forms or services you must complete. For a blank first page, check [startup troubleshooting](troubleshooting.md) rather than trying to run without the page worker.

---

[日本語](../docs-ja/getting-started.md) · [Documentation index](README.md)
