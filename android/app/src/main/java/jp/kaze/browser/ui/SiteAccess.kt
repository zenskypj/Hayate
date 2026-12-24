package jp.kaze.browser.ui

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import androidx.core.net.toUri
import jp.kaze.browser.MainActivity
import jp.kaze.browser.R
import java.net.URI
import java.util.Locale

internal fun siteOrigin(url: String?): String? {
    val uri = URI(safeWebLink(url) ?: return null)
    if (!uri.scheme.equals("https", true) || uri.port == 0) return null
    val port = if (uri.port == -1 || uri.port == 443) "" else ":${uri.port}"
    return "https://${uri.host.lowercase(Locale.ROOT)}$port"
}

internal enum class Capability(val label: String, val permission: String? = null) {
    Camera("カメラ", Manifest.permission.CAMERA),
    Microphone("マイク", Manifest.permission.RECORD_AUDIO),
    Location("おおよその位置情報", Manifest.permission.ACCESS_COARSE_LOCATION),
    Notifications("通知", if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null),
    Copy("クリップボードへの書き込み"),
}

internal class AccessPrompt(
    val tab: Tab, val origin: String, val kinds: Set<Capability>, val token: Any,
    val finish: (Boolean) -> Unit,
)

internal class SiteAccess(private val context: Context) {
    private val prefs = context.getSharedPreferences("site-access", Context.MODE_PRIVATE)
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val channel = "web-pages"
    var prompt by mutableStateOf<AccessPrompt?>(null)
        private set
    val revision get() = globalRevision
    var resumed = false
    private fun key(origin: String, kind: Capability) = "${kind.name}|$origin"
    private fun granted(permission: String) = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    fun decision(origin: String, kind: Capability): Boolean? {
        val key = key(origin, kind)
        if (!prefs.contains(key)) return null
        if (!prefs.getBoolean(key, false)) return false
        return kind == Capability.Notifications && manager.areNotificationsEnabled() &&
            manager.getNotificationChannel(channel)?.importance != NotificationManager.IMPORTANCE_NONE
    }

    fun request(tab: Tab, source: String?, kinds: Set<Capability>, token: Any, finish: (Boolean) -> Unit) {
        val origin = siteOrigin(source)
        if (!resumed || origin == null || origin != siteOrigin(tab.url) || kinds.isEmpty() ||
            prompt != null || kinds.any { decision(origin, it) == false }) return finish(false)
        if (kinds.all { decision(origin, it) == true }) return finish(true)
        prompt = AccessPrompt(tab, origin, kinds, token, finish)
    }

    fun cancel(tab: Tab, token: Any? = null) {
        val p = prompt ?: return
        if (p.tab != tab || token != null && p.token !== token) return
        prompt = null
        // WebView has already cancelled its callback when supplying a token.
        if (token == null) p.finish(false)
    }

    fun answer(p: AccessPrompt, current: Tab, allow: Boolean, block: Boolean = false) {
        if (prompt !== p) return
        prompt = null
        if (p.tab !== current || p.origin != siteOrigin(current.url)) return p.finish(false)
        val ok = allow && p.kinds.mapNotNull { it.permission }.all(::granted) &&
            (Capability.Notifications !in p.kinds || manager.areNotificationsEnabled())
        if (block || ok && Capability.Notifications in p.kinds) {
            prefs.edit {
                for (kind in p.kinds) if (block || kind == Capability.Notifications)
                    putBoolean(key(p.origin, kind), ok)
            }
            globalRevision++
        }
        p.finish(ok)
    }

    fun origins(): List<String> = prefs.all.keys.map { it.substringAfter('|') }.distinct().sorted()

    fun setBlocked(origin: String, kind: Capability, blocked: Boolean) {
        prefs.edit {
            if (blocked) putBoolean(key(origin, kind), false) else remove(key(origin, kind))
        }
        if (kind == Capability.Notifications) manager.cancel(origin, 1)
        globalRevision++
    }

    fun reset(origin: String? = null) {
        prefs.edit {
            if (origin == null) clear() else Capability.entries.forEach { remove(key(origin, it)) }
        }
        if (origin == null) manager.cancelAll() else manager.cancel(origin, 1)
        globalRevision++
    }

    fun notify(tab: Tab, origin: String, title: String, body: String): Boolean {
        if (!resumed || siteOrigin(tab.url) != origin || decision(origin, Capability.Notifications) != true) return false
        if (Build.VERSION.SDK_INT >= 33 && !granted(Manifest.permission.POST_NOTIFICATIONS)) return false
        val now = SystemClock.elapsedRealtime()
        if (now - lastPost < 3000) return false
        lastPost = now
        return runCatching {
            manager.createNotificationChannel(NotificationChannel(channel, "ウェブサイト", NotificationManager.IMPORTANCE_DEFAULT))
            val open = Intent(context, MainActivity::class.java).setAction(Intent.ACTION_VIEW).setData(tab.url.toUri())
            val click = PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val message = Notification.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_launcher_monochrome)
                .setContentTitle(origin).setContentText(title.take(160))
                .setStyle(Notification.BigTextStyle().bigText(title.take(160) + "\n" + body.take(400)))
                .setContentIntent(click).setAutoCancel(true).setTimeoutAfter(86_400_000)
                .setVisibility(Notification.VISIBILITY_PRIVATE).build()
            manager.notify(origin, 1, message)
            true
        }.getOrDefault(false)
    }

    companion object {
        private var globalRevision by mutableIntStateOf(0)
        private var lastPost = -3000L
    }
}

@Composable
internal fun AccessDialog(state: BrowserState) {
    val access = state.access
    var launched by remember { mutableStateOf<AccessPrompt?>(null) }
    val permissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        val p = launched
        launched = null
        if (p != null) access.answer(p, state.current, true)
    }
    val p = access.prompt ?: return
    if (launched != null) return
    val notifications = Capability.Notifications in p.kinds
    val dismiss = { access.answer(p, state.current, false) }
    AlertDialog(onDismissRequest = dismiss,
        title = { Text("サイトの権限") },
        text = { Text(p.origin + "\n\n" + p.kinds.joinToString("・") { it.label } + "を許可しますか？" +
            if (notifications) "\n通知の許可は保存されます。" else "\n今回のリクエストに限り許可します。") },
        confirmButton = {
            TextButton(onClick = {
                val names = p.kinds.mapNotNull { it.permission }.toTypedArray()
                if (names.isEmpty()) access.answer(p, state.current, true)
                else {
                    launched = p
                    runCatching { permissions.launch(names) }.onFailure { launched = null; dismiss() }
                }
            }) { Text(if (notifications) "許可" else "今回のみ許可") }
        },
        dismissButton = {
            TextButton(onClick = { access.answer(p, state.current, false, block = true) }) { Text("ブロック") }
            TextButton(onClick = dismiss) { Text("閉じる") }
        })
}

@Composable
internal fun SiteSettings(state: BrowserState) {
    val access = state.access
    val current = siteOrigin(state.current.url)
    val origins = remember(current, access.revision) { (listOfNotNull(current) + access.origins()).distinct() }
    Text("カメラ・マイク・位置情報は WebView で、コピーの確認は Hayate で利用できます。通知はページを開いている間のみ届きます。",
        Modifier.padding(16.dp))
    origins.forEach { origin ->
        Column(Modifier.fillMaxWidth().padding(16.dp)) {
            Text(origin, color = MaterialTheme.colorScheme.primary)
            Capability.entries.forEach { kind ->
                val status = access.decision(origin, kind)
                if (status != null || origin == current) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(kind.label)
                            Text(when (status) { true -> "許可"; false -> "ブロック"; null -> "確認する" },
                                color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                        }
                        TextButton(onClick = {
                            access.setBlocked(origin, kind, status == null)
                            if (kind in setOf(Capability.Camera, Capability.Microphone, Capability.Location))
                                state.tabs.filter { siteOrigin(it.url) == origin }.forEach { it.web?.stopCapture() }
                        }) { Text(if (status == null) "ブロック" else "確認に戻す") }
                    }
                }
            }
            TextButton(onClick = {
                access.reset(origin)
                state.tabs.filter { siteOrigin(it.url) == origin }.forEach { it.web?.stopCapture() }
            }) { Text("許可とブロックをリセット") }
        }
    }
}
