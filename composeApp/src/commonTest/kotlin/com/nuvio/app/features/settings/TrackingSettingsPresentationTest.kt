package com.nuvio.app.features.settings

import com.nuvio.app.features.tracking.MoreLikeThisSourcePreference
import kotlin.test.Test
import kotlin.test.assertEquals

class TrackingSettingsPresentationTest {

    @Test
    fun `TMDB recommendations are shown as saved`() {
        assertEquals(
            MoreLikeThisSourcePreference.TMDB,
            effectiveTrackingRecommendationsSource(MoreLikeThisSourcePreference.TMDB),
        )
    }
}
