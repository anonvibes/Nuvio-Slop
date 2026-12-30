package com.nuvio.app.features.settings

import com.nuvio.app.features.tracking.MoreLikeThisSourcePreference

internal fun effectiveTrackingRecommendationsSource(
    source: MoreLikeThisSourcePreference,
): MoreLikeThisSourcePreference {
    if (source == MoreLikeThisSourcePreference.SIMKL) {
        com.nuvio.app.features.simkl.SimklAuthRepository.ensureLoaded()
        if (!com.nuvio.app.features.simkl.SimklAuthRepository.isAuthenticated.value) {
            return MoreLikeThisSourcePreference.TMDB
        }
    }
    return source
}

