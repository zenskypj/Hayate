package jp.kaze.browser.ui

import androidx.core.net.toUri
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.*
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
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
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
fun BrowserApp(initialUrl: String?, incoming: kotlinx.coroutines.flow.Flow<String>, standalone: Boolean = false) {
    val context = LocalContext.current
    val state = remember { BrowserState(context, standalone) }
    val dark = when (state.theme) {
        0 -> isSystemInDarkTheme()
        2 -> false
        else -> true
    }
    HayateTheme(dark, state.palette) {
        Surface(Modifier.fillMaxSize()) { BrowserContent(state, initialUrl, incoming) }
    }
}

@Composable
private fun BrowserContent(state: BrowserState, initialUrl: String?, incoming: kotlinx.coroutines.flow.Flow<String>) {
    val tab = state.current
    val focus = LocalFocusManager.current
    SystemPicker(state)
    AccessDialog(state)
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { state.access.resumed = true }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { state.access.resumed = false }
    DisposableEffect(tab) {
        onDispose { state.access.cancel(tab) }
    }
    LaunchedEffect(tab, tab.site) {
        val request = tab.site ?: return@LaunchedEffect
        state.handleSite(tab, request)
    }
    LaunchedEffect(tab, tab.useWeb, tab.url) { state.openWeb(tab) }
    LaunchedEffect(tab, tab.finding) { if (!tab.finding) tab.web?.clearMatches() }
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
            state.appPrompt?.let { state.resolveApp(it, false) }
            if (state.current.url.isNotEmpty()) state.newTab()
            state.load(url)
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { state.saveSession() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(tab, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            watchPageUpdates(tab) { state.tick(tab) }
        }
    }
    LaunchedEffect(tab, tab.url, state.panel) {
        if (tab.web == null || state.panel.isNotEmpty()) focus.clearFocus()
    }
    BackHandler(enabled = tab.url.isNotEmpty() || state.tabs.size > 1) { state.goBack() }

    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top))
            .imePadding()
    ) {
        val submit: (String) -> Unit = { focus.clearFocus(); if (it.isNotBlank()) state.load(it) }
        if (state.standalone) WebAppBar(state)
        else if (!state.bottomAddress && !tab.finding) AddressBar(state, submit)
        if (state.showStrip && state.tabs.size > 1 && !tab.finding) TabStrip(state)
        Box(Modifier.weight(1f).fillMaxWidth().clipToBounds()) {
            when {
                tab.url.isEmpty() -> HomeScreen(state, state::load)
                tab.error.isNotEmpty() -> Column(Modifier.padding(24.dp).verticalScroll(rememberScrollState())) {
                    Text(tab.error, style = MaterialTheme.typography.titleMedium)
                    TextButton(onClick = state::reload) { Text("再読み込み") }
                    TextButton(onClick = state::goBack) { Text("戻る") }
                }
                tab.reader || tab.source != null -> key(tab.id, tab.source != null) { ReadingPane(state, tab) }
                tab.recovery -> Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                    Text("直前の本文")
                    Button(onClick = state::toggleWeb) { Text("WebView で開く") }
                    Text(tab.frame?.text.toString())
                }
                tab.useWeb -> tab.web?.let { view -> key(view) { WebPane(tab, view) } }
                else -> key(tab.id, tab.desktop) {
                    AndroidView(factory = { NativePage(it, state, tab) }, modifier = Modifier.fillMaxSize(),
                        update = { it.display(tab.frame, tab.displayTitle, if (tab.finding) tab.matches else emptyList(), tab.matchIndex) })
                }
            }
        }
        if (!tab.useWeb && !tab.reader && tab.source == null && !tab.finding && googleResults(tab.url)) {
            SearchRecovery(state, tab)
        }
        if (state.standalone) Spacer(Modifier.navigationBarsPadding())
        else {
            if (tab.finding) FindBar(tab) else if (state.bottomAddress) AddressBar(state, submit)
            BottomToolbar(state)
        }
    }
    if (state.panel.isNotEmpty()) MenuSheet(state)
    tab.media?.let { file -> MediaPlayerDialog(file) { tab.media = null } }
    state.appPrompt?.let { AppPrompt(state, it) }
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
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .then(if (focused) Modifier.border(2.dp, MaterialTheme.colorScheme.primary, RoundedCornerShape(24.dp)) else Modifier),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surface,
        tonalElevation = 2.dp,
    ) {
        Column {
            Box {
                Row(
                    Modifier.heightIn(min = 48.dp).padding(start = 14.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (state.current.useWeb && !focused) {
                        Text(if (state.current.compatibility) "WebView・一時" else "WebView", color = MaterialTheme.colorScheme.primary, fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(end = 8.dp))
                    }
                    val secure = state.current.url.startsWith("https://") && state.current.error.isEmpty()
                    Icon(
                        imageVector = if (secure) Icons.Rounded.Lock else Icons.Rounded.Search,
                        contentDescription = null,
                        tint = if (secure) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(Modifier.width(10.dp))
                    BasicTextField(
                        value = if (focused) field else TextFieldValue(state.current.url),
                        onValueChange = { field = it },
                        singleLine = true,
                        textStyle = TextStyle(color = MaterialTheme.colorScheme.onSurface, fontSize = 15.sp),
                        cursorBrush = androidx.compose.ui.graphics.SolidColor(MaterialTheme.colorScheme.primary),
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
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        fontSize = 15.sp,
                                    )
                                }
                                inner()
                            }
                        },
                    )
                    if (focused && field.text.isNotEmpty()) {
                        IconButton(onClick = { field = TextFieldValue() }) { Icon(Icons.Rounded.Close, "入力を消去") }
                    } else if (state.current.loading || (showingCurrent && state.current.url.isNotBlank())) {
                        val loading = state.current.loading
                        Icon(
                            if (loading) Icons.Rounded.Close else Icons.Rounded.Refresh,
                            contentDescription = if (loading) "停止" else "再読み込み",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier
                                .size(48.dp)
                                .clickable { state.reload() }.padding(14.dp),
                        )
                    }
                }
                if (state.current.loading) {
                    LinearProgressIndicator(
                        modifier = Modifier
                            .align(Alignment.BottomCenter).fillMaxWidth()
                            .height(2.dp),
                        color = MaterialTheme.colorScheme.primary,
                        trackColor = Color.Transparent,
                    )
                }
            }
            val typed = field.text.trim()
            if (focused && typed.isNotEmpty() && typed != state.current.url) {
                val candidates = addressCandidates(
                    typed,
                    state.tabs.asSequence().filter { it != state.current }
                        .map { AddressCandidate(it.displayTitle, it.url, it.id) },
                    (state.bookmarks.asSequence() + state.history.asSequence())
                        .map { AddressCandidate(it.title, it.url) },
                )
                Column(Modifier.heightIn(max = 144.dp).verticalScroll(rememberScrollState())) {
                    candidates.forEach { entry ->
                        Row(Modifier.fillMaxWidth().clickable {
                            focusManager.clearFocus()
                            keyboard?.hide()
                            if (entry.tabId != null) state.select(entry.tabId) else onSubmit(entry.url)
                        }
                            .padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Icon(if (entry.tabId != null) Icons.AutoMirrored.Rounded.List else Icons.Rounded.Search,
                                null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
                            Column(Modifier.padding(start = 10.dp)) {
                                Text(if (entry.tabId != null) "タブに移動 · ${entry.title}" else entry.title, maxLines = 1, fontSize = 14.sp, overflow = TextOverflow.Ellipsis)
                                Text(entry.url, maxLines = 1, fontSize = 12.sp, color = MaterialTheme.colorScheme.primary, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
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
                color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface,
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
                        color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(
                        Icons.Rounded.Close,
                        contentDescription = "タブを閉じる",
                        tint = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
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
                color = MaterialTheme.colorScheme.surface,
                modifier = Modifier
                    .size(34.dp)
                    .clickable { state.newTab() },
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Add, contentDescription = "新しいタブ", tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(20.dp))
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
            .background(if (selected) MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.16f) else MaterialTheme.colorScheme.surfaceVariant),
        contentAlignment = Alignment.Center,
    ) {
        Text(tab.displayTitle.take(1).uppercase(), fontSize = 10.sp,
            color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.primary)
    }
}

@Composable
private fun HomeScreen(state: BrowserState, onOpen: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(28.dp))) {
            WindBackdrop(state.palette, Modifier.matchParentSize())
            Column(Modifier.padding(16.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Image(androidx.compose.ui.res.painterResource(jp.kaze.browser.R.drawable.hayate), null,
                        Modifier.size(44.dp).background(Color.White, CircleShape).padding(5.dp))
                    Text("Hayate", Modifier.weight(1f).padding(start = 10.dp), color = Color.White,
                        fontSize = 28.sp, fontWeight = FontWeight.Bold, maxLines = 1)
                    IconButton(onClick = { state.panel = "設定" },
                        modifier = Modifier.background(Color.White.copy(alpha = .15f), CircleShape)) {
                        Icon(Icons.Rounded.Settings, "設定", tint = Color.White)
                    }
                }
                Spacer(Modifier.height(18.dp))
                BasicTextField(
                    value = query,
                    onValueChange = { query = it },
                    singleLine = true,
                    textStyle = TextStyle(color = HayateInk, fontSize = 15.sp),
                    cursorBrush = androidx.compose.ui.graphics.SolidColor(state.palette.ink),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text, imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { if (query.isNotBlank()) onOpen(query) }),
                    modifier = Modifier.fillMaxWidth().background(Color.White, RoundedCornerShape(18.dp)),
                    decorationBox = { inner ->
                        Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                            Box(Modifier.weight(1f)) {
                                if (query.isEmpty()) Text("${providers[state.provider]} で検索",
                                    color = Color(0xFF475569), fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                inner()
                            }
                            IconButton(enabled = query.isNotBlank(), onClick = { onOpen(query) }) {
                                Icon(Icons.Rounded.Search, "検索", tint = state.palette.ink)
                            }
                        }
                    },
                )
            }
        }
        TextButton(onClick = { state.panel = "保護" }) {
            Icon(Icons.Rounded.Lock, "通信保護", Modifier.size(18.dp))
            Text(if (state.protect) "  広告・トラッカーを ${state.blocked} 件ブロック" else "  通信保護はオフ")
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
            QuickLink("ブックマーク", Palette.Sunset, Icons.Rounded.Star, Modifier.weight(1f)) { state.panel = "ブックマーク" }
            QuickLink("履歴", Palette.Mint, Icons.Rounded.DateRange, Modifier.weight(1f)) { state.panel = "履歴" }
            QuickLink("タブ", Palette.Iris, Icons.AutoMirrored.Rounded.List, Modifier.weight(1f)) { state.panel = "タブ一覧" }
        }
        if (state.closed.isNotEmpty()) {
            MenuRow(Icons.Rounded.Refresh, "閉じたタブを開き直す") { state.reopen() }
        }
        Text("ショートカット", Modifier.fillMaxWidth().padding(top = 24.dp, bottom = 10.dp), fontWeight = FontWeight.SemiBold)
        val links = (state.bookmarks + listOf(Entry("GitHub", "https://github.com"),
            Entry("Wikipedia", "https://ja.wikipedia.org"), Entry("DuckDuckGo", "https://duckduckgo.com"),
            Entry("はてな", "https://b.hatena.ne.jp"))).distinctBy { it.url.trimEnd('/') }.take(6)
        links.chunked(2).forEach { pair ->
            Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                pair.forEach { page ->
                    Surface(Modifier.weight(1f).clickable { onOpen(page.url) }, shape = RoundedCornerShape(16.dp),
                        color = MaterialTheme.colorScheme.surface) {
                        Column(Modifier.padding(14.dp)) {
                            Text(page.title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.Medium)
                            Text(page.url.toUri().host ?: page.url, color = MaterialTheme.colorScheme.primary, fontSize = 12.sp,
                                maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
        Spacer(Modifier.height(6.dp))
        PalettePicker(state)
        TextButton(onClick = { onOpen("hayate:home") }) { Text("Hayate ホームをエンジンで開く") }
    }
}

@Composable
private fun QuickLink(label: String, palette: Palette, icon: androidx.compose.ui.graphics.vector.ImageVector, modifier: Modifier, onClick: () -> Unit) {
    Surface(onClick = onClick, modifier = modifier, shape = RoundedCornerShape(18.dp),
        color = palette.glow.copy(alpha = .24f)) {
        Column(Modifier.padding(vertical = 12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.size(36.dp).background(palette.ink, CircleShape), contentAlignment = Alignment.Center) {
                Icon(icon, null, tint = Color.White, modifier = Modifier.size(21.dp))
            }
            Spacer(Modifier.height(6.dp))
            Text(label, color = MaterialTheme.colorScheme.onBackground, fontSize = 12.sp, fontWeight = FontWeight.Medium,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun BottomToolbar(state: BrowserState) {
    Surface(color = MaterialTheme.colorScheme.background, tonalElevation = 0.dp) {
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
            ToolButton(Icons.AutoMirrored.Rounded.ArrowForward, "進む", (state.current.webForward || state.current.forward.isNotEmpty())) { state.goForward() }
            ToolButton(Icons.Rounded.Home, "ホーム", true) { state.home() }
            Box(Modifier.size(48.dp).semantics { contentDescription = "タブ一覧" }.clickable { state.panel = "タブ一覧" }, contentAlignment = Alignment.Center) {
                Text(state.tabs.size.toString(), modifier = Modifier.border(1.5.dp, MaterialTheme.colorScheme.primary, RoundedCornerShape(6.dp))
                    .padding(horizontal = 7.dp, vertical = 2.dp), color = MaterialTheme.colorScheme.primary, fontSize = 13.sp)
            }
            IconButton(onClick = { state.newTab() }) {
                Box(Modifier.size(38.dp).background(MaterialTheme.colorScheme.primary, CircleShape),
                    contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Add, "新しいタブ", tint = MaterialTheme.colorScheme.onPrimary)
                }
            }
            ToolButton(Icons.Rounded.MoreVert, "メニュー", true) { state.panel = "メニュー" }
        }
    }
}

@Composable
private fun ToolButton(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, enabled: Boolean, onClick: () -> Unit) {
    val tint = if (enabled) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant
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
        containerColor = MaterialTheme.colorScheme.surface) {
        key(state.panel) {
            if (state.panel in listOf("履歴", "ブックマーク", "タブ一覧")) {
                PageList(state, close)
            } else Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 28.dp)) {
                if (state.panel != "メニュー") {
                    MenuRow(Icons.AutoMirrored.Rounded.ArrowBack, state.panel) {
                        if (state.standalone) close() else state.panel = if (state.panel == "最近閉じたタブ") "タブ一覧" else "メニュー"
                    }
                    HorizontalDivider()
                }
                when (state.panel) {
                    "最近閉じたタブ" -> {
                        state.closed.forEachIndexed { index, item ->
                            Column(Modifier.fillMaxWidth().clickable { close(); state.reopen(index) }
                                .padding(horizontal = 16.dp, vertical = 12.dp)) {
                                Text(item.title.ifBlank { item.url }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(item.url, color = MaterialTheme.colorScheme.primary, fontSize = 12.sp,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                    "タブを整理" -> {
                        Text("現在のタブ以外の ${state.tabs.size - 1} 件を閉じます。入力中の内容は失われます。", Modifier.padding(18.dp))
                        MenuRow(Icons.Rounded.Delete, "他のタブを閉じる") {
                            state.tabs.filter { it != tab }.forEach { state.close(it.id) }
                            close()
                        }
                        MenuRow(Icons.AutoMirrored.Rounded.ArrowBack, "キャンセル") { state.panel = "タブ一覧" }
                    }
                    "リンク" -> {
                        val url = state.link
                        Text(url, Modifier.padding(16.dp), color = MaterialTheme.colorScheme.primary, maxLines = 4, overflow = TextOverflow.Ellipsis)
                        MenuRow(Icons.Rounded.Add, "新しいタブで開く") { close(); state.newTab(url) }
                        MenuRow(Icons.AutoMirrored.Rounded.List, "背景タブに追加") { close(); state.background(url) }
                        MenuRow(Icons.Rounded.Edit, "リンクをコピー") { close(); state.copy(url) }
                        MenuRow(Icons.Rounded.Share, "リンクを共有") { close(); state.share(url) }
                    }
                    "ページ操作", "メニュー" -> {
                        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 18.dp)) {
                            listOf("Hayate", "WebView").forEachIndexed { index, name ->
                                val selected = (tab.webMode || tab.compatibility) == (index == 1)
                                SegmentedButton(
                                    selected = selected,
                                    onClick = { close(); if (!selected) state.toggleWeb() },
                                    shape = SegmentedButtonDefaults.itemShape(index, 2)
                                ) { Text(name) }
                            }
                        }
                        HorizontalDivider()
                        if (tab.frame != null || tab.web != null) {
                            if (!tab.useWeb && googleResults(tab.url))
                                MenuRow(Icons.Rounded.Search, "この検索を WebView で再表示") { close(); state.retrySearch(tab) }
                            if (siteOrigin(tab.url) != null && !tab.loading)
                                MenuRow(Icons.Rounded.Home, "ホーム画面に追加") { state.panel = "ウェブアプリ" }
                            MenuRow(Icons.Rounded.FavoriteBorder, if (state.bookmarks.any { it.url == tab.url }) "ブックマークを解除" else "ブックマークに追加") { state.bookmark(); close() }
                            MenuRow(Icons.Rounded.Search, "ページ内検索") { close(); tab.source = null; tab.reader = false; tab.finding = true }
                            MenuRow(Icons.Rounded.Edit, "URL をコピー") { close(); state.copy(tab.url) }
                            MenuRow(Icons.Rounded.Share, "共有") { close(); state.share() }
                            MenuRow(Icons.AutoMirrored.Rounded.List, if (tab.reader) "ページに戻る" else "テキスト表示") {
                                close()
                                val web = tab.web
                                if (web != null && !tab.reader) web.read(false)
                                else { tab.source = null; tab.finding = false; tab.reader = !tab.reader }
                            }
                            MenuRow(Icons.Rounded.Info, "ページのソースを表示") { close(); state.source() }
                            if (tab.url.startsWith("http")) MenuRow(Icons.Rounded.Add, "タブを複製") { close(); state.openSnapshot(tab.snapshot()) }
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
                        MenuRow(Icons.Rounded.AddCircle, "拡張機能",
                            unavailable = if (tab.webMode || tab.compatibility) "WebView では拡張機能を使えません" else null) {
                            state.panel = "拡張機能"
                            state.extension("extensions")
                        }
                        MenuRow(Icons.Rounded.Lock, "サイトの権限") { state.panel = "サイトの権限" }
                        MenuRow(Icons.Rounded.Lock, "プライバシーと通信保護") { state.panel = "保護" }
                        MenuRow(Icons.Rounded.Settings, "設定") { state.panel = "設定" }
                        MenuRow(Icons.Rounded.Info, "Hayate ${jp.kaze.browser.BuildConfig.VERSION_NAME} ・ ライセンス") { close(); state.load("hayate:licenses") }
                    }

                    "検索エンジン" -> {
                        providers.forEach { (id, name) ->
                            MenuRow(if (state.provider == id) Icons.Rounded.Check else Icons.Rounded.Search, name) {
                                state.chooseProvider(id)
                                state.panel = "設定"
                            }
                        }
                    }
                    "ウェブアプリ" -> InstallWebApp(state, tab)
                    "サイトの権限" -> SiteSettings(state)
                    "設定" -> {
                        DefaultBrowserRow()
                        Text("テーマカラー　${state.palette.label}", Modifier.padding(horizontal = 18.dp), fontWeight = FontWeight.Bold)
                        Box(Modifier.padding(start = 12.dp)) { PalettePicker(state) }
                        val component = remember { runCatching { android.webkit.WebView.getCurrentWebViewPackage() }.getOrNull() }
                        Text("Android System WebView　" + (component?.let { "${it.packageName} ${it.versionName}" } ?: "利用できません") +
                            "\nライセンス　端末設定 › オープンソースライセンス", Modifier.padding(18.dp), fontSize = 12.sp)
                        MenuRow(Icons.Rounded.Search, "検索エンジン　${providers[state.provider]}") { state.panel = "検索エンジン" }
                        Text("外観", Modifier.padding(horizontal = 18.dp), fontWeight = FontWeight.Bold)
                        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 18.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf("端末に合わせる", "ダーク", "ライト").forEachIndexed { index, name ->
                                FilterChip(selected = state.theme == index, onClick = { state.chooseTheme(index) }, label = { Text(name) })
                            }
                        }
                        Row(Modifier.padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("上部にタブを表示", Modifier.weight(1f))
                            Switch(state.showStrip, state::toggleStrip)
                        }
                        Row(Modifier.padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("アドレス欄を下に配置", Modifier.weight(1f))
                            Switch(state.bottomAddress, state::setAddressPosition)
                        }
                        Row(Modifier.padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("スワイプ操作", Modifier.weight(1f))
                            Switch(state.gestures, state::toggleGestures)
                        }
                        Row(Modifier.padding(18.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text("次回起動時にタブを復元")
                                Text("URL、読み位置、デスクトップ版の設定を保存", fontSize = 12.sp)
                            }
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
                        Text("ブロック数　${state.blocked} 件", Modifier.padding(horizontal = 18.dp))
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
private fun PageList(state: BrowserState, close: () -> Unit) {
    val showTabs = state.panel == "タブ一覧"
    val history = state.panel == "履歴"
    var filter by remember { mutableStateOf("") }
    Column(Modifier.fillMaxWidth().padding(bottom = 28.dp)) {
        MenuRow(Icons.AutoMirrored.Rounded.ArrowBack, state.panel) { state.panel = "メニュー" }
        HorizontalDivider()
        OutlinedTextField(filter, { filter = it }, Modifier.fillMaxWidth().padding(12.dp), singleLine = true,
            placeholder = { Text(if (showTabs) "タブを検索" else "タイトル・URL で検索") })
        val terms = remember(filter) { searchTerms(filter) }
        val list = if (history) state.history else state.bookmarks
        val tabs = if (showTabs) state.tabs.filter { matchesPage(it.displayTitle, it.url, terms) } else emptyList()
        val pages = if (showTabs) emptyList() else list.filter { matchesPage(it.title, it.url, terms) }
        key(filter) {
            LazyColumn(Modifier.weight(1f, fill = false)) {
                if (showTabs && filter.isBlank()) item {
                    MenuRow(Icons.Rounded.Add, "新しいタブ") { close(); state.newTab() }
                    if (state.closed.isNotEmpty()) MenuRow(Icons.Rounded.Refresh, "最近閉じたタブ（${state.closed.size}）") {
                        state.panel = "最近閉じたタブ"
                    }
                    if (state.tabs.size > 1) MenuRow(Icons.Rounded.Delete, "他のタブを閉じる") { state.panel = "タブを整理" }
                }
                if (tabs.isEmpty() && pages.isEmpty()) item {
                    Text(if (showTabs) "該当するタブはありません" else "該当するページはありません", Modifier.padding(20.dp))
                }
                items(tabs, key = { it.id }) { tab ->
                    PageRow(tab.displayTitle, tab.url, tab == state.current, { close(); state.select(tab.id) }) {
                        IconButton(onClick = { state.close(tab.id) }) { Icon(Icons.Rounded.Close, "タブを閉じる") }
                    }
                }
                items(pages, key = { it.url }) { entry ->
                    PageRow(entry.title, entry.url, false, { close(); state.load(entry.url) }) {
                        IconButton(onClick = { state.removeEntry(entry, history) }) {
                            Icon(Icons.Rounded.Delete, "一覧から削除")
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PageRow(title: String, url: String, selected: Boolean, open: () -> Unit, action: @Composable () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).clickable(onClick = open).padding(vertical = 12.dp)) {
            Text(title, color = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (url.isNotEmpty()) Text(url, color = MaterialTheme.colorScheme.primary, fontSize = 12.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        action()
    }
}

@Composable
private fun Extensions(state: BrowserState) {
    var url by remember { mutableStateOf("https://addons.mozilla.org/firefox/addon/ublock-origin/") }
    Column(Modifier.padding(18.dp)) {
        Text("一部 API 未対応・再読み込みで反映")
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
internal fun MenuRow(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String,
                     unavailable: String? = null, onClick: () -> Unit) {
    val context = LocalContext.current
    Row(
        Modifier
            .fillMaxWidth()
            .alpha(if (unavailable == null) 1f else 0.38f)
            .semantics { if (unavailable != null) stateDescription = unavailable }
            .clickable(onClickLabel = if (unavailable != null) "理由を表示" else null) {
                if (unavailable == null) onClick()
                else android.widget.Toast.makeText(context, unavailable, android.widget.Toast.LENGTH_SHORT).show()
            }
            .padding(horizontal = 20.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(14.dp))
        Text(label, color = MaterialTheme.colorScheme.onSurface, fontSize = 15.sp)
    }
}
@Composable
private fun FindBar(tab: Tab) {
    val requester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { requester.requestFocus() }
    LaunchedEffect(tab.query, tab.frame, tab.web) {
        val query = tab.query
        tab.web?.let {
            tab.webHits = 0
            if (query.isBlank()) it.clearMatches() else it.findAllAsync(query)
            return@LaunchedEffect
        }
        val frame = tab.frame
        val hits = withContext(Dispatchers.Default) { pageMatches(frame?.text ?: "", query) }
        tab.matches = hits
        if (tab.matchIndex !in hits.indices) tab.matchIndex = 0
    }
    val count = if (tab.web == null) tab.matches.size else tab.webHits
    fun step(delta: Int) {
        keyboard?.hide()
        if (tab.web != null) tab.web?.findNext(delta > 0)
        else if (count > 0) tab.matchIndex = (tab.matchIndex + delta + count) % count
    }
    Row(Modifier.fillMaxWidth().padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        BasicTextField(tab.query, {
            tab.query = it.take(256)
            tab.matchIndex = 0
        }, Modifier.weight(1f).focusRequester(requester), singleLine = true,
            cursorBrush = androidx.compose.ui.graphics.SolidColor(MaterialTheme.colorScheme.primary),
            textStyle = TextStyle(color = MaterialTheme.colorScheme.onSurface, fontSize = 16.sp),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { step(1) }),
            decorationBox = { inner ->
                Box {
                    if (tab.query.isEmpty()) Text("ページ内検索", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    inner()
                }
            })
        Text(if (count == 0) "0 件" else "${tab.matchIndex + 1} / $count", color = MaterialTheme.colorScheme.primary, fontSize = 12.sp)
        ToolButton(Icons.Rounded.KeyboardArrowUp, "前の一致", count > 0) { step(-1) }
        ToolButton(Icons.Rounded.KeyboardArrowDown, "次の一致", count > 0) { step(1) }
        ToolButton(Icons.Rounded.Close, "検索を終了", true) { tab.finding = false }
    }
}

// A fast JNI reply can restore pending before Compose has recomposed. The
// collector must stay alive across that transition, even for a no-paint tick.
internal suspend fun watchPageUpdates(tab: Tab, tick: () -> Unit) {
    snapshotFlow {
        tab.pending && !tab.useWeb && tab.error.isEmpty() && tab.field == null &&
            !tab.reader && tab.source == null && tab.media == null && tab.site == null
    }.collectLatest { running ->
        if (running) while (true) {
            delay(50)
            tick()
        }
    }
}

@Composable
private fun SearchRecovery(state: BrowserState, tab: Tab) {
    val address = tab.url
    var dismissed by remember(tab, address) { mutableStateOf(false) }
    var delayed by remember(tab, address) { mutableStateOf(false) }
    val repeated = tab.frame?.repeatedOverview == true
    val missing = repeated || tab.frame?.hasResultsText != true
    LaunchedEffect(tab, address, missing) {
        delayed = false
        if (missing) {
            delay(6500)
            delayed = true
        }
    }
    if (!dismissed && delayed && missing && tab.field == null) {
        Surface(color = MaterialTheme.colorScheme.surfaceVariant) {
            Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(if (repeated) "重複した読み込み表示を省略しました" else "検索結果が表示されませんか？", Modifier.weight(1f), fontSize = 13.sp)
                TextButton(onClick = { state.retrySearch(tab) }) { Text("WebView で再表示") }
                IconButton(onClick = { dismissed = true }) { Icon(Icons.Rounded.Close, "案内を閉じる") }
            }
        }
    }
}
