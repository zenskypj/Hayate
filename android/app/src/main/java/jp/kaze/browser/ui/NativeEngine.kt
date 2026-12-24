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
                    },
                    meta.getJSONArray("userScroll").getBoolean(0),
                    meta.getJSONArray("userScroll").getBoolean(1),
                    body.optInt("h").toFloat() / body.optInt("w").coerceAtLeast(1),
                    meta.optBoolean("repeatedOverview")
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

// Wire values are shared with layout/borders.rs.
private const val DASHED = 1
private const val DOTTED = 2
private const val DOUBLE = 3
private const val BEVEL = 4

private data class Border(val width: Float, val color: Int, val pattern: Int, val inner: Int)

private fun ByteBuffer.border(): Border {
    val width = float
    val color = int
    val pattern = if (width > 0f) int else 0
    return Border(width, color, pattern, if (pattern == BEVEL) int else color)
}

private fun ByteBuffer.radii(): FloatArray? = if (int != 0) FloatArray(8) { float } else null

private fun Canvas.drawBox(box: RectF, corners: FloatArray?, paint: Paint) {
    when {
        corners == null -> drawRect(box, paint)
        corners.all { it == corners[0] } -> drawRoundRect(box, corners[0], corners[0], paint)
        else -> drawPath(Path().apply { addRoundRect(box, corners, Path.Direction.CW) }, paint)
    }
}

private fun Canvas.borders(box: RectF, corners: FloatArray?, sides: Array<Border>, paint: Paint) {
    if (sides.all { it.width <= 0f }) return
    val uniform = sides.all { it == sides[0] }
    val w = box.width()
    val h = box.height()
    for (i in sides.indices) {
        val (width, color, pattern, inner) = sides[i]
        if (width <= 0f || Color.alpha(color) == 0) continue
        withSave {
            if (!uniform) {
                // Neighbouring sides share the diagonal through both corners.
                val outer = floatArrayOf(0f, 0f, w, 0f, w, h, 0f, h)
                val x0 = sides[3].width
                val x1 = w - sides[1].width
                val y0 = sides[0].width
                val y1 = h - sides[2].width
                val inside = floatArrayOf(x0, y0, x1, y0, x1, y1, x0, y1)
                val a = i * 2
                val b = (a + 2) % 8
                clipPath(Path().apply {
                    moveTo(outer[a], outer[a + 1])
                    lineTo(outer[b], outer[b + 1])
                    if (corners != null) lineTo(w / 2f, h / 2f)
                    else {
                        lineTo(inside[b], inside[b + 1])
                        lineTo(inside[a], inside[a + 1])
                    }
                    close()
                })
            }
            fun stripe(offset: Float, size: Float, ink: Int) {
                val inset = offset + size * 0.5f
                paint.color = ink
                if (w <= 2f * inset || h <= 2f * inset) {
                    paint.style = Paint.Style.FILL
                    drawBox(box, corners, paint)
                } else {
                    paint.style = Paint.Style.STROKE
                    paint.strokeWidth = size
                    val edge = corners?.let { radii -> FloatArray(8) { max(0f, radii[it] - inset) } }
                    drawBox(RectF(inset, inset, w - inset, h - inset), edge, paint)
                }
            }
            when (pattern) {
                DASHED, DOTTED -> {
                    val distance = max(width, (w + h) / 16384f)
                    val dotted = pattern == DOTTED
                    val intervals = if (dotted) floatArrayOf(0.01f, distance * 2f)
                                    else floatArrayOf(distance * 3f, distance * 2f)
                    paint.strokeCap = if (dotted) Paint.Cap.ROUND else Paint.Cap.BUTT
                    paint.pathEffect = DashPathEffect(intervals, 0f)
                    stripe(0f, width, color)
                    paint.pathEffect = null
                    paint.strokeCap = Paint.Cap.BUTT
                }
                DOUBLE -> {
                    val size = (width / 3f).roundToInt().toFloat()
                    stripe(0f, size, color)
                    stripe(width - size, size, color)
                }
                BEVEL -> {
                    val size = (width / 2f).roundToInt().toFloat()
                    stripe(0f, size, color)
                    stripe(size, width - size, inner)
                }
                else -> stripe(0f, width, color)
            }
            paint.style = Paint.Style.FILL
        }
        if (uniform) break
    }
}

private fun ByteBuffer.string() = String(ByteArray(int).also { get(it) }, Charsets.UTF_8)
private fun ByteBuffer.rect() = RectF(float, float, float, float)

// Record once on the engine worker. Scrolling replays the immutable picture
// without parsing HTML, crossing JNI or rebuilding bitmaps on the UI thread.
internal class Frame(
    data: ByteBuffer, val height: Float, val layoutWidth: Float, val contentWidth: Float,
    val panels: List<ScrollPanel>, val userScrollX: Boolean, val userScrollY: Boolean, viewportRatio: Float,
    val repeatedOverview: Boolean
) {
    private val recordedX = data.float
    private val recordedY = data.float
    private val maxX = max(0f, contentWidth - layoutWidth)
    private val maxY = max(0f, height - layoutWidth * viewportRatio)
    private class Layer(val fixed: Boolean = false, val sticky: FloatArray? = null) {
        val picture = Picture()
    }
    private val layers = mutableListOf(Layer())
    var localScroll = panels.isEmpty()
        private set

    fun draw(canvas: Canvas, left: Float = recordedX, top: Float = recordedY) {
        val x = left.coerceIn(0f, maxX)
        val y = top.coerceIn(0f, maxY)
        for (layer in layers) {
            val range = layer.sticky
            canvas.withSave {
                if (layer.fixed) canvas.translate(x - recordedX, y - recordedY)
                if (range != null) {
                    val offset = (y - range[0]).coerceIn(range[1], range[2])
                    canvas.translate(0f, offset - range[3])
                }
                layer.picture.draw(canvas)
            }
        }
    }
    val text = StringBuilder()
    // A search header and loading bars are not result text. Check only the
    // opening viewport, ignoring related searches and footers far below it.
    var hasResultsText = false
        private set
    // Sample the opening viewport on the engine worker. Text can still be
    // present in the display list beneath a white overlay or transparent group.
    fun whiteViewport(width: Int, height: Int): Boolean {
        if (width <= 0 || height <= 0 || layoutWidth <= 0f) return false
        val sample = createBitmap(96, 144)
        return try {
            val canvas = Canvas(sample)
            canvas.scale(96f / layoutWidth, 144f * width / (height * layoutWidth))
            draw(canvas)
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
        var bodyCharacters = 0
        val bitmaps = ArrayList<Bitmap>()
        var pixelBuffer = ByteArray(0)
        val w = ceil(contentWidth).toInt().coerceIn(1, 16384)
        val h = ceil(height).toInt().coerceIn(1, 2_000_000)
        var canvas = layers.last().picture.beginRecording(w, h)
        // The encoder only splits under ancestors with plain translations.
        // Recreate their saves so subsequent siblings retain document coordinates.
        val origins = FloatArray(2 * 257)
        var depth = 0
        fun beginLayer(layer: Layer) {
            canvas.restoreToCount(1)
            layers.last().picture.endRecording()
            layers.add(layer)
            canvas = layer.picture.beginRecording(w, h)
            for (i in 0 until depth) {
                canvas.save()
                canvas.translate(origins[2 * i], origins[2 * i + 1])
                canvas.save()
            }
        }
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
                    origins[2 * depth] = data.float
                    origins[2 * depth + 1] = data.float
                    canvas.translate(origins[2 * depth], origins[2 * depth + 1])
                    depth++
                    val opacity = data.float.coerceIn(0f, 1f)
                    val box = data.rect()
                    if (data.int != 0) canvas.clipRect(data.rect())
                    val corners = data.radii()
                    val background = data.int
                    val inner = if (data.int != 0) data.rect() else null
                    val innerCorners = if (inner != null) data.radii() else null
                    val masked = data.int != 0
                    if (masked || opacity < 1f) {
                        canvas.saveLayerAlpha(box, (255 * opacity).toInt())
                    } else canvas.save()
                    paint.color = background
                    if (paint.alpha > 0) canvas.drawBox(box, corners, paint)
                    val borders = Array(4) { data.border() }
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
                            canvas.drawBox(box, corners, paint)
                            paint.shader = null
                        }
                    }
                    canvas.borders(box, corners, borders, paint)
                    if (inner != null) {
                        if (innerCorners != null) {
                            val path = Path()
                            path.addRoundRect(inner, innerCorners, Path.Direction.CW)
                            canvas.clipPath(path)
                        } else canvas.clipRect(inner)
                    }
                }
                2 -> { depth--; canvas.restore(); canvas.restore() }
                8 -> beginLayer(Layer(fixed = true))
                9 -> beginLayer(Layer(sticky = FloatArray(4) { data.float }))
                10 -> beginLayer(Layer())
                11 -> localScroll = false
                3 -> {
                    val r = data.rect()
                    val baseline = data.float
                    paint.font(data.float, data.int, data.string())
                    paint.letterSpacing = data.float / max(1f, paint.textSize)
                    val wordSpacing = data.float
                    if (android.os.Build.VERSION.SDK_INT >= 29) paint.wordSpacing = wordSpacing
                    val searchable = data.int != 0
                    val spaceBefore = data.int != 0
                    val decoration = data.int
                    paint.isUnderlineText = (decoration and 1) != 0
                    paint.isStrikeThruText = (decoration and 2) != 0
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
                        if (!hasResultsText && r.top >= layoutWidth * viewportRatio * .30f &&
                            r.top < layoutWidth * viewportRatio && r.right > 0f && r.left < layoutWidth) {
                            bodyCharacters += run.trim().length
                            hasResultsText = bodyCharacters >= 32
                        }
                    }
                }
                4 -> {
                    val rect = data.rect()
                    val clip = data.rect()
                    val repeat = data.int
                    val index = data.int
                    val bitmap = if (index == bitmaps.size) {
                        createBitmap(data.int, data.int, Bitmap.Config.ARGB_8888).also {
                            // Android 9 can release an offset pointer when it
                            // unpins a heap buffer. Give Bitmap a zero-based
                            // buffer, reused for every image in this frame.
                            val count = it.byteCount
                            if (pixelBuffer.size < count) pixelBuffer = ByteArray(count)
                            data.get(pixelBuffer, 0, count)
                            it.copyPixelsFromBuffer(ByteBuffer.wrap(pixelBuffer, 0, count))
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
        layers.last().picture.endRecording()
    }
}
