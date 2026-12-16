# Everyday browsing

## Navigation, search and appearance

Type a full address to navigate or search text to send it to the selected engine. Bookmark and history suggestions are local candidates. In **設定 → 既定の検索エンジン**, choose a preset or use an HTTP(S) template such as `https://example.com/search?q=%s`. The query value must contain exactly one `%s`, and the browser URL-encodes the query. The address bar, home search and selected-text search share this setting. In **言語と端末情報**, reload after changing locale, time zone or the device hint. The hint does not turn the engine into another browser.

Theme (light/dark) and style (standard/classic) are separate. Change the tab strip to top, left or right and configure bookmark-bar visibility and density. Page zoom runs from 50% to 300%; the current site can have its own remembered zoom. Change the default in `hayate:settings`.

| Action | Shortcut or gesture |
| --- | --- |
| New / close tab | Ctrl+T / Ctrl+W |
| Search tabs / reopen closed tab | Ctrl+Shift+A / Ctrl+Shift+T |
| Move tab left/right | Ctrl+Shift+PageUp / PageDown |
| Open link in background | Middle click or Ctrl+click; add Shift to select the new tab |
| Find on page | Ctrl+F; Enter or F3 goes forward, Shift+F3 backward |
| Bookmark / bookmark all tabs | Ctrl+D / Ctrl+Shift+D |
| Bookmarks / history / downloads | Ctrl+Shift+O / Ctrl+H / Ctrl+J |
| Clear HTTP cache and reload | Ctrl+Shift+R or Ctrl+F5 |
| View HTML / save HTML / export A4 PDF | Ctrl+U / Ctrl+S / Ctrl+P |

Use the tab context menu to duplicate a tab or close other/right-side tabs. Edit bookmarks from their list; rearrange items on the bookmarks bar. History holds the 500 most recent URLs, not a record of every click. A closed tab and an on-disk session restore do not restore arbitrary page state.

## Sessions, forms and files

- Without an explicit address, a normal window can restore its saved tabs, selected tab, zoom and scroll positions. POST results reopen as fresh tabs; the browser does not repeat the submission. An explicitly supplied address opens independently of session restore.
- The default tab limit is 64; selectable limits range from 12 to 256. Background suspension is off by default; when enabled, selected idle times begin at five minutes. Active work such as a form, sound, loading or a POST result can prevent suspension. Activation reloads eligible discarded pages, not their complete JavaScript state or navigation history.
- Forms support common controls, validation, and GET or several POST encodings. File selection permits 8 MiB per file, 16 MiB total per tab and at most 64 files per selection. A page receives a file name and content, not its actual local path. Inspect what you attach before submitting.
- Downloads normally ask where to save. The Downloads UI shows transfer progress and cancellation; the limit is 1 GiB. A download manually saved in a private window remains on disk.
- Ctrl+S saves the fetched HTML, not an offline archive of all resources. Ctrl+P writes a PDF of the displayed content; there is no printer picker or print-CSS pagination. Opening an existing PDF uses a separate raster viewer; it does not provide selectable or searchable PDF text.

## Video and audio

Hayate plays one media element at a time on Windows and x86-64 Linux. It downloads regular HTTP(S) files before playback and accepts up to 8 GiB per file. Files over 8 MiB use temporary disk storage that Hayate reuses when seeking. Data URLs and individual HLS segments have a separate 256 MiB limit. Unencrypted HLS supports live and on-demand playback.

Video decoding supports up to 60 frames per second, 8192 pixels on either axis and 16,777,216 pixels per frame. Hardware acceleration is enabled by default. You can change it in the video playback section of browser settings, then reload the page. Linux uses VA-API when the render device is accessible. Windows uses Media Foundation. Hayate falls back to software if hardware initialization fails.

Media Source Extensions support is experimental. A MediaSource accepts one video and one audio SourceBuffer. The page can hold up to 128 MiB of appended data. Playback can pause between batches. Time-range removal, timestamp adjustment, and adaptive switching are unsupported.

Encrypted Media Extensions support is experimental. On HTTPS and loopback origins, Hayate supports temporary Clear Key sessions for single-track, single-chunk CENC AES-CTR MP4 files supplied through MSE. It accepts keyids initialization data and holds the page-provided key in memory. Widevine, PlayReady, persistent licenses and key rotation are unsupported.

Implementation pointers: [settings](../src/browser/settings.rs), [tab menu](../src/desktop/tab_menu.rs), [session restore](../src/desktop/restore.rs), [form submission](../src/browser/submission.rs), and [downloads](../src/browser/download.rs).

---

[日本語](../docs-ja/browsing.md) · [Documentation index](README.md)
