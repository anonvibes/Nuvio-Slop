package com.nuvio.app.features.streams

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals

class StreamLinkCacheRepositoryTest {

    @Test
    fun `a saved link turns back into a playable source`() {
        val saved = CachedStreamLink(
            url = "https://example.com/a.mkv",
            streamName = "1080p",
            addonName = "Addon",
            addonId = "addon",
            cachedAtMs = 1,
            requestHeaders = mapOf("Referer" to "https://example.com"),
        )

        val stream = saved.toStreamItem()!!

        assertEquals(saved.url, stream.playableDirectUrl)
        assertEquals(saved.requestHeaders, stream.behaviorHints.proxyHeaders?.request)
        assertEquals(null, saved.copy(url = "").toStreamItem())
    }

    @Test
    fun `movie cache key keeps legacy type and video id shape`() {
        val key = StreamLinkCacheRepository.contentKey(
            type = "movie",
            videoId = "tt123",
        )

        assertEquals("movie|tt123", key)
    }

    @Test
    fun `episode cache key is scoped to parent show and episode`() {
        val firstEpisode = StreamLinkCacheRepository.contentKey(
            type = "series",
            videoId = "video-id",
            parentMetaId = "tt999",
            season = 1,
            episode = 1,
        )
        val secondEpisode = StreamLinkCacheRepository.contentKey(
            type = "series",
            videoId = "video-id",
            parentMetaId = "tt999",
            season = 1,
            episode = 2,
        )

        assertNotEquals(firstEpisode, secondEpisode)
        assertEquals("series|tt999|s1|e1|video-id", firstEpisode)
    }
}
