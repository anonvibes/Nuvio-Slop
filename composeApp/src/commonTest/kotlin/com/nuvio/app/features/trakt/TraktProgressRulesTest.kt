package com.nuvio.app.features.trakt

import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.WatchProgressSourceTraktPlayback
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.yield
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class TraktProgressRulesTest {

    @Test
    fun `progress of one percent or less stays a percentage`() {
        assertEquals(1f, normalizeTraktProgressPercent(1f))
        assertEquals(0.5f, normalizeTraktProgressPercent(0.5f))
        assertEquals(100f, normalizeTraktProgressPercent(120f))
        assertNull(normalizeTraktProgressPercent(Float.NaN))
    }

    @Test
    fun `shows sharing an IMDb id go under their own ids`() {
        val shared = sharedTraktImdbIds(listOf("tt1", "tt1", "tt2", null))

        assertEquals(setOf("tt1"), shared)
        assertEquals("tmdb:10", traktShowContentId(TraktExternalIds(imdb = "tt1", tmdb = 10), "A", shared))
        assertEquals("trakt:7", traktShowContentId(TraktExternalIds(imdb = "tt1", trakt = 7), "B", shared))
        assertEquals("tt2", traktShowContentId(TraktExternalIds(imdb = "tt2", tmdb = 20), "C", shared))
    }

    @Test
    fun `a renumbered paused episode still knows its Trakt numbers`() {
        val renumbered = WatchProgressEntry(
            contentType = "series",
            parentMetaId = "tmdb:5",
            parentMetaType = "series",
            videoId = "tmdb:5:1:25",
            title = "Show",
            seasonNumber = 2,
            episodeNumber = 1,
            lastPositionMs = 0L,
            durationMs = 0L,
            lastUpdatedEpochMs = 1L,
            source = WatchProgressSourceTraktPlayback,
        )

        assertEquals(1 to 25, renumbered.traktPlaybackEpisodeNumbers())
        assertNull(renumbered.copy(videoId = "other").traktPlaybackEpisodeNumbers())
    }

    @Test
    fun `a superseded refresh ends without cancelling its caller`() = runTest {
        val refresh = CompletableDeferred<Unit>()
        val caller = async {
            refresh.awaitUnlessSuperseded()
            true
        }
        yield()
        refresh.cancel()

        assertTrue(caller.await())
    }
}
