# Install and update Hayate

[日本語](../../docs-ja/guide/install-update.md) · [User guide](README.md)

Get the desktop build from [Hayate Releases](https://github.com/zenskypj/Hayate/releases). Open the release you intend to install, read its notices, and expand **Assets**. **Source code (zip)** is not an installer. Do not infer support for other operating systems or processors from the names of the files.

| Your computer | Look for | How to start |
| --- | --- | --- |
| Linux on an x86-64 PC | `*-x86_64.AppImage` | In file properties, allow executing the file if your file manager offers that option. Then open it. Terminal alternative: `chmod u+x ./name.AppImage`, then `./name.AppImage`, using the actual filename. |
| Debian or Ubuntu on an amd64 PC | `*_amd64.deb` | Open the file with your system software installer if available. Terminal alternative: `sudo apt install ./name.deb`, with the actual filename. |
| Windows on an x64 PC | `*-Windows-x64.exe` | Run the verified installer and open Hayate from the Start menu. Keep the installed files together; running only a copied `hayate.exe` can leave out required helpers. |

Linux desktop browsing needs a kernel/environment with working Landlock isolation. The AppImage also normally uses FUSE. If the app will not start, see [troubleshooting](troubleshooting.md) rather than trying to remove protections. An Android shell or Python prototype in the repository is not this desktop application.

## Check the download before opening it

1. Save **SHA256SUMS** from the **same** release as the installer. It lists a long checksum alongside each filename.
2. Open a terminal in your Downloads folder. On Windows PowerShell, run `Get-FileHash -Algorithm SHA256 ".\actual-installer.exe"`. On Linux, run `sha256sum "./actual-filename"`. Substitute the filename that you downloaded.
3. Compare **every character** with the checksum for that filename. Letter case does not matter. A different value means you should not run the file. Check that you picked the right line, then download again from the release if needed.

A match checks that the file matches the published list. It does not turn an unsigned Windows installer into a signed app. If your computer or organization will not allow the installer, don't disable that protection.

## First launch and updates

1. In a normal window, use **Settings** (設定) via the menu (Alt+F) or press **Ctrl+,**. Pick a search provider and a readable default zoom.
2. Open a known public HTTPS page in a new tab. Try opening a link, going Back, and finding a word with **Ctrl+F**. You can test ordinary browsing without setting up passwords, extensions, or AI.
3. To update, check Releases for the next version of **the same package type and architecture**. Read the new notices, verify the new download, and close Hayate first. For AppImage, keep the new file and check that shortcuts open it rather than an older copy. For deb or Windows, use the new package or installer normally.
4. After updating, launch again and try a known page plus a saved bookmark. If something is missing, check you didn't open a private window or an old copy. Don't reset your profile as a first step, and don't expect downgrading to undo changes to saved data.
