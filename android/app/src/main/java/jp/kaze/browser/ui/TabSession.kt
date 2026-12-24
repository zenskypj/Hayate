package jp.kaze.browser.ui

import org.json.JSONArray

internal data class SavedTab(
    val title: String,
    val url: String,
    val scroll: Int = 0,
    val desktop: Boolean = false,
    val legacyWebMode: Boolean = false,
)

internal fun Tab.snapshot() = SavedTab(title, url, (scroll / zoom).toInt().coerceAtLeast(0), desktop)

internal fun Tab.restoreFrom(saved: SavedTab) {
    title = saved.title
    url = saved.url
    scroll = saved.scroll
    desktop = saved.desktop
}

// Keep one slot per tab so an unsupported URL cannot shift the selected index.
// Column 2 was the per-tab WebView preference in earlier releases.
internal fun encodeSession(tabs: List<SavedTab>): String {
    val rows = JSONArray()
    for (tab in tabs) {
        rows.put(if (safeWebLink(tab.url) == null) JSONArray().put("").put("")
            else JSONArray().put(tab.title).put(tab.url).put(tab.legacyWebMode).put(tab.scroll).put(tab.desktop))
    }
    return rows.toString()
}

internal fun decodeSession(raw: String): List<SavedTab> {
    val rows = runCatching { JSONArray(raw) }.getOrNull() ?: return emptyList()
    return List(rows.length()) { index ->
        val row = rows.optJSONArray(index)
        val url = safeWebLink(row?.optString(1))
        if (row == null || url == null) SavedTab("", "", legacyWebMode = row?.optBoolean(2) == true)
        else SavedTab(row.optString(0), url, row.optInt(3, 0).coerceAtLeast(0), row.optBoolean(4), row.optBoolean(2))
    }
}
