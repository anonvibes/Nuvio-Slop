package com.nuvio.app.features.home

import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.toContinueWatchingItem
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class HomeScreenTest {

    @Test
    fun `home remains loading while initial addon manifests are pending`() {
        assertTrue(
            shouldShowInitialHomeLoading(
                hasRenderableHomeRows = false,
                addonManifestsLoading = true,
                homeCatalogLoading = false,
            ),
        )
    }

    @Test
    fun `home does not show loading over rows or a terminal empty state`() {
        assertFalse(
            shouldShowInitialHomeLoading(
                hasRenderableHomeRows = true,
                addonManifestsLoading = true,
                homeCatalogLoading = true,
            ),
        )
        assertFalse(
            shouldShowInitialHomeLoading(
                hasRenderableHomeRows = false,
                addonManifestsLoading = false,
                homeCatalogLoading = false,
            ),
        )
    }

    @Test
    fun `home collapses hero space for terminal empty content`() {
        assertFalse(
            shouldShowHomeHeroSlot(
                heroEnabled = true,
                hasHeroItems = false,
                isResolvingHeroSources = false,
                hasRenderableHomeRows = false,
            ),
        )
        assertTrue(
            shouldShowHomeHeroSlot(
                heroEnabled = true,
                hasHeroItems = false,
                isResolvingHeroSources = true,
                hasRenderableHomeRows = false,
            ),
        )
    }

    @Test
    fun `continue watching artwork selection skips blank values`() {
        val progress = progressEntry(
            videoId = "show:1:4",
            title = "Show",
            lastUpdatedEpochMs = 500L,
        ).copy(
            logo = " ",
            poster = "https://example.test/poster.jpg",
            background = "\t",
            episodeThumbnail = "",
        )

        val item = progress.toContinueWatchingItem()

        assertEquals("https://example.test/poster.jpg", item.imageUrl)
        assertEquals("https://example.test/poster.jpg", item.poster)
        assertNull(item.logo)
        assertNull(item.background)
        assertNull(item.episodeThumbnail)
    }

    private fun progressEntry(
        videoId: String,
        title: String,
        lastUpdatedEpochMs: Long,
        seasonNumber: Int? = 1,
        episodeNumber: Int? = 4,
        episodeTitle: String? = "Episode",
        isCompleted: Boolean = false,
    ): WatchProgressEntry =
        WatchProgressEntry(
            contentType = if (seasonNumber != null && episodeNumber != null) "series" else "movie",
            parentMetaId = videoId.substringBefore(':'),
            parentMetaType = if (seasonNumber != null && episodeNumber != null) "series" else "movie",
            videoId = videoId,
            title = title,
            seasonNumber = seasonNumber,
            episodeNumber = episodeNumber,
            episodeTitle = episodeTitle,
            lastPositionMs = if (seasonNumber != null && episodeNumber != null) 120_000L else 60_000L,
            durationMs = 1_000_000L,
            lastUpdatedEpochMs = lastUpdatedEpochMs,
            isCompleted = isCompleted,
        )
}
