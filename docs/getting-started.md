# Getting started

## Pick the right build

| Build | Intended use | Important difference |
| --- | --- | --- |
| Linux x86-64 AppImage | Try the Rust desktop browser without installing a Debian package | The desktop page worker needs Linux with Landlock enabled. Some features use host helpers. |
| Debian 13 / Ubuntu 24.04 amd64 deb | Install the Rust desktop browser through the package manager | The package uses system libraries and has optional feature dependencies. |
| Windows x64 installer | Install the Rust desktop browser and its companion runtime | This release is not code signed. The AppContainer worker and installed helper files are part of the program. |
| Python prototype | Work on static rendering and basic navigation | No JavaScript, modern layout such as Flexbox/Grid, or desktop Rust worker isolation. |
| Android project | Develop the mobile UI shell and WebView integration | Not the Rust engine. Do not assume desktop extension, privacy or media behavior; consult [Android development notes](../android/README.md). |

## Verify and start

1. Open the [GitHub release](https://github.com/zenskypj/Hayate/releases/tag/v0.4.2) and download the matching file from **Assets**, along with `SHA256SUMS`. Confirm the filename and version. Do not disable a platform protection just to run an unsigned file.
2. On Linux, run `sha256sum /path/to/download`. On Windows, run `Get-FileHash .\HayateBrowser-0.4.2-Windows-x64.exe -Algorithm SHA256` in PowerShell. Compare the complete digest with the line for that **exact** filename, not with another platform's line. This checks the bytes against the GitHub manifest; it does not add Windows code signing.
3. On Linux, make the AppImage executable with `chmod u+x HayateBrowser-0.4.2-x86_64.AppImage` and launch it. If FUSE is unavailable, try the same file with `--appimage-extract-and-run`. For the deb, run `sudo apt install ./hayate-browser_0.4.2_amd64.deb`. On Windows, use the installer and launch from the Start menu. Keep the executable and its runtime files together.
4. On first launch, choose **Use device language**, **日本語** or **English**. The device option uses Japanese on Japanese devices and English otherwise. To change it later, open **Settings → Language and region → Interface language**. Restart Hayate to update all open windows. You can set the language reported to websites separately.
5. After setup, start Hayate without a URL to reopen an eligible saved session or show `hayate:home`. Type a full HTTPS URL to visit a specific page. Open `hayate:settings` with Ctrl+, and check your theme, search provider and zoom before testing a site.

The browser is experimental. Keep a second browser available for forms or services you must complete. For a blank first page, check [startup troubleshooting](troubleshooting.md) rather than trying to run without the page worker.

---

[日本語](../docs-ja/getting-started.md) · [Documentation index](README.md)
