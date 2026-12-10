package jp.kaze.browser.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.concurrent.atomic.AtomicLong

data class Tab(
    val id: Long,
    val url: String = "",
    val title: String = "",
    val favicon: Bitmap? = null,
    val progress: Float = 0f,
    val loading: Boolean = false,
    val canGoBack: Boolean = false,
    val canGoForward: Boolean = false,
) {
    val displayTitle: String
        get() = title.ifBlank {
            when {
                url.isBlank() -> "新しいタブ"
                else -> url.substringAfter("://").substringBefore("/")
            }
        }
}

class BrowserState(private val context: Context) {

    private val nextId = AtomicLong(1)
    val tabs = mutableStateListOf(Tab(id = nextId.getAndIncrement()))
    val webViews = HashMap<Long, WebView>()

    var selectedId: Long by mutableStateOf(tabs.first().id)
        private set
    var menuOpen: Boolean by mutableStateOf(false)
    var addressFocused: Boolean by mutableStateOf(false)
    var settingsOpen: Boolean by mutableStateOf(false)

    val current: Tab
        get() = tabs.firstOrNull { it.id == selectedId } ?: tabs.first()

    fun newTab(url: String? = null): Tab {
        val tab = Tab(id = nextId.getAndIncrement())
        tabs.add(tab)
        selectedId = tab.id
        if (url != null) {
            load(url)
        }
        return tab
    }

    fun select(id: Long) {
        selectedId = id
        addressFocused = false
    }

    fun close(id: Long) {
        val index = tabs.indexOfFirst { it.id == id }
        if (index < 0) return
        webViews.remove(id)?.let { view ->
            (view.parent as? ViewGroup)?.removeView(view)
            view.destroy()
        }
        tabs.removeAt(index)
        if (tabs.isEmpty()) {
            val tab = Tab(id = nextId.getAndIncrement())
            tabs.add(tab)
            selectedId = tab.id
        } else if (selectedId == id) {
            selectedId = tabs[minOf(index, tabs.lastIndex)].id
        }
    }

    fun load(input: String) {
        val url = normalize(input)
        if (url.isBlank()) return
        val view = viewFor(current)
        view.loadUrl(url)
        update(current.id) { it.copy(url = url) }
    }

    fun reload() {
        val view = webViews[current.id] ?: return
        if (current.loading) view.stopLoading() else view.reload()
    }

    fun goBack() {
        webViews[current.id]?.let { if (it.canGoBack()) it.goBack() }
    }

    fun goForward() {
        webViews[current.id]?.let { if (it.canGoForward()) it.goForward() }
    }

    fun home() {
        update(current.id) { it.copy(url = "", title = "", favicon = null, loading = false, progress = 0f) }
        webViews[current.id]?.loadUrl("about:blank")
        addressFocused = false
    }

    fun destroy() {
        webViews.values.forEach { view ->
            (view.parent as? ViewGroup)?.removeView(view)
            view.destroy()
        }
        webViews.clear()
    }

    @SuppressLint("SetJavaScriptEnabled")
    fun viewFor(tab: Tab): WebView = webViews.getOrPut(tab.id) {
        WebView(context).apply {
            layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                mediaPlaybackRequiresUserGesture = false
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                allowFileAccess = false
                allowContentAccess = false
                javaScriptCanOpenWindowsAutomatically = false
                setSupportMultipleWindows(false)
                userAgentString = "$userAgentString HayateMobile/0.1.7"
                builtInZoomControls = true
                displayZoomControls = false
                loadWithOverviewMode = true
                useWideViewPort = true
            }
            CookieManager.getInstance().setAcceptThirdPartyCookies(this, false)
            webViewClient = object : WebViewClient() {
                override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
                    update(tab.id) { it.copy(url = url ?: it.url, loading = true, progress = 0f, favicon = favicon) }
                }

                override fun onPageFinished(view: WebView, url: String?) {
                    update(tab.id) {
                        it.copy(
                            url = url ?: it.url,
                            loading = false,
                            progress = 1f,
                            canGoBack = view.canGoBack(),
                            canGoForward = view.canGoForward(),
                        )
                    }
                }
            }
            webChromeClient = object : WebChromeClient() {
                override fun onReceivedTitle(view: WebView, title: String?) {
                    update(tab.id) { it.copy(title = title.orEmpty()) }
                }

                override fun onReceivedIcon(view: WebView, icon: Bitmap?) {
                    update(tab.id) { it.copy(favicon = icon) }
                }

                override fun onProgressChanged(view: WebView, newProgress: Int) {
                    update(tab.id) {
                        it.copy(
                            progress = newProgress / 100f,
                            loading = newProgress < 100,
                            canGoBack = view.canGoBack(),
                            canGoForward = view.canGoForward(),
                        )
                    }
                }
            }
        }
    }

    private fun update(id: Long, change: (Tab) -> Tab) {
        val index = tabs.indexOfFirst { it.id == id }
        if (index >= 0) tabs[index] = change(tabs[index])
    }

    private fun normalize(input: String): String {
        val text = input.trim()
        if (text.isBlank()) return ""
        if (text.startsWith("about:")) return text
        val hasScheme = Regex("^[a-zA-Z][a-zA-Z0-9+.-]*://").containsMatchIn(text)
        if (hasScheme) return text
        val looksLikeHost = !text.contains(" ") && text.contains(".")
        return if (looksLikeHost) "https://$text" else "https://duckduckgo.com/?q=${java.net.URLEncoder.encode(text, "UTF-8")}"
    }
}