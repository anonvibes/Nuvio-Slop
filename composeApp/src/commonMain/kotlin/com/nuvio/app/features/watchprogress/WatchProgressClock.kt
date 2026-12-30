package com.nuvio.app.features.watchprogress

import com.nuvio.app.core.time.EpisodeReleaseDatePlatform

internal object WatchProgressClock {
    fun nowEpochMs(): Long = EpisodeReleaseDatePlatform.nowEpochMs()
}
