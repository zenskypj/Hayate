package jp.kaze.browser.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.view.MotionEvent
import android.view.ViewGroup
import android.webkit.*
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import org.json.JSONTokener
import java.io.ByteArrayInputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL

internal class WebPicker(val view: SystemWeb, val callback: ValueCallback<Array<Uri>>)

@Composable
internal fun SystemPicker(state: BrowserState) {
    var active by remember { mutableStateOf<WebPicker?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val request = active
        active = null
        if (request != null && request === state.picker) {
            state.picker = null
            request.callback.onReceiveValue(if (uri?.scheme == "content" && request.view === state.current.web)
                arrayOf(uri) else null)
        }
    }
    LaunchedEffect(state.picker, active) {
        val request = state.picker ?: return@LaunchedEffect
        if (active != null) return@LaunchedEffect
        active = request
        runCatching { pick.launch(arrayOf("*/*")) }.onFailure {
            state.picker = null
            active = null
            request.callback.onReceiveValue(null)
        }
    }
}

@Composable
internal fun WebPane(tab: Tab, view: SystemWeb) {
    DisposableEffect(view) {
        view.onResume()
        onDispose {
            if (tab.web === view) {
                view.onPause()
                view.stopCapture()
            }
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { view.onPause() }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { view.onResume() }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { if (tab.web === view) view.stopCapture() }
    AndroidView(factory = { view }, modifier = Modifier.fillMaxSize())
}

// The user selects the destination before any GET. Do not forward cookies to
// redirects, or replay POST bodies from a download notification.
internal class WebSave(private val address: String? = null, private val agent: String = "",
                       private val cookie: String? = null, private val html: String? = null) {
    fun write(output: OutputStream) {
        if (html != null) {
            output.write(html.toByteArray())
            return
        }
        val connection = URL(requireNotNull(safeWebLink(address))).openConnection() as HttpURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 15000
            connection.readTimeout = 30000
            connection.setRequestProperty("User-Agent", agent)
            cookie?.let { connection.setRequestProperty("Cookie", it) }
            check(connection.responseCode in 200..299)
            connection.inputStream.use { it.copyTo(output) }
        } finally {
            connection.disconnect()
        }
    }
}

@SuppressLint("ViewConstructor", "SetJavaScriptEnabled")
internal class SystemWeb(context: Context, private val state: BrowserState, private val tab: Tab) : WebView(context) {
    @Volatile private var origin = tab.url
    private var startX = 0f
    private var startY = 0f
    private var multi = false
    private var atTop = false
    private var atEdge = false
    private val density = resources.displayMetrics.density
    private var restoreY = tab.scroll
    private val active get() = tab.web === this
    internal val foreground get() = active && tab === state.current
    private var capture = false
    private var lastTap = -5000L
    private var locationCallback: GeolocationPermissions.Callback? = null

    fun consumeTap(): Boolean {
        val age = android.os.SystemClock.elapsedRealtime() - lastTap
        lastTap = -5000L
        return age in 0L until 5000L
    }

    fun stopCapture() {
        if (!capture) return
        capture = false
        release()
        tab.loading = false
        tab.error = "権限の使用を終了しました。再読み込みでページを開きます。"
    }

    init {
        settings.apply {
            javaScriptEnabled = true
            setGeolocationEnabled(true)
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(false)
            useWideViewPort = true
            loadWithOverviewMode = true
            builtInZoomControls = true
            displayZoomControls = false
            if (tab.desktop) {
                userAgentString = userAgentString.replace(Regex("\\(Linux; Android [^)]*\\)"), "(X11; Linux x86_64)")
                    .replace(" Mobile ", " ")
            }
        }
        CookieManager.getInstance().setAcceptThirdPartyCookies(this, false)
        installSiteBridge(state, tab)
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                if (!active) return true
                val target = request.url.toString()
                val web = safeWebLink(target) != null
                if (!request.isForMainFrame) return !web && request.url.scheme !in setOf("about", "blob", "data")
                if (foreground && request.hasGesture() && !request.isRedirect &&
                    target.substringBefore('#') != origin.substringBefore('#') &&
                    (web || target.startsWith("intent://")) && state.offerWebApp(tab, target)) return true
                return !web
            }

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                val target = request.url
                if (target.scheme in setOf("file", "content")) return emptyResponse()
                if (!request.isForMainFrame && state.filterWeb && target.scheme in setOf("https", "http") &&
                    NativeEngine.blockedRequest(target.toString(), origin, request.method)) {
                    post { if (active) state.blocked++ }
                    return emptyResponse()
                }
                return null
            }

            override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
                if (!active || safeWebLink(url) == null) return
                state.access.cancel(tab)
                lastTap = -5000L
                capture = false
                tab.manifestName = null
                tab.manifestStart = null
                origin = url
                tab.url = url
                tab.title = ""
                tab.loading = true
                tab.finding = false
                tab.source = null
                tab.reader = false
                tab.webText = ""
                state.cancelPicker(this@SystemWeb)
            }

            override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
                if (!active || safeWebLink(url) == null) return
                origin = url
                tab.url = url
                syncHistory()
            }

            override fun onPageFinished(view: WebView, url: String) {
                if (!active || view.url != url || safeWebLink(url) == null) return
                tab.loading = false
                tab.title = view.title.orEmpty()
                syncHistory()
                state.record(tab)
                if (restoreY > 0) {
                    scrollTo(0, restoreY)
                    restoreY = 0
                }
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (active && request.isForMainFrame) {
                    tab.loading = false
                    tab.error = error.description.toString()
                }
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (active) {
                    tab.error = "WebView が終了しました"
                    tab.loading = false
                    release()
                }
                return true
            }
        }
        webChromeClient = object : WebChromeClient() {
            override fun onPermissionRequest(request: PermissionRequest) {
                val resources = request.resources
                val kinds = resources.map { resource ->
                    when (resource) {
                        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> Capability.Camera
                        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> Capability.Microphone
                        else -> return request.deny()
                    }
                }.toSet()
                if (!foreground || siteOrigin(url) != siteOrigin(request.origin.toString())) return request.deny()
                state.access.request(tab, request.origin.toString(), kinds, request) { allowed ->
                    if (allowed && foreground && siteOrigin(url) == siteOrigin(request.origin.toString())) {
                        capture = true
                        request.grant(resources)
                    } else request.deny()
                }
            }

            override fun onPermissionRequestCanceled(request: PermissionRequest) {
                state.access.cancel(tab, request)
            }

            override fun onGeolocationPermissionsShowPrompt(source: String, callback: GeolocationPermissions.Callback) {
                if (!foreground || siteOrigin(url) != siteOrigin(source)) return callback.invoke(source, false, false)
                locationCallback = callback
                state.access.request(tab, source, setOf(Capability.Location), callback) { allowed ->
                    locationCallback = null
                    val grant = allowed && foreground && siteOrigin(url) == siteOrigin(source)
                    if (grant) capture = true
                    callback.invoke(source, grant, false)
                }
            }

            override fun onGeolocationPermissionsHidePrompt() {
                locationCallback?.let { state.access.cancel(tab, it) }
                locationCallback = null
            }

            override fun onReceivedTitle(view: WebView, title: String?) {
                if (active) tab.title = title.orEmpty()
            }
            override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                if (!foreground || state.picker != null || params.mode == FileChooserParams.MODE_SAVE) return false
                state.picker = WebPicker(this@SystemWeb, callback)
                return true
            }
        }
        setDownloadListener { url, agent, disposition, mime, _ ->
            if (foreground && tab.download == null) {
                tab.loading = false
                val target = safeWebLink(url)
                if (target != null) {
                    tab.webSave = WebSave(target, agent.orEmpty(), CookieManager.getInstance().getCookie(target))
                    tab.download = safeFilename(URLUtil.guessFileName(target, disposition, mime))
                } else state.toast("この形式のダウンロードには対応していません")
            }
        }
        setFindListener { index, count, _ ->
            if (active && tab.finding) {
                tab.webHits = count
                tab.matchIndex = index
            }
        }
        setOnLongClickListener {
            if (state.standalone) return@setOnLongClickListener false
            val link = safeWebLink(hitTestResult.extra)
            if (!foreground || link == null || hitTestResult.type !in
                setOf(HitTestResult.SRC_ANCHOR_TYPE, HitTestResult.SRC_IMAGE_ANCHOR_TYPE)) false
            else {
                state.link = link
                state.panel = "リンク"
                true
            }
        }
    }

    private fun emptyResponse() = WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(byteArrayOf()))

    private fun syncHistory() {
        tab.webBack = canGoBack()
        tab.webForward = canGoForward()
    }

    fun read(source: Boolean) {
        val page = url
        val script = if (source) "document.documentElement.outerHTML" else "document.body.innerText"
        evaluateJavascript("($script).slice(0, 2097152)") { result ->
            if (!foreground || url != page) return@evaluateJavascript
            val text = runCatching { JSONTokener(result).nextValue() as? String }.getOrNull()
            if (text == null) return@evaluateJavascript state.toast("ページを読み取れません")
            tab.finding = false
            if (source) {
                tab.reader = false
                tab.source = text
            } else {
                tab.source = null
                tab.webText = text
                tab.reader = true
            }
        }
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        if (active) tab.scroll = t
    }

    // WebView handles clicks and accessibility. Only intercept completed swipes.
    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                startX = event.x
                startY = event.y
                atTop = !canScrollVertically(-1)
                atEdge = !canScrollHorizontally(-1) && !canScrollHorizontally(1)
                multi = false
            }
            MotionEvent.ACTION_POINTER_DOWN -> multi = true
            MotionEvent.ACTION_UP -> if (foreground && state.gestures && !tab.loading) {
                val gesture = pageGesture(startX/density, width/density, (event.x-startX)/density,
                    (event.y-startY)/density, atTop && !canScrollVertically(-1), false, multi)
                val action: (() -> Unit)? = when (gesture) {
                    PageGesture.BACK -> if (atEdge && (tab.webBack || tab.back.isNotEmpty())) state::goBack else null
                    PageGesture.FORWARD -> if (atEdge && (tab.webForward || tab.forward.isNotEmpty())) state::goForward else null
                    PageGesture.REFRESH -> state::reload
                    else -> null
                }
                if (action != null) {
                    val cancel = MotionEvent.obtain(event)
                    cancel.action = MotionEvent.ACTION_CANCEL
                    super.onTouchEvent(cancel)
                    cancel.recycle()
                    action()
                    return true
                }
            }
        }
        if (event.actionMasked == MotionEvent.ACTION_UP && foreground && !multi &&
            kotlin.math.abs(event.x - startX) < 18 * density && kotlin.math.abs(event.y - startY) < 18 * density)
            lastTap = android.os.SystemClock.elapsedRealtime()
        return super.onTouchEvent(event)
    }

    private var exported = false
    fun exportHistory() {
        if (exported) return
        exported = true
        val history = copyBackForwardList()
        if (history.currentIndex < 0) return
        for (i in 0 until history.currentIndex)
            safeWebLink(history.getItemAtIndex(i)?.url)?.let { tab.back.add(it to 0) }
        for (i in history.size - 1 downTo history.currentIndex + 1)
            safeWebLink(history.getItemAtIndex(i)?.url)?.let { tab.forward.add(it to 0) }
    }

    fun release() {
        if (!active) return
        tab.manifestName = null
        tab.manifestStart = null
        state.access.cancel(tab)
        tab.web = null
        tab.webBack = false
        tab.webForward = false
        state.cancelPicker(this)
        (parent as? ViewGroup)?.removeView(this)
        destroy()
    }
}
