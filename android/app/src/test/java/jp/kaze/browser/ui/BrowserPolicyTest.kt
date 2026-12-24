package jp.kaze.browser.ui

import androidx.compose.ui.graphics.luminance
import androidx.compose.runtime.snapshots.Snapshot
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.IOException
import java.io.InputStream

class BrowserPolicyTest {
    @get:Rule val temp = TemporaryFolder()

    @Test fun fastNoPaintTicksKeepPollingUntilThePageSettles() = runBlocking {
        val tab = Tab(8).apply { pending = true }
        var ticks = 0
        val poll = launch {
            watchPageUpdates(tab) {
                ticks++
                tab.pending = false
                if (ticks < 3) tab.pending = true
                Snapshot.sendApplyNotifications()
            }
        }
        withTimeout(3000) { while (ticks < 3) delay(10) }
        delay(150)
        assertEquals(3, ticks)
        tab.reader = true
        tab.pending = true
        Snapshot.sendApplyNotifications()
        delay(120)
        assertEquals(3, ticks)
        tab.reader = false
        Snapshot.sendApplyNotifications()
        withTimeout(3000) { while (ticks < 4) delay(10) }
        poll.cancelAndJoin()
    }

    @Test fun googleRecoveryDoesNotChangeTheDefaultEngine() {
        val tab = Tab(1).apply { url = "https://www.google.com/search?q=test" }
        assertTrue(googleResults(tab.url))
        assertTrue(googleResults("https://google.co.jp/search?hl=ja&q=%E5%B1%B1"))
        for (url in listOf("https://www.google.com.evil.org/search?q=t", "https://google.com/url?q=t",
                "https://www.google.com/search?q=", "https://www.google.com:9443/search?q=t",
                "https://accounts.google.com/search?q=t", "http://www.google.com/search?q=t"))
            assertFalse(url, googleResults(url))
        tab.compatibility = true
        assertTrue(tab.useWeb)
        assertFalse(tab.webMode)
        tab.compatibility = false
        assertFalse(tab.useWeb)
    }

    @Test fun permissionsUseExactHttpsOrigins() {
        assertEquals("https://example.org", siteOrigin("https://EXAMPLE.ORG:443/a?q=1"))
        assertEquals("https://example.org:8443", siteOrigin("https://example.org:8443/"))
        for (invalid in listOf("https://user@example.org", "http://example.org", "file:///a",
                "https://example.org:0", "https://example.org:99999", "https://a\\@evil.org"))
            assertNull(invalid, siteOrigin(invalid))
    }

    @Test fun webAppUsesOnlySameOriginManifestStart() {
        val page = "https://example.org/news/"
        assertEquals("https://example.org/app", webApp(page, "App", "https://example.org/app")?.address)
        for (other in listOf("https://evil.org", "https://example.org:8443", "javascript:alert(1)", "http://example.org"))
            assertEquals(page, webApp(page, "App", other)?.address)
        assertNull(webApp("http://example.org", "App", null))
        assertEquals("example.org", webApp(page, "\u202e", null)?.label)
    }

    @Test fun palettesKeepTextLegibleInBothThemes() {
        for (palette in Palette.entries) {
            assertTrue(palette.label, 1.05f / (palette.ink.luminance() + .05f) >= 4.5f)
            assertTrue(palette.label, 1.05f / (palette.end.luminance() + .05f) >= 4.5f)
            assertTrue(palette.label, (palette.glow.luminance() + .05f) / (HayateInk.luminance() + .05f) >= 4.5f)
        }
    }

    @Test fun restoringTabKeepsReadingPositionAtNormalZoom() {
        val original = Tab(1).apply {
            url = "https://example.org/"
            title = "記事"
            desktop = true
            scroll = 1800
            zoom = 2f
            query = "private"
        }
        val restored = Tab(2).apply { restoreFrom(original.snapshot()) }
        assertEquals(original.url, restored.url)
        assertEquals(original.title, restored.title)
        assertTrue(restored.desktop)
        assertEquals(900, restored.scroll)
        assertEquals(1f, restored.zoom, 0f)
        assertEquals("", restored.query)
    }

    @Test fun addressSuggestionsPreferOpenTabsAndMatchAcrossFields() {
        val open = AddressCandidate("東京", "https://ja.wikipedia.org/", 7)
        val saved = listOf(open.copy(tabId = null), AddressCandidate("東京", "https://wiki.example/"))
        assertEquals(listOf(open, saved.last()),
            addressCandidates("Wiki 東京", sequenceOf(open), saved.asSequence()))
        assertTrue(addressCandidates(" ", sequenceOf(open), saved.asSequence()).isEmpty())
        assertEquals(4, addressCandidates("東京", emptySequence(),
            (1..10).asSequence().map { AddressCandidate("東京", "https://example.org/$it") }).size)
    }

    @Test fun resizeDuringTapKeepsTheEditorOpen() {
        assertFalse(needsResize(390, 700, 390, 698, true))
        assertFalse(needsResize(390, 700, 390, 410, true))
        assertTrue(needsResize(390, 700, 390, 410, false))
        assertFalse(needsResize(390, 700, 390, 700, false))
    }

    @Test fun engineSelectionSurvivesRestartsWithoutTabs() {
        var saved: Boolean? = null
        fun launch() = EnginePreference(saved) { saved = it }
        assertFalse(launch().web)
        launch().select(true)
        assertTrue(Tab(2, launch().web).useWeb)
        launch().select(false)
        assertFalse(Tab(3, launch().web).useWeb)
    }

    @Test fun legacyTabCannotOverrideExplicitEngineChoice() {
        var saved: Boolean? = null
        val engine = EnginePreference(saved) { saved = it }
        engine.migrate(true)
        assertEquals(true, saved)
        engine.select(false)
        val restored = EnginePreference(saved) { fail("Unexpected write") }
        restored.migrate(true)
        assertFalse(restored.web)
    }

    @Test fun webModeKeepsInternalPagesInHayate() {
        val tab = Tab(1)
        tab.url = "https://github.com/"
        assertFalse(tab.useWeb)
        tab.webMode = true
        assertTrue(tab.useWeb)
        for (url in listOf("HAYATE:licenses", "kaze:home")) {
            tab.url = url
            assertFalse(tab.useWeb)
        }
    }

    @Test fun savedWebDocumentUsesUtf8() {
        val out = java.io.ByteArrayOutputStream()
        WebSave(html = "<p>日本語</p>").write(out)
        assertEquals("<p>日本語</p>", out.toString("UTF-8"))
    }

    @Test fun autofillUsesCanonicalWebOrigin() {
        assertEquals("https://example.org", autofillOrigin("HTTPS://Example.ORG:443/path?a=b#c"))
        assertEquals("https://sub.example.org", autofillOrigin("https://sub.example.org"))
        assertEquals("https://xn--r8jz45g.xn--zckzah", autofillOrigin("https://xn--r8jz45g.xn--zckzah/"))
    }

    @Test fun autofillRejectsUntrustedOrAmbiguousOrigins() {
        for (url in listOf("http://example.org", "https://example.org@evil.test", "https://example.org:8443/",
            "https://example.org\\@evil.test", "https://", "file:///private", "hayate:home", "javascript:alert(1)")) {
            assertNull(url, autofillOrigin(url))
        }
    }

    @Test fun uploadDoesNotExposePathsOrControlCharacters() {
        assertEquals("file.jpg", safeFilename("../../a\\file\u202e.jpg"))
        assertEquals("upload", safeFilename(".."))
        assertEquals("upload", safeFilename(null))
        assertEquals("漢字.png", safeFilename("画像/漢字\n.png"))
        assertEquals(160, safeFilename("X".repeat(2048)).length)
    }

    @Test fun exactUploadLimitWorksEvenWhenProviderReportsZeroAvailable() {
        val data = ByteArray(8 * 1024 * 1024) { it.toByte() }
        val source = object : java.io.ByteArrayInputStream(data) { override fun available() = 0 }
        val file = stageUpload(temp.root, source)
        assertArrayEquals(data, file.readBytes())
    }

    @Test fun partialUploadIsDeletedOnOverflowOrReadFailure() {
        assertThrows(IllegalArgumentException::class.java) {
            stageUpload(temp.root, ByteArray(8 * 1024 * 1024 + 1).inputStream())
        }
        val source = object : InputStream() {
            override fun read(): Int = throw IOException("interrupted")
        }
        assertThrows(IOException::class.java) { stageUpload(temp.root, source) }
        assertEquals(0, temp.root.listFiles()!!.size)
    }

    @Test fun edgeSwipesNeedDirectionAndDistance() {
        assertEquals(PageGesture.BACK, pageGesture(34f, 360f, 87f, -14f, false, false, false))
        assertEquals(PageGesture.FORWARD, pageGesture(324f, 360f, -86f, 8f, true, false, false))
        assertNull(pageGesture(150f, 360f, 130f, 2f, false, false, false))
        assertNull(pageGesture(30f, 360f, 74f, 2f, false, false, false))
        assertNull(pageGesture(30f, 360f, 87f, 80f, false, false, false))
    }

    @Test fun pinchAndZoomNeverNavigate() {
        assertNull(pageGesture(22f, 360f, 101f, 0f, false, true, false))
        assertNull(pageGesture(22f, 360f, 101f, 0f, false, false, true))
        assertNull(pageGesture(22f, 360f, 0f, 107f, true, false, true))
    }

    @Test fun reloadOnlyAtTop() {
        assertEquals(PageGesture.REFRESH, pageGesture(132f, 360f, 15f, 104f, true, false, false))
        assertNull(pageGesture(132f, 360f, 15f, 104f, false, false, false))
        assertNull(pageGesture(132f, 360f, 15f, -104f, true, false, false))
    }

    @Test fun matchPositionsAreBoundedAndUnicodeAware() {
        assertEquals(listOf(0, 8), pageMatches("日本語 🌊 あ日本語", "日本語"))
        assertEquals(listOf(0, 7), pageMatches("Hayate HAYATE", "hayate"))
        assertTrue(pageMatches("123", " ").isEmpty())
        assertEquals(2000, pageMatches("a".repeat(2010), "a").size)
    }

    @Test fun cleanupOnlyRemovesOwnedFiles() {
        val cache = temp.newFolder("cache")
        val files = temp.newFolder("files")
        val upload = stageUpload(files.resolve("uploads"), "test".byteInputStream())
        val media = cache.resolve("media-123.tmp").apply { writeText("audio") }
        val other = cache.resolve("saved.tmp").apply { writeText("keep") }
        cleanTemporaryFiles(files, cache)
        assertFalse(upload.exists())
        assertFalse(media.exists())
        assertTrue(other.exists())
    }

    @Test fun mobileAndFixedPagesUseTheirActualLayoutWidth() {
        assertEquals(3f, pageScale(1080, 360f, 3f), 0.001f)
        assertEquals(1080f, 980f * pageScale(1080, 980f, 3f), 0.001f)
        assertEquals(2.75f, pageScale(0, 0f, 2.75f), 0.001f)
        for (width in listOf(320, 360, 390, 412, 768)) {
            val pixels = width * 3
            val scale = pageScale(pixels, width.toFloat(), 3f)
            assertEquals(0, horizontalRange(pixels, width.toFloat(), scale))
            assertEquals(120, horizontalRange(pixels, width + 40f, scale))
        }
    }

    @Test fun zoomAndRotationKeepTheRightEdgeReachable() {
        val portrait = pageScale(1080, 980f, 3f)
        val landscape = pageScale(2160, 980f, 3f)
        assertEquals(0, horizontalRange(1080, 980f, portrait))
        assertEquals(1080, horizontalRange(1080, 980f, portrait * 2f))
        assertEquals(2160, horizontalRange(2160, 980f, landscape * 2f))
    }

    @Test fun appFallbackOnlyAcceptsWebLinks() {
        for (url in listOf("https://github.com/a/b?x=1#c", "http://localhost:8000/page"))
            assertEquals(url, safeWebLink(url))
        for (url in listOf(null, "javascript:alert(1)", "content://file", "file:///etc", "intent://evil",
            "https://github.com@evil.test/", "https://a.b:99999/", "//test", "https://a.b/\n"))
            assertNull(safeWebLink(url))
    }

    @Test fun panelDragMatchesBoundsAndDirection() {
        val panel = ScrollPanel(10f, 20f, 80f, 60f, true, false)
        assertTrue(panel.accepts(10f, 24f, -40f, 1f))
        assertFalse(panel.accepts(80f, 24f, -40f, 1f))
        assertFalse(panel.accepts(16f, 24f, -4f, 17f))
    }

    @Test fun searchMatchesAcrossTitleAndUrl() {
        assertTrue(matchesPage("東京", "https://ja.wikipedia.org/", searchTerms("Wiki　東京")))
        assertFalse(matchesPage("東京", "https://ja.wikipedia.org/", searchTerms("Wiki　大阪")))
    }
}
