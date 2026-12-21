package jp.kaze.browser.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.view.HapticFeedbackConstants
import android.graphics.Color
import android.os.Build
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import android.widget.OverScroller
import androidx.core.graphics.withScale
import kotlin.math.roundToInt

// Constructed by AndroidView with live tab state, never inflated from XML.
@android.annotation.SuppressLint("ViewConstructor")
internal class NativePage(context: Context, private val state: BrowserState, private val tab: Tab) : View(context) {
    private val scroller = OverScroller(context)
    private var frame: Frame? = null
    private val base get() = pageScale(width, frame?.layoutWidth ?: 0f, density)
    private val scale get() = base * tab.zoom
    private val maxY get() = (((frame?.height ?: 0f) * scale).roundToInt() - height).coerceAtLeast(0)
    private val maxX get() = horizontalRange(width, frame?.contentWidth ?: 0f, scale)
    // A locked layout viewport can still be panned under magnification.
    private val panX get() = tab.zoom > 1f || frame?.userScrollX == true
    private val panY get() = tab.zoom > 1f || frame?.userScrollY == true

    private val density = resources.displayMetrics.density
    private val overlay = Paint(Paint.ANTI_ALIAS_FLAG)
    private var multi = false
    private var atTop = false
    private var originX = 0f
    private var originY = 0f
    private var armed: PageGesture? = null
    private var matches = emptyList<Int>()
    private var selected = -1

    init {
        setBackgroundColor(Color.WHITE)
        if (Build.VERSION.SDK_INT < 28) setLayerType(LAYER_TYPE_SOFTWARE, null)
    }

    fun display(next: Frame?, title: String, hits: List<Int>, index: Int) {
        contentDescription = title
        if (frame !== next) {
            val oldScale = scale
            val wasPanningX = panX
            val wasPanningY = panY
            frame = next
            if (next == null || wasPanningX != panX || wasPanningY != panY) scroller.forceFinished(true)
            val x = tab.pendingScrollX?.let { (it * scale).roundToInt() }
                ?: if (oldScale != scale && scrollX > 0) (scrollX * scale / oldScale).roundToInt() else tab.horizontalScroll
            val y = tab.pendingScroll?.let { (it * scale).roundToInt() }
                ?: if (oldScale != scale && scrollY > 0) (scrollY * scale / oldScale).roundToInt() else tab.scroll
            if (tab.pendingScrollX != null || tab.pendingScroll != null) scroller.forceFinished(true)
            tab.pendingScrollX = null
            tab.pendingScroll = null
            if (next == null) scrollTo(0, 0)
            else if (height > 0) move(x, y)
            invalidate()
        }
        if (matches != hits || selected != index) {
            matches = hits
            selected = index
            hits.getOrNull(index)?.let { next?.boundsAt(it) }?.let {
                scroller.forceFinished(true)
                move((it.left * scale).toInt(), (it.top * scale - height / 3).toInt())
            }
            invalidate()
        }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        val cssWidth = if (tab.desktop) 1080 else (w / density).roundToInt()
        if (w > 0) state.viewport(tab, cssWidth, (h.toFloat() * cssWidth / w).roundToInt())
        if (frame != null) {
            move(tab.horizontalScroll, tab.scroll)
            if (tab.zoom > 1f || scrollX != 0 || scrollY != 0) queueViewport()
        }
    }

    private var scrollQueued = false
    private val reportScroll = object : Runnable {
        override fun run() {
            if (isAttachedToWindow && frame != null && !state.scroll(tab, scrollX / scale, scrollY / scale))
                postOnAnimation(this)
            else scrollQueued = false
        }
    }

    override fun onDetachedFromWindow() {
        removeCallbacks(reportPan)
        removeCallbacks(reportScroll)
        scrollQueued = false
        super.onDetachedFromWindow()
    }

    private fun move(x: Int, y: Int) {
        val previousX = scrollX
        val previousY = scrollY
        scrollTo(x.coerceIn(0, maxX), y.coerceIn(0, maxY))
        tab.scroll = scrollY
        tab.horizontalScroll = scrollX
        if (previousX != scrollX || previousY != scrollY) {
            invalidate()
            queueViewport()
        }
    }

    private fun drag(dx: Float, dy: Float) {
        move(if (panX) scrollX + dx.roundToInt() else scrollX,
            if (panY) scrollY + dy.roundToInt() else scrollY)
    }

    private fun queueViewport() {
        if (!scrollQueued && frame != null) {
            scrollQueued = true
            postOnAnimation(reportScroll)
        }
    }

    private fun zoom(factor: Float, x: Float, y: Float) {
        val old = scale
        tab.zoom = (tab.zoom * factor).coerceIn(1f, 5f)
        move(((scrollX + x) * scale / old - x).roundToInt(), ((scrollY + y) * scale / old - y).roundToInt())
        if (scale != old) queueViewport()
        invalidate()
    }

    // Coalesce touch samples while the engine is painting. Keep hit testing at
    // the start of the drag even when the content moves under the finger.
    private var panelDrag = false
    private var gestureId = 0
    private var hitX = 0f
    private var hitY = 0f
    private var pendingX = 0f
    private var pendingY = 0f
    private val reportPan = object : Runnable {
        override fun run() {
            if (!isAttachedToWindow || tab != state.current || tab.loading || tab.frame == null || multi) return
            if (tab.rendering) {
                postDelayed(this, 16)
                return
            }
            val dx = pendingX
            val dy = pendingY
            val gesture = gestureId
            pendingX = 0f
            pendingY = 0f
            state.pan(hitX, hitY, dx / scale, dy / scale) {
                if (gesture == gestureId && isAttachedToWindow && tab == state.current && !multi)
                    drag(dx, dy)
            }
        }
    }

    private val pinch = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(detector: ScaleGestureDetector): Boolean {
            zoom(detector.scaleFactor, detector.focusX, detector.focusY)
            return true
        }
    })
    private val touch = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onDown(e: MotionEvent): Boolean {
            scroller.forceFinished(true)
            return true
        }
        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, distanceX: Float, distanceY: Float): Boolean {
            if (pinch.isInProgress || multi) return true
            if (panelDrag || frame?.panels?.any { it.accepts(hitX, hitY, distanceX, distanceY) } == true) {
                panelDrag = true
                pendingX += distanceX
                pendingY += distanceY
                removeCallbacks(reportPan)
                postOnAnimation(reportPan)
            } else drag(distanceX, distanceY)
            return true
        }
        override fun onFling(e1: MotionEvent?, e2: MotionEvent, velocityX: Float, velocityY: Float): Boolean {
            if (panelDrag || multi || armed != null || pinch.isInProgress) return true
            scroller.fling(scrollX, scrollY, if (panX) -velocityX.toInt() else 0,
                if (panY) -velocityY.toInt() else 0, 0, maxX, 0, maxY)
            postInvalidateOnAnimation()
            return true
        }
        override fun onLongPress(e: MotionEvent) {
            if (multi || !isAttachedToWindow || tab != state.current || frame == null || tab.loading) return
            performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            state.contextMenu((scrollX + e.x) / scale, (scrollY + e.y) / scale, scrollX / scale, scrollY / scale)
            multi = true
        }
        override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
            if (isAttachedToWindow && state.current == tab && frame != null)
                state.tap((scrollX + e.x) / scale, (scrollY + e.y) / scale, scrollX / scale, scrollY / scale)
            return performClick()
        }
        override fun onDoubleTap(e: MotionEvent): Boolean {
            multi = true
            zoom(if (tab.zoom > 1f) 1f / tab.zoom else 2f, e.x, e.y)
            return true
        }
    })

    override fun performClick(): Boolean { super.performClick(); return true }
    // GestureDetector calls performClick only after excluding a double tap.
    @android.annotation.SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                gestureId++
                removeCallbacks(reportPan)
                pendingX = 0f
                pendingY = 0f
                panelDrag = false
                hitX = (scrollX + event.x) / scale
                hitY = (scrollY + event.y) / scale
                multi = false
                originX = event.x
                originY = event.y
                atTop = scrollY == 0
            }
            MotionEvent.ACTION_POINTER_DOWN -> multi = true
            MotionEvent.ACTION_MOVE -> if (scrollY > 0) atTop = false
        }
        val gesture = if (!panelDrag && state.gestures && !tab.loading && frame != null && tab == state.current)
            pageGesture(originX / density, width / density, (event.x - originX) / density,
                (event.y - originY) / density, atTop, tab.zoom > 1f, multi)?.takeUnless {
                    (it != PageGesture.REFRESH && maxX > 1) ||
                        (it == PageGesture.BACK && tab.back.isEmpty()) ||
                        (it == PageGesture.FORWARD && tab.forward.isEmpty())
                } else null
        if (armed != gesture) {
            armed = gesture
            if (gesture != null) performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
            invalidate()
        }
        pinch.onTouchEvent(event)
        touch.onTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_UP || event.actionMasked == MotionEvent.ACTION_CANCEL) {
            armed = null
            invalidate()
            if (event.actionMasked == MotionEvent.ACTION_UP) when (gesture) {
                PageGesture.BACK -> state.goBack()
                PageGesture.FORWARD -> state.goForward()
                PageGesture.REFRESH -> state.reload()
                null -> Unit
            }
        }
        return true
    }
    override fun computeScroll() {
        if (scroller.computeScrollOffset()) {
            move(scroller.currX, scroller.currY)
            postInvalidateOnAnimation()
        }
    }
    override fun onDraw(canvas: Canvas) {
        canvas.withScale(scale, scale) {
            frame?.draw(canvas, scrollX / scale, scrollY / scale)
            matches.forEachIndexed { index, offset ->
                frame?.boundsAt(offset)?.let {
                    overlay.color = if (index == selected) 0x99ff872d.toInt() else 0x66ffde37
                    canvas.drawRect(it, overlay)
                }
            }
        }
        armed?.let {
            val x = scrollX + width / 2f
            val y = scrollY + 38 * density
            overlay.color = 0xee0f1727.toInt()
            canvas.drawRoundRect(x - 90*density, y - 21*density, x + 90*density, y + 21*density,
                21*density, 21*density, overlay)
            overlay.color = 0xff5eead4.toInt()
            overlay.textSize = 14*density
            overlay.textAlign = Paint.Align.CENTER
            canvas.drawText(when (it) {
                PageGesture.BACK -> "離して戻る"
                PageGesture.FORWARD -> "離して進む"
                PageGesture.REFRESH -> "離して再読み込み"
            }, x, y + 5*density, overlay)
        }
    }
}
