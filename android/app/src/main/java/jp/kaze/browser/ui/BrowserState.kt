package jp.kaze.browser.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import androidx.compose.runtime.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicLong

internal data class Entry(val title: String, val url: String)
internal class Tab(val id: Long, initialWebMode: Boolean = false) {
    var webMode by mutableStateOf(initialWebMode)
    val internalPage get() = url.startsWith("hayate:", true) || url.startsWith("kaze:", true)
    var compatibility by mutableStateOf(false)
    val useWeb get() = (webMode || compatibility) && !internalPage
    var web by mutableStateOf<SystemWeb?>(null)
    var recovery by mutableStateOf(false)
    var manifestName by mutableStateOf<String?>(null)
    var manifestStart by mutableStateOf<String?>(null)
    var webText by mutableStateOf("")
    var webHits by mutableIntStateOf(0)
    var webBack by mutableStateOf(false)
    var webForward by mutableStateOf(false)
    var webSave: WebSave? = null
    var url by mutableStateOf("")
    var title by mutableStateOf("")
    var frame by mutableStateOf<Frame?>(null)
    var loading by mutableStateOf(false)
    var error by mutableStateOf("")
    var field by mutableStateOf<JSONObject?>(null)
    var media by mutableStateOf<File?>(null)
    var download by mutableStateOf<String?>(null)
    var finding by mutableStateOf(false)
    var query by mutableStateOf("")
    var matchIndex by mutableIntStateOf(0)
    var matches by mutableStateOf<List<Int>>(emptyList())
    var scroll = 0
    var horizontalScroll = 0
    var rendering = false
    var pendingScroll: Float? = null
    var pendingScrollX: Float? = null
    var zoom by mutableFloatStateOf(1f)
    var desktop by mutableStateOf(false)
    var source by mutableStateOf<String?>(null)
    var reader by mutableStateOf(false)
    var width = 0
    var height = 0
    var revision = 0L
    var pending by mutableStateOf(false)
    var site by mutableStateOf<JSONObject?>(null)
    var lastTap = -5000L
    val back = mutableStateListOf<Pair<String, Int>>()
    val forward = mutableStateListOf<Pair<String, Int>>()
    val displayTitle get() = title.ifBlank { url.ifBlank { "新しいタブ" } }
}

internal class BrowserState(private val context: Context, val standalone: Boolean = false) {
    companion object {
        private val nextId = AtomicLong()
        private val started = java.util.concurrent.atomic.AtomicBoolean()
    }
    private val prefs = context.getSharedPreferences("browser", Context.MODE_PRIVATE)
    val access = SiteAccess(context)
    private var disposed = false
    private val engine = EnginePreference(
        if (prefs.contains("webMode")) prefs.getBoolean("webMode", false) else null
    ) { prefs.edit().putBoolean("webMode", it).apply() }
    private fun createTab() = Tab(nextId.incrementAndGet(), standalone || engine.web)
    val tabs = mutableStateListOf(createTab())
    var current by mutableStateOf(tabs.first())
        private set
    val selectedId get() = current.id
    var panel by mutableStateOf("")
    var protect by mutableStateOf(prefs.getBoolean("protect", true))
    @Volatile var filterWeb = protect
        private set
    var picker by mutableStateOf<WebPicker?>(null)
    var blocked by mutableIntStateOf(0)
    var busy by mutableStateOf(false)
    var extensions by mutableStateOf(JSONArray())
    var install by mutableStateOf<JSONObject?>(null)
    var restore by mutableStateOf(prefs.getBoolean("restore", false))
        private set
    var textSize by mutableIntStateOf(prefs.getInt("textSize", 18))
        private set
    var theme by mutableIntStateOf(prefs.getInt("theme", 1))
        private set
    var provider by mutableStateOf(prefs.getString("provider", "duckduckgo") ?: "duckduckgo")
        private set
    var showStrip by mutableStateOf(prefs.getBoolean("showStrip", true))
        private set

    var palette by mutableStateOf(Palette.entries.firstOrNull { it.name == prefs.getString("palette", null) } ?: Palette.Sky)
        private set

    fun choosePalette(value: Palette) {
        palette = value
        prefs.edit().putString("palette", value.name).apply()
    }

    fun chooseTheme(value: Int) {
        theme = value
        prefs.edit().putInt("theme", value).apply()
    }

    fun chooseProvider(value: String) {
        provider = value
        prefs.edit().putString("provider", value).apply()
    }

    fun toggleStrip(value: Boolean) {
        showStrip = value
        prefs.edit().putBoolean("showStrip", value).apply()
    }

    val history = read("history")
    val bookmarks = read("bookmarks")
    fun start(initialUrl: String?) {
        if (started.compareAndSet(false, true)) cleanTemporaryFiles(context.filesDir, context.cacheDir)
        if (restore && !standalone) {
            val saved = decodeSession(prefs.getString("session", null).orEmpty())
            if (saved.isNotEmpty()) {
                val selected = prefs.getInt("selected", 0).coerceIn(saved.indices)
                engine.migrate(saved[selected].legacyWebMode)
                tabs.clear()
                saved.forEach { entry ->
                    tabs.add(createTab().apply { restoreFrom(entry) })
                }
                current = tabs[selected]
            }
        }
        if (!initialUrl.isNullOrBlank()) {
            if (current.url.isNotBlank()) newTab()
            load(initialUrl)
        }
    }

    fun saveSession() {
        if (restore && !standalone && !disposed) {
            prefs.edit().putString("session", encodeSession(tabs.map { it.snapshot() }))
                .putInt("selected", tabs.indexOf(current)).apply()
        }
    }

    fun restoreTabs(enabled: Boolean) {
        restore = enabled
        prefs.edit().putBoolean("restore", enabled).apply()
        if (enabled) saveSession() else prefs.edit().remove("session").remove("selected").apply()
    }

    fun textSize(size: Int) {
        textSize = size.coerceIn(12, 32)
        prefs.edit().putInt("textSize", textSize).apply()
    }

    private fun read(key: String) = mutableStateListOf<Entry>().apply {
        val data = JSONArray(prefs.getString(key, "[]"))
        repeat(data.length()) {
            val row = data.getJSONArray(it)
            add(Entry(row.getString(0), row.getString(1)))
        }
    }

    private fun save(key: String, entries: List<Entry>) {
        val data = JSONArray()
        entries.forEach { data.put(JSONArray().put(it.title).put(it.url)) }
        prefs.edit().putString(key, data.toString()).apply()
    }

    fun removeEntry(entry: Entry, fromHistory: Boolean) {
        val list = if (fromHistory) history else bookmarks
        list.remove(entry)
        save(if (fromHistory) "history" else "bookmarks", list)
        if (fromHistory) closed.removeAll { it.url == entry.url }
    }

    fun bookmark() {
        if (!bookmarks.removeAll { it.url == current.url })
            bookmarks.add(0, Entry(current.displayTitle, current.url))
        save("bookmarks", bookmarks)
    }

    var link by mutableStateOf("")
    val closed = mutableStateListOf<SavedTab>()
    var bottomAddress by mutableStateOf(prefs.getBoolean("bottomAddress", true))
        private set

    fun setAddressPosition(bottom: Boolean) {
        bottomAddress = bottom
        prefs.edit().putBoolean("bottomAddress", bottom).apply()
    }

    var gestures by mutableStateOf(prefs.getBoolean("gestures", true))
        private set

    fun toggleGestures(enabled: Boolean) {
        gestures = enabled
        prefs.edit().putBoolean("gestures", enabled).apply()
    }

    fun adjacent(direction: Int) {
        tabs.getOrNull(tabs.indexOf(current) + direction)?.let(::activate)
    }

    fun reopen(index: Int = 0) {
        if (index in closed.indices) openSnapshot(closed.removeAt(index))
    }

    fun openSnapshot(saved: SavedTab) {
        val tab = createTab().apply { restoreFrom(saved) }
        tabs.add(tab)
        current = tab
    }

    fun copy(value: String) {
        context.getSystemService(android.content.ClipboardManager::class.java)
            ?.setPrimaryClip(android.content.ClipData.newPlainText("Hayate", value))
        if (android.os.Build.VERSION.SDK_INT < 33) toast("コピーしました")
    }

    private fun hitRequest(op: String, x: Float, y: Float, left: Float, top: Float) =
        request(op).put("x", x).put("y", y).put("hitViewport", true)
            .put("scrollX", left).put("scroll", top).put("zoom", current.zoom)
            .put("w", current.width).put("h", current.height).put("desktop", current.desktop)

    fun contextMenu(x: Float, y: Float, left: Float, top: Float) {
        val tab = current
        if (tab.loading) return
        val url = tab.url
        NativeEngine.request(tab.id, hitRequest("context", x, y, left, top)) { meta, _ ->
            if (disposed || tab != current || tab.url != url || tab.loading || panel.isNotEmpty()) return@request
            link = meta.opt("link") as? String ?: ""
            panel = if (link.isEmpty()) "ページ操作" else "リンク"
        }
    }

    fun share(value: String = current.url) {
        val intent = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, value)
        context.startActivity(Intent.createChooser(intent, "ページを共有"))
    }

    fun protection(enabled: Boolean) {
        protect = enabled
        filterWeb = enabled
        NativeEngine.request(0, request("preferences"))
        prefs.edit().putBoolean("protect", enabled).apply()
        if (current.web != null) current.web?.reload()
        else if (current.url.isNotEmpty()) load(current.url, false)
    }

    private fun request(op: String, value: String = "") = JSONObject()
        .put("op", op).put("value", value).put("protect", protect)
        .put("profile", context.filesDir.absolutePath)

    fun extension(op: String, value: String = "", store: String = "", enabled: Boolean = false) {
        if (busy) return
        busy = true
        install = null
        NativeEngine.request(0, request(op, value).put("store", store).put("enabled", enabled)) { meta, _ ->
            busy = false
            if (disposed) return@request
            if (meta.has("error")) toast(meta.getString("error"))
            meta.optJSONArray("extensions")?.let { extensions = it }
            install = meta.optJSONObject("install")
        }
    }

    fun cancelPicker(view: SystemWeb) {
        val request = picker ?: return
        if (request.view === view) {
            picker = null
            request.callback.onReceiveValue(null)
        }
    }

    fun retrySearch(tab: Tab) {
        if (current != tab || tab.useWeb || !googleResults(tab.url)) return
        load(tab.url, push = false, compatibility = true)
    }

    fun toggleWeb() {
        if (current.compatibility) {
            current.compatibility = false
            current.width = 0
            current.height = 0
            load(current.url, false)
            return
        }
        engine.select(!engine.web)
        activate(current)
    }

    // Switch background tabs only when selected, without fetching every open URL.
    private fun activate(tab: Tab) {
        current = tab
        if (tab.webMode == engine.web) return
        tab.webMode = engine.web
        if (tab.url.isNotEmpty() && !tab.internalPage) {
            val position = (tab.scroll / tab.zoom).toInt()
            tab.width = 0
            tab.height = 0
            load(tab.url, false, position)
        }
    }

    fun openWeb(tab: Tab) {
        if (tab != current || tab.web != null || !tab.useWeb || tab.url.isEmpty() || tab.loading || tab.error.isNotEmpty()) return
        val address = safeWebLink(tab.url)
        if (address == null) {
            send(tab, request("resolve", tab.url))
            return
        }
        NativeEngine.request(tab.id, request("close"))
        runCatching {
            val view = SystemWeb(context, this, tab)
            tab.web = view
            tab.loading = true
            view.loadUrl(address)
        }.onFailure {
            tab.web?.release()
            tab.loading = false
            tab.error = "WebView を起動できません"
        }
    }

    fun record(tab: Tab) {
        if (disposed || tab !in tabs || !tab.url.startsWith("http")) return
        if (standalone) return
        history.removeAll { it.url == tab.url }
        history.add(0, Entry(tab.displayTitle, tab.url))
        if (history.size > 250) history.removeAt(history.lastIndex)
        save("history", history)
    }

    fun clear() {
        access.reset()
        val cleared = runCatching {
            android.webkit.CookieManager.getInstance().removeAllCookies(null)
            android.webkit.WebStorage.getInstance().deleteAllData()
            val view = tabs.firstNotNullOfOrNull { it.web }
            if (view != null) view.clearCache(true)
            else android.webkit.WebView(context).apply { clearCache(true); destroy() }
        }.isSuccess
        tabs.forEach { stop(it) }
        tabs.clear()
        newTab()
        history.clear()
        closed.clear()
        link = ""
        save("history", history)
        prefs.edit().remove("session").remove("selected").apply()
        panel = ""
        NativeEngine.request(0, request("clear")) { meta, _ ->
            blocked = meta.optInt("blocked")
            toast(meta.optString("error", if (cleared) "履歴とサイトデータを削除しました" else "WebView のデータ削除を確認できませんでした"))
        }
    }

    fun toast(message: String) {
        if (!disposed) Toast.makeText(context, message, Toast.LENGTH_LONG).show()
    }

    fun finishDownload(tab: Tab, uri: Uri?) {
        tab.download = null
        val web = tab.webSave
        tab.webSave = null
        if (web != null) {
            if (uri != null) Thread {
                val saved = runCatching { checkNotNull(context.contentResolver.openOutputStream(uri)).use(web::write) }
                Handler(Looper.getMainLooper()).post { toast(if (saved.isSuccess) "保存しました" else "保存できませんでした") }
            }.start()
            return
        }
        if (uri == null) {
            NativeEngine.request(tab.id, request("discard"))
            return
        }
        val file = runCatching { File.createTempFile("download-", ".tmp", context.cacheDir) }
            .getOrElse {
                NativeEngine.request(tab.id, request("discard"))
                toast("保存用の空き容量がありません")
                return
            }
        NativeEngine.request(tab.id, request("save", file.absolutePath)) { meta, _ ->
            if (meta.has("error")) {
                file.delete()
                toast(meta.getString("error"))
            } else Thread {
                val message = runCatching {
                    checkNotNull(context.contentResolver.openOutputStream(uri)).use { out ->
                        file.inputStream().use { it.copyTo(out) }
                    }
                    "保存しました"
                }.getOrDefault("保存できませんでした")
                file.delete()
                Handler(Looper.getMainLooper()).post { toast(message) }
            }.start()
        }
    }

    fun newTab(url: String? = null) {
        val tab = createTab()
        tabs.add(tab)
        current = tab
        if (url != null) load(url)
    }

    fun background(url: String) {
        tabs.add(createTab().apply { this.url = url })
        toast("バックグラウンドに追加しました")
    }

    var appPrompt by mutableStateOf<AppChoice?>(null)
        private set

    fun resolveApp(choice: AppChoice, launch: Boolean) {
        if (appPrompt !== choice) return
        appPrompt = null
        if (current != choice.tab || current.url != choice.from || disposed) return
        if (launch && runCatching { context.startActivity(choice.intent) }.isSuccess) return
        if (choice.fallback != null) {
            val web = current.web
            if (web != null) web.loadUrl(choice.fallback)
            else send(current, request("follow", choice.fallback))
        }
        else if (launch) toast("アプリを開けませんでした")
    }

    fun offerWebApp(tab: Tab, link: String): Boolean {
        val (target, fallback) = appTarget(link)
        val choice = target?.let { runCatching { context.appChoice(tab, it, fallback) }.getOrNull() }
        if (choice != null) appPrompt = choice
        else if (link.startsWith("intent://")) {
            if (fallback != null) tab.web?.loadUrl(fallback) else toast("対応するアプリやウェブリンクがありません")
        } else return false
        return true
    }

    private fun offerApp(tab: Tab, link: String) {
        val (target, fallback) = appTarget(link)
        val choice = if (tab == current && target != null)
            runCatching { context.appChoice(tab, target, fallback) }.getOrNull() else null
        if (choice != null) appPrompt = choice
        else if (fallback != null) send(tab, request("follow", fallback))
        else toast("対応するアプリやウェブリンクがありません")
    }

    fun saveSource() {
        if (current.web != null && current.source != null) {
            current.webSave = WebSave(html = current.source)
            current.download = safeFilename(current.displayTitle) + ".html"
        } else if (!current.loading) send(current, request("saveSource"))
    }

    fun source() {
        val tab = current
        tab.web?.let { it.read(true); return }
        val url = tab.url
        NativeEngine.request(tab.id, request("source")) { meta, _ ->
            if (!disposed && current == tab && tab.url == url && !tab.loading) {
                val source = meta.opt("source") as? String
                if (source == null) toast("ソースを取得できません")
                else {
                    tab.finding = false
                    tab.reader = false
                    tab.source = source
                }
            }
        }
    }

    fun select(id: Long) { activate(tabs.first { it.id == id }) }

    fun close(id: Long) {
        val index = tabs.indexOfFirst { it.id == id }
        if (index < 0) return
        val tab = tabs[index]
        if (safeWebLink(tab.url) != null) {
            closed.add(0, tab.snapshot())
            if (closed.size > 10) closed.removeAt(10)
        }
        stop(tabs.removeAt(index))
        NativeEngine.request(id, request("close"))
        if (tabs.isEmpty()) newTab()
        else if (selectedId == id) activate(tabs[minOf(index, tabs.lastIndex)])
    }

    private fun stop(tab: Tab) {
        tab.site = null
        tab.lastTap = -5000L
        access.cancel(tab)
        if (appPrompt?.tab == tab) appPrompt = null
        tab.web?.release()
        tab.manifestName = null
        tab.manifestStart = null
        tab.webText = ""
        tab.webHits = 0
        tab.media?.delete()
        tab.media = null
        tab.revision++
        tab.rendering = false
        tab.pending = false
        if (tab.loading) {
            NativeEngine.cancel(tab.id)
            tab.loading = false
            tab.error = "読み込みを停止しました"
        }
    }

    fun load(input: String, push: Boolean = true, restoreScroll: Int = 0, compatibility: Boolean = false) {
        val tab = current
        if (input.isNotBlank()) tab.web?.exportHistory()
        stop(tab)
        if (tab.compatibility != compatibility) {
            tab.width = 0
            tab.height = 0
        }
        tab.compatibility = compatibility
        tab.recovery = false
        if (push && input != tab.url) {
            if (tab.url.isNotBlank()) tab.back.add(tab.url to (tab.scroll / tab.zoom).toInt())
            tab.forward.clear()
        }
        tab.url = input.trim()
        tab.title = ""
        tab.horizontalScroll = 0
        tab.scroll = restoreScroll
        tab.pendingScroll = null
        tab.pendingScrollX = null
        tab.zoom = 1f
        tab.finding = false
        tab.query = ""
        tab.matches = emptyList()
        tab.frame = null
        tab.reader = false
        tab.source = null
        tab.field = null
        tab.error = ""
        if (tab.url.isEmpty()) NativeEngine.request(tab.id, request("close"))
        else if (tab.useWeb) openWeb(tab)
        else if (tab.width > 0) send(tab, request("load", tab.url))
    }

    fun viewport(tab: Tab, width: Int, height: Int) {
        if (tab.useWeb || width <= 0 || height <= 0 || (tab.width == width && tab.height == height)) return
        tab.width = width
        tab.height = height
        if (!tab.loading && tab.field == null && tab.error.isEmpty() && tab.url.isNotBlank())
            send(tab, if (tab.frame == null) request("load", tab.url) else request("resize"))
    }

    fun reload() {
        val web = current.web
        if (web == null || current.error.isNotEmpty()) {
            if (current.loading) stop(current) else load(current.url, false, compatibility = current.compatibility)
        } else if (current.loading) {
            web.stopLoading()
            current.loading = false
        } else {
            current.reader = false
            current.source = null
            web.reload()
        }
    }
    fun goBack() {
        if (current.source != null) current.source = null
        else if (current.finding) current.finding = false
        else if (current.reader) current.reader = false
        else if (current.webBack) {
            current.error = ""
            current.web?.goBack()
        }
        else if (current.back.isNotEmpty()) {
            current.web?.exportHistory()
            current.forward.add(current.url to (current.scroll / current.zoom).toInt())
            val (url, scroll) = current.back.removeAt(current.back.lastIndex)
            load(url, false, scroll)
        } else if (tabs.size > 1) close(selectedId)
        else if (standalone) (context as android.app.Activity).finish()
        else home()
    }

    fun goForward() {
        if (current.webForward) {
            current.error = ""
            current.web?.goForward()
            return
        }
        if (current.forward.isEmpty()) return
        current.web?.exportHistory()
        current.back.add(current.url to (current.scroll / current.zoom).toInt())
        val (url, scroll) = current.forward.removeAt(current.forward.lastIndex)
        load(url, false, scroll)
    }

    fun home() {
        current.back.clear()
        current.forward.clear()
        load("", false)
    }
    fun tap(x: Float, y: Float, left: Float, top: Float) {
        if (!current.loading) {
            current.lastTap = android.os.SystemClock.elapsedRealtime()
            send(current, hitRequest("tap", x, y, left, top).put("checkApps", true))
        }
    }

    fun choose(indices: List<Int>) {
        current.field = null
        send(current, request("choose").put("chosen", JSONArray(indices)))
    }

    fun upload(tab: Tab, field: JSONObject, uri: Uri?) {
        if (tab.field !== field || disposed) return
        if (uri?.scheme != "content") {
            tab.field = null
            return
        }
        val resolver = context.contentResolver
        Thread {
            val staged = runCatching {
                val name = resolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                    if (it.moveToFirst()) it.getString(0) else null
                }
                val mime = resolver.getType(uri)?.takeIf { it.all { ch -> ch.code in 33..126 } } ?: "application/octet-stream"
                val file = checkNotNull(resolver.openInputStream(uri)).use {
                    stageUpload(File(context.filesDir, "uploads"), it)
                }
                Triple(file, safeFilename(name), mime)
            }
            Handler(Looper.getMainLooper()).post {
                if (disposed || current != tab || tab.field !== field) {
                    staged.getOrNull()?.first?.delete()
                    return@post
                }
                tab.field = null
                staged.onSuccess { (file, name, mime) ->
                    send(tab, request("upload", file.absolutePath).put("name", name).put("mime", mime), file)
                }.onFailure { toast(it.message ?: "添付できませんでした") }
            }
        }.start()
    }

    private fun prepareMedia(tab: Tab, ticket: Long) {
        val file = runCatching { File.createTempFile("media-", ".tmp", context.cacheDir) }
            .getOrElse {
                NativeEngine.request(tab.id, request("discard"))
                toast("再生用の空き容量がありません")
                return
            }
        tab.loading = true
        NativeEngine.request(tab.id, request("save", file.absolutePath)) { result, _ ->
            if (disposed || tab.revision != ticket || tab != current || result.has("error")) {
                file.delete()
                if (tab.revision == ticket) {
                    tab.loading = false
                    if (result.has("error")) toast(result.getString("error"))
                }
            } else {
                tab.loading = false
                tab.media = file
            }
        }
    }

    fun edit(value: String, submit: Boolean) {
        current.field = null
        send(current, request("edit", value).put("submit", submit))
    }

    fun scroll(tab: Tab, left: Float, top: Float): Boolean {
        if (tab.rendering) return false
        if (!disposed && tab == current && !tab.loading && tab.frame != null && tab.field == null && tab.media == null)
            send(tab, request("scroll").put("scrollX", left).put("scroll", top)
                .put("localScroll", tab.frame?.localScroll == true && !tab.finding))
        return true
    }

    fun tick(tab: Tab) {
        if (!disposed && appPrompt == null && tab.site == null && tab == current && tab.pending && !tab.rendering && !tab.loading && tab.field == null && tab.media == null)
            send(tab, request("tick"))
    }

    fun pan(x: Float, y: Float, dx: Float, dy: Float, bubble: () -> Unit) {
        send(current, request("pan").put("x", x).put("y", y).put("dx", dx).put("dy", dy), bubble = bubble)
    }

    private fun send(tab: Tab, body: JSONObject, upload: File? = null, bubble: (() -> Unit)? = null) {
        val ticket = ++tab.revision
        tab.rendering = true
        val op = body.getString("op")
        tab.loading = op !in setOf("tick", "resize", "scroll", "pan", "permission")
        if (op != "tick") tab.pending = false
        val width = tab.width
        val height = tab.height
        body.put("provider", provider)
        body.put("density", context.resources.displayMetrics.density.toDouble())
        body.put("w", width).put("h", height).put("desktop", tab.desktop).put("zoom", tab.zoom)
        NativeEngine.request(tab.id, body) { meta, frame ->
            upload?.delete()
            if (disposed || tab.revision != ticket) return@request
            tab.loading = false
            tab.rendering = false
            tab.pending = meta.optBoolean("pending")
            blocked = meta.optInt("blocked")
            if (meta.has("error")) {
                tab.error = meta.getString("error")
                return@request
            }
            if (op == "resolve") {
                val address = safeWebLink(meta.getString("url"))
                if (address == null) tab.error = "この URL は WebView で開けません"
                else {
                    tab.url = address
                    openWeb(tab)
                }
                return@request
            }
            if (meta.has("notice")) toast(meta.getString("notice"))
            if (meta.has("media")) {
                if (current == tab) prepareMedia(tab, ticket)
                else NativeEngine.request(tab.id, request("discard"))
                return@request
            }
            if (meta.has("download")) {
                tab.download = meta.getString("download")
                if (tab.frame == null) tab.error = "ダウンロード"
                return@request
            }
            if (meta.has("appLink")) {
                offerApp(tab, meta.getString("appLink"))
                return@request
            }
            if (meta.optBoolean("bubble")) bubble?.invoke()
            if (frame != null) {
                val url = meta.getString("url")
                val changed = url != tab.url
                tab.recovery = !changed && op == "tick" && meta.optBoolean("blank") &&
                    !tab.frame?.text.isNullOrBlank()
                if (tab.recovery) return@request
                if (changed && op != "load") {
                    tab.lastTap = -5000L
                    tab.back.add(tab.url to (tab.scroll / tab.zoom).toInt())
                    tab.forward.clear()
                    tab.horizontalScroll = 0
                    tab.scroll = 0
                    tab.zoom = 1f
                    tab.finding = false
                }
                tab.url = url
                tab.title = meta.getString("title")
                if (meta.has("scrollX")) tab.pendingScrollX = meta.getDouble("scrollX").toFloat()
                if (meta.has("scroll")) tab.pendingScroll = meta.getDouble("scroll").toFloat()
                tab.frame = frame
                val site = meta.optJSONObject("site")
                if (site != null && (site.optLong("document") != tab.site?.optLong("document") ||
                    site.optLong("id") != tab.site?.optLong("id"))) {
                    tab.site = site
                } else if (site == null && changed) tab.site = null
                if (op == "tap") {
                    tab.field = meta.takeIf { it.has("field") || it.has("options") || it.has("upload") }
                }
                if (changed || op == "load") record(tab)
                // A resize queued during a tap must not replace the field response.
                if (needsResize(width, height, tab.width, tab.height, tab.field != null))
                    send(tab, request("resize"))
            }
        }
    }

    fun handleSite(tab: Tab, site: JSONObject) {
        if (tab !== current || tab.site !== site || disposed) return
        val origin = siteOrigin(tab.url)
        val data = site.getJSONObject("operation")
        fun reply(value: String) {
            if (tab.site !== site || disposed || tab !in tabs) return
            tab.site = null
            send(tab, request("permission", value).put("document", site.getLong("document")).put("id", site.getLong("id")))
        }
        if (origin == null) return reply("deny")
        val notice = Capability.Notifications
        when (data.getString("kind")) {
            "query" -> reply(when (access.decision(origin, notice)) { true -> "allow"; false -> "deny"; null -> "ask" })
            "queryCopy" -> reply(if (access.decision(origin, Capability.Copy) == false) "deny" else "ask")
            "request" -> {
                val recent = android.os.SystemClock.elapsedRealtime() - tab.lastTap in 0L until 5000L
                tab.lastTap = -5000L
                if (!recent && access.decision(origin, notice) == null) reply("ask")
                else access.request(tab, origin, setOf(notice), site) { reply(if (it) "allow" else "deny") }
            }
            "notify" -> reply(if (access.notify(tab, origin, data.getString("title"), data.getString("body"))) "done" else "deny")
            "copy" -> access.request(tab, origin, setOf(Capability.Copy), site) {
                val copied = it && tab.site === site && runCatching { copy(data.getString("text")) }.isSuccess
                reply(if (copied) "done" else "deny")
            }
            else -> reply("deny")
        }
    }

    fun destroy() {
        saveSession()
        disposed = true
        tabs.forEach { stop(it); NativeEngine.request(it.id, request("close")) }
    }
}
