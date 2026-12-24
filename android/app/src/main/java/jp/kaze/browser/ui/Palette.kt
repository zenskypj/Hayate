package jp.kaze.browser.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

internal enum class Palette(val label: String, val ink: Color, val glow: Color, val end: Color) {
    Sky("青空", Color(0xFF2156C5), Color(0xFF89CFFF), Color(0xFF6336C4)),
    Sunset("夕焼け", Color(0xFFB52D49), Color(0xFFFFAC90), Color(0xFF882E85)),
    Mint("ミント", Color(0xFF006D60), Color(0xFF5EEAD4), Color(0xFF1453A0)),
    Iris("すみれ", Color(0xFF7134BB), Color(0xFFD0A9FF), Color(0xFFB42568)),
}

@Composable
internal fun PalettePicker(state: BrowserState) {
    Row(Modifier.selectableGroup(), verticalAlignment = Alignment.CenterVertically) {
        Palette.entries.forEach { option ->
            val chosen = option == state.palette
            val size by animateFloatAsState(if (chosen) 1f else 0.76f, label = "色の選択")
            Box(Modifier.size(48.dp).clip(CircleShape)
                .selectable(chosen, role = Role.RadioButton) { state.choosePalette(option) }
                .semantics { contentDescription = option.label }, contentAlignment = Alignment.Center) {
                Box(Modifier.size(36.dp).scale(size).background(
                    Brush.linearGradient(listOf(option.ink, option.end)), CircleShape),
                    contentAlignment = Alignment.Center) {
                    if (chosen) Icon(Icons.Rounded.Check, null, tint = Color.White, modifier = Modifier.size(20.dp))
                }
            }
        }
    }
}

@Composable
internal fun WindBackdrop(palette: Palette, modifier: Modifier) {
    val start by animateColorAsState(palette.ink, label = "空")
    val end by animateColorAsState(palette.end, label = "風")
    Canvas(modifier.background(Brush.linearGradient(listOf(start, end)))) {
        val w = size.width
        val h = size.height
        drawCircle(Color.White.copy(alpha = .09f), w * .32f, Offset(w * .93f, 0f))
        repeat(3) { i ->
            val y = h * (.62f + .075f * i)
            val wave = Path().apply {
                moveTo(-.05f * w, y)
                cubicTo(w * .36f, y - .56f * h, w * .52f, y + .38f * h, w * 1.08f, y - .5f * h)
            }
            drawPath(wave, Color.White.copy(alpha = .13f), style = Stroke((2 + i * 3).dp.toPx()))
        }
        for ((x, y) in listOf(.57f to .17f, .72f to .38f, .77f to .12f)) {
            val center = Offset(x * w, y * h)
            val r = 4.dp.toPx()
            drawLine(Color.White.copy(.65f), center - Offset(r, 0f), center + Offset(r, 0f), 1.5.dp.toPx())
            drawLine(Color.White.copy(.65f), center - Offset(0f, r), center + Offset(0f, r), 1.5.dp.toPx())
        }
    }
}
