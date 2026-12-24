package com.nuvio.app.features.player

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import com.nuvio.app.isDesktop
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/*
 * Live stats for the desktop Stream info panel (#27).
 *
 * The controls page sends "streamInfo" when it opens the panel, "streamInfoAlive" about once a
 * second while the panel stays open, and "streamInfoClosed" when it closes. Polling runs only while
 * that lease is held, so it stops when the panel closes, when the page stops sending (a lost
 * message, timers paused while minimised), or when the player leaves the screen.
 */

internal fun PlayerScreenRuntime.renewStreamInfoLive() {
    if (!isDesktop) return
    streamInfoLiveLease.renew()
    streamInfoLiveActive = true
}

internal fun PlayerScreenRuntime.endStreamInfoLive() {
    streamInfoLiveLease.end()
    streamInfoLiveActive = false
}

@Composable
internal fun PlayerScreenRuntime.StreamInfoLiveStatsPolling() {
    val controller = playerController
    val active = streamInfoLiveActive
    LaunchedEffect(active, controller, activeSourceUrl) {
        streamLiveStats = null
        streamLiveStatsKeys = emptySet()
        if (!active || controller == null) return@LaunchedEffect
        while (streamInfoLiveLease.isHeld) {
            val stats = withContext(Dispatchers.Default) { controller.getLiveStats() }
            // Null: nothing could be read now (minimised, no player); keep the last values.
            if (stats != null) {
                streamLiveStats = stats.keepingLastKnown(streamLiveStats)
                streamLiveStatsKeys = nextStreamInfoLiveKeys(stats, streamLiveStatsKeys)
            }
            delay(StreamInfoLivePollInterval)
        }
        streamInfoLiveActive = false
    }
}
