package com.nuvio.app.features.settings

import com.nuvio.app.features.trakt.MoreLikeThisSourcePreference

internal fun effectiveTrackingRecommendationsSource(
    source: MoreLikeThisSourcePreference,
    traktConnected: Boolean,
): MoreLikeThisSourcePreference {
    if (source == MoreLikeThisSourcePreference.TRAKT && !traktConnected) {
        return MoreLikeThisSourcePreference.TMDB
    }
    if (source == MoreLikeThisSourcePreference.SIMKL) {
        com.nuvio.app.features.simkl.SimklAuthRepository.ensureLoaded()
        if (!com.nuvio.app.features.simkl.SimklAuthRepository.isAuthenticated.value) {
            return MoreLikeThisSourcePreference.TMDB
        }
    }
    return source
}

