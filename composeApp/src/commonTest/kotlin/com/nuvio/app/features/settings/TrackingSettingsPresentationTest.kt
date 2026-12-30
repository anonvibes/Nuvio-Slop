package com.nuvio.app.features.settings

import com.nuvio.app.features.simkl.SimklConnectionMode
import com.nuvio.app.features.trakt.MoreLikeThisSourcePreference
import com.nuvio.app.features.trakt.TraktConnectionMode
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class TrackingSettingsPresentationTest {

    @Test
    fun `Trakt recommendations fall back visually without rewriting preference`() {
        val stored = MoreLikeThisSourcePreference.TRAKT

        assertEquals(
            MoreLikeThisSourcePreference.TMDB,
            effectiveTrackingRecommendationsSource(stored, traktConnected = false),
        )
        assertEquals(
            MoreLikeThisSourcePreference.TRAKT,
            effectiveTrackingRecommendationsSource(stored, traktConnected = true),
        )
        assertEquals(MoreLikeThisSourcePreference.TRAKT, stored)
    }
}
