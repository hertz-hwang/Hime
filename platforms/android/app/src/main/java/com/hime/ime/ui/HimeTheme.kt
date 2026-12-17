package com.hime.ime.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val HimeTeal = Color(0xFF0E8078)
val HimeTealBright = Color(0xFF17A99A)
val HimeTealLightContainer = Color(0xFFD4F2EE)
val HimeTealDarkContainer = Color(0xFF0A4D48)

private val LightColors = lightColorScheme(
    primary = HimeTeal,
    onPrimary = Color.White,
    primaryContainer = HimeTealLightContainer,
    onPrimaryContainer = Color(0xFF00201D),
    secondary = HimeTealBright,
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFE0F2F0),
    onSecondaryContainer = Color(0xFF0A2E2B),
    background = Color(0xFFF5F8F7),
    onBackground = Color(0xFF15201F),
    surface = Color(0xFFFFFFFF),
    onSurface = Color(0xFF15201F),
    surfaceVariant = Color(0xFFE8EFEF),
    onSurfaceVariant = Color(0xFF475B59),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFF4DD6C6),
    onPrimary = Color(0xFF003732),
    primaryContainer = HimeTealDarkContainer,
    onPrimaryContainer = Color(0xFFB5F4EC),
    secondary = HimeTealBright,
    onSecondary = Color(0xFF002925),
    secondaryContainer = Color(0xFF173634),
    onSecondaryContainer = Color(0xFFCDEBE7),
    background = Color(0xFF101515),
    onBackground = Color(0xFFE6ECEB),
    surface = Color(0xFF171E1E),
    onSurface = Color(0xFFE6ECEB),
    surfaceVariant = Color(0xFF212B2B),
    onSurfaceVariant = Color(0xFF9EB3B1),
)

@Composable
fun HimeTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    MaterialTheme(
        colorScheme = if (darkTheme) DarkColors else LightColors,
        content = content,
    )
}
