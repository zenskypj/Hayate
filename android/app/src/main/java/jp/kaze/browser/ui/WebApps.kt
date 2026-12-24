package jp.kaze.browser.ui

import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.drawable.Icon
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import jp.kaze.browser.MainActivity
import jp.kaze.browser.R
import org.json.JSONObject
import java.util.UUID

internal data class WebApp(val address: String, val label: String)

internal fun webApp(page: String, name: String, start: String?): WebApp? {
    val origin = siteOrigin(page) ?: return null
    val address = start?.takeIf { it.length <= 8192 && siteOrigin(it) == origin } ?: page
    if (address.length > 8192) return null
    val label = name.filterNot { it.isISOControl() || it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069' }
        .trim().ifBlank { origin.removePrefix("https://") }.take(48)
    return WebApp(address, label)
}

class WebAppActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val address = intent.dataString
        if (address == null || siteOrigin(address) == null) {
            finish()
            return
        }
        enableEdgeToEdge()
        setContent { BrowserApp(address, kotlinx.coroutines.flow.emptyFlow(), standalone = true) }
    }
}

private fun pin(context: Context, app: WebApp): Boolean = runCatching {
    val manager = context.getSystemService(ShortcutManager::class.java)
    if (!manager.isRequestPinShortcutSupported) return false
    val launch = Intent(context, WebAppActivity::class.java)
        .setAction(Intent.ACTION_VIEW).setData(app.address.toUri())
        .addFlags(Intent.FLAG_ACTIVITY_NEW_DOCUMENT or Intent.FLAG_ACTIVITY_NEW_TASK)
    val id = UUID.nameUUIDFromBytes(app.address.toByteArray()).toString()
    val shortcut = ShortcutInfo.Builder(context, id)
        .setIntent(launch).setShortLabel(app.label)
        .setIcon(Icon.createWithResource(context, R.drawable.hayate_launcher_square)).build()
    manager.requestPinShortcut(shortcut, null)
}.getOrDefault(false)

@Composable
internal fun InstallWebApp(state: BrowserState, tab: Tab) {
    val context = LocalContext.current
    val page = tab.url
    LaunchedEffect(page) {
        tab.web?.evaluateJavascript("window.dispatchEvent(new Event('hayate-install'))", null)
    }
    val app = webApp(page, tab.manifestName ?: tab.displayTitle, tab.manifestStart)
    if (app == null) {
        Text("HTTPS のサイトを開いてください", Modifier.padding(16.dp))
        return
    }
    var editedLabel by remember(page) { mutableStateOf<String?>(null) }
    val label = editedLabel ?: app.label
    Column(Modifier.padding(16.dp)) {
        OutlinedTextField(label, { editedLabel = it.take(48) }, singleLine = true, label = { Text("アプリ名") })
        Text(app.address, Modifier.padding(vertical = 12.dp))
        Text("ホーム画面から WebView の専用ウィンドウで開きます。サイトデータは WebView と共有されます。")
        Button(enabled = label.isNotBlank(), onClick = {
            state.panel = ""
            if (!pin(context, app.copy(label = label.trim()))) state.toast("ホーム画面に追加できませんでした")
        }) { Text("ホーム画面に追加") }
    }
}

@Composable
internal fun WebAppBar(state: BrowserState) {
    val context = LocalContext.current as ComponentActivity
    val tab = state.current
    Row(Modifier.fillMaxWidth(), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
        TextButton(onClick = { context.finish() }) { Text("閉じる") }
        TextButton(onClick = { state.panel = "サイトの権限" }, modifier = Modifier.weight(1f)) {
            Text(siteOrigin(tab.url) ?: "安全でない接続", maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
        TextButton(onClick = {
            safeWebLink(tab.url)?.let {
                context.startActivity(Intent(context, MainActivity::class.java).setAction(Intent.ACTION_VIEW)
                    .setData(it.toUri()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
        }) { Text("Hayate") }
    }
    if (tab.loading) LinearProgressIndicator(Modifier.fillMaxWidth())
}

// WebView supplies the calling frame and origin independently of the JSON payload.
internal fun SystemWeb.installSiteBridge(state: BrowserState, tab: Tab) {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return
    // A redirect must not expose the bridge to a different site in the same WebView.
    val origins = setOf(siteOrigin(tab.url) ?: return)
    WebViewCompat.addWebMessageListener(this, "hayateSite", origins) { _, message, source, main, reply ->
        val origin = siteOrigin(source.toString())
        if (!main || origin == null || !foreground || origin != siteOrigin(url) || origin != siteOrigin(tab.url))
            return@addWebMessageListener
        val data = runCatching {
            val raw = message.data ?: return@addWebMessageListener
            if (raw.length > 16384) return@addWebMessageListener
            JSONObject(raw)
        }.getOrNull() ?: return@addWebMessageListener
        val access = state.access
        val notice = Capability.Notifications
        fun respond(value: String) {
            if (foreground && origin == siteOrigin(url)) runCatching { reply.postMessage(data.optString("op") + ":" + value) }
        }
        when (data.optString("op")) {
            "manifest" -> {
                if (data.optString("page") != url) return@addWebMessageListener
                val app = webApp(tab.url, data.optString("name"), data.optString("start")) ?: return@addWebMessageListener
                tab.manifestName = app.label
                tab.manifestStart = app.address
            }
            "query" -> respond(when (access.decision(origin, notice)) {
                true -> "granted"; false -> "denied"; null -> "default"
            })
            "request" -> {
                // Page scripts can call the bridge directly, bypassing navigator.userActivation.
                if (!consumeTap()) respond("denied")
                else access.request(tab, origin, setOf(notice), reply) { respond(if (it) "granted" else "denied") }
            }
            "notify" -> access.notify(tab, origin, data.optString("title"), data.optString("body"))
        }
    }
    WebViewCompat.addDocumentStartJavaScript(this, SITE_SCRIPT, origins)
}

private const val SITE_SCRIPT = """
(() => {
  if (window !== top || location.protocol !== 'https:' || !window.hayateSite) return;
  const bridge = window.hayateSite;
  const send = message => bridge.postMessage(JSON.stringify(message));
  addEventListener('hayate-install', async () => {
    const link = document.querySelector('link[rel~="manifest"]');
    if (!link) return;
    try {
      const url = new URL(link.href);
      if (url.origin !== location.origin) return;
      const response = await fetch(url, {mode:'same-origin', redirect:'error', credentials:'omit'});
      if (!response.ok || +response.headers.get('content-length') > 131072) return;
      const stream = response.body.getReader(), decoder = new TextDecoder();
      let bytes = 0, text = '';
      for (;;) {
        const {value, done} = await stream.read();
        if (done) break;
        if ((bytes += value.length) > 131072) { stream.cancel(); return; }
        text += decoder.decode(value, {stream:true});
      }
      const app = JSON.parse(text + decoder.decode());
      const start = app.start_url ? new URL(app.start_url, url).href : location.href;
      send({op:'manifest', page:location.href, name:String(app.short_name || app.name || document.title).slice(0,48), start});
    } catch (_) {}
  });
  if ('Notification' in window) return;
  let permission = 'default', pending;
  bridge.onmessage = e => {
    const [op, answer] = e.data.split(':');
    permission = answer;
    if (op === 'request' && pending) { pending(permission); pending = null; }
  };
  send({op:'query'});
  window.Notification = class Notification extends EventTarget {
    static get permission() { return permission; }
    static requestPermission(callback) {
      const result = new Promise(resolve => {
        if (pending || !navigator.userActivation?.isActive) return resolve(permission);
        pending = resolve;
        send({op:'request'});
      });
      if (typeof callback === 'function') result.then(callback);
      return result;
    }
    constructor(title, options = {}) {
      super();
      if (permission !== 'granted') throw new DOMException('Notification permission required','NotAllowedError');
      this.title = String(title).slice(0,160);
      this.body = String(options.body || '').slice(0,400);
      send({op:'notify', title:this.title, body:this.body});
    }
  };
})();
"""
