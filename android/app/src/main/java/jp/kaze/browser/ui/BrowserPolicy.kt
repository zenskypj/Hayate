package jp.kaze.browser.ui

import java.io.File
import java.io.InputStream
import java.net.URI
import java.util.Locale

/** Only offer autofill for a verified HTTPS page on the standard port. */
internal fun autofillOrigin(url: String): String? {
    val parsed = runCatching { URI(url) }.getOrNull() ?: return null
    if (!parsed.scheme.equals("https", true) || parsed.rawUserInfo != null || parsed.port !in listOf(-1, 443)) return null
    val host = parsed.host?.lowercase(Locale.ROOT) ?: return null
    return "https://$host"
}

internal fun safeFilename(input: String?): String = input.orEmpty()
    .substringAfterLast('/').substringAfterLast('\\')
    .filterNot { it.isISOControl() || it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069' }
    .trim().trim('.').take(160).ifBlank { "upload" }

// Keep the limit in sync with html::forms::MAX_FILE_BYTES.
// Never rely on the size claimed by the document provider.
internal fun stageUpload(directory: File, source: InputStream): File {
    directory.mkdirs()
    val file = File.createTempFile("upload-", ".tmp", directory)
    try {
        file.outputStream().buffered().use { output ->
            val buffer = ByteArray(32768)
            var remaining = 8 * 1024 * 1024
            while (true) {
                val count = source.read(buffer)
                if (count < 0) break
                require(count > 0 && count <= remaining) { "添付できるファイルは8 MiBまでです" }
                output.write(buffer, 0, count)
                remaining -= count
            }
        }
        return file
    } catch (error: Throwable) {
        file.delete()
        throw error
    }
}

internal enum class PageGesture { BACK, FORWARD, REFRESH }

// Distances are dp. Require a clear axis and never hijack a zoomed page.
internal fun pageGesture(startX: Float, width: Float, dx: Float, dy: Float,
                         atTop: Boolean, zoomed: Boolean, multi: Boolean): PageGesture? {
    if (zoomed || multi || width <= 0f) return null
    if (dy >= 92f && atTop && dy > kotlin.math.abs(dx) * 2) return PageGesture.REFRESH
    if (kotlin.math.abs(dx) < 76f || kotlin.math.abs(dx) < kotlin.math.abs(dy) * 2) return null
    return when {
        startX <= 48f && dx > 0 -> PageGesture.BACK
        startX >= width - 48f && dx < 0 -> PageGesture.FORWARD
        else -> null
    }
}

internal fun pageMatches(text: CharSequence, query: String): List<Int> {
    if (query.isBlank()) return emptyList()
    val hits = mutableListOf<Int>()
    var start = 0
    while (hits.size < 2000) {
        val index = text.indexOf(query, start, ignoreCase = true)
        if (index < 0) break
        hits.add(index)
        start = index + query.length
    }
    return hits
}

internal fun cleanTemporaryFiles(files: File, cache: File) {
    fun clear(dir: File, prefix: String, vararg extensions: String) {
        dir.listFiles()?.filter { it.isFile && it.name.startsWith(prefix) && it.extension in extensions }
            ?.forEach { it.delete() }
    }
    clear(cache, "media-", "tmp")
    clear(cache, "download-", "tmp")
    clear(File(files, "uploads"), "upload-", "tmp")
    clear(File(files, "web-fonts"), "hayate-webfont-", "ttf", "otf")
}

// Always use the layout width returned by the engine. The initial request
// can be narrower than a fixed-width page's final CSS viewport.
internal fun pageScale(viewWidth: Int, layoutWidth: Float, density: Float): Float =
    if (viewWidth > 0 && layoutWidth.isFinite() && layoutWidth > 0f) viewWidth / layoutWidth else density

internal fun horizontalRange(viewWidth: Int, contentWidth: Float, scale: Float): Int =
    kotlin.math.round(contentWidth * scale - viewWidth).toInt().coerceAtLeast(0)


internal data class ScrollPanel(val left: Float, val top: Float, val right: Float, val bottom: Float,
                                val horizontal: Boolean, val vertical: Boolean) {
    fun accepts(x: Float, y: Float, dx: Float, dy: Float): Boolean =
        x >= left && x < right && y >= top && y < bottom &&
            (if (kotlin.math.abs(dx) > kotlin.math.abs(dy)) horizontal else vertical)
}

internal fun searchTerms(filter: String) = filter.split(' ', '　', '\t').filter { it.isNotBlank() }

internal fun matchesPage(title: String, url: String, terms: List<String>): Boolean =
    terms.all { title.contains(it, true) || url.contains(it, true) }

internal fun safeWebLink(raw: String?): String? {
    if (raw.isNullOrBlank() || raw.any { it.isISOControl() || it == '\\' }) return null
    val uri = runCatching { URI(raw) }.getOrNull() ?: return null
    return raw.takeIf { uri.scheme?.lowercase(Locale.ROOT) in setOf("https", "http") &&
        !uri.host.isNullOrBlank() && uri.rawUserInfo == null && uri.port in -1..65535 }
}

internal fun needsResize(width: Int, height: Int, newWidth: Int, newHeight: Int, editing: Boolean) =
    !editing && (width != newWidth || height != newHeight)

// mobile.5 stored the mode in each session row. Import the active row only once.
internal class EnginePreference(private var saved: Boolean?, private val persist: (Boolean) -> Unit) {
    val web get() = saved ?: false
    fun migrate(previous: Boolean) {
        if (saved == null) select(previous)
    }
    fun select(web: Boolean) {
        saved = web
        persist(web)
    }
}

internal data class AddressCandidate(val title: String, val url: String, val tabId: Long? = null)

internal fun addressCandidates(
    query: String,
    open: Sequence<AddressCandidate>,
    saved: Sequence<AddressCandidate>,
): List<AddressCandidate> {
    if (query.isBlank()) return emptyList()
    val terms = searchTerms(query)
    return (open + saved).filter { it.url.isNotBlank() && matchesPage(it.title, it.url, terms) }
        .distinctBy { it.url }.take(4).toList()
}

// Only offer a one-tab compatibility view for an actual HTTPS search, never
// for a lookalike host, an account page, a redirect endpoint or arbitrary input.
internal fun googleResults(url: String): Boolean {
    val uri = URI(safeWebLink(url) ?: return false)
    if (uri.scheme != "https" || uri.port !in listOf(-1, 443) || uri.rawPath != "/search") return false
    if (uri.host.lowercase(Locale.ROOT) !in setOf("google.com", "www.google.com", "google.co.jp", "www.google.co.jp"))
        return false
    return uri.rawQuery?.split('&')?.any { it.startsWith("q=") && it.length > 2 } == true
}
