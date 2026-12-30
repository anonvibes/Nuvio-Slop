package com.nuvio.app.features.tracking

data class TrackingMembershipResolution(
    val providerId: TrackingProviderId,
    val requestedListKey: String,
    val resolvedListKey: String,
)

enum class TrackingMembershipRemovalImpact {
    WATCHED_HISTORY,
    RATING,
}

data class TrackingMembershipRemovalConfirmation(
    val providerId: TrackingProviderId,
    val impacts: Set<TrackingMembershipRemovalImpact>,
)

data class TrackingMembershipApplyResult(
    val resolutions: List<TrackingMembershipResolution> = emptyList(),
    val requiredRemovalConfirmations: List<TrackingMembershipRemovalConfirmation> = emptyList(),
) {
    val requiresRemovalConfirmation: Boolean
        get() = requiredRemovalConfirmations.isNotEmpty()
}
