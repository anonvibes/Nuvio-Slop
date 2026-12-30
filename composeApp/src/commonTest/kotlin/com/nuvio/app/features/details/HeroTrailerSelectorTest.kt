package com.nuvio.app.features.details

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class HeroTrailerSelectorTest {

    @Test
    fun `original selector prefers the earliest official trailer over later cuts`() {
        val trailers = listOf(
            trailer(id = "international", name = "International Trailer", type = "Trailer", official = true, publishedAt = "2026-04-02T10:00:00.000Z"),
            trailer(id = "trailer-2", name = "Official Trailer 2", type = "Trailer", official = true, publishedAt = "2026-03-01T10:00:00.000Z"),
            trailer(id = "original", name = "Official Trailer", type = "Trailer", official = true, publishedAt = "2026-01-15T10:00:00.000Z"),
            trailer(id = "early-teaser", type = "Teaser", official = true, publishedAt = "2025-12-01T10:00:00.000Z"),
        )

        assertEquals("original", selectOriginalTrailer(trailers)?.id)
    }

    @Test
    fun `original selector sends undated trailers last and keeps type priority`() {
        val undated = trailer(id = "undated", type = "Trailer", official = true, publishedAt = null)
        val dated = trailer(id = "dated", type = "Trailer", official = true, publishedAt = "2026-02-01")
        assertEquals("dated", selectOriginalTrailer(listOf(undated, dated))?.id)
        assertEquals("official", selectOriginalTrailer(listOf(
            trailer(id = "older-unofficial", type = "Trailer", official = false, publishedAt = "2025-01-01"),
            trailer(id = "official", type = "Trailer", official = true, publishedAt = "2026-01-01"),
        ))?.id)
        assertNull(selectOriginalTrailer(emptyList()))
        assertNull(selectOriginalTrailer(listOf(trailer(id = "blank", key = ""), trailer(id = "other", site = "Vimeo"))))
    }

    @Test
    fun `original selector prefers a real trailer name over earlier promos`() {
        val trailers = listOf(
            trailer(id = "first-look", name = "Comic-Con First Look", official = true, publishedAt = "2015-07-11"),
            trailer(id = "official-1", name = "Official Trailer 1", official = true, publishedAt = "2016-01-19"),
            trailer(id = "blitz", name = "Blitz Trailer", official = true, publishedAt = "2016-03-15"),
            trailer(id = "imax", name = "Suicide Squad IMAX® Trailer #2", official = true, publishedAt = "2016-04-01"),
            trailer(id = "remix", name = "Official Comic-Con Soundtrack Remix", official = true, publishedAt = "2015-07-12"),
        )

        assertEquals("official-1", selectOriginalTrailer(trailers)?.id)
    }

    @Test
    fun `original ordering lists oldest first with undated last`() {
        val sorted = listOf(
            trailer(id = "c", publishedAt = "2026-03-01"),
            trailer(id = "none", publishedAt = null),
            trailer(id = "a", publishedAt = "2026-01-01"),
            trailer(id = "b", publishedAt = "2026-02-01"),
        ).sortedWith(originalTrailerFirst).map { it.id }
        assertEquals(listOf("a", "b", "c", "none"), sorted)
    }

    private fun trailer(
        id: String,
        key: String = id,
        name: String = id,
        site: String = "YouTube",
        type: String = "Trailer",
        official: Boolean = false,
        publishedAt: String? = null,
        seasonNumber: Int? = null,
    ): MetaTrailer =
        MetaTrailer(
            id = id,
            key = key,
            name = name,
            site = site,
            type = type,
            official = official,
            publishedAt = publishedAt,
            seasonNumber = seasonNumber,
        )
}
