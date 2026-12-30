package com.nuvio.app.features.home

import com.nuvio.app.features.cloud.CloudLibraryFile
import com.nuvio.app.features.cloud.CloudLibraryItem
import com.nuvio.app.features.cloud.CloudLibraryItemType
import com.nuvio.app.features.cloud.CloudLibraryProviderState
import com.nuvio.app.features.cloud.CloudLibraryUiState
import com.nuvio.app.features.cloud.playbackVideoId
import com.nuvio.app.features.debrid.DebridProviders
import com.nuvio.app.features.watchprogress.CachedInProgressItem
import com.nuvio.app.features.watchprogress.CachedNextUpItem
import com.nuvio.app.features.watchprogress.ContinueWatchingClickAction
import com.nuvio.app.features.watchprogress.ContinueWatchingItem
import com.nuvio.app.features.watchprogress.ContinueWatchingSortMode
import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.WatchProgressSourceTraktHistory
import com.nuvio.app.features.watchprogress.nextUpDismissKey
import com.nuvio.app.features.watchprogress.parseReleaseDateToEpochMs
import com.nuvio.app.features.watchprogress.resolvedProgressKey
import com.nuvio.app.features.watchprogress.toContinueWatchingItem
import com.nuvio.app.features.watched.WatchedItem
import com.nuvio.app.features.watching.domain.WatchingContentRef
import kotlinx.serialization.json.Json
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

    private fun continueWatchingItem(
        videoId: String,
        subtitle: String,
        seasonNumber: Int? = 1,
        episodeNumber: Int? = 4,
        seedSeasonNumber: Int? = seasonNumber,
        seedEpisodeNumber: Int? = episodeNumber,
        imageUrl: String? = null,
        logo: String? = null,
        episodeThumbnail: String? = null,
    ): ContinueWatchingItem =
        ContinueWatchingItem(
            parentMetaId = videoId.substringBefore(':'),
            parentMetaType = "series",
            videoId = videoId,
            title = "Show",
            subtitle = subtitle,
            imageUrl = imageUrl,
            logo = logo,
            seasonNumber = seasonNumber,
            episodeNumber = episodeNumber,
            episodeTitle = subtitle.substringAfterLast(" • ", "Episode"),
            episodeThumbnail = episodeThumbnail,
            isNextUp = true,
            nextUpSeedSeasonNumber = seedSeasonNumber,
            nextUpSeedEpisodeNumber = seedEpisodeNumber,
            resumePositionMs = 0L,
            durationMs = 0L,
            progressFraction = 0f,
        )

    private fun watchedItem(
        id: String,
        season: Int,
        episode: Int,
        markedAtEpochMs: Long,
    ): WatchedItem =
        WatchedItem(
            id = id,
            type = "series",
            name = "Show",
            season = season,
            episode = episode,
            markedAtEpochMs = markedAtEpochMs,
        )

    private fun cachedNextUpItem(
        released: String?,
        hasAired: Boolean,
    ): CachedNextUpItem =
        CachedNextUpItem(
            contentId = "show",
            contentType = "series",
            name = "Show",
            videoId = "show:1:2",
            season = 1,
            episode = 2,
            released = released,
            hasAired = hasAired,
            lastWatched = 1_000L,
            sortTimestamp = 1_000L,
            seedSeason = 1,
            seedEpisode = 1,
        )

    private companion object {
        const val MILLIS_PER_DAY = 24L * 60L * 60L * 1000L
    }
}
