package com.nuvio.app.features.player

internal actual fun applyExoPlayerNativeMemory(enabled: Boolean) = Unit

internal actual fun isExoNativeMemorySupported(): Boolean = false

internal actual fun playbackHeapBufferMaxMb(): Int = PlaybackBufferSettings.MIN_TARGET_MB
