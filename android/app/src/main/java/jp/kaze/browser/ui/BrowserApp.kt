package jp.kaze.browser.ui

import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.*
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.automirrored.rounded.List
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import kotlinx.coroutines.delay
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle

@Composable
fun BrowserApp(initialUrl: String?, incoming: kotlinx.coroutines.flow.Flow<String>) {
    val context = LocalContext.current
    val state = remember { BrowserState(context) }
    val tab = state.current
    val focus = LocalFocusManager.current
    var download by remember { mutableStateOf<Tab?>(null) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("*/*")) { uri ->
        download?.let { state.finishDownload(it, uri) }
        download = null
    }
    LaunchedEffect(tab, tab.download) {
        if (download == null) tab.download?.let { download = tab; save.launch(it) }
    }
    DisposableEffect(Unit) {
        state.start(initialUrl)
        onDispose { state.destroy() }
    }
    LaunchedEffect(incoming) {
        incoming.collect { url ->
            state.panel = ""
            if (state.current.url.isNotEmpty()) state.newTab()
            state.load(url)
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { state.saveSession() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(tab, lifecycle, tab.pending, tab.field, tab.reader, tab.media) {
        if (!tab.pending || tab.field != null || tab.reader || tab.media != null) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (tab.pending) {
                delay(100)
                state.tick(tab)
            }
        }
    }
    LaunchedEffect(tab, tab.url, state.panel) { focus.clearFocus() }
    BackHandler(enabled = tab.url.isNotEmpty() || state.tabs.size > 1) { state.goBack() }

    Column(Modifier.fillMaxSize().background(HayateInk).statusBarsPadding().imePadding()) {
        val submit: (String) -> Unit = { focus.clearFocus(); if (it.isNotBlank()) state.load(it) }
        if (!state.bottomAddress && !tab.finding) AddressBar(state, submit)
        if (state.tabs.size > 1 && !tab.finding) TabStrip(state)
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                tab.url.isEmpty() -> HomeScreen(state, state::load)
                tab.error.isNotEmpty() -> Column(Modifier.padding(24.dp).verticalScroll(rememberScrollState())) {
                    Text(tab.error, style = MaterialTheme.typography.titleMedium)
                    TextButton(onClick = state::reload) { Text("再読み込み") }
                    TextButton(onClick = state::goBack) { Text("戻る") }
                }
                tab.reader -> Column(Modifier.verticalScroll(rememberScrollState()).padding(20.dp)) {
                    TextButton(onClick = { tab.reader = false }) { Text("ページに戻る") }
                    Text(tab.displayTitle, style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.height(20.dp))
                    SelectionContainer { Text(tab.frame?.text.toString(), fontSize = state.textSize.sp, lineHeight = (state.textSize * 1.8).sp) }
                }
                else -> key(tab.id, tab.desktop) {
                    AndroidView(factory = { NativePage(it, state, tab) }, modifier = Modifier.fillMaxSize(),
                        update = { it.display(tab.frame, tab.displayTitle, if (tab.finding) tab.matches else emptyList(), tab.matchIndex) })
                }
            }
        }
        if (tab.finding) FindBar(tab) else if (state.bottomAddress) AddressBar(state, submit)
        BottomToolbar(state)
    }
    if (state.panel.isNotEmpty()) MenuSheet(state)
    tab.media?.let { file -> MediaPlayerDialog(file) { tab.media = null } }
    PageForms(tab, state)
}

@Composable
private fun AddressBar(state: BrowserState, onSubmit: (String) -> Unit) {
    val keyboard = LocalSoftwareKeyboardController.current
    var field by remember { mutableStateOf(TextFieldValue()) }
    var focused by remember { mutableStateOf(false) }
    val showingCurrent = !focused
    val focusManager = LocalFocusManager.current
    BackHandler(enabled = focused) { focusManager.clearFocus() }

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
                Modifier.heightIn(min = 48.dp).padding(start = 14.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val secure = state.current.url.startsWith("https://")
                Icon(
                    imageVector = if (secure) Icons.Rounded.Lock else Icons.Rounded.Search,
                    contentDescription = null,
                    tint = if (secure) HayateTeal else Color(0xFF94A3B8),
                    modifier = Modifier.size(16.dp),
                )
                Spacer(Modifier.width(10.dp))
                BasicTextField(
                    value = if (focused) field else TextFieldValue(state.current.url),
                    onValueChange = { field = it },
                    singleLine = true,
                    textStyle = TextStyle(color = Color(0xFFE6EDF7), fontSize = 15.sp),
                    cursorBrush = androidx.compose.ui.graphics.SolidColor(HayateTeal),
                    keyboardOptions = KeyboardOptions(
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Go,
                    ),
                    keyboardActions = KeyboardActions(onGo = {
                        onSubmit(if (focused) field.text else state.current.url)
                        keyboard?.hide()
                    }),
                    modifier = Modifier
                        .weight(1f)
                        .onFocusChanged { focus ->
                            if (focus.isFocused && !focused) {
                                field = TextFieldValue(state.current.url, TextRange(0, state.current.url.length))
                            }
                            focused = focus.isFocused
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
                if (focused && field.text.isNotEmpty()) {
                    IconButton(onClick = { field = TextFieldValue() }) { Icon(Icons.Rounded.Close, "入力を消去") }
                } else if (state.current.loading) {
                    Icon(
                        Icons.Rounded.Close,
                        contentDescription = "停止",
                        tint = Color(0xFF94A3B8),
                        modifier = Modifier
                            .size(48.dp)
                            .clickable { state.reload() }.padding(14.dp),
                    )
                } else if (showingCurrent && state.current.url.isNotBlank()) {
                    Icon(
                        Icons.Rounded.Refresh,
                        contentDescription = "再読み込み",
                        tint = Color(0xFF94A3B8),
                        modifier = Modifier
                            .size(48.dp)
                            .clickable { state.reload() }.padding(14.dp),
                    )
                }
            }
            val typed = field.text.trim()
            if (focused && typed.isNotEmpty() && typed != state.current.url) {
                val candidates = (state.bookmarks.asSequence() + state.history.asSequence())
                    .filter { it.title.contains(typed, true) || it.url.contains(typed, true) }
                    .distinctBy { it.url }.take(4).toList()
                Column(Modifier.heightIn(max = 144.dp).verticalScroll(rememberScrollState())) {
                    candidates.forEach { entry ->
                        Row(Modifier.fillMaxWidth().clickable { onSubmit(entry.url); keyboard?.hide() }
                            .padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Rounded.Search, null, tint = HayateTeal, modifier = Modifier.size(18.dp))
                            Column(Modifier.padding(start = 10.dp)) {
                                Text(entry.title, maxLines = 1, fontSize = 14.sp, overflow = TextOverflow.Ellipsis)
                                Text(entry.url, maxLines = 1, fontSize = 12.sp, color = HayateTeal, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
            }
            if (state.current.loading) {
                LinearProgressIndicator(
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
    val list = rememberLazyListState()
    LaunchedEffect(state.selectedId) { list.scrollToItem(state.tabs.indexOf(state.current)) }
    LazyRow(
        state = list,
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
    Box(
        Modifier
            .size(18.dp)
            .clip(CircleShape)
            .background(if (selected) HayateTeal.copy(alpha = 0.22f) else Color(0xFF1B2740)),
        contentAlignment = Alignment.Center,
    ) {
        Text(tab.displayTitle.take(1).uppercase(), color = HayateTeal, fontSize = 10.sp)
    }
}

@Composable
private fun HomeScreen(state: BrowserState, onOpen: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 24.dp, vertical = 18.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(16.dp))
        Image(androidx.compose.ui.res.painterResource(jp.kaze.browser.R.drawable.hayate), null, Modifier.size(72.dp))
        Text("Hayate", fontSize = 56.sp, fontWeight = FontWeight.Light, color = Color(0xFFE6EDF7))
        Text("Hayate Engine  /  Rust", color = HayateTeal, fontSize = 13.sp)
        TextButton(onClick = { state.panel = "保護" }) {
            Icon(Icons.Rounded.Lock, "通信保護", Modifier.size(18.dp))
            Text(if (state.protect) "  広告・トラッカーを ${state.blocked} 件ブロック" else "  通信保護はオフ")
        }
        Spacer(Modifier.height(8.dp))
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
        Spacer(Modifier.height(14.dp))
        state.bookmarks.take(5).forEach { entry ->
            MenuRow(Icons.Rounded.FavoriteBorder, entry.title) { onOpen(entry.url) }
        }
        TextButton(onClick = { onOpen("hayate:home") }) { Text("Hayate ホームをエンジンで開く") }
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
                .navigationBarsPadding()
                .pointerInput(state.gestures, state.selectedId) {
                    if (!state.gestures) return@pointerInput
                    var distance = 0f
                    detectHorizontalDragGestures(
                        onDragStart = { distance = 0f },
                        onDragEnd = {
                            if (distance > 56.dp.toPx()) state.adjacent(-1)
                            if (distance < -56.dp.toPx()) state.adjacent(1)
                        },
                        onHorizontalDrag = { change, delta -> change.consume(); distance += delta }
                    )
                }
                .padding(
                    bottom = 4.dp,
                    top = 4.dp,
                )
                .padding(horizontal = 4.dp),
            horizontalArrangement = Arrangement.SpaceAround,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ToolButton(Icons.AutoMirrored.Rounded.ArrowBack, "戻る", state.current.url.isNotEmpty() || state.tabs.size > 1) { state.goBack() }
            ToolButton(Icons.AutoMirrored.Rounded.ArrowForward, "進む", state.current.forward.isNotEmpty()) { state.goForward() }
            ToolButton(Icons.Rounded.Home, "ホーム", true) { state.home() }
            Box(Modifier.size(48.dp).semantics { contentDescription = "タブ一覧" }.clickable { state.panel = "タブ一覧" }, contentAlignment = Alignment.Center) {
                Text(state.tabs.size.toString(), modifier = Modifier.border(1.5.dp, HayateTeal, RoundedCornerShape(6.dp))
                    .padding(horizontal = 7.dp, vertical = 2.dp), color = HayateTeal, fontSize = 13.sp)
            }
            ToolButton(Icons.Rounded.Add, "新しいタブ", true) { state.newTab() }
            ToolButton(Icons.Rounded.MoreVert, "メニュー", true) { state.panel = "メニュー" }
        }
    }
}

@Composable
private fun ToolButton(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, enabled: Boolean, onClick: () -> Unit) {
    val tint = if (enabled) Color(0xFFE6EDF7) else Color(0xFF475569)
    Box(
        Modifier
            .size(48.dp)
            .clip(CircleShape)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = label, tint = tint, modifier = Modifier.size(22.dp))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MenuSheet(state: BrowserState) {
    val tab = state.current
    val close = { state.panel = "" }
    ModalBottomSheet(onDismissRequest = close,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = Color(0xFF0F1727)) {
        key(state.panel) {
            Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 28.dp)) {
                if (state.panel != "メニュー") {
                    MenuRow(Icons.AutoMirrored.Rounded.ArrowBack, state.panel) { state.panel = "メニュー" }
                    HorizontalDivider()
                }
                when (state.panel) {
                    "タブ一覧" -> {
                        MenuRow(Icons.Rounded.Add, "新しいタブ") { close(); state.newTab() }
                        if (state.closed.isNotEmpty()) MenuRow(Icons.Rounded.Refresh, "閉じたタブを開き直す") { close(); state.reopen() }
                        state.tabs.toList().forEach { item ->
                            Row(Modifier.fillMaxWidth().clickable { close(); state.select(item.id) }.padding(start = 16.dp),
                                verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f)) {
                                    Text(item.displayTitle, color = if (item == tab) HayateTeal else Color.White,
                                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    if (item.url.isNotEmpty()) Text(item.url, maxLines = 1, fontSize = 12.sp, overflow = TextOverflow.Ellipsis)
                                }
                                IconButton(onClick = { state.close(item.id) }) { Icon(Icons.Rounded.Close, "タブを閉じる") }
                            }
                        }
                    }
                    "リンク" -> {
                        val url = state.link
                        Text(url, Modifier.padding(16.dp), color = HayateTeal, maxLines = 4, overflow = TextOverflow.Ellipsis)
                        MenuRow(Icons.Rounded.Add, "新しいタブで開く") { close(); state.newTab(url) }
                        MenuRow(Icons.Rounded.Edit, "リンクをコピー") { close(); state.copy(url) }
                        MenuRow(Icons.Rounded.Share, "リンクを共有") { close(); state.share(url) }
                    }
                    "ページ操作", "メニュー" -> {
                        if (tab.frame != null) {
                            MenuRow(Icons.Rounded.FavoriteBorder, if (state.bookmarks.any { it.url == tab.url }) "ブックマークを解除" else "ブックマークに追加") { state.bookmark(); close() }
                            MenuRow(Icons.Rounded.Search, "ページ内検索") { close(); tab.reader = false; tab.finding = true }
                            MenuRow(Icons.Rounded.Edit, "URL をコピー") { close(); state.copy(tab.url) }
                            MenuRow(Icons.Rounded.Share, "共有") { close(); state.share() }
                            MenuRow(Icons.AutoMirrored.Rounded.List, if (tab.reader) "ページに戻る" else "テキスト表示") { tab.reader = !tab.reader; close() }
                            MenuRow(Icons.Rounded.Build, if (tab.desktop) "モバイル版に戻す" else "デスクトップ版サイト") {
                                close()
                                tab.desktop = !tab.desktop
                                tab.width = 0
                                tab.zoom = 1f
                                state.load(tab.url, false)
                            }
                            HorizontalDivider()
                        }
                        MenuRow(Icons.Rounded.Star, "ブックマーク") { state.panel = "ブックマーク" }
                        MenuRow(Icons.Rounded.DateRange, "履歴") { state.panel = "履歴" }
                        MenuRow(Icons.Rounded.AddCircle, "拡張機能") { state.panel = "拡張機能"; state.extension("extensions") }
                        MenuRow(Icons.Rounded.Lock, "プライバシーと通信保護") { state.panel = "保護" }
                        MenuRow(Icons.Rounded.Settings, "設定") { state.panel = "設定" }
                        MenuRow(Icons.Rounded.Info, "Hayate 0.4.2 ・ ライセンス") { close(); state.load("hayate:licenses") }
                    }
                    "履歴", "ブックマーク" -> {
                        val list = if (state.panel == "履歴") state.history else state.bookmarks
                        var filter by remember { mutableStateOf("") }
                        OutlinedTextField(filter, { filter = it }, Modifier.fillMaxWidth().padding(12.dp), singleLine = true,
                            placeholder = { Text("タイトル・URL で検索") })
                        val results = list.filter { it.title.contains(filter, true) || it.url.contains(filter, true) }
                        if (results.isEmpty()) Text("該当するページはありません", Modifier.padding(20.dp))
                        results.forEach { entry ->
                            Row(Modifier.fillMaxWidth().padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f).clickable { close(); state.load(entry.url) }.padding(vertical = 12.dp)) {
                                    Text(entry.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(entry.url, color = HayateTeal, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                                IconButton(onClick = { state.removeEntry(entry, state.panel == "履歴") }) {
                                    Icon(Icons.Rounded.Delete, "一覧から削除")
                                }
                            }
                        }
                    }
                    "設定" -> {
                        DefaultBrowserRow()
                        Row(Modifier.padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("アドレス欄を下に配置", Modifier.weight(1f))
                            Switch(state.bottomAddress, state::setAddressPosition)
                        }
                        Row(Modifier.padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("スワイプ操作", Modifier.weight(1f))
                            Switch(state.gestures, state::toggleGestures)
                        }
                        Text("左右の端から内側へスワイプで戻る・進む。ページ先頭で下に引くと更新。下のバーを左右に払うとタブを切り替えます。", Modifier.padding(horizontal = 18.dp), fontSize = 13.sp)
                        Row(Modifier.padding(18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("次回起動時にタブを復元", Modifier.weight(1f))
                            Switch(state.restore, state::restoreTabs)
                        }
                        Text("テキスト表示の文字サイズ  ${state.textSize}", Modifier.padding(horizontal = 18.dp))
                        Slider(state.textSize.toFloat(), { state.textSize(it.toInt()) },
                            Modifier.padding(horizontal = 18.dp), valueRange = 12f..32f, steps = 19)
                    }
                    "保護" -> {
                        Row(Modifier.padding(18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("広告・トラッカーをブロック", Modifier.weight(1f))
                            Switch(state.protect, { state.protection(it) })
                        }
                        Text("内蔵の通信ルールで起動後に ${state.blocked} 件をブロック", Modifier.padding(horizontal = 18.dp))
                        MenuRow(Icons.Rounded.Delete, "履歴とサイトデータを削除") { state.panel = "削除の確認" }
                    }
                    "削除の確認" -> {
                        Text("すべてのタブを閉じて履歴、Cookie、サイトの保存データを削除します。ブックマークは残ります。", Modifier.padding(18.dp))
                        MenuRow(Icons.Rounded.Delete, "削除する") { state.clear() }
                    }
                    "拡張機能" -> Extensions(state)
                }
            }
        }
    }
}

@Composable
private fun Extensions(state: BrowserState) {
    var url by remember { mutableStateOf("https://addons.mozilla.org/firefox/addon/ublock-origin/") }
    Column(Modifier.padding(18.dp)) {
        Text("ストアの掲載ページから署名を検証して追加します。対応する拡張機能のAPIには制限があります。変更は再読み込み後に反映されます。")
        OutlinedTextField(url, { url = it }, label = { Text("ストアの URL") }, singleLine = true)
        Button(onClick = { state.extension("prepare", url) }, enabled = !state.busy && state.install == null) { Text("権限を確認") }
        if (state.busy) LinearProgressIndicator()
        state.install?.let { req ->
            Text(req.getString("name") + "  " + req.getString("version"), fontWeight = FontWeight.Bold)
            val permissions = req.getJSONObject("permissions")
            Text("必須の権限  " + permissions.getJSONArray("required").join("、"))
            Text("任意の権限  " + permissions.getJSONArray("optional").join("、"))
            Row {
                Button(onClick = { state.extension("confirm") }) { Text("許可して追加") }
                TextButton(onClick = { state.extension("decline") }) { Text("キャンセル") }
            }
        }
        repeat(state.extensions.length()) { index ->
            val entry = state.extensions.getJSONObject(index)
            val id = entry.getString("id")
            val store = entry.getString("store")
            HorizontalDivider()
            Text(entry.getString("name") + "  " + entry.getString("version"))
            Row {
                Switch(entry.getBoolean("enabled"), { state.extension("toggle", id, store, it) }, enabled = !state.busy)
                TextButton(onClick = { state.extension("remove", id, store) }, enabled = !state.busy) { Text("削除") }
            }
        }
    }
}

@Composable
internal fun MenuRow(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, onClick: () -> Unit) {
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
@Composable
private fun FindBar(tab: Tab) {
    val requester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { requester.requestFocus() }
    LaunchedEffect(tab.query, tab.frame) {
        val query = tab.query
        val frame = tab.frame
        val hits = withContext(Dispatchers.Default) { pageMatches(frame?.text ?: "", query) }
        tab.matches = hits
        if (tab.matchIndex !in hits.indices) tab.matchIndex = 0
    }
    val count = tab.matches.size
    fun step(delta: Int) {
        keyboard?.hide()
        if (count > 0) tab.matchIndex = (tab.matchIndex + delta + count) % count
    }
    Row(Modifier.fillMaxWidth().padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        BasicTextField(tab.query, {
            tab.query = it.take(256)
            tab.matchIndex = 0
        }, Modifier.weight(1f).focusRequester(requester), singleLine = true,
            cursorBrush = androidx.compose.ui.graphics.SolidColor(HayateTeal),
            textStyle = TextStyle(color = Color.White, fontSize = 16.sp),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { step(1) }),
            decorationBox = { inner ->
                Box {
                    if (tab.query.isEmpty()) Text("ページ内検索", color = Color.LightGray)
                    inner()
                }
            })
        Text(if (count == 0) "0 件" else "${tab.matchIndex + 1} / $count", color = HayateTeal, fontSize = 12.sp)
        ToolButton(Icons.Rounded.KeyboardArrowUp, "前の一致", count > 0) { step(-1) }
        ToolButton(Icons.Rounded.KeyboardArrowDown, "次の一致", count > 0) { step(1) }
        ToolButton(Icons.Rounded.Close, "検索を終了", true) { tab.finding = false }
    }
}
