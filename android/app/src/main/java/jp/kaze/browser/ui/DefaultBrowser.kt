package jp.kaze.browser.ui

import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.net.toUri
import android.os.Build
import android.provider.Settings
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

private fun Context.isDefaultBrowser(): Boolean = runCatching {
    if (Build.VERSION.SDK_INT >= 29) {
        getSystemService(RoleManager::class.java)?.isRoleHeld(RoleManager.ROLE_BROWSER) == true
    } else {
        // Resolve locally against an unclaimed host without opening a page.
        val web = Intent(Intent.ACTION_VIEW, "https://browser.invalid/".toUri())
            .addCategory(Intent.CATEGORY_BROWSABLE)
        packageManager.resolveActivity(web, PackageManager.MATCH_DEFAULT_ONLY)
            ?.activityInfo?.packageName == packageName
    }
}.getOrDefault(false)

@Composable
internal fun DefaultBrowserRow() {
    val context = LocalContext.current
    var held by remember { mutableStateOf(context.isDefaultBrowser()) }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        held = context.isDefaultBrowser()
    }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { held = context.isDefaultBrowser() }
    MenuRow(if (held) Icons.Rounded.Check else Icons.Rounded.Settings,
        if (held) "標準ブラウザに設定済み" else "標準ブラウザに設定") {
        if (!held && Build.VERSION.SDK_INT >= 29) {
            val launched = runCatching {
                val roles = context.getSystemService(RoleManager::class.java)
                if (roles == null || !roles.isRoleAvailable(RoleManager.ROLE_BROWSER)) return@runCatching false
                request.launch(roles.createRequestRoleIntent(RoleManager.ROLE_BROWSER))
                true
            }.getOrDefault(false)
            if (launched) return@MenuRow
        }
        for (action in listOf(Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS, Settings.ACTION_SETTINGS)) {
            if (runCatching { context.startActivity(Intent(action)) }.isSuccess) return@MenuRow
        }
        Toast.makeText(context, "端末の設定から標準のブラウザアプリを選択してください", Toast.LENGTH_LONG).show()
    }
}
