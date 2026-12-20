package jp.kaze.browser.ui

import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.IOException
import java.io.InputStream

class BrowserPolicyTest {
    @get:Rule val temp = TemporaryFolder()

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
}
