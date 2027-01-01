package io.github.janoschbl.amboso

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

/** The colours of the desktop app, src/theme.rs. */
@Immutable
class Palette(
    val background: Color,
    val surface: Color,
    val raised: Color,
    val popup: Color,
    val border: Color,
    val borderStrong: Color,
    val text: Color,
    val soft: Color,
    val muted: Color,
    val faint: Color,
    val accent: Color,
    val accentText: Color,
    val onAccent: Color,
    val own: Color,
    val green: Color,
    val red: Color,
    val amber: Color,
    val merged: Color,
    val mark: Color,
    val added: Color,
    val removed: Color,
    /** By the numbers of crates/core/src/code.rs. */
    val code: List<Color>,
)

private fun rgb(hex: Long) = Color(0xFF000000 or hex)

val Dark = Palette(
    background = rgb(0x0F0F10), surface = rgb(0x161617), raised = rgb(0x232325), popup = rgb(0x1C1C1E),
    border = rgb(0x262628), borderStrong = rgb(0x3F3F42), text = rgb(0xF4F4F5), soft = rgb(0xD4D4D8),
    muted = rgb(0xA1A1A6), faint = rgb(0x8E8E93), accent = rgb(0xCE6A3B), accentText = rgb(0xE08A5C),
    onAccent = rgb(0x0F0F10), own = rgb(0x2E1D15), green = rgb(0x22C55E), red = rgb(0xF87171),
    amber = rgb(0xFBBF24), merged = rgb(0xA9A2F0), mark = Color(0x66CE6A3B), added = Color(0x1F22C55E),
    removed = Color(0x1FEF4444),
    code = listOf(
        rgb(0xD4D4D8), rgb(0xE0916B), rgb(0x9CCB86), rgb(0xD9B36C), rgb(0x808086), rgb(0x7FB4DC), rgb(0xC3A6E8),
    ),
)

val Light = Palette(
    background = rgb(0xF1F1F3), surface = rgb(0xFCFCFD), raised = rgb(0xE9E9EB), popup = rgb(0xFFFFFF),
    border = rgb(0xE2E2E5), borderStrong = rgb(0xD0D0D4), text = rgb(0x18181B), soft = rgb(0x3F3F46),
    muted = rgb(0x5F5F66), faint = rgb(0x6E6E76), accent = rgb(0xB4501F), accentText = rgb(0xA84A1D),
    onAccent = rgb(0xFFFFFF), own = rgb(0xFBEBE1), green = rgb(0x15803D), red = rgb(0xC81E1E),
    amber = rgb(0x9A5B00), merged = rgb(0x4F52B2), mark = Color(0x40B4501F), added = Color(0x1F16A34A),
    removed = Color(0x1AC81E1E),
    code = listOf(
        rgb(0x3F3F46), rgb(0xA8431A), rgb(0x2F7A3B), rgb(0x8A5A00), rgb(0x7A7A82), rgb(0x1F6399), rgb(0x6B3FA0),
    ),
)

@Immutable
class Look(val colors: Palette, val sans: FontFamily, val mono: FontFamily)

private val LocalLook = staticCompositionLocalOf<Look> { error("no theme") }

val p: Palette @Composable @ReadOnlyComposable get() = LocalLook.current.colors
val mono: FontFamily @Composable @ReadOnlyComposable get() = LocalLook.current.mono

@Composable
fun AmbosoTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val assets = LocalContext.current.assets
    val look = remember(dark) {
        fun sans(file: String, weight: FontWeight, style: FontStyle = FontStyle.Normal) =
            Font("GoogleSansFlex-$file.ttf", assets, weight, style)
        Look(
            if (dark) Dark else Light,
            FontFamily(
                sans("Regular", FontWeight.Normal),
                sans("SemiBold", FontWeight.SemiBold),
                sans("Bold", FontWeight.Bold),
                sans("Italic", FontWeight.Normal, FontStyle.Italic),
            ),
            FontFamily(
                Font("JetBrainsMono-Regular.ttf", assets, FontWeight.Normal),
                Font("JetBrainsMono-Bold.ttf", assets, FontWeight.Bold),
            ),
        )
    }
    val c = look.colors
    val scheme = (if (dark) darkColorScheme() else lightColorScheme()).copy(
        primary = c.accent, onPrimary = c.onAccent, background = c.background, onBackground = c.text,
        surface = c.surface, onSurface = c.text, onSurfaceVariant = c.muted, surfaceVariant = c.raised,
        surfaceContainer = c.popup, surfaceContainerLow = c.popup, surfaceContainerHigh = c.raised,
        outline = c.borderStrong, outlineVariant = c.border, error = c.red, secondaryContainer = c.raised,
        onSecondaryContainer = c.text, primaryContainer = c.own, onPrimaryContainer = c.accentText,
    )
    val base = TextStyle(fontFamily = look.sans, color = c.text)
    val type = Typography().run {
        copy(
            titleLarge = base.copy(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.SemiBold),
            titleMedium = base.copy(fontSize = 16.sp, lineHeight = 22.sp, fontWeight = FontWeight.SemiBold),
            bodyLarge = base.copy(fontSize = 15.sp, lineHeight = 22.sp),
            bodyMedium = base.copy(fontSize = 14.sp, lineHeight = 20.sp),
            bodySmall = base.copy(fontSize = 12.5.sp, lineHeight = 17.sp, color = c.muted),
            labelLarge = base.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
            labelMedium = base.copy(fontSize = 12.sp, lineHeight = 16.sp),
        )
    }
    CompositionLocalProvider(LocalLook provides look) {
        MaterialTheme(colorScheme = scheme, typography = type, content = content)
    }
}
