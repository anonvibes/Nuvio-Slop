package com.nuvio.desktop.bridge

import com.nuvio.app.features.watched.WatchedItem
import com.nuvio.app.features.watchprogress.WatchProgressEntry
import kotlin.test.Test
import kotlin.test.assertEquals

class HomeBridgeUpNextTest {
    private val finished = WatchProgressEntry(
        contentType = "series", parentMetaId = "tt1", parentMetaType = "series", videoId = "tt1:1:1", title = "Show",
        seasonNumber = 1, episodeNumber = 1, lastPositionMs = 100, durationMs = 100, lastUpdatedEpochMs = 10, isCompleted = true,
    )
    private val watched = listOf(
        WatchedItem(id = "tt1", type = "series", name = "Show", season = 2, episode = 1, markedAtEpochMs = 20),
        WatchedItem(id = "tt2", type = "series", name = "Dropped", season = 1, episode = 1, markedAtEpochMs = 30),
    )

    @Test fun excludedShowsSeedNothing() {
        val seeds = HomeBridge.upNextSeeds(listOf(finished), watched, false, true) { it == "tt2" }
        assertEquals(listOf("tt1" to 2), seeds.map { it.id to it.season })
    }

    @Test fun watchedListIsIgnoredWhenTheTrackerOwnsHistory() {
        val seeds = HomeBridge.upNextSeeds(listOf(finished), watched, true, true) { false }
        assertEquals(listOf("tt1" to 1), seeds.map { it.id to it.season })
    }
}
