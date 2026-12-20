package jp.kaze.browser.ui

import android.graphics.*
import androidx.core.graphics.createBitmap
import androidx.core.graphics.withSave
import android.os.Handler
import android.os.Looper
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Executors
import kotlin.math.*

internal object NativeEngine {
    init { System.loadLibrary("hayate") }

    private external fun dispatch(id: Long, input: String): ByteArray
    external fun cancel(id: Long)
    external fun blockedRequest(target: String, origin: String, method: String): Boolean

    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor { run ->
        Thread(null, run, "Hayate", 16L * 1024 * 1024)
    }
    private val measurePaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG)

    @JvmStatic
    fun measure(text: String, size: Float, style: Int, path: String): Float {
        measurePaint.font(size, style, path)
        return measurePaint.measureText(text)
    }

    @JvmStatic
    fun canvasText(pixels: ByteArray, options: String, text: String) {
        val args = JSONObject(options)
        val bitmap = createBitmap(args.getInt("w"), args.getInt("h"), Bitmap.Config.ARGB_8888)
        bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(pixels))
        val canvas = Canvas(bitmap)
        val transform = args.getJSONArray("transform")
        val matrix = Matrix()
        matrix.setValues(floatArrayOf(*intArrayOf(0, 2, 4, 1, 3, 5).map { transform.getDouble(it).toFloat() }.toFloatArray(), 0f, 0f, 1f))
        canvas.concat(matrix)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        paint.font(args.getDouble("size").toFloat(), args.getInt("style"), args.getString("path"))
        paint.color = args.getInt("color")
        if (args.getBoolean("stroke")) {
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = args.getDouble("width").toFloat()
        }
        paint.textAlign = when (args.getString("align")) {
            "center" -> Paint.Align.CENTER
            "end", "right" -> Paint.Align.RIGHT
            else -> Paint.Align.LEFT
        }
        val baseline = when (args.getString("baseline")) {
            "top", "hanging" -> -paint.ascent()
            "bottom", "ideographic" -> -paint.descent()
            "middle" -> -(paint.ascent() + paint.descent()) / 2
            else -> 0f
        }
        val limit = args.optDouble("max").toFloat()
        val width = paint.measureText(text)
        if (width > limit && limit > 0f) paint.textScaleX = limit / width
        canvas.drawText(text, args.getDouble("x").toFloat(), args.getDouble("y").toFloat() + baseline, paint)
        bitmap.copyPixelsToBuffer(ByteBuffer.wrap(pixels))
        bitmap.recycle()
    }

    fun request(id: Long, body: JSONObject, callback: (JSONObject, Frame?) -> Unit = { _, _ -> }) {
        val input = body.toString()
        worker.execute {
            try {
                val bytes = dispatch(id, input)
                if (bytes.isEmpty()) return@execute
                val data = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
                val meta = JSONObject(data.string())
                val frame = if (data.hasRemaining()) Frame(
                    data, meta.getDouble("height").toFloat(), meta.getDouble("width").toFloat(),
                    meta.getDouble("contentWidth").toFloat(),
                    meta.getJSONArray("panels").let { panels ->
                        List(panels.length()) { i ->
                            val row = panels.getJSONArray(i)
                            ScrollPanel(row.getDouble(0).toFloat(), row.getDouble(1).toFloat(),
                                row.getDouble(2).toFloat(), row.getDouble(3).toFloat(),
                                row.getBoolean(4), row.getBoolean(5))
                        }
                    }
                ) else null
                if (frame != null && meta.optBoolean("checkBlank")) {
                    meta.put("blank", frame.whiteViewport(body.optInt("w"), body.optInt("h")))
                }
                main.post { callback(meta, frame) }
            } catch (e: Exception) {
                main.post { callback(JSONObject().put("error", e.message ?: "表示できません"), null) }
            }
        }
    }
}

// Each document receives random, app-private paths from the Rust font loader.
private val fonts = android.util.LruCache<String, Typeface>(12)

private fun Paint.font(size: Float, style: Int, path: String) {
    textSize = size
    val custom = if (path.isEmpty()) null else fonts.get(path) ?: runCatching {
        Typeface.Builder(path).build()?.also { fonts.put(path, it) }
    }.getOrNull()
    val face = custom ?: when (style and 12) {
        4 -> Typeface.MONOSPACE
        8 -> Typeface.SERIF
        else -> Typeface.SANS_SERIF
    }
    val variant = when (style and 3) {
        1 -> Typeface.BOLD
        2 -> Typeface.ITALIC
        3 -> Typeface.BOLD_ITALIC
        else -> Typeface.NORMAL
    }
    typeface = Typeface.create(face, variant)
}

private fun ByteBuffer.string() = String(ByteArray(int).also { get(it) }, Charsets.UTF_8)
private fun ByteBuffer.rect() = RectF(float, float, float, float)

// Record once on the engine worker. Scrolling replays the immutable picture
// without parsing HTML, crossing JNI or rebuilding bitmaps on the UI thread.
internal class Frame(
    data: ByteBuffer, val height: Float, val layoutWidth: Float, val contentWidth: Float,
    val panels: List<ScrollPanel>
) {
    val picture = Picture()
    val text = StringBuilder()
    // Sample the opening viewport on the engine worker. Text can still be
    // present in the display list beneath a white overlay or transparent group.
    fun whiteViewport(width: Int, height: Int): Boolean {
        if (width <= 0 || height <= 0 || layoutWidth <= 0f) return false
        val sample = createBitmap(96, 144)
        return try {
            val canvas = Canvas(sample)
            canvas.scale(96f / layoutWidth, 144f * width / (height * layoutWidth))
            picture.draw(canvas)
            val pixels = IntArray(96 * 144)
            sample.getPixels(pixels, 0, 96, 0, 0, 96, 144)
            pixels.all { it == Color.WHITE }
        } finally {
            sample.recycle()
        }
    }
    private val offsets = ArrayList<Int>()
    private val bounds = ArrayList<RectF>()
    fun boundsAt(offset: Int): RectF? {
        val index = offsets.binarySearch(offset)
        return bounds.getOrNull(if (index >= 0) index else -index - 2)
    }
    init {
        val bitmaps = ArrayList<Bitmap>()
        val canvas = picture.beginRecording(ceil(contentWidth).toInt().coerceIn(1, 16384), ceil(height).toInt().coerceIn(1, 2_000_000))
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG or Paint.FILTER_BITMAP_FLAG)
        val matrix = Matrix()
        canvas.drawColor(Color.WHITE)
        canvas.drawColor(data.int)
        while (data.hasRemaining()) {
            when (data.int) {
                1 -> {
                    val a = data.float
                    val b = data.float
                    val c = data.float
                    val d = data.float
                    val x = data.float
                    val y = data.float
                    matrix.setValues(floatArrayOf(a, c, x, b, d, y, 0f, 0f, 1f))
                    canvas.save()
                    canvas.concat(matrix)
                    canvas.translate(data.float, data.float)
                    val opacity = data.float.coerceIn(0f, 1f)
                    val box = data.rect()
                    if (data.int != 0) canvas.clipRect(data.rect())
                    val radius = data.float
                    val background = data.int
                    val clip = data.int != 0
                    val masked = data.int != 0
                    if (masked || opacity < 1f) {
                        canvas.saveLayerAlpha(box, (255 * opacity).toInt())
                    } else canvas.save()
                    paint.color = background
                    if (paint.alpha > 0) canvas.drawRoundRect(box, radius, radius, paint)
                    val borders = Array(4) { data.float to data.int }
                    val count = data.int
                    if (count > 0) {
                        val angle = Math.toRadians(data.float.toDouble())
                        val colors = IntArray(count)
                        val stops = FloatArray(count)
                        repeat(count) {
                            stops[it] = data.float.coerceIn(0f, 1f)
                            colors[it] = data.int
                        }
                        val dx = sin(angle).toFloat()
                        val dy = -cos(angle).toFloat()
                        val midX = box.centerX()
                        val midY = box.centerY()
                        val span = abs(dx * midX) + abs(dy * midY)
                        if (count >= 2 && span > 0) {
                            paint.alpha = 255
                            paint.shader = LinearGradient(midX - dx * span, midY - dy * span,
                                midX + dx * span, midY + dy * span, colors, stops, Shader.TileMode.CLAMP)
                            canvas.drawRoundRect(box, radius, radius, paint)
                            paint.shader = null
                        }
                    }
                    borders.forEachIndexed { i, (width, color) ->
                        if (width > 0) {
                            paint.color = color
                            val w = box.width()
                            val h = box.height()
                            when (i) {
                                0 -> canvas.drawRect(0f, 0f, w, width, paint)
                                1 -> canvas.drawRect(w - width, 0f, w, h, paint)
                                2 -> canvas.drawRect(0f, h - width, w, h, paint)
                                3 -> canvas.drawRect(0f, 0f, width, h, paint)
                            }
                        }
                    }
                    if (clip) {
                        val inner = RectF(borders[3].first, borders[0].first,
                            box.right - borders[1].first, box.bottom - borders[2].first)
                        if (radius > 0f) {
                            val path = Path()
                            path.addRoundRect(inner, radius, radius, Path.Direction.CW)
                            canvas.clipPath(path)
                        } else canvas.clipRect(inner)
                    }
                }
                2 -> { canvas.restore(); canvas.restore() }
                3 -> {
                    val r = data.rect()
                    val baseline = data.float
                    paint.font(data.float, data.int, data.string())
                    paint.letterSpacing = data.float / max(1f, paint.textSize)
                    val wordSpacing = data.float
                    if (android.os.Build.VERSION.SDK_INT >= 29) paint.wordSpacing = wordSpacing
                    val searchable = data.int != 0
                    val spaceBefore = data.int != 0
                    paint.isUnderlineText = data.int != 0
                    val color = data.int
                    paint.color = data.int
                    if (paint.alpha != 0) canvas.drawRect(r, paint)
                    paint.color = color
                    val run = data.string()
                    canvas.drawText(run, r.left, r.top + baseline, paint)
                    if (searchable && run.isNotEmpty() && paint.alpha > 0) {
                        @Suppress("DEPRECATION")
                        canvas.getMatrix(matrix)
                        matrix.mapRect(r)
                        if (spaceBefore && text.isNotEmpty()) text.append(' ')
                        offsets.add(text.length)
                        bounds.add(r)
                        text.append(run)
                    }
                }
                4 -> {
                    val rect = data.rect()
                    val clip = data.rect()
                    val repeat = data.int
                    val index = data.int
                    val bitmap = if (index == bitmaps.size) {
                        createBitmap(data.int, data.int, Bitmap.Config.ARGB_8888).also {
                            it.copyPixelsFromBuffer(data)
                            bitmaps.add(it)
                        }
                    } else bitmaps[index]
                    paint.alpha = 255
                    canvas.withSave {
                        canvas.clipRect(clip)
                        if (repeat == 0) {
                            canvas.drawBitmap(bitmap, null, rect, paint)
                        } else {
                            // Limit a non-repeating axis to its single tile.
                            if (repeat and 1 == 0) canvas.clipRect(rect.left, clip.top, rect.right, clip.bottom)
                            if (repeat and 2 == 0) canvas.clipRect(clip.left, rect.top, clip.right, rect.bottom)
                            val shader = BitmapShader(bitmap, Shader.TileMode.REPEAT, Shader.TileMode.REPEAT)
                            matrix.setScale(rect.width() / bitmap.width, rect.height() / bitmap.height)
                            matrix.postTranslate(rect.left, rect.top)
                            shader.setLocalMatrix(matrix)
                            paint.shader = shader
                            canvas.drawRect(clip, paint)
                            paint.shader = null
                        }
                    }
                }
                6 -> {
                    val mask = Paint().apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.DST_IN) }
                    canvas.saveLayer(data.rect(), mask)
                }
                7 -> canvas.restore()
                5 -> {
                    val area = data.rect()
                    val radius = min(30f, min(area.width(), area.height()) * 0.4f)
                    val x = area.centerX()
                    val y = area.centerY()
                    paint.color = 0xce112238.toInt()
                    canvas.drawCircle(x, y, radius, paint)
                    paint.color = 0xff5eead4.toInt()
                    val triangle = Path().apply {
                        moveTo(x - radius * .3f, y - radius * .5f)
                        lineTo(x + radius * .55f, y)
                        lineTo(x - radius * .3f, y + radius * .5f)
                        close()
                    }
                    canvas.drawPath(triangle, paint)
                }
                else -> error("描画データが不正です")
            }
        }
        picture.endRecording()
    }
}
