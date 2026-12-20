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

Download the [APK](https://github.com/zenskypj/Hayate/releases/download/v0.4.2/HayateBrowser-0.4.2-mobile.1-Android-debug.apk) and compare its digest with the [Android SHA-256 file](https://github.com/zenskypj/Hayate/releases/download/v0.4.2/SHA256SUMS-Android.txt). This APK is signed with a debug key. Open the file to launch the Android installer. It cannot update an existing copy signed with a different key. This build has not been tested on a physical device. Pages run in the app process. Avoid sensitive accounts and confidential data.

Enter a URL or search term in the bottom address bar. Swipe along the bottom toolbar to switch tabs. Long-press a link to share it or open it in a new tab. The menu item **ページ内検索** finds text on the page. See the [Android notes in Japanese](../android/README.md) for limitations.

## Verify and start on Windows or Linux

1. Open the [GitHub release](https://github.com/zenskypj/Hayate/releases/tag/v0.4.2) and download the matching file from **Assets**, along with `SHA256SUMS`. Confirm the filename and version. Do not disable a platform protection just to run an unsigned file.
2. On Linux, run `sha256sum /path/to/download`. On Windows, run `Get-FileHash .\HayateBrowser-0.4.2-Windows-x64.exe -Algorithm SHA256` in PowerShell. Compare the complete digest with the line for that **exact** filename, not with another platform's line. This checks the bytes against the GitHub manifest; it does not add Windows code signing.
3. On Linux, make the AppImage executable with `chmod u+x HayateBrowser-0.4.2-x86_64.AppImage` and launch it. If FUSE is unavailable, try the same file with `--appimage-extract-and-run`. For the deb, run `sudo apt install ./hayate-browser_0.4.2_amd64.deb`. On Windows, use the installer and launch from the Start menu. Keep the executable and its runtime files together.
4. On first launch, choose **Use device language**, **日本語** or **English**. The device option uses Japanese on Japanese devices and English otherwise. To change it later, open **Settings → Language and region → Interface language**. Restart Hayate to update all open windows. You can set the language reported to websites separately.
5. After setup, start Hayate without a URL to reopen an eligible saved session or show `hayate:home`. Type a full HTTPS URL to visit a specific page. Open `hayate:settings` with Ctrl+, and check your theme, search provider and zoom before testing a site.

The browser is experimental. Keep a second browser available for forms or services you must complete. For a blank first page, check [startup troubleshooting](troubleshooting.md) rather than trying to run without the page worker.

---

[日本語](../docs-ja/getting-started.md) · [Documentation index](README.md)
