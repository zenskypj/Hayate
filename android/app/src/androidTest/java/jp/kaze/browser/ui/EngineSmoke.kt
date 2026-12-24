package jp.kaze.browser.ui

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Bundle
import org.json.JSONObject
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/** Runs in a fresh instrumentation process with a private, temporary profile. */
class EngineSmoke : Instrumentation() {
    override fun onCreate(arguments: Bundle?) {
        super.onCreate(arguments)
        start()
    }

    override fun onStart() {
        val app = targetContext
        for (scheme in listOf("http", "https", "file", "custom")) {
            val link = Intent(Intent.ACTION_VIEW, Uri.parse("$scheme://browser.invalid/test"))
                .addCategory(Intent.CATEGORY_BROWSABLE).setPackage(app.packageName)
            val resolved = app.packageManager.resolveActivity(link, PackageManager.MATCH_DEFAULT_ONLY)
            if ((resolved != null) != (scheme == "http" || scheme == "https")) {
                finish(Activity.RESULT_CANCELED, Bundle().apply { putString("stream", "Unexpected handler for $scheme") })
                return
            }
        }
        val (status, result) = runSmoke(targetContext.cacheDir)
        finish(status, result)
    }
}

// Also runnable from app_process on a development emulator during early boot.
object SmokeMain {
    @JvmStatic
    fun main(args: Array<String>) {
        if (android.os.Looper.getMainLooper() == null) android.os.Looper.prepareMainLooper()
        thread {
            val (status, result) = runSmoke(java.io.File(args.single()))
            println(result.getString("stream"))
            kotlin.system.exitProcess(if (status == Activity.RESULT_OK) 0 else 1)
        }
        android.os.Looper.loop()
    }
}

private fun runSmoke(root: java.io.File): Pair<Int, Bundle> {
    val result = Bundle()
    val profile = java.nio.file.Files.createTempDirectory(root.toPath(), "engine-test").toFile()
    val status = try {
        val saved = SavedTab("日本語", "https://example.org/page", 1234, desktop = true)
        val session = encodeSession(listOf(SavedTab("Private", "file:///secret"), saved))
        check("secret" !in session && decodeSession(session) == listOf(SavedTab("", ""), saved))
        check(decodeSession("""[["old","https://example.org/",true]]""").single().legacyWebMode)
        check(decodeSession("broken").isEmpty())
        ServerSocket(0, 8, InetAddress.getByName("127.0.0.1")).use { server ->
            val url = "http://127.0.0.1:${server.localPort}/"
            thread(isDaemon = true) {
                while (!server.isClosed) {
                    val client = runCatching { server.accept() }.getOrNull() ?: break
                    client.use {
                        val reader = it.getInputStream().bufferedReader()
                        val request = reader.readLine() ?: return@use
                        while (!reader.readLine().isNullOrEmpty()) Unit
                        val html = if (request.startsWith("GET /next ")) """
                            <!doctype html><title>Next</title>
                            <style>body{margin:0}input{display:block;width:200px;height:60px}</style>
                            <form action="/result"><input name="q" value="Start"></form>"""
                        else if (request.startsWith("GET /panel ")) """
                            <!doctype html><style>body{margin:0}section{overflow:auto;height:80px}
                            a{display:block;height:80px}svg{color:#008040;fill:currentColor}</style>
                            <section><div style="height:80px"><svg width="60" height="60" viewBox="0 0 10 10">
                            <path d="M0 0H10V10H0Z"/></svg></div><a href="/next">Next</a></section>"""
                        else if (request.startsWith("GET /sticky ")) """
                            <!doctype html><meta name="viewport" content="width=device-width">
                            <style>html{scrollbar-gutter:stable}body{margin:0}
                            section{height:800px}a{display:block;position:sticky;top:0;height:50px;background:red}
                            footer{height:400px;background:green}</style>
                            <section><div style="height:80px"></div><a href="/next"></a></section><footer></footer>"""
                        else if (request.startsWith("GET /delayed-summary ")) """
                            <!doctype html><meta name="viewport" content="width=device-width">
                            <style>body{margin:0}header{height:210px}article{background:#eef3fa;min-height:32px}</style>
                            <header>Google AI モード すべて 画像 動画</header><article id="result"></article>
                            <script>
                            setTimeout(() => fetch('/summary-text').then(r => r.text()).then(text => {
                                setTimeout(() => { document.getElementById('result').textContent = text; }, 80);
                            }), 150);
                            </script>"""
                        else if (request.startsWith("GET /summary-text ")) "AI による概要：検索結果の読み込みが完了しました。これは遅延表示を確認するテストです。"
                        else if (request.startsWith("GET /permission ")) """
                            <!doctype html><title>Waiting</title><p>Permissions</p><script>
                            Notification.requestPermission().then(value => {
                                document.title = value;
                                if (value === "granted") new Notification("Test", {body: "Body"});
                            });
                            </script>"""
                        else if (request.startsWith("GET /range ")) """
                            <!doctype html><p id="sample">Hayate日本語</p><script>
                            const node = document.getElementById('sample').firstChild;
                            const r = document.createRange();
                            r.setStart(node, 6); r.setEnd(node, 8);
                            const rect = r.getBoundingClientRect();
                            r.setStart(node, 8);
                            const caret = r.getBoundingClientRect();
                            document.title = rect.width > 0 && caret.width === 0 &&
                                Math.abs(caret.left - rect.right) < 1 ? 'RangeOK' : 'RangeError';
                            </script>"""
                        else if (request.startsWith("GET /wide ")) """
                            <!doctype html><style>body{margin:0}main{width:960px;height:720px}</style><main></main>"""
                        else if (request.startsWith("GET /pan-viewport ")) """
                            <!doctype html><meta name="viewport" content="width=device-width">
                            <style>body{margin:0}main{width:880px;height:1100px;background:white}
                            a{display:block;position:fixed;left:0;top:0;height:80px;width:80px}
                            svg{border-radius:50%}footer{position:absolute;top:1000px;left:780px;
                            width:100px;height:100px;background:#007744}</style>
                            <main><footer></footer></main><a href="/next">
                            <svg width="80" height="80" viewBox="0 0 10 10">
                            <path fill="#ff0000" d="M0 0H10V10H0Z"/></svg></a>
                            <script>window.scrollTo(1000,1200)</script>"""
                        else if (request.startsWith("GET /lock-x ")) """
                            <!doctype html><meta name="viewport" content="width=device-width">
                            <style>html{overflow-x:hidden}body{margin:0}main{width:880px;height:1100px}</style>
                            <main></main>"""
                        else if (request.startsWith("GET /viewport ")) """
                            <!doctype html><meta name="viewport" content="width=device-width, initial-scale=1">
                            <style>body{margin:0;height:1000px}main{width:120px;height:80px;border:9px double #000;background:white}</style>
                            <main></main><script>
                            const view = window.visualViewport;
                            function report() {
                                document.title = [innerWidth, view.width, view.height, view.scale,
                                    view.pageLeft, view.pageTop, view.offsetLeft, view.offsetTop].join('-');
                            }
                            view.addEventListener('resize', report); view.onscroll = report; report();
                            </script>"""
                        else if (request.startsWith("GET /phone ")) """
                            <!doctype html><meta name="viewport" content="width=device-width, initial-scale=1">
                            <style>body{margin:0}div{height:80px;width:100%;background:red}
                            @media (max-width:400px) and (pointer:coarse) and (hover:none) and (min-resolution: 288dpi){div{background:#00aa44}}
                            @media (pointer:fine){div{background:red}}</style><div></div>
                            <script>document.title = [innerWidth, devicePixelRatio, navigator.maxTouchPoints].join('-')</script>"""
                        else if (request.startsWith("GET /result?q=Android ")) "<title>Submitted</title>OK"
                        else """<!doctype html><title>Before</title>
                            <style>body{margin:0}a{display:block;background:#00aa44;height:80px}</style>
                            <a href="/next">Hayate 日本語</a><script>document.title='After'</script>"""
                        val bytes = html.toByteArray()
                        it.getOutputStream().apply {
                            write("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray())
                            write(bytes)
                            flush()
                        }
                    }
                }
            }
            fun send(
                op: String, value: String = url, width: Int = 360, height: Int = 640,
                zoom: Int = 1, left: Int = 0, top: Int = 0,
                x: Int = 12, y: Int = 40, hitViewport: Boolean = false, localScroll: Boolean = false,
                site: JSONObject? = null,
            ): Pair<JSONObject, Frame?> {
                val queue = ArrayBlockingQueue<Pair<JSONObject, Frame?>>(1)
                val body = JSONObject().put("profile", profile.path).put("op", op).put("value", value)
                    .put("submit", op == "edit").put("dy", 80).put("checkApps", op == "tap")
                    .put("density", 3).put("w", width).put("h", height).put("x", x).put("y", y)
                    .put("zoom", zoom).put("scrollX", left).put("scroll", top)
                    .put("hitViewport", hitViewport).put("localScroll", localScroll)
                if (site != null) body.put("document", site.getLong("document")).put("id", site.getLong("id"))
                NativeEngine.request(1, body) { meta, frame -> queue.put(meta to frame) }
                return checkNotNull(queue.poll(90, TimeUnit.SECONDS)) { "Timeout: $op" }
            }
            check(send("resolve", url).first.optString("url") == url)
            check(NativeEngine.blockedRequest("https://doubleclick.net/ad", url, "GET"))
            check(!NativeEngine.blockedRequest(url, url, "GET"))
            val (meta, frame) = send("load")
            check(meta.optString("title") == "After") { meta }
            checkNotNull(frame)
            check(!frame.whiteViewport(360, 640))
            check(frame.text.contains("Hayate"))
            val bitmap = Bitmap.createBitmap(360, 640, Bitmap.Config.ARGB_8888)
            frame.draw(Canvas(bitmap))
            check(bitmap.getPixel(100, 60) == 0xff00aa44.toInt()) { "CSS paint" }
            val context = send("context").first
            check(context.optString("link") == url + "next") { context }
            val paused = send("tap").first
            check(paused.optString("appLink") == url + "next") { paused }
            val next = send("follow", paused.getString("appLink")).first
            check(next.optString("url") == url + "next") { next }
            val field = send("tap").first
            check(field.optString("field") == "Start") { field }
            val submitted = send("edit", "Android").first
            check(submitted.optString("title") == "Submitted") { submitted }
            val (initialSummary, skeleton) = send("load", url + "delayed-summary")
            check(initialSummary.optBoolean("pending") && skeleton?.hasResultsText == false) { initialSummary }
            var summary = skeleton
            for (attempt in 1..40) {
                Thread.sleep(50)
                val (update, painted) = send("tick")
                if (painted != null) summary = painted
                if (summary?.hasResultsText == true || !update.optBoolean("pending")) break
            }
            check(summary?.hasResultsText == true && summary.text.contains("遅延表示")) { summary?.text.toString() }
            val stale = send("load", url + "permission").first.getJSONObject("site")
            val prompt = send("load", url + "permission").first.getJSONObject("site")
            check(prompt.getLong("document") != stale.getLong("document"))
            check(send("permission", "allow", site = stale).second == null)
            val granted = send("permission", "allow", site = prompt).first
            check(granted.getString("title") == "granted") { granted }
            val notification = granted.getJSONObject("site")
            check(notification.getJSONObject("operation").getString("body") == "Body")
            check(!send("permission", "done", site = notification).first.has("site"))
            val range = send("load", url + "range").first
            check(range.optString("title") == "RangeOK") { range }
            val wide = checkNotNull(send("load", url + "wide").second)
            check(wide.whiteViewport(360, 640))
            check(wide.layoutWidth == 980f && wide.contentWidth == 980f)
            val (phone, mobile) = send("load", url + "phone")
            check(phone.optString("title") == "360-3-5") { phone }
            checkNotNull(mobile)
            check(mobile.layoutWidth == 360f)
            mobile.draw(Canvas(bitmap))
            check(bitmap.getPixel(330, 40) == 0xff00aa44.toInt()) { "touch media queries" }
            val (initial, bordered) = send("load", url + "viewport")
            check(initial.optString("title") == "360-360-640-1-0-0-0-0") { initial }
            checkNotNull(bordered).draw(Canvas(bitmap))
            check(bitmap.getPixel(42, 1) == 0xff000000.toInt()) { "double outer stroke" }
            check(bitmap.getPixel(42, 4) == 0xffffffff.toInt()) { "double gap" }
            check(bitmap.getPixel(42, 7) == 0xff000000.toInt()) { "double inner stroke" }
            val zoomed = send("scroll", zoom = 2, left = 70, top = 400).first
            check(zoomed.optString("title") == "360-180-320-2-70-400-70-40") { zoomed }
            val landscape = send("resize", width = 640, height = 360).first
            check(landscape.optString("title").startsWith("640-640-360-1-")) { landscape }
            val (position, wideFrame) = send("load", url + "pan-viewport")
            check(position.optInt("scrollX") == 520 && position.optInt("scroll") == 460) { position }
            checkNotNull(wideFrame)
            check(wideFrame.userScrollX && wideFrame.userScrollY && wideFrame.contentWidth == 880f)
            wideFrame.draw(Canvas(bitmap).apply { translate(-520f, -460f) })
            check(bitmap.getPixel(310, 590) == 0xff007744.toInt()) { "scroll to far corner" }
            check(bitmap.getPixel(40, 40) == 0xffff0000.toInt()) { "fixed control" }
            check(bitmap.getPixel(2, 2) == 0xffffffff.toInt()) { "rounded SVG" }
            check(send("context", x = 560, y = 500).first.optString("link") == url + "next")
            // Reuse one recording, with no engine round trip between scroll positions.
            wideFrame.draw(Canvas(bitmap), 0f, 0f)
            check(bitmap.getPixel(40, 40) == 0xffff0000.toInt()) { "fixed control after reverse pan" }
            val sticky = checkNotNull(send("load", url + "sticky").second)
            check(sticky.height == 1200f)
            sticky.draw(Canvas(bitmap))
            check(bitmap.getPixel(359, 90) == 0xffff0000.toInt()) { "overlay gutter" }
            sticky.draw(Canvas(bitmap).apply { translate(0f, -560f) }, 0f, 560f)
            check(bitmap.getPixel(359, 1) == 0xffff0000.toInt()) { "synchronous sticky header" }
            check(bitmap.getPixel(359, 639) == 0xff008000.toInt()) { "footer edge" }
            sticky.draw(Canvas(bitmap).apply { translate(0f, -20f) }, 0f, 20f)
            check(bitmap.getPixel(1, 1) == 0xffffffff.toInt()) { "sticky release" }
            check(sticky.localScroll)
            check(send("context", top = 560, y = 570, hitViewport = true).first.optString("link") == url + "next")
            val (scrolled, recording) = send("scroll", top = 420, localScroll = true)
            check(!scrolled.has("error") && recording == null) { scrolled }
            check(send("context", y = 430).first.optString("link") == url + "next")
            val locked = checkNotNull(send("load", url + "lock-x").second)
            check(!locked.userScrollX && locked.userScrollY)
            val panel = checkNotNull(send("load", url + "panel").second)
            check(panel.panels.any { it.vertical })
            panel.draw(Canvas(bitmap))
            check(bitmap.getPixel(20, 20) == 0xff008040.toInt()) { "SVG fill" }
            check(send("source").first.optString("source").contains("<section>"))
            check(send("pan").second != null)
            check(send("context").first.optString("link") == url + "next")
            check(send("pan").first.optBoolean("bubble"))
            val (target, fallback) = appTarget("intent://example.org/path#Intent;scheme=https;package=org.example;S.browser_fallback_url=https%3A%2F%2Fexample.org%2Fweb;S.secret=x;end")
            check(target?.dataString == "https://example.org/path" && target.extras == null && target.component == null)
            check(fallback == "https://example.org/web")
            check(send("extensions").first.has("extensions"))
            check(send("load", "file:///invalid").first.has("error"))
            check(!send("clear").first.has("error"))
        }
        result.putString("stream", "PASS: delayed summary, permissions, tab session, DOM Range, JNI, HTTP, JS, CSS, paint, touch, navigation, form submission, extension registry, URL policy, clear")
        Activity.RESULT_OK
    } catch (failure: Throwable) {
        result.putString("stream", failure.stackTraceToString())
        Activity.RESULT_CANCELED
    } finally {
        profile.deleteRecursively()
    }
    return status to result
}
