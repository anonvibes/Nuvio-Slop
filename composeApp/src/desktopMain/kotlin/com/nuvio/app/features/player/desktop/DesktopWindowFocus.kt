package com.nuvio.app.features.player.desktop

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

private val windowFocusGains = MutableStateFlow(0)

/**
 * Emits whenever the app window regains OS focus (e.g. after alt-tabbing back in).
 * The active native player uses this to re-focus its embedded webview, since AWT
 * focus alone doesn't route keyboard input into it.
 */
internal val desktopWindowFocusEvents: StateFlow<Int> = windowFocusGains.asStateFlow()

internal fun notifyDesktopWindowGainedFocus() {
    windowFocusGains.value += 1
}
