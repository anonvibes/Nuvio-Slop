package com.nuvio.app.features.tracking

import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class TrackingReadsTest {
    @Test
    fun `content type support filters provider specific statuses`() {
        val seriesOnly = tab("simkl:watching").copy(supportedContentTypes = setOf("series"))

        assertTrue(seriesOnly.supportsContentType("SERIES"))
        assertFalse(seriesOnly.supportsContentType("movie"))
        assertTrue(tab("trakt:watchlist").supportsContentType("movie"))
    }

    private fun tab(
        key: String,
        providerId: TrackingProviderId? = TrackingProviderId.SIMKL,
        selectionGroup: String? = null,
    ) = TrackingLibraryTab(
        key = key,
        title = key,
        providerId = providerId,
        kind = TrackingLibraryTabKind.STATUS,
        selectionGroup = selectionGroup,
    )
}
