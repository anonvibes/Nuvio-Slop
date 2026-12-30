package com.nuvio.app.features.watching.application

import com.nuvio.app.core.time.parseZonedIsoDateTimeToEpochMs
import com.nuvio.app.features.home.MetaPreview
import com.nuvio.app.features.watched.WatchedItem
import com.nuvio.app.features.watched.watchedItemKey
import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.WatchProgressSourceTraktPlayback
import com.nuvio.app.features.watching.domain.WatchingCompletedEpisode
import com.nuvio.app.features.watching.domain.WatchingContentRef
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class WatchingStateTest {
    @Test
    fun `tv poster matches fully watched series key`() {
        val result = WatchingState.isPosterWatched(
            watchedKeys = emptySet(),
            item = MetaPreview(id = "tmdb:123", type = "tv", name = "Show"),
            fullyWatchedSeriesKeys = setOf(watchedItemKey("series", "tmdb:123")),
        )

        assertTrue(result)
    }

    @Test
    fun `film poster matches movie watched key`() {
        val result = WatchingState.isPosterWatched(
            watchedKeys = setOf(watchedItemKey("movie", "tt1234567")),
            item = MetaPreview(id = "tt1234567", type = "film", name = "Movie"),
        )

        assertTrue(result)
    }

    private fun watched(id: String, episode: Int, markedAtEpochMs: Long): WatchedItem =
        WatchedItem(
            id = id,
            type = "series",
            name = id,
            season = 1,
            episode = episode,
            markedAtEpochMs = markedAtEpochMs,
        )

    private fun entry(
        videoId: String,
        seasonNumber: Int?,
        episodeNumber: Int?,
        lastUpdatedEpochMs: Long = 1L,
        isCompleted: Boolean = false,
        progressPercent: Float? = null,
        source: String = "local",
    ): WatchProgressEntry =
        WatchProgressEntry(
            contentType = "series",
            parentMetaId = "show",
            parentMetaType = "series",
            videoId = videoId,
            title = "Show",
            seasonNumber = seasonNumber,
            episodeNumber = episodeNumber,
            lastPositionMs = 120_000L,
            durationMs = 1_000_000L,
            lastUpdatedEpochMs = lastUpdatedEpochMs,
            isCompleted = isCompleted,
            progressPercent = progressPercent,
            source = source,
        )
}
