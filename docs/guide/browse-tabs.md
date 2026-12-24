# Find and read pages

[日本語](../../docs-ja/guide/browse-tabs.md) · [User guide](README.md)

## Customize a new tab

Press **Ctrl+T** and choose **Customize** (カスタマイズ) at the top right. The automatic wallpaper follows your theme. Preview the [light coast](../assets/home-day.png) and [dark lake with example shortcuts](../assets/home-night.png).

- Choose a solid color, gradient or illustration under **Wallpaper** (壁紙), then **Save** (保存). To enter a color such as `#c2e6da`, select 好きな色 first.
- Selecting a PNG, JPEG or WebP file up to 8 MB overrides the preset when you save. Hayate stores a resized copy in your profile. Saving a different wallpaper removes that copy.
- Sites with at least two visits qualify for up to six shortcuts, ranked by visits. Each opens the site’s root page. Clear よく開くサイトを表示 and save to hide shortcuts while keeping your history. Private windows omit shortcuts.

Press **Ctrl+L** and type `@` to choose history, bookmarks or open tabs. For example, type `@history Kyoto` and press **Enter** to filter history for “Kyoto”.

## Search the web or go straight to a page

1. Click the address bar. If you know the address, enter the full URL starting with `https://` and press **Enter**. If you only know the topic, type words instead. Those words are sent to the search provider you selected.
2. To switch providers, open **Settings** (設定) and find **Default search engine** (既定の検索エンジン). Choose a preset, save, and try a harmless search. Check the results page's address to confirm where the search was sent.
3. Switch to a custom engine only if you know and trust its search URL. In the URL for its results page, put one `%s` in place of the search term, for example `https://example.com/search?q=%s`. The example is a format, not a working provider. A blank custom setting returns to DuckDuckGo.

A suggestion can come from your bookmarks or history. It isn't proof that a site is official. If you know the official address for an account, use that rather than a similarly titled result.

## Compare two pages without losing your place

1. Open a second page with **Ctrl+T**, or hold **Ctrl** while clicking a link to open it in the background. Add **Shift** to select the new tab. Middle-clicking the link also opens it in the background.
2. Press **Ctrl+Shift+A** (**Tab management** / タブの管理 → **Search tabs** / タブを検索) when you can remember a page but not its position. Right-click a tab for **Duplicate tab** (タブを複製). Don't count on duplication to copy an unfinished form.
3. Press **Ctrl+W** to close a tab. If you closed the wrong one, press **Ctrl+Shift+T** (**Open closed tab** / 閉じたタブを開き直す). Check the page reopened before typing again; unsent work may be lost. See [session restore](bookmarks-history.md) for how restarting differs from reopening a tab.

## Read comfortably

- **Ctrl+F** finds text on this page, not the web. Press **Enter** or **F3** for the next match and **Shift+F3** for the previous one. An opened PDF is a separate viewer; see [Forms and files](forms-files.md) if search finds nothing there.
- **Ctrl++** and **Ctrl+-** change page zoom (50%–300%). **Ctrl+0** restores the default, which need not be 100%. The site can remember its zoom, so compare settings before deciding that text is broken.
- Choose **Tab bar position** (タブバーの位置) under **Tabs and bookmarks** (タブとブックマーク) to put tabs above the page or on either side. Theme and standard/classic style are separate settings; they don't change website compatibility.

## Play Hayate Flight offline

On desktop, choose **Settings → Games → Play** or enter `hayate:flight` in the address bar. If the game appears after a connection failure, choose **Retry** when you're back online to open the original page.

Hold Space or press and hold the sky to climb. Release to descend. Avoid storm clouds and the top and bottom edges. Each golden ring earns 50 extra points. Press **P** or switch tabs to pause. Press Space or click the sky to resume or to try again after a flight ends.

Hayate saves your best score locally. In a private window, the score lasts only while the game page stays open.
