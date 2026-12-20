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
                        else if (request.startsWith("GET /wide ")) """
                            <!doctype html><style>body{margin:0}main{width:960px;height:720px}</style><main></main>"""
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
            fun send(op: String, value: String = url): Pair<JSONObject, Frame?> {
                val queue = ArrayBlockingQueue<Pair<JSONObject, Frame?>>(1)
                val body = JSONObject().put("profile", profile.path).put("op", op).put("value", value)
                    .put("submit", op == "edit").put("dy", 80).put("checkApps", op == "tap")
                    .put("density", 3).put("w", 360).put("h", 640).put("x", 12).put("y", 40)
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
            frame.picture.draw(Canvas(bitmap))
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
            val wide = checkNotNull(send("load", url + "wide").second)
            check(wide.whiteViewport(360, 640))
            check(wide.layoutWidth == 980f && wide.contentWidth == 980f)
            val (phone, mobile) = send("load", url + "phone")
            check(phone.optString("title") == "360-3-5") { phone }
            checkNotNull(mobile)
            check(mobile.layoutWidth == 360f)
            mobile.picture.draw(Canvas(bitmap))
            check(bitmap.getPixel(330, 40) == 0xff00aa44.toInt()) { "touch media queries" }
            val panel = checkNotNull(send("load", url + "panel").second)
            check(panel.panels.any { it.vertical })
            panel.picture.draw(Canvas(bitmap))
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
        result.putString("stream", "PASS: JNI, HTTP, JS, CSS, paint, touch, navigation, form submission, extension registry, URL policy, clear")
        Activity.RESULT_OK
    } catch (failure: Throwable) {
        result.putString("stream", failure.stackTraceToString())
        Activity.RESULT_CANCELED
    } finally {
        profile.deleteRecursively()
    }
    return status to result
}
