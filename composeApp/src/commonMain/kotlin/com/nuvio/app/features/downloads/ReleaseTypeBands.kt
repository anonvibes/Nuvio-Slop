package com.nuvio.app.features.downloads

/** The kinds of release a download can be, from leanest to largest. */
enum class ReleaseType {
    COMPACT,
    STREAMING,
    BLURAY_ENCODE,
    REMUX,
}

/**
 * Typical bitrate ranges of each [ReleaseType] at one resolution. [upperKbps] holds where each
 * type ends, in [ReleaseType] order; the last one is where the scale ends. These are rough
 * ranges to explain the limit, not rules the filter applies.
 */
internal class ReleaseTypeBands(val upperKbps: List<Int>) {
    init {
        require(upperKbps.size == ReleaseType.entries.size)
    }

    companion object {
        private val FHD = ReleaseTypeBands(listOf(4_000, 10_000, 20_000, 40_000))
        private val UHD = ReleaseTypeBands(listOf(10_000, 30_000, 50_000, 90_000))

        /** The bands for [tier]'s preview; only 1080p and 4K are previewed. */
        fun forTier(tier: StreamResolutionTier): ReleaseTypeBands =
            if (tier == StreamResolutionTier.UHD_4K) UHD else FHD
    }
}

/** The resolutions the Data use card can preview. */
internal val previewTiers: List<StreamResolutionTier> =
    listOf(StreamResolutionTier.FHD_1080, StreamResolutionTier.UHD_4K)
