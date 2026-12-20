package jp.kaze.browser.ui

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.material3.*
import androidx.compose.runtime.Composable

internal data class AppChoice(val tab: Tab, val from: String, val intent: Intent, val fallback: String?)

// Rebuild the intent from the browsable URI. Never pass through a web page's
// component, flags, selector, action, extras or grants to another application.
internal fun appTarget(link: String): Pair<Intent?, String?> {
    val web = safeWebLink(link)
    val parsed = if (web == null && link.startsWith("intent://") && link.length <= 16384)
        runCatching { Intent.parseUri(link, Intent.URI_INTENT_SCHEME) }.getOrNull() else null
    val data = web?.let(Uri::parse) ?: parsed?.data
    val fallback = web ?: safeWebLink(parsed?.getStringExtra("browser_fallback_url")) ?: safeWebLink(data?.toString())
    val scheme = data?.scheme?.lowercase() ?: return null to fallback
    if (scheme in setOf("https", "http")) {
        if (safeWebLink(data.toString()) == null) return null to fallback
    } else if (parsed?.`package`.isNullOrEmpty() || scheme in setOf("file", "content", "javascript", "data",
            "intent", "android-app", "android.resource", "hayate", "about", "blob") || !data.isHierarchical) {
        return null to fallback
    }
    val intent = Intent(Intent.ACTION_VIEW, data).addCategory(Intent.CATEGORY_BROWSABLE)
    parsed?.`package`?.let { intent.setPackage(it) }
    return intent to fallback
}

@Suppress("DEPRECATION")
internal fun Context.appChoice(tab: Tab, target: Intent, fallback: String?): AppChoice? {
    val candidates = packageManager.queryIntentActivities(target, PackageManager.MATCH_DEFAULT_ONLY or PackageManager.GET_RESOLVED_FILTER)
    val info = candidates.firstOrNull {
        it.activityInfo.exported && it.activityInfo.packageName != packageName &&
            (target.`package` != null || (it.filter?.countDataAuthorities() ?: 0) > 0) && it.activityInfo.permission.isNullOrEmpty()
    }?.activityInfo ?: return null
    return AppChoice(tab, tab.url, target.setClassName(info.packageName, info.name), fallback)
}

@Composable
internal fun AppPrompt(state: BrowserState, choice: AppChoice) {
    val web = { state.resolveApp(choice, false) }
    AlertDialog(onDismissRequest = web,
        title = { Text("アプリで開きますか？") },
        text = { Text("${choice.intent.component?.packageName}\n\n${choice.intent.data}" +
            (choice.fallback?.let { "\n\nウェブで開く場合\n$it" } ?: ""), Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = { TextButton(onClick = { state.resolveApp(choice, true) }) { Text("アプリで開く") } },
        dismissButton = { TextButton(onClick = web) { Text(if (choice.fallback == null) "キャンセル" else "ウェブで開く") } })
}
