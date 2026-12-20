package jp.kaze.browser.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal val providers = linkedMapOf(
    "duckduckgo" to "DuckDuckGo", "google" to "Google", "bing" to "Bing",
    "yahoojapan" to "Yahoo! JAPAN", "brave" to "Brave Search", "ecosia" to "Ecosia",
    "wikipedia" to "Wikipedia（日本語）", "hesearch" to "HeSearch"
)

@Composable
internal fun ReadingPane(state: BrowserState, tab: Tab) {
    val source = tab.source
    val size = if (source == null) state.textSize else 13
    val text = remember(source, tab.frame, tab.webText) { source ?: tab.frame?.text?.toString() ?: tab.webText }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = state::goBack) { Text("ページに戻る") }
            Spacer(Modifier.weight(1f))
            if (source != null) {
                TextButton(onClick = state::saveSource) { Text("HTML を保存") }
            } else {
                TextButton(onClick = { state.textSize(size - 2) }, enabled = size > 12) { Text("小さく") }
                Text("${size}sp")
                TextButton(onClick = { state.textSize(size + 2) }, enabled = size < 32) { Text("大きく") }
            }
        }
        HorizontalDivider()
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(18.dp)) {
            Text(tab.displayTitle, style = MaterialTheme.typography.titleLarge, maxLines = 3, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(16.dp))
            SelectionContainer {
                Text(text, fontSize = size.sp, lineHeight = (size * 1.7).sp,
                    fontFamily = if (source != null) FontFamily.Monospace else FontFamily.Default)
            }
        }
    }
}
