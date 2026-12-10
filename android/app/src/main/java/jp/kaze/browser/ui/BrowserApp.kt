package jp.kaze.browser.ui

import android.app.Activity
import android.graphics.Bitmap
import android.view.ViewGroup
import android.webkit.WebView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowBack
import androidx.compose.material.icons.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Extension
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.foundation.layout.PaddingValues

@Composable
fun BrowserApp(initialUrl: String?) {
    val context = LocalContext.current
    val state = remember { BrowserState(context) }
    var desktopSite by rememberSaveable { mutableStateOf(false) }

    DisposableEffect(Unit) {
        if (!initialUrl.isNullOrBlank()) state.load(initialUrl)
        onDispose { state.destroy() }
    }

    BackHandler(enabled = state.current.canGoBack) { state.goBack() }

    Box(
        Modifier
            .fillMaxSize()
            .background(
                Brush.verticalGradient(
                    listOf(
                        Color(0xFF070C16),
                        Color(0xFF0B1220),
                    )
                )
            )
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .padding(WindowInsets.statusBars.asPaddingValues())
        ) {
            AddressBar(
                state = state,
                onSubmit = { input ->
                    state.load(input)
                    state.addressFocused = false
                },
            )
            TabStrip(state)
            Box(Modifier.weight(1f)) {
                if (state.current.url.isBlank()) {
                    HomeScreen(onOpen = state::load)
                } else {
                    PageSurface(state, desktopSite)
                }
            }
            BottomToolbar(state)
        }

        if (state.menuOpen) {
            MenuSheet(
                state = state,
                desktopSite = desktopSite,
                onDesktopSite = { enabled ->
                    desktopSite = enabled
                    state.reload()
                },
            )
        }
    }
}

@Composable
private fun AddressBar(state: BrowserState, onSubmit: (String) -> Unit) {
    val keyboard = LocalSoftwareKeyboardController.current
    var field by remember { mutableStateOf("") }
    var focused by remember { mutableStateOf(false) }
    val showingCurrent = !focused

    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 8.dp),
        shape = RoundedCornerShape(24.dp),
        color = Color(0xFF111A2B),
        tonalElevation = 2.dp,
    ) {
        Column {
            Row(
                Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val secure = state.current.url.startsWith("https://") || state.current.url.isBlank()
                Icon(
                    imageVector = if (secure) Icons.Rounded.Lock else Icons.Rounded.Search,
                    contentDescription = null,
                    tint = if (secure) HayateTeal else Color(0xFF94A3B8),
                    modifier = Modifier.size(16.dp),
                )
                Spacer(Modifier.width(10.dp))
                BasicTextField(
                    value = if (focused) field else state.current.url,
                    onValueChange = { field = it },
                    singleLine = true,
                    textStyle = TextStyle(color = Color(0xFFE6EDF7), fontSize = 15.sp),
                    cursorBrush = androidx.compose.ui.graphics.SolidColor(HayateTeal),
                    keyboardOptions = KeyboardOptions(
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Go,
                    ),
                    keyboardActions = KeyboardActions(onGo = {
                        onSubmit(if (focused) field else state.current.url)
                        keyboard?.hide()
                    }),
                    modifier = Modifier
                        .weight(1f)
                        .onFocusChanged { focus ->
                            if (focus.isFocused && !focused) {
                                field = state.current.url
                            }
                            focused = focus.isFocused
                            state.addressFocused = focus.isFocused
                        },
                    decorationBox = { inner ->
                        Box {
                            if (showingCurrent && state.current.url.isBlank()) {
                                Text(
                                    "検索または URL を入力",
                                    color = Color(0xFF64748B),
                                    fontSize = 15.sp,
                                )
                            }
                            inner()
                        }
                    },
                )
                if (state.current.loading) {
                    Icon(
                        Icons.Rounded.Close,
                        contentDescription = "停止",
                        tint = Color(0xFF94A3B8),
                        modifier = Modifier
                            .size(20.dp)
                            .clickable { state.reload() },
                    )
                } else if (showingCurrent && state.current.url.isNotBlank()) {
                    Icon(
                        Icons.Rounded.Refresh,
                        contentDescription = "再読み込み",
                        tint = Color(0xFF94A3B8),
                        modifier = Modifier
                            .size(20.dp)
                            .clickable { state.reload() },
                    )
                }
            }
            if (state.current.loading && state.current.progress > 0f) {
                LinearProgressIndicator(
                    progress = { state.current.progress },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(2.dp),
                    color = HayateTeal,
                    trackColor = Color.Transparent,
                )
            }
        }
    }
}

@Composable
private fun TabStrip(state: BrowserState) {
    LazyRow(
        contentPadding = PaddingValues(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier
            .fillMaxWidth()
            .padding(bottom = 6.dp),
    ) {
        items(state.tabs, key = { it.id }) { tab ->
            val selected = tab.id == state.selectedId
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = if (selected) Color(0xFF1B2740) else Color(0x66111A2B),
                modifier = Modifier
                    .width(168.dp)
                    .clickable { state.select(tab.id) },
            ) {
                Row(
                    Modifier.padding(start = 10.dp, end = 6.dp, top = 7.dp, bottom = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Favicon(tab, selected)
                    Spacer(Modifier.width(8.dp))
                    Text(
                        tab.displayTitle,
                        color = if (selected) Color(0xFFE6EDF7) else Color(0xFF94A3B8),
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(
                        Icons.Rounded.Close,
                        contentDescription = "タブを閉じる",
                        tint = Color(0xFF64748B),
                        modifier = Modifier
                            .size(16.dp)
                            .clip(CircleShape)
                            .clickable { state.close(tab.id) },
                    )
                }
            }
        }
        item {
            Surface(
                shape = CircleShape,
                color = Color(0x66111A2B),
                modifier = Modifier
                    .size(34.dp)
                    .clickable { state.newTab() },
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Add, contentDescription = "新しいタブ", tint = HayateTeal, modifier = Modifier.size(20.dp))
                }
            }
        }
    }
}

@Composable
private fun Favicon(tab: Tab, selected: Boolean) {
    val icon = tab.favicon
    Box(
        Modifier
            .size(18.dp)
            .clip(CircleShape)
            .background(if (selected) HayateTeal.copy(alpha = 0.22f) else Color(0xFF1B2740)),
        contentAlignment = Alignment.Center,
    ) {
        if (icon != null) {
            Image(icon.asImageBitmap(), contentDescription = null, modifier = Modifier.size(14.dp))
        } else {
            Text(
                tab.displayTitle.take(1).uppercase(),
                color = if (selected) HayateTeal else Color(0xFF94A3B8),
                fontSize = 9.sp,
                fontWeight = FontWeight.SemiBold,
            )
        }
    }
}

@Composable
private fun PageSurface(state: BrowserState, desktopSite: Boolean) {
    val tab = state.current
    AndroidView(
        modifier = Modifier.fillMaxSize(),
        factory = { context -> android.widget.FrameLayout(context) },
        update = { container ->
            val view: WebView = state.viewFor(tab)
            val ua = if (desktopSite) {
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 HayateMobile/0.1.7"
            } else {
                view.settings.userAgentString.substringBefore(" HayateMobile/").trim() + " HayateMobile/0.1.7"
            }
            if (view.settings.userAgentString != ua) view.settings.userAgentString = ua
            if (view.parent !== container) {
                (view.parent as? ViewGroup)?.removeView(view)
                container.removeAllViews()
                container.addView(view)
            }
        },
    )
}

@Composable
private fun HomeScreen(onOpen: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    Column(
        Modifier
            .fillMaxSize()
            .padding(horizontal = 24.dp, vertical = 18.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.weight(0.6f))
        Text("Hayate", fontSize = 56.sp, fontWeight = FontWeight.Light, color = Color(0xFFE6EDF7))
        Text("風のように軽いブラウザ", color = Color(0xFF7C8BA3), fontSize = 13.sp)
        Spacer(Modifier.height(28.dp))
        Surface(
            shape = RoundedCornerShape(22.dp),
            color = Color(0xFF111A2B),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.Search, contentDescription = null, tint = Color(0xFF64748B), modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(10.dp))
                BasicTextField(
                    value = query,
                    onValueChange = { query = it },
                    singleLine = true,
                    textStyle = TextStyle(color = Color(0xFFE6EDF7), fontSize = 15.sp),
                    cursorBrush = androidx.compose.ui.graphics.SolidColor(HayateTeal),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text, imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { if (query.isNotBlank()) onOpen(query) }),
                    modifier = Modifier.weight(1f),
                    decorationBox = { inner ->
                        Box {
                            if (query.isEmpty()) Text("検索", color = Color(0xFF64748B), fontSize = 15.sp)
                            inner()
                        }
                    },
                )
            }
        }
        Spacer(Modifier.height(22.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.fillMaxWidth()) {
            QuickLink("GitHub", Color(0xFF1F2937), Modifier.weight(1f)) { onOpen("https://github.com") }
            QuickLink("Wikipedia", Color(0xFF334155), Modifier.weight(1f)) { onOpen("https://ja.wikipedia.org") }
        }
        Spacer(Modifier.height(12.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.fillMaxWidth()) {
            QuickLink("DuckDuckGo", Color(0xFF0F766E), Modifier.weight(1f)) { onOpen("https://duckduckgo.com") }
            QuickLink("はてな", Color(0xFF1E3A5F), Modifier.weight(1f)) { onOpen("https://b.hatena.ne.jp") }
        }
        Spacer(Modifier.weight(1f))
    }
}

@Composable
private fun QuickLink(label: String, accent: Color, modifier: Modifier, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(18.dp),
        color = Color(0xFF111A2B),
        modifier = modifier
            .height(76.dp)
            .clickable(onClick = onClick),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.SpaceBetween) {
            Box(
                Modifier
                    .size(10.dp)
                    .clip(CircleShape)
                    .background(accent)
            )
            Text(label, color = Color(0xFFE6EDF7), fontSize = 14.sp)
        }
    }
}

@Composable
private fun BottomToolbar(state: BrowserState) {
    Surface(color = Color(0xFF0B1220), tonalElevation = 0.dp) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(
                    bottom = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding() + 4.dp,
                    top = 4.dp,
                )
                .padding(horizontal = 10.dp),
            horizontalArrangement = Arrangement.SpaceAround,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ToolButton(Icons.Rounded.ArrowBack, "戻る", state.current.canGoBack) { state.goBack() }
            ToolButton(Icons.Rounded.ArrowForward, "進む", state.current.canGoForward) { state.goForward() }
            ToolButton(Icons.Rounded.Home, "ホーム", true) { state.home() }
            ToolButton(Icons.Rounded.Add, "タブ", true) { state.newTab() }
            ToolButton(Icons.Rounded.MoreVert, "メニュー", true) { state.menuOpen = true }
        }
    }
}

@Composable
private fun ToolButton(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, enabled: Boolean, onClick: () -> Unit) {
    val tint = if (enabled) Color(0xFFE6EDF7) else Color(0xFF475569)
    Box(
        Modifier
            .size(44.dp)
            .clip(CircleShape)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = label, tint = tint, modifier = Modifier.size(22.dp))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MenuSheet(state: BrowserState, desktopSite: Boolean, onDesktopSite: (Boolean) -> Unit) {
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = { state.menuOpen = false },
        sheetState = sheetState,
        containerColor = Color(0xFF0F1727),
    ) {
        Column(Modifier.padding(bottom = 28.dp)) {
            MenuRow(Icons.Rounded.Add, "新しいタブ") { state.menuOpen = false; state.newTab() }
            MenuRow(Icons.Rounded.History, "履歴") { state.menuOpen = false }
            MenuRow(Icons.Rounded.Extension, "拡張機能") { state.menuOpen = false; state.settingsOpen = true }
            MenuRow(Icons.Rounded.Shield, "プライバシー") { state.menuOpen = false }
            HorizontalDivider(color = Color(0xFF1B2740))
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.Settings, contentDescription = null, tint = Color(0xFF94A3B8), modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(14.dp))
                Text("デスクトップ版サイト", color = Color(0xFFE6EDF7), fontSize = 15.sp, modifier = Modifier.weight(1f))
                Switch(checked = desktopSite, onCheckedChange = onDesktopSite)
            }
            MenuRow(Icons.Rounded.Settings, "設定") { state.menuOpen = false; state.settingsOpen = true }
            if (state.settingsOpen) {
                Text(
                    "拡張機能（uBlock Origin など）は Rust エンジン統合後に有効になります。",
                    color = Color(0xFF64748B),
                    fontSize = 12.sp,
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp),
                )
            }
        }
    }
}

@Composable
private fun MenuRow(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 20.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = Color(0xFF94A3B8), modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(14.dp))
        Text(label, color = Color(0xFFE6EDF7), fontSize = 15.sp)
    }
}