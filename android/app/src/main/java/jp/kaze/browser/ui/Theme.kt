package jp.kaze.browser.ui

import android.app.Activity
import androidx.compose.animation.animateColorAsState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat

val HayateTeal = Color(0xFF5EEAD4)
val HayateBlue = Color(0xFF38BDF8)
val HayateInk = Color(0xFF0B1220)
val HayateMist = Color(0xFFF4F7FB)

private val DarkColors = darkColorScheme(
    primary = HayateTeal,
    onPrimary = Color(0xFF042F2E),
    secondary = HayateBlue,
    background = HayateInk,
    onBackground = Color(0xFFE6EDF7),
    surface = Color(0xFF111A2B),
    onSurface = Color(0xFFE6EDF7),
    surfaceVariant = Color(0xFF1B2740),
    onSurfaceVariant = Color(0xFFA9B7CC),
    outline = Color(0xFF33415C),
)

private val LightColors = lightColorScheme(
    primary = Color(0xFF0F766E),
    onPrimary = Color.White,
    secondary = Color(0xFF0369A1),
    background = HayateMist,
    onBackground = Color(0xFF101828),
    surface = Color.White,
    onSurface = Color(0xFF101828),
    surfaceVariant = Color(0xFFE8EEF6),
    onSurfaceVariant = Color(0xFF4A5568),
    outline = Color(0xFFCBD5E1),
)

private val HayateTypography = Typography(
    headlineLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 34.sp, letterSpacing = (-0.5).sp),
    titleLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 20.sp),
    titleMedium = TextStyle(fontWeight = FontWeight.Medium, fontSize = 16.sp),
    bodyMedium = TextStyle(fontSize = 14.sp),
    labelSmall = TextStyle(fontWeight = FontWeight.Medium, fontSize = 11.sp, letterSpacing = 0.2.sp),
)

@Composable
internal fun HayateTheme(dark: Boolean, palette: Palette, content: @Composable () -> Unit) {
    val accent = animateColorAsState(if (dark) palette.glow else palette.ink, label = "テーマカラー")
    val colors = (if (dark) DarkColors else LightColors).copy(
        primary = accent.value,
        onPrimary = if (dark) HayateInk else Color.White,
        primaryContainer = if (dark) palette.ink else palette.glow,
        onPrimaryContainer = if (dark) Color.White else HayateInk,
        surfaceTint = accent.value,
    )
    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as Activity).window
            window.statusBarColor = Color.Transparent.toArgb()
            window.navigationBarColor = Color.Transparent.toArgb()
            WindowCompat.getInsetsController(window, view).isAppearanceLightStatusBars = !dark
            WindowCompat.getInsetsController(window, view).isAppearanceLightNavigationBars = !dark
        }
    }
    MaterialTheme(colorScheme = colors, typography = HayateTypography, content = content)
}