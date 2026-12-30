package com.nuvio.app.core.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.InternalComposeUiApi
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalPlatformWindowInsets
import androidx.compose.ui.platform.PlatformInsets
import androidx.compose.ui.platform.PlatformWindowInsets
import androidx.compose.ui.unit.dp
import com.nuvio.app.features.player.desktop.DesktopHostOs

@OptIn(InternalComposeUiApi::class)
@Composable
internal fun ProvideDesktopWindowInsets(
    isFullscreen: Boolean,
    content: @Composable () -> Unit,
) {
    if (DesktopHostOs.current != DesktopHostOs.MACOS) {
        content()
        return
    }

    val inheritedInsets = LocalPlatformWindowInsets.current
    val titleBarTop = with(LocalDensity.current) { if (isFullscreen) 0 else 28.dp.roundToPx() }
    val windowInsets = remember(inheritedInsets, titleBarTop) {
        object : PlatformWindowInsets by inheritedInsets {
            override val captionBar = inheritedInsets.captionBar.withTopInset(titleBarTop)
            override val statusBars = inheritedInsets.statusBars.withTopInset(titleBarTop)
            override val systemBars = inheritedInsets.systemBars.withTopInset(titleBarTop)
        }
    }
    CompositionLocalProvider(LocalPlatformWindowInsets provides windowInsets, content = content)
}

@OptIn(InternalComposeUiApi::class)
private fun PlatformInsets.withTopInset(topInset: Int): PlatformInsets =
    object : PlatformInsets by this {
        override val top: Int
            get() = maxOf(this@withTopInset.top, topInset)
    }

@Composable
internal actual fun ResizeForKeyboard() = Unit
